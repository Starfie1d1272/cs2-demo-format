//! Lightweight CS2DF ZIP consumer. It does not link the demo parser, exporter,
//! filesystem services, or the full JSON Schema validator.
mod enums;
mod index;
mod model;

pub use enums::*;
pub use index::{
    event_end_tick, CombatStreams, CoreIndex, CoreStreams, FullStreams, RoundEventWindow,
};
pub use model::*;

use serde::de::DeserializeOwned;
use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    io::{Cursor, Read, Seek, SeekFrom},
};
use zip::ZipArchive;

pub const REQUIRED_KEYS: [&str; 11] = [
    "blinds",
    "bombs",
    "clutches",
    "damages",
    "grenades",
    "kills",
    "match",
    "playerEconomies",
    "playerStats",
    "players",
    "rounds",
];
pub const OPTIONAL_KEYS: [&str; 4] = ["duels", "replay", "shots", "weapons"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Archive,
    Missing,
    Limit,
    Read,
    Decode,
    Validate,
    UnsupportedVersion,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderError {
    pub key: String,
    pub phase: Phase,
    pub detail: String,
}
impl ReaderError {
    pub(crate) fn new(key: impl Into<String>, phase: Phase, detail: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            phase,
            detail: detail.into(),
        }
    }
}
impl fmt::Display for ReaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CS2DF {} {:?}: {}", self.key, self.phase, self.detail)
    }
}
impl std::error::Error for ReaderError {}
pub type Result<T> = std::result::Result<T, ReaderError>;

#[derive(Debug, Clone, Copy)]
pub struct ReadLimits {
    pub max_archive_bytes: u64,
    pub max_entries: usize,
    pub max_manifest_bytes: u64,
    pub max_stream_bytes: u64,
    pub max_total_read_bytes: u64,
}
impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_archive_bytes: 512 * 1024 * 1024,
            max_entries: 128,
            max_manifest_bytes: 256 * 1024,
            max_stream_bytes: 256 * 1024 * 1024,
            max_total_read_bytes: 512 * 1024 * 1024,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamStatus {
    Missing,
    Unloaded,
    Loaded,
    Failed,
}

/// A selective, seek-based ZIP reader. Opening inflates only the manifest; each
/// requested stream is owned by the caller (no retained duplicate cache).
/// Status is the last read result; missing optional streams return `None`.
pub struct DemoPackage<R: Read + Seek> {
    archive: ZipArchive<R>,
    manifest: Manifest,
    states: BTreeMap<String, StreamStatus>,
    limits: ReadLimits,
    total: u64,
}

impl<'a> DemoPackage<Cursor<&'a [u8]>> {
    pub fn from_bytes(bytes: &'a [u8], limits: ReadLimits) -> Result<Self> {
        Self::open(Cursor::new(bytes), limits)
    }
}

fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}
fn decode_entry<R: Read + Seek, T: DeserializeOwned>(
    archive: &mut ZipArchive<R>,
    path: &str,
    key: &str,
    limit: u64,
    total: &mut u64,
) -> Result<T> {
    let mut entry = archive
        .by_name(path)
        .map_err(|_| ReaderError::new(key, Phase::Missing, "entry not found"))?;
    if entry.size() > limit {
        return Err(ReaderError::new(
            key,
            Phase::Limit,
            "uncompressed entry exceeds byte budget",
        ));
    }
    let mut bytes = Vec::new();
    let read = entry
        .by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes);
    *total = total.saturating_add(bytes.len() as u64);
    read.map_err(|_| ReaderError::new(key, Phase::Read, "ZIP entry read or CRC failure"))?;
    if bytes.len() as u64 > limit {
        return Err(ReaderError::new(
            key,
            Phase::Limit,
            "inflated entry exceeds byte budget",
        ));
    }
    serde_json::from_slice(&bytes).map_err(|e| {
        ReaderError::new(
            key,
            Phase::Decode,
            format!(
                "invalid JSON or typed stream at line {} column {}",
                e.line(),
                e.column()
            ),
        )
    })
}
impl<R: Read + Seek> DemoPackage<R> {
    pub fn open(mut reader: R, limits: ReadLimits) -> Result<Self> {
        let size = reader
            .seek(SeekFrom::End(0))
            .map_err(|_| ReaderError::new("archive", Phase::Archive, "seek failed"))?;
        if size > limits.max_archive_bytes {
            return Err(ReaderError::new(
                "archive",
                Phase::Limit,
                "archive exceeds byte budget",
            ));
        }
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|_| ReaderError::new("archive", Phase::Archive, "seek failed"))?;
        let mut archive = ZipArchive::new(reader)
            .map_err(|_| ReaderError::new("archive", Phase::Archive, "invalid ZIP"))?;
        if archive.has_duplicate_names() {
            return Err(ReaderError::new(
                "archive",
                Phase::Validate,
                "duplicate ZIP entry",
            ));
        }
        if archive.len() > limits.max_entries {
            return Err(ReaderError::new(
                "archive",
                Phase::Limit,
                "too many ZIP entries",
            ));
        }
        let mut names = HashSet::new();
        for n in archive.file_names() {
            let n = n
                .map_err(|_| ReaderError::new("archive", Phase::Archive, "invalid ZIP entry name"))?
                .into_owned();
            if !names.insert(n) {
                return Err(ReaderError::new(
                    "archive",
                    Phase::Validate,
                    "duplicate ZIP entry",
                ));
            }
        }
        let mut total = 0;
        let manifest: Manifest = decode_entry(
            &mut archive,
            "manifest.json",
            "manifest",
            limits.max_manifest_bytes.min(limits.max_total_read_bytes),
            &mut total,
        )?;
        let minor = manifest
            .schema_version
            .strip_prefix("cs2-demo-format/3.")
            .and_then(|s| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then_some(s))
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| {
                ReaderError::new("manifest", Phase::UnsupportedVersion, "expected CS2DF 3.x")
            })?;
        let _ = minor; // known 3.0/3.1/3.2; higher minor versions are accepted with explicit diagnostic via schema_minor().
        if manifest.tickrate <= 0
            || manifest.map_name.is_empty()
            || manifest.exported_at.is_empty()
            || manifest.exporter.name.is_empty()
            || manifest.exporter.version.is_empty()
            || manifest.parser.name.is_empty()
            || manifest.parser.version.is_empty()
        {
            return Err(ReaderError::new(
                "manifest",
                Phase::Validate,
                "invalid required manifest field",
            ));
        }
        let mut declared = HashSet::new();
        for path in manifest.files.values() {
            if !safe_path(path) || path == "manifest.json" || !declared.insert(path.as_str()) {
                return Err(ReaderError::new(
                    "manifest",
                    Phase::Validate,
                    "unsafe or duplicate declared path",
                ));
            }
        }
        let mut states = BTreeMap::new();
        for key in REQUIRED_KEYS.into_iter().chain(OPTIONAL_KEYS) {
            let present = manifest.files.get(key).is_some_and(|p| names.contains(p));
            if !present && REQUIRED_KEYS.contains(&key) {
                return Err(ReaderError::new(
                    key,
                    Phase::Missing,
                    "required stream missing",
                ));
            }
            states.insert(
                key.to_owned(),
                if present {
                    StreamStatus::Unloaded
                } else {
                    StreamStatus::Missing
                },
            );
        }
        Ok(Self {
            archive,
            manifest,
            states,
            limits,
            total,
        })
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub fn schema_minor(&self) -> u32 {
        self.manifest
            .schema_version
            .rsplit('.')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }
    pub fn is_forward_minor(&self) -> bool {
        self.schema_minor() > 2
    }
    pub fn status(&self, key: &str) -> Option<StreamStatus> {
        self.states.get(key).copied()
    }
    /// Raw JSON stream for known keys not yet covered by typed Rust rows. The
    /// complete schema validator is deliberately outside this lightweight API.
    pub fn read_value(&mut self, key: &str) -> Result<Option<serde_json::Value>> {
        self.read(key)
    }
    fn read<T: DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>> {
        if !self.states.contains_key(key) {
            return Err(ReaderError::new(key, Phase::Validate, "unknown stream key"));
        }
        let Some(path) = self.manifest.files.get(key) else {
            return Ok(None);
        };
        if self.states[key] == StreamStatus::Missing {
            return Err(ReaderError::new(
                key,
                Phase::Missing,
                "declared optional stream missing",
            ));
        }
        let result = decode_entry(
            &mut self.archive,
            path,
            key,
            self.limits
                .max_stream_bytes
                .min(self.limits.max_total_read_bytes.saturating_sub(self.total)),
            &mut self.total,
        );
        self.states.insert(
            key.to_owned(),
            if result.is_ok() {
                StreamStatus::Loaded
            } else {
                StreamStatus::Failed
            },
        );
        result.map(Some)
    }
    fn required<T: DeserializeOwned>(&mut self, key: &str) -> Result<T> {
        self.read(key)?
            .ok_or_else(|| ReaderError::new(key, Phase::Missing, "required stream missing"))
    }
    pub fn read_match(&mut self) -> Result<MatchRow> {
        self.required("match")
    }
    pub fn read_players(&mut self) -> Result<Vec<PlayerRow>> {
        self.required("players")
    }
    pub fn read_rounds(&mut self) -> Result<Vec<RoundRow>> {
        self.required("rounds")
    }
    pub fn read_kills(&mut self) -> Result<Vec<KillRow>> {
        self.required("kills")
    }
    pub fn read_damages(&mut self) -> Result<Vec<DamageRow>> {
        self.required("damages")
    }
    pub fn read_player_economies(&mut self) -> Result<Vec<EconomyRow>> {
        self.required("playerEconomies")
    }
    pub fn read_combat(&mut self) -> Result<CombatStreams> {
        Ok(CombatStreams {
            match_row: self.read_match()?,
            players: self.read_players()?,
            rounds: self.read_rounds()?,
            kills: self.read_kills()?,
        })
    }
    pub fn read_core(&mut self) -> Result<CoreStreams> {
        Ok(CoreStreams {
            match_row: self.read_match()?,
            players: self.read_players()?,
            rounds: self.read_rounds()?,
            kills: self.read_kills()?,
            damages: self.read_damages()?,
            player_economies: self.read_player_economies()?,
        })
    }
    pub fn read_player_stats(&mut self) -> Result<Vec<PlayerStatsRow>> {
        self.required("playerStats")
    }
    pub fn read_blinds(&mut self) -> Result<Vec<BlindRow>> {
        self.required("blinds")
    }
    pub fn read_bombs(&mut self) -> Result<Vec<BombRow>> {
        self.required("bombs")
    }
    pub fn read_grenades(&mut self) -> Result<Vec<GrenadeRow>> {
        self.required("grenades")
    }
    pub fn read_clutches(&mut self) -> Result<Vec<ClutchRow>> {
        self.required("clutches")
    }
    /// Read all eleven required v3 streams. Optional research/replay streams are not inflated.
    pub fn read_full(&mut self) -> Result<FullStreams> {
        Ok(FullStreams {
            core: self.read_core()?,
            player_stats: self.read_player_stats()?,
            blinds: self.read_blinds()?,
            bombs: self.read_bombs()?,
            grenades: self.read_grenades()?,
            clutches: self.read_clutches()?,
        })
    }
}
