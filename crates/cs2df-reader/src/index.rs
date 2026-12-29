use crate::{
    DamageRow, EconomyRow, KillRow, Manifest, MatchRow, Phase, PlayerRow, ReaderError, Result,
    RoundRow, TeamKey,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundEventWindow {
    pub freeze_end_tick: i64,
    pub result_tick: i64,
    pub event_end_tick: i64,
}
impl RoundEventWindow {
    pub fn contains(self, tick: i64) -> bool {
        (self.freeze_end_tick..=self.event_end_tick).contains(&tick)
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
                freeze_end_tick: r.freeze_end_tick,
                result_tick: r.end_tick,
                event_end_tick: end,
            },
        );
    }
    let player_valid = |p: usize| p < players.len();
    let check_event = |key: &str, i: usize, round: i64, tick: i64| -> Result<bool> {
        let window = event_windows
            .get(&round)
            .ok_or_else(|| invalid(key, format!("unknown round at row {i}")))?;
        if !window.contains(tick) {
            return Err(invalid(
                key,
                format!("event outside canonical window at row {i}"),
            ));
        }
        Ok(tick > window.result_tick)
    };
    let mut post_round_kill_rows = 0;
    let mut post_round_damage_rows = 0;
    for (i, k) in kills.iter().enumerate() {
        post_round_kill_rows += usize::from(check_event("kills", i, k.round_number, k.tick)?);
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
        post_round_damage_rows += usize::from(check_event("damages", i, d.round_number, d.tick)?);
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
    })
}
