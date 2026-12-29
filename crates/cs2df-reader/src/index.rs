use crate::{
    BlindRow, BombEventKind, BombRow, ClutchRow, DamageRow, EconomyRow, GrenadeRow, KillRow,
    Manifest, MatchRow, Phase, PlayerRow, PlayerStatsRow, ReaderError, Result, RoundRow, TeamKey,
};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct CombatStreams {
    pub match_row: MatchRow,
    pub players: Vec<PlayerRow>,
    pub rounds: Vec<RoundRow>,
    pub kills: Vec<KillRow>,
}

#[derive(Debug, Clone)]
pub struct CoreStreams {
    pub match_row: MatchRow,
    pub players: Vec<PlayerRow>,
    pub rounds: Vec<RoundRow>,
    pub kills: Vec<KillRow>,
    pub damages: Vec<DamageRow>,
    pub player_economies: Vec<EconomyRow>,
}

#[derive(Debug, Clone)]
pub struct FullStreams {
    pub core: CoreStreams,
    pub player_stats: Vec<PlayerStatsRow>,
    pub blinds: Vec<BlindRow>,
    pub bombs: Vec<BombRow>,
    pub grenades: Vec<GrenadeRow>,
    pub clutches: Vec<ClutchRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundEventWindow {
    pub start_tick: i64,
    pub freeze_end_tick: i64,
    pub result_tick: i64,
    pub event_end_tick: i64,
}
impl RoundEventWindow {
    pub fn contains(self, tick: i64) -> bool {
        (self.freeze_end_tick..=self.event_end_tick).contains(&tick)
    }
    /// Source damage can legitimately occur during freeze time, unlike ordinary combat events.
    pub fn contains_damage(self, tick: i64) -> bool {
        (self.start_tick..=self.event_end_tick).contains(&tick)
    }
}
/// Winner determination is not the end of the observation window for a nonfinal round.
pub fn event_end_tick(result_tick: i64, next_start_tick: Option<i64>) -> i64 {
    next_start_tick.map_or(result_tick, |tick| tick.saturating_sub(1))
}

#[derive(Debug, Clone)]
pub struct CoreIndex {
    pub player_by_steam_id: HashMap<String, usize>,
    pub round_by_number: BTreeMap<i64, usize>,
    pub event_windows: BTreeMap<i64, RoundEventWindow>,
    pub post_round_kill_rows: usize,
    pub post_round_damage_rows: usize,
    pub pre_freeze_damage_rows: usize,
}
fn invalid(key: &str, detail: impl Into<String>) -> ReaderError {
    ReaderError::new(key, Phase::Validate, detail)
}
impl CombatStreams {
    pub fn validate(&self, manifest: &Manifest) -> Result<CoreIndex> {
        validate_selected(
            manifest,
            &self.match_row,
            &self.players,
            &self.rounds,
            &self.kills,
            &[],
            &[],
        )
    }
}
impl CoreStreams {
    /// Validate only the selected core streams and build indexes without sorting
    /// player rows or reordering event streams. This is not full-package QA.
    pub fn validate(&self, manifest: &Manifest) -> Result<CoreIndex> {
        validate_selected(
            manifest,
            &self.match_row,
            &self.players,
            &self.rounds,
            &self.kills,
            &self.damages,
            &self.player_economies,
        )
    }
}
fn validate_selected(
    manifest: &Manifest,
    m: &MatchRow,
    players: &[PlayerRow],
    rounds: &[RoundRow],
    kills: &[KillRow],
    damages: &[DamageRow],
    player_economies: &[EconomyRow],
) -> Result<CoreIndex> {
    if m.map_name != manifest.map_name
        || m.tickrate != manifest.tickrate
        || m.tickrate <= 0
        || !m.duration_seconds.is_finite()
        || m.duration_seconds <= 0.
        || m.source.is_empty()
        || m.team_a.team_key != TeamKey::TeamA
        || m.team_b.team_key != TeamKey::TeamB
        || m.team_a.score < 0
        || m.team_b.score < 0
    {
        return Err(invalid(
            "match",
            "manifest/metadata mismatch or invalid match fields",
        ));
    }
    let mut player_by_steam_id = HashMap::new();
    for (i, p) in players.iter().enumerate() {
        if p.steam_id64.len() != 17
            || !p.steam_id64.bytes().all(|b| b.is_ascii_digit())
            || p.name.is_empty()
            || player_by_steam_id.insert(p.steam_id64.clone(), i).is_some()
        {
            return Err(invalid(
                "players",
                format!("invalid or duplicate player row {i}"),
            ));
        }
    }
    let mut round_by_number = BTreeMap::new();
    let mut event_windows = BTreeMap::new();
    for (i, r) in rounds.iter().enumerate() {
        if r.round_number <= 0
            || r.start_tick <= 0
            || r.start_tick >= r.freeze_end_tick
            || r.freeze_end_tick > r.end_tick
            || r.team_a_side == r.team_b_side
            || r.team_a_score_before < 0
            || r.team_b_score_before < 0
            || round_by_number.insert(r.round_number, i).is_some()
        {
            return Err(invalid(
                "rounds",
                format!("invalid or duplicate round row {i}"),
            ));
        }
    }
    let ordered: Vec<_> = round_by_number.iter().collect();
    for (i, (&n, &row)) in ordered.iter().copied().enumerate() {
        let r = &rounds[row];
        let next = ordered
            .get(i + 1)
            .map(|(&nr, &ri)| (nr, rounds[ri].start_tick));
        if n != i as i64 + 1 || next.is_some_and(|(nr, start)| nr != n + 1 || start <= r.end_tick) {
            return Err(invalid(
                "rounds",
                format!("noncontiguous or overlapping round {n}"),
            ));
        }
        let end = event_end_tick(r.end_tick, next.map(|(_, s)| s));
        event_windows.insert(
            n,
            RoundEventWindow {
                start_tick: r.start_tick,
                freeze_end_tick: r.freeze_end_tick,
                result_tick: r.end_tick,
                event_end_tick: end,
            },
        );
    }
    let player_valid = |p: usize| p < players.len();
    let mut post_round_kill_rows = 0;
    let mut post_round_damage_rows = 0;
    let mut pre_freeze_damage_rows = 0;
    for (i, k) in kills.iter().enumerate() {
        post_round_kill_rows += usize::from(
            k.tick > check_event(&event_windows, "kills", i, k.round_number, k.tick)?.result_tick,
        );
        if !player_valid(k.victim_index)
            || [k.killer_index, k.assister_index, k.flash_assister_index]
                .into_iter()
                .flatten()
                .any(|p| !player_valid(p))
            || k.weapon.is_empty()
            || k.penetrated_objects < 0
            || (k.flash_assist && k.flash_assister_index.is_none())
        {
            return Err(invalid(
                "kills",
                format!("invalid reference or field at row {i}"),
            ));
        }
    }
    for (i, d) in damages.iter().enumerate() {
        let window = check_event(&event_windows, "damages", i, d.round_number, d.tick)?;
        post_round_damage_rows += usize::from(d.tick > window.result_tick);
        pre_freeze_damage_rows += usize::from(d.tick < window.freeze_end_tick);
        if !player_valid(d.victim_index)
            || d.attacker_index.is_some_and(|p| !player_valid(p))
            || d.weapon.is_empty()
            || d.health_damage < 0
            || d.health_damage_raw < 0
            || d.armor_damage < 0
            || !(0..=100).contains(&d.victim_health_before)
            || !(0..=100).contains(&d.victim_armor_after)
            || d.health_damage != d.health_damage_raw.min(d.victim_health_before)
        {
            return Err(invalid(
                "damages",
                format!("invalid reference or damage field at row {i}"),
            ));
        }
    }
    let mut economies = HashSet::new();
    for (i, e) in player_economies.iter().enumerate() {
        if !round_by_number.contains_key(&e.round_number)
            || !player_valid(e.player_index)
            || e.start_money < 0
            || e.money_spent < 0
            || e.equipment_value < 0
            || !economies.insert((e.round_number, e.player_index))
        {
            return Err(invalid(
                "playerEconomies",
                format!("invalid or duplicate economy row {i}"),
            ));
        }
    }
    Ok(CoreIndex {
        player_by_steam_id,
        round_by_number,
        event_windows,
        post_round_kill_rows,
        post_round_damage_rows,
        pre_freeze_damage_rows,
    })
}

fn check_event(
    windows: &BTreeMap<i64, RoundEventWindow>,
    key: &str,
    i: usize,
    round: i64,
    tick: i64,
) -> Result<RoundEventWindow> {
    let window = windows
        .get(&round)
        .copied()
        .ok_or_else(|| invalid(key, format!("unknown round at row {i}")))?;
    let contains = if key == "damages" {
        window.contains_damage(tick)
    } else {
        window.contains(tick)
    };
    if !contains {
        return Err(invalid(
            key,
            format!("event outside canonical window at row {i}"),
        ));
    }
    Ok(window)
}

impl FullStreams {
    /// Relational validation of all eleven required streams. Source aggregate
    /// stats remain observations; this does not derive analytical facts or
    /// replace the strict producer package validator.
    pub fn validate(&self, manifest: &Manifest) -> Result<CoreIndex> {
        let index = self.core.validate(manifest)?;
        let valid_player = |i: usize| i < self.core.players.len();
        let windows = &index.event_windows;
        let mut seen = HashSet::new();
        for (i, s) in self.player_stats.iter().enumerate() {
            if !valid_player(s.player_index)
                || !seen.insert(s.player_index)
                || s.damage_health < 0
                || s.damage_armor < 0
                || s.utility_damage < 0
                || ![
                    s.adr,
                    s.kast,
                    s.average_utility_damage_per_round,
                    s.enemy_flash_duration_seconds,
                    s.team_flash_duration_seconds,
                ]
                .into_iter()
                .all(|n| n.is_finite() && n >= 0.)
                || s.kast > 100.
            {
                return Err(invalid(
                    "playerStats",
                    format!("invalid or duplicate source stats at row {i}"),
                ));
            }
        }
        for (i, b) in self.blinds.iter().enumerate() {
            check_event(windows, "blinds", i, b.round_number, b.tick)?;
            if !valid_player(b.flasher_index)
                || !valid_player(b.flashed_index)
                || !(0.0..=6.0).contains(&b.duration_seconds)
            {
                return Err(invalid(
                    "blinds",
                    format!("invalid reference or duration at row {i}"),
                ));
            }
        }
        for (i, b) in self.bombs.iter().enumerate() {
            check_event(windows, "bombs", i, b.round_number, b.tick)?;
            if b.actor_index.is_some_and(|p| !valid_player(p))
                || b.site.as_deref().is_some_and(|s| !matches!(s, "a" | "b"))
                || (matches!(
                    b.event_type,
                    BombEventKind::Planted | BombEventKind::Defused
                ) && b.actor_index.is_none())
            {
                return Err(invalid(
                    "bombs",
                    format!("invalid actor or site at row {i}"),
                ));
            }
        }
        // Stable chronological projection for lifecycle validation only. The
        // original row order and identities remain untouched for consumers.
        let mut bomb_order: Vec<_> = self.bombs.iter().enumerate().collect();
        bomb_order.sort_by_key(|(_, b)| (b.round_number, b.tick));
        let mut planted = HashSet::new();
        for (i, b) in bomb_order {
            match b.event_type {
                BombEventKind::Planted => {
                    planted.insert(b.round_number);
                }
                BombEventKind::Exploded | BombEventKind::Defused
                    if !planted.contains(&b.round_number) =>
                {
                    return Err(invalid(
                        "bombs",
                        format!("terminal bomb event before plant at row {i}"),
                    ))
                }
                _ => {}
            }
        }
        for (i, g) in self.grenades.iter().enumerate() {
            check_event(windows, "grenades", i, g.round_number, g.throw_tick)?;
            check_event(windows, "grenades", i, g.round_number, g.effect_tick)?;
            if let Some(t) = g.destroy_tick {
                check_event(windows, "grenades", i, g.round_number, t)?;
            }
            if !valid_player(g.thrower_index)
                || g.throw_tick > g.effect_tick
                || g.destroy_tick.is_some_and(|t| t < g.effect_tick)
            {
                return Err(invalid(
                    "grenades",
                    format!("invalid thrower or lifecycle at row {i}"),
                ));
            }
        }
        for (i, c) in self.clutches.iter().enumerate() {
            check_event(windows, "clutches", i, c.round_number, c.tick)?;
            if !valid_player(c.clutcher_index)
                || !(1..=5).contains(&c.opponent_count)
                || c.kill_count > 5
            {
                return Err(invalid(
                    "clutches",
                    format!("invalid reference or count at row {i}"),
                ));
            }
        }
        Ok(index)
    }
}
