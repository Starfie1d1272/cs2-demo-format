//! Minimal consumer example: counts only, no player or demo identifiers.
use cs2df_reader::{DemoPackage, ReadLimits};
use std::{env, fs::File};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let path = args.next().ok_or("usage: inspect_core <zip>")?;
    let mut package = DemoPackage::open(File::open(path)?, ReadLimits::default())?;
    let scope = args.next();
    if scope.as_deref().is_some_and(|a| a == "--full") {
        let full = package.read_full()?;
        let idx = full.validate(package.manifest())?;
        println!("{} players={} rounds={} kills={} damages={} economies={} stats={} blinds={} bombs={} grenades={} clutches={} pre-freeze damage={} post-result kills={} damages={}",package.manifest().schema_version,full.core.players.len(),full.core.rounds.len(),full.core.kills.len(),full.core.damages.len(),full.core.player_economies.len(),full.player_stats.len(),full.blinds.len(),full.bombs.len(),full.grenades.len(),full.clutches.len(),idx.pre_freeze_damage_rows,idx.post_round_kill_rows,idx.post_round_damage_rows);
        return Ok(());
    }
    if scope.as_deref().is_some_and(|a| a == "--combat") {
        let combat = package.read_combat()?;
        let idx = combat.validate(package.manifest())?;
        println!(
            "{} players={} rounds={} kills={} post-result kills={}",
            package.manifest().schema_version,
            combat.players.len(),
            combat.rounds.len(),
            combat.kills.len(),
            idx.post_round_kill_rows
        );
        return Ok(());
    }
    let core = package.read_core()?;
    let idx = core.validate(package.manifest())?;
    println!(
        "{} players={} rounds={} kills={} damages={} economies={} post-result kills={} damages={}",
        package.manifest().schema_version,
        core.players.len(),
        core.rounds.len(),
        core.kills.len(),
        core.damages.len(),
        core.player_economies.len(),
        idx.post_round_kill_rows,
        idx.post_round_damage_rows
    );
    Ok(())
}
