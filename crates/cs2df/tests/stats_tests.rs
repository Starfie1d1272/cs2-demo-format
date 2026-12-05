use std::collections::HashMap;

use cs2df::enums::{EconomyType, Side, TeamKey};
use cs2df::events::{
    build_clutches, build_player_stats, KillRow, PlayerDirectory, PlayerRow, Pos3,
};
use cs2df::rounds::{RoundModel, RoundRow};

fn players_5v5() -> PlayerDirectory {
    let teams = [
        TeamKey::TeamA,
        TeamKey::TeamA,
        TeamKey::TeamA,
        TeamKey::TeamA,
        TeamKey::TeamA,
        TeamKey::TeamB,
        TeamKey::TeamB,
        TeamKey::TeamB,
        TeamKey::TeamB,
        TeamKey::TeamB,
    ];
    PlayerDirectory::new(
        teams
            .iter()
            .enumerate()
            .map(|(i, team)| {
                let num = 76561198000000000u64 + i as u64;
                PlayerRow {
                    steam_id64: num.to_string(),
                    name: format!("p{i}"),
                    team_key: *team,
                    crosshair_code: None,
                    steam_id_num: num,
                }
            })
            .collect(),
    )
}

fn kill(killer: Option<usize>, victim: usize, tick: i64, round_number: i64) -> KillRow {
    KillRow {
        round_number,
        tick,
        killer_index: killer,
        victim_index: victim,
        assister_index: None,
        flash_assister_index: None,
        weapon: "ak47".to_string(),
        killer_active_weapon: None,
        victim_active_weapon: None,
        headshot: false,
        flash_assist: false,
        trade_kill: false,
        trade_death: false,
        through_smoke: false,
        no_scope: false,
        penetrated_objects: 0,
        killer_position: None,
        victim_position: Pos3 { x: 0, y: 0, z: 0 },
        killer_blinded: None,
    }
}

fn round(round_number: i64, end_tick: i64, winner_team_key: TeamKey) -> RoundRow {
    let winner_side = if winner_team_key == TeamKey::TeamA {
        Side::Ct
    } else {
        Side::T
    };
    RoundRow {
        round_number,
        start_tick: 1,
        freeze_end_tick: 10,
        end_tick,
        team_a_side: Side::Ct,
        team_b_side: Side::T,
        team_a_score_before: 0,
        team_b_score_before: 0,
        team_a_economy: EconomyType::Full,
        team_b_economy: EconomyType::Full,
        winner_team_key,
        winner_side,
        end_reason: "elimination".to_string(),
    }
}

fn stats_for(
    kills: &[KillRow],
    rounds: &[RoundRow],
    players: &PlayerDirectory,
) -> Vec<cs2df::events::PlayerStatsRow> {
    build_player_stats(
        &[],
        players,
        &RoundModel::new(Vec::new(), HashMap::new()),
        rounds,
        kills,
        &[],
        &[],
        &[],
    )
}

#[test]
fn team_kills_do_not_count_for_attacker_but_still_count_as_deaths() {
    let players = players_5v5();
    let rounds = vec![round(1, 200, TeamKey::TeamA)];

    let mut team_kill = kill(Some(0), 1, 10, 1);
    team_kill.headshot = true;
    team_kill.no_scope = true;
    team_kill.penetrated_objects = 3;

    let mut first_enemy = kill(Some(0), 6, 100, 1);
    first_enemy.headshot = true;
    first_enemy.no_scope = true;
    first_enemy.penetrated_objects = 2;

    let same_tick_second = kill(Some(0), 7, 100, 1);
    let later_enemy = kill(Some(0), 8, 101, 1);
    let kills = vec![team_kill, first_enemy, same_tick_second, later_enemy];
    let stats = stats_for(&kills, &rounds, &players);

    // The team kill is a combat death, but the attacker earns no kill credit
    // and none of its headshot / no-scope / wallbang markers leak into stats.
    assert_eq!(stats[1].deaths, 1);
    assert_eq!(stats[1].combat_death_count, 1);
    assert_eq!(stats[1].bomb_death_count, 0);
    assert_eq!(stats[0].kills, 3);
    assert_eq!(stats[0].headshot_count, 1);
    assert_eq!(stats[0].no_scope_kill_count, 1);
    assert_eq!(stats[0].wallbang_kill_count, 1);
    assert_eq!(stats[0].three_kill_count, 1);
    assert_eq!(stats[0].two_kill_count, 0);
    assert_eq!(stats[0].collateral_kill_count, 2);
    assert_eq!(stats[0].first_kill_count, 1);
    assert_eq!(stats[6].first_death_count, 1);
    assert_eq!(stats[1].first_death_count, 0);
}

#[test]
fn suicide_and_environment_deaths_isolate_first_death_and_assists() {
    let players = players_5v5();
    let rounds = vec![round(1, 200, TeamKey::TeamA)];

    let mut suicide = kill(Some(9), 9, 10, 1);
    suicide.assister_index = Some(0);
    suicide.flash_assister_index = Some(1);

    let mut environment = kill(None, 9, 11, 1);
    environment.assister_index = Some(0);
    environment.flash_assister_index = Some(1);

    let enemy = kill(Some(0), 5, 20, 1);
    let kills = vec![suicide, environment, enemy];
    let stats = stats_for(&kills, &rounds, &players);

    assert_eq!(stats[9].deaths, 2);
    assert_eq!(stats[9].combat_death_count, 0);
    assert_eq!(stats[9].bomb_death_count, 2);
    assert_eq!(stats[9].first_death_count, 0);
    assert_eq!(stats[0].kills, 1);
    assert_eq!(stats[0].assists, 0);
    assert_eq!(stats[1].flash_assist_count, 0);
    assert_eq!(stats[5].first_death_count, 1);
    assert_eq!(stats[0].first_kill_count, 1);
}

