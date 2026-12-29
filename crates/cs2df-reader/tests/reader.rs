use cs2df_reader::{DemoPackage, Phase, ReadLimits, StreamStatus};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipWriter};

fn fixture() -> Vec<u8> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/v3-mid");
    let manifest = fs::read(dir.join("manifest.json")).unwrap();
    let parsed: cs2df_reader::Manifest = serde_json::from_slice(&manifest).unwrap();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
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
        ]
        .contains(&key.as_str())
        {
            zip.write_all(&fs::read(dir.join(path)).unwrap()).unwrap();
        } else {
            zip.write_all(b"deliberately not JSON").unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn golden_selective_core_and_event_window() {
    let bytes = fixture();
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
    let limit = ReadLimits {
        max_manifest_bytes: 1,
        ..ReadLimits::default()
    };
    assert_eq!(
        DemoPackage::from_bytes(&bytes, limit).err().unwrap().phase,
        Phase::Limit
    );
}
