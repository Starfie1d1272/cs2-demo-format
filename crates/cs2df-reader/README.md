# cs2df-reader

Selective Rust reader for existing CS2 Demo Format 3.x ZIP packages. It shares
the producer's wire rows and enums, and depends only on serde, serde_json and
zip (no demo parser, CLI, filesystem service, or JSON Schema engine). Use it as
a Git dependency pinned to a reviewed CS2DF commit, or as a path dependency
inside this workspace. The crate version follows the CS2DF product release.
Build a standalone candidate from the reviewed tree with
`cargo package --locked -p cs2df-reader`. The package includes the repository
MIT license; registry publication remains a separate release decision.

The exporter re-exports the shared row names from its existing Rust modules.
ZIP JSON, CLI and TypeScript contracts are unchanged. Source-level Rust code
that constructed the exporter DTOs directly must derive the numeric Steam ID
from `PlayerRow.steam_id64` instead of `steam_id_num`; `MatchRow.source` and
`DamageRow.hitgroup` now own `String` values. These changes make the actual
wire types readable without hidden exporter-only state or borrowed static strings.
`BombRow.site` is likewise `Option<String>`; the transient `GrenadeRow.entity_id`
now lives only in the exporter. `EconomyRow.grenades` is `Option<Vec<GrenadeType>>`
so a missing inventory in an older source is distinct from an observed empty
list. Producer output still writes the inventory array, including an empty array.

```rust
use cs2df_reader::{DemoPackage, ReadLimits};
use std::fs::File;

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let mut demo = DemoPackage::open(File::open("match.zip")?, ReadLimits::default())?;
let combat = demo.read_combat()?; // match, players, rounds, kills only
let index = combat.validate(demo.manifest())?;
assert_eq!(index.round_by_number.len(), combat.rounds.len());
# Ok(())
# }
```

`DemoPackage::from_bytes(&bytes, limits)` supports in-memory/wasm32 consumers.
The host controls input acquisition and may wrap the synchronous reader in a
Web Worker. `read_core()` additionally reads damages and player economies; `read_full()`
reads all eleven required streams (adds source player stats, blinds, bombs,
grenades and clutches), with typed rows shared with the exporter. Optional
research/replay streams are left unloaded and remain available through
`read_value(key)` as raw JSON. Required missing/malformed streams are errors;
valid empty arrays are retained, not synthesized. Opening inflates
only the manifest and checks all required entries; optional undeclared streams
are `None`, declared-but-missing streams return a `Missing` error. `status(key)`
reports `Missing`, `Unloaded`, `Loaded` or `Failed`. No decompressed copies are
retained; rereading consumes the cumulative budget again. Caller-supplied
`ReadLimits` bound archive, manifest, stream, entry count and total inflation.

3.0/3.1/3.2 are known. Higher 3.x minor versions are explicitly observable
(`schema_minor`, `is_forward_minor`), unknown fields are ignored and unknown
major versions rejected. This is selective wire decoding and core relational
validation, **not** the complete schema, package integrity or analytical QA
provided by `cs2df validate`. `ReaderError` supplies key and processing phase;
legacy inputs can be decoded without changing source observations. The consumer
event window for ordinary events begins at `freezeEndTick`; damage observations
may begin at `startTick`. Nonfinal rounds end just before the next round start,
not at the match-result `endTick`; final rounds end at `endTick` inclusive.
This permits genuinely recorded historical freeze-phase damage in the same round.
The current producer and strict CLI validator keep their narrower active-play
damage filter; the reader is an observation consumer, not a replacement for
producer QA. Original player indices and event order are retained. Pre-freeze
damage and post-result observation counts are diagnostics, not errors.
Source `playerStats` aggregates are preserved as observations, not recomputed
or treated as ground truth. Analytics such as trade inference, KAST or rating
remain consumers' responsibility. See [field contract](../../docs/field-contract.md).

Run the focused golden fixture test (`cargo test -p cs2df-reader`) and example
(`cargo run -p cs2df-reader --example inspect_core -- /path/to/match.zip [--combat|--full]`).