fn clutch_setup(round_number: i64, kills: &mut Vec<KillRow>) {
    // Three enemies fall first, then B8 removes the rest of A0's team so A0
    // becomes the lone defender against B8 and B9.
    kills.push(kill(Some(1), 5, 10, round_number));
    kills.push(kill(Some(2), 6, 11, round_number));
    kills.push(kill(Some(3), 7, 12, round_number));
    kills.push(kill(Some(8), 1, 20, round_number));
    kills.push(kill(Some(8), 2, 21, round_number));
    kills.push(kill(Some(8), 3, 22, round_number));
    kills.push(kill(Some(8), 4, 23, round_number));
}

#[test]
fn clutches_cover_won_lost_and_survived_died_quadrants() {
    let players = players_5v5();
    let mut kills = Vec::new();

    // Round 1: won and survived.
    clutch_setup(1, &mut kills);
    kills.push(kill(Some(0), 8, 30, 1));
    kills.push(kill(Some(0), 9, 31, 1));

    // Round 2: won, but the clutcher dies to the bomb after clearing enemies.
    clutch_setup(2, &mut kills);
    kills.push(kill(Some(0), 8, 30, 2));
    kills.push(kill(Some(0), 9, 31, 2));
    kills.push(kill(None, 0, 32, 2));

    // Round 3: lost while the clutcher survives.
    clutch_setup(3, &mut kills);

    // Round 4: lost and the clutcher dies to the remaining enemy.
    clutch_setup(4, &mut kills);
    kills.push(kill(Some(0), 8, 30, 4));
    kills.push(kill(Some(9), 0, 31, 4));

    let rounds = vec![
        round(1, 100, TeamKey::TeamA),
        round(2, 100, TeamKey::TeamA),
        round(3, 100, TeamKey::TeamB),
        round(4, 100, TeamKey::TeamB),
    ];
    let clutches = build_clutches(&kills, &rounds, &players);
    // A 1v1 also gives the last opponent a clutch row; assert the four A0
    // quadrants specifically.
    let a0: Vec<_> = clutches.iter().filter(|c| c.clutcher_index == 0).collect();
    assert_eq!(a0.len(), 4);

    let by_round: HashMap<i64, _> = a0.iter().map(|c| (c.round_number, c)).collect();
    assert_eq!(by_round[&1].clutcher_index, 0);
    assert_eq!(by_round[&1].opponent_count, 2);
    assert!(by_round[&1].won && by_round[&1].survived);
    assert_eq!(by_round[&1].kill_count, 2);

    assert!(by_round[&2].won);
    assert!(!by_round[&2].survived);
    assert_eq!(by_round[&2].kill_count, 2);

    assert!(!by_round[&3].won);
    assert!(by_round[&3].survived);
    assert_eq!(by_round[&3].kill_count, 0);

    assert!(!by_round[&4].won);
    assert!(!by_round[&4].survived);
    assert_eq!(by_round[&4].kill_count, 1);
}

#[test]
fn post_round_kills_and_deaths_stay_out_of_clutch_boundaries() {
    let players = players_5v5();
    let kills = vec![
        // A0 becomes the lone defender at tick 23.
        kill(Some(8), 1, 20, 1),
        kill(Some(8), 2, 21, 1),
        kill(Some(8), 3, 22, 1),
        kill(Some(8), 4, 23, 1),
        // One enemy dies inside the round; the rest land after endTick 100.
        kill(Some(0), 8, 60, 1),
        kill(Some(0), 9, 101, 1),
        kill(Some(5), 0, 102, 1),
    ];

    let rounds = vec![round(1, 100, TeamKey::TeamA)];
    let clutches = build_clutches(&kills, &rounds, &players);
    assert_eq!(clutches.len(), 1);
    assert_eq!(clutches[0].kill_count, 1);
    assert_eq!(clutches[0].opponent_count, 5);
    // The post-round death is outside the clutch boundary...
    assert!(clutches[0].survived);
    // ...but kills.json still preserves it for deaths.
    let stats = stats_for(&kills, &rounds, &players);
    assert_eq!(stats[0].deaths, 1);
    assert_eq!(stats[0].combat_death_count, 1);
}

#[test]
fn clutch_kill_count_skips_team_kills_and_same_tick_preceding_kills() {
    let players = players_5v5();
    let kills = vec![
        kill(Some(8), 2, 20, 1),
        kill(Some(9), 3, 30, 1),
        // Same tick as the clutch trigger: a friendly kill, a kill of B8, then
        // the kill that leaves A0 alone. Only strictly later enemy kills count.
        kill(Some(0), 1, 50, 1),
        kill(Some(0), 8, 50, 1),
        kill(Some(8), 4, 50, 1),
        kill(Some(0), 9, 60, 1),
        kill(Some(0), 7, 70, 1),
    ];

    let rounds = vec![round(1, 100, TeamKey::TeamB)];
    let clutches = build_clutches(&kills, &rounds, &players);
    assert_eq!(clutches.len(), 1);
    assert_eq!(clutches[0].clutcher_index, 0);
    assert_eq!(clutches[0].opponent_count, 4);
    assert_eq!(clutches[0].kill_count, 2);
    assert!(clutches[0].survived);
}
