use cs2df_reader::{DemoPackage, Phase, ReadLimits, StreamStatus};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipWriter};

fn fixture(edit: impl FnOnce(&mut serde_json::Value)) -> (Vec<u8>, u64, u64) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/v3-mid");
    let manifest = fs::read(dir.join("manifest.json")).unwrap();
    let parsed: cs2df_reader::Manifest = serde_json::from_slice(&manifest).unwrap();
    let mut declared: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    edit(&mut declared);
    let manifest = serde_json::to_vec(&declared).unwrap();
    let players_size = fs::metadata(dir.join(&parsed.files["players"]))
        .unwrap()
        .len();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("manifest.json", opt).unwrap();
    zip.write_all(&manifest).unwrap();
    for (key, path) in parsed.files {
        zip.start_file(&path, opt).unwrap();
        if [
            "match",
            "players",
            "rounds",
            "kills",
            "damages",
            "playerEconomies",
            "playerStats",
            "blinds",
            "bombs",
            "grenades",
            "clutches",
        ]
        .contains(&key.as_str())
        {
            zip.write_all(&fs::read(dir.join(path)).unwrap()).unwrap();
        } else {
            zip.write_all(b"deliberately not JSON").unwrap();
        }
    }
    (
        zip.finish().unwrap().into_inner(),
        manifest.len() as u64,
        players_size,
    )
}

#[test]
fn golden_selective_core_and_event_window() {
    let (bytes, _, _) = fixture(|_| {});
    let mut package = DemoPackage::from_bytes(&bytes, ReadLimits::default()).unwrap();
    assert_eq!(package.schema_minor(), 0);
    assert_eq!(package.status("replay"), Some(StreamStatus::Unloaded));
    let combat = package.read_combat().unwrap();
    let idx = combat.validate(package.manifest()).unwrap();
    assert_eq!(combat.rounds.len(), 21);
    assert_eq!(idx.round_by_number.len(), 21);
    assert_eq!(package.status("damages"), Some(StreamStatus::Unloaded));
    assert_eq!(
        package.status("playerEconomies"),
        Some(StreamStatus::Unloaded)
    );
    let mut core = package.read_core().unwrap();
    let idx = core.validate(package.manifest()).unwrap();
    assert!(core
        .kills
        .iter()
        .any(|k| idx.event_windows[&k.round_number].contains(k.tick)));
    let k = &mut core.kills[0];
    k.tick = idx.event_windows[&k.round_number].event_end_tick + 1;
    assert_eq!(core.validate(package.manifest()).unwrap_err().key, "kills");
    assert_eq!(package.status("replay"), Some(StreamStatus::Unloaded));
    assert_eq!(
        package.read_value("replay").unwrap_err().phase,
        Phase::Decode
    );
    assert_eq!(package.status("replay"), Some(StreamStatus::Failed));
    assert!(package.read_value("weapons").unwrap().is_none());
    let mut full = package.read_full().unwrap();
    let index = full.validate(package.manifest()).unwrap();
    for key in cs2df_reader::REQUIRED_KEYS {
        assert_eq!(package.status(key), Some(StreamStatus::Loaded));
    }
    let window = index.event_windows[&full.core.damages[0].round_number];
    full.core.damages[0].tick = window.start_tick;
    let counts = full.validate(package.manifest()).unwrap();
    assert!(counts.pre_freeze_damage_rows > 0);
    full.core.damages[0].tick = window.start_tick - 1;
    assert_eq!(
        full.validate(package.manifest()).unwrap_err().key,
        "damages"
    );
    // Old 3.0 absent held grenade inventory is not an observed empty list.
    let mut eco = serde_json::to_value(&full.core.player_economies[0]).unwrap();
    eco.as_object_mut().unwrap().remove("grenades");
    let omitted: cs2df_reader::EconomyRow = serde_json::from_value(eco.clone()).unwrap();
    assert!(omitted.grenades.is_none());
    eco["grenades"] = serde_json::json!([]);
    let empty: cs2df_reader::EconomyRow = serde_json::from_value(eco).unwrap();
    assert_eq!(empty.grenades, Some(Vec::new()));
    let limit = ReadLimits {
        max_manifest_bytes: 1,
        ..ReadLimits::default()
    };
    assert_eq!(
        DemoPackage::from_bytes(&bytes, limit).err().unwrap().phase,
        Phase::Limit
    );
}

#[test]
fn archive_rejects_ambiguous_paths_and_exhausted_inflation_budget() {
    for path in ["../kills.json", "players.json"] {
        let (bytes, _, _) = fixture(|m| m["files"]["kills"] = path.into());
        let err = DemoPackage::from_bytes(&bytes, ReadLimits::default())
            .err()
            .unwrap();
        assert_eq!((err.key.as_str(), err.phase), ("manifest", Phase::Validate));
    }
    let (bytes, manifest_size, players_size) = fixture(|_| {});
    let limits = ReadLimits {
        max_stream_bytes: players_size - 1,
        ..ReadLimits::default()
    };
    let mut package = DemoPackage::from_bytes(&bytes, limits).unwrap();
    assert_eq!(package.read_players().unwrap_err().phase, Phase::Limit);
    assert_eq!(package.status("players"), Some(StreamStatus::Failed));
    let limits = ReadLimits {
        max_total_read_bytes: manifest_size + players_size,
        ..ReadLimits::default()
    };
    let mut package = DemoPackage::from_bytes(&bytes, limits).unwrap();
    assert!(!package.read_players().unwrap().is_empty());
    assert_eq!(package.read_players().unwrap_err().phase, Phase::Limit);
}
