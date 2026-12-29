use crate::{BombEventKind, EconomyType, GrenadeType, Side, TeamKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Pos3 {
    pub x: i64,
    pub y: i64,
    pub z: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerRow {
    #[serde(rename = "steamId64")]
    pub steam_id64: String,
    pub name: String,
    pub team_key: TeamKey,
    pub crosshair_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMatchInfo {
    pub team_key: TeamKey,
    pub name: Option<String>,
    pub score: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchRow {
    pub map_name: String,
    pub tickrate: i64,
    pub duration_seconds: f64,
    pub server_name: Option<String>,
    pub source: String,
    pub team_a: TeamMatchInfo,
    pub team_b: TeamMatchInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KillRow {
    pub round_number: i64,
    pub tick: i64,
    pub killer_index: Option<usize>,
    pub victim_index: usize,
    pub assister_index: Option<usize>,
    pub flash_assister_index: Option<usize>,
    pub weapon: String,
    pub killer_active_weapon: Option<String>,
    pub victim_active_weapon: Option<String>,
    pub headshot: bool,
    pub flash_assist: bool,
    pub trade_kill: bool,
    pub trade_death: bool,
    pub through_smoke: bool,
    pub no_scope: bool,
    pub penetrated_objects: i64,
    pub killer_position: Option<Pos3>,
    pub victim_position: Pos3,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub killer_blinded: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DamageRow {
    pub round_number: i64,
    pub tick: i64,
    pub attacker_index: Option<usize>,
    pub victim_index: usize,
    pub weapon: String,
    pub hitgroup: String,
    pub health_damage: i64,
    pub health_damage_raw: i64,
    pub armor_damage: i64,
    pub victim_health_before: i64,
    pub victim_armor_after: i64,
    pub attacker_position: Option<Pos3>,
    pub victim_position: Pos3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EconomyRow {
    pub round_number: i64,
    pub player_index: usize,
    pub start_money: i64,
    pub money_spent: i64,
    pub equipment_value: i64,
    #[serde(rename = "type")]
    pub eco_type: EconomyType,
    pub has_armor: bool,
    pub has_helmet: bool,
    pub has_defuse_kit: bool,
    pub primary_weapon: Option<String>,
    pub secondary_weapon: Option<String>,
    pub grenade_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grenades: Option<Vec<GrenadeType>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundRow {
    pub round_number: i64,
    pub start_tick: i64,
    pub freeze_end_tick: i64,
    pub end_tick: i64,
    pub team_a_side: Side,
    pub team_b_side: Side,
    pub team_a_score_before: i64,
    pub team_b_score_before: i64,
    pub team_a_economy: EconomyType,
    pub team_b_economy: EconomyType,
    pub winner_team_key: TeamKey,
    pub winner_side: Side,
    pub end_reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolVersion {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DemoRef {
    pub hash: Option<String>,
    pub source_file_name: Option<String>,
    pub game_build: Option<u64>,
    pub header_build_number: Option<i32>,
    pub patch_version: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub schema_version: String,
    pub exporter: ToolVersion,
    pub parser: ToolVersion,
    pub demo: DemoRef,
    pub map_name: String,
    pub tickrate: i64,
    pub exported_at: String,
    pub files: BTreeMap<String, String>,
}

impl Pos3 {
    pub fn from_opts(x: Option<f64>, y: Option<f64>, z: Option<f64>) -> Self {
        Self {
            x: round_ties_even_i64(x.filter(|v| v.is_finite()).unwrap_or(0.0)),
            y: round_ties_even_i64(y.filter(|v| v.is_finite()).unwrap_or(0.0)),
            z: round_ties_even_i64(z.filter(|v| v.is_finite()).unwrap_or(0.0)),
        }
    }

    pub fn from_opts_nullable(x: Option<f64>, y: Option<f64>, z: Option<f64>) -> Option<Self> {
        let xf = x.filter(|v| v.is_finite());
        let yf = y.filter(|v| v.is_finite());
        let zf = z.filter(|v| v.is_finite());
        if xf.is_none() && yf.is_none() && zf.is_none() {
            return None;
        }
        Some(Self {
            x: round_ties_even_i64(xf.unwrap_or(0.0)),
            y: round_ties_even_i64(yf.unwrap_or(0.0)),
            z: round_ties_even_i64(zf.unwrap_or(0.0)),
        })
    }
}

impl DemoRef {
    pub fn from_header(
        path: &Path,
        hash: Option<String>,
        header: &HashMap<String, String>,
    ) -> Self {
        let positive = |key: &str| header.get(key)?.parse::<i32>().ok().filter(|&n| n > 0);
        Self {
            hash,
            source_file_name: path.file_name().map(|s| s.to_string_lossy().into_owned()),
            // The header exposes engine/protocol numbers, not a Steam public build ID.
            game_build: None,
            header_build_number: positive("build_num"),
            patch_version: positive("patch_version"),
        }
    }
}

pub fn round_ties_even_i64(v: f64) -> i64 {
    if v.is_finite() {
        v.round_ties_even() as i64
    } else {
        0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlindRow {
    pub round_number: i64,
    pub tick: i64,
    pub flash_id: Option<String>,
    pub flasher_index: usize,
    pub flashed_index: usize,
    pub duration_seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BombRow {
    pub round_number: i64,
    pub tick: i64,
    #[serde(rename = "type")]
    pub event_type: BombEventKind,
    pub site: Option<String>,
    pub actor_index: Option<usize>,
    pub position: Pos3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrenadeRow {
    pub round_number: i64,
    pub grenade_id: Option<String>,
    pub throw_tick: i64,
    pub effect_tick: i64,
    pub destroy_tick: Option<i64>,
    pub grenade: GrenadeType,
    pub thrower_index: usize,
    pub throw_position: Pos3,
    pub effect_position: Pos3,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fire_points: Option<Vec<Pos3>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClutchRow {
    pub round_number: i64,
    pub tick: i64,
    pub clutcher_index: usize,
    pub opponent_count: usize,
    pub won: bool,
    pub survived: bool,
    pub kill_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerStatsRow {
    pub player_index: usize,
    pub rounds: usize,
    pub kills: usize,
    pub deaths: usize,
    pub assists: usize,
    pub damage_health: i64,
    pub damage_armor: i64,
    pub utility_damage: i64,
    pub headshot_count: usize,
    pub first_kill_count: usize,
    pub first_death_count: usize,
    pub trade_kill_count: usize,
    pub trade_death_count: usize,
    pub no_scope_kill_count: usize,
    pub wallbang_kill_count: usize,
    pub collateral_kill_count: usize,
    pub bomb_plant_count: usize,
    pub bomb_defuse_count: usize,
    pub one_kill_count: usize,
    pub two_kill_count: usize,
    pub three_kill_count: usize,
    pub four_kill_count: usize,
    pub five_kill_count: usize,
    pub vs_one_count: usize,
    pub vs_one_won_count: usize,
    pub vs_one_lost_count: usize,
    pub vs_two_count: usize,
    pub vs_two_won_count: usize,
    pub vs_two_lost_count: usize,
    pub vs_three_count: usize,
    pub vs_three_won_count: usize,
    pub vs_three_lost_count: usize,
    pub vs_four_count: usize,
    pub vs_four_won_count: usize,
    pub vs_four_lost_count: usize,
    pub vs_five_count: usize,
    pub vs_five_won_count: usize,
    pub vs_five_lost_count: usize,
    pub kast_rounds: usize,
    pub flash_assist_count: usize,
    pub enemy_flash_duration_seconds: f64,
    pub team_flash_duration_seconds: f64,
    pub combat_death_count: usize,
    pub bomb_death_count: usize,
    pub adr: f64,
    pub kast: f64,
    pub average_utility_damage_per_round: f64,
}
