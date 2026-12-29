# cs2-demo-format

**Language:** English | [简体中文](./README.zh-CN.md)

`cs2-demo-format` is a strict, implementation-neutral ZIP data contract for
parsed Counter-Strike 2 demos.

It is not a demo parser, rating model, replay viewer, or web app. It is the
shared data layer those tools can agree on: one producer exports a valid ZIP,
and many consumers can validate, inspect, replay, score, or research the same
match without copying each other's private data shapes.

## Why This Exists

Raw `.dem` files are hard to consume directly. Demo parsers expose useful data,
but every downstream project tends to invent its own shape for rounds, players,
kills, damage, economy, replay frames, and derived stats.

This repository defines that shared shape:

- **A ZIP package layout** for parsed CS2 demo data.
- **Zod schemas and TypeScript types** for JavaScript/TypeScript consumers.
- **Generated JSON Schema** for Python, Go, Rust, and other tools.
- **A strict parser and validators** so packages fail loudly when malformed.
- **A reference Rust exporter** (`cs2df`) that turns `.dem` files into v3 ZIPs.
- **A lightweight Rust reader** ([`cs2df-reader`](./crates/cs2df-reader/README.md)) for selective 3.x ZIP consumption, shared wire rows and core indexes.
- **A real v3 fixture** you can inspect without exporting a demo yourself.

The contract lives in [`schemas/index.ts`](./schemas/index.ts) and the generated
[`spec/*.schema.json`](./spec/) files. Any producer that emits a valid package is
conformant.

## What Is in a v3 ZIP?

A v3 package is a ZIP file with `manifest.json` plus JSON files declared by the
manifest.

```text
match.zip
├── manifest.json
├── match.json
├── players.json
├── rounds.json
├── player-stats.json
├── player-economies.json
├── kills.json
├── damages.json
├── blinds.json
├── bombs.json
├── grenades.json
├── clutches.json
├── shots.json      optional
├── replay.json     optional
└── duels.json      optional, research profile
```

The files fall into four groups:

| Group | Files | Purpose |
|---|---|---|
| Match identity | `manifest`, `match`, `players`, `rounds` | Stable match, player, team, side, and round timeline facts. |
| Events | `kills`, `damages`, `blinds`, `bombs`, `grenades`, `clutches` | Formal-round event rows using `playerIndex` references. |
| Aggregates | `player-stats`, `player-economies` | Per-player match stats and per-round economy snapshots. |
| Streams | `shots`, `replay`, `duels` | Columnar integer streams for fire events, 8 Hz replay, and full-tick combat windows. |

For every field and calculation rule, see
[`docs/field-contract.md`](./docs/field-contract.md).

## Release Highlights

- **v6.2.0 adds the general data SDK.** Use [the model entry](./docs/data-model.md) for indexed facts, selective streams and version-aware observations. The ZIP schema stays unchanged.
  Historical result ticks crossing the next round start are reported by opt-in diagnostics;
  original facts and event-window boundaries are preserved.

- **v6.1.0 adds selective reads and 3.2 header provenance.** The exporter records
  raw demo integers in `manifest.demo.headerBuildNumber` and `patchVersion`.
  `gameBuild` stays null without independent evidence of the Steam public build ID.
  Upgrade strict readers before switching exporters.
- **v6.0.0 ships compiled ESM + `.d.ts` and makes `jszip` an optional peer.**
  The root entry requires only `zod` (no ZIP dependency installed); consumers of
  `cs2-demo-format/parser` must explicitly install `jszip` and may pass
  `Uint8Array` (including `Buffer`) or `ArrayBuffer` without `@types/node`.
  The wire format stays `cs2-demo-format/3.1`; `cs2df` version advances in lockstep
  with no Rust or schema behavior changes.
- **v5.0.2 assigns pistol-round team economy by round result.** Both teams are
  `pistol` in R1/R13; a pistol-round winner is `full` in R2/R14 even when player
  economy samples are missing.
- **v5.0.1 aligns enemy-kill statistics and clutch outcomes.**
  Clutch survival and kills use the round-end boundary.
- **v5.0.0 switches to the pure-Rust `cs2df` CLI and `cs2-demo-format/3.1`.**
  Removes the legacy Python exporter, ships prebuilt binaries for macOS
  Apple Silicon, Linux x64, and Windows x64 via GitHub Releases, adds `3.1`
  combat/utility/weapon-lifecycle telemetry, and makes the TypeScript consumer
  `3.x` forward-compatible.
- **v4.0.0 upgrades the toolchain to Zod 4 and Python >= 3.14.** Native Zod 4
  schemas and `z.toJSONSchema` tighten integer bounds to JS safe integers while
  keeping `schemaVersion: "cs2-demo-format/3.0"` ZIPs wire-compatible with
  `3.x` producers and consumers.
- **v3.1.1 fixes round restarts and restores.** Export the final scoring
  timeline.
- **v3.1.0 adds multi-part demo merging.** Pass split GOTV parts
  (`…-p1.dem …-p2.dem`) to `cs2df export` and they are merged into one
  coherent v3 ZIP; tick timelines are reconciled and duplicate round events
  from the recording resume are filtered automatically.
- **v3.0.4 fixes replay bomb-carrier state.** `flags & 2` now comes from the
  sampled player inventory, including rounds where C4 is assigned without a
  pickup event.
- **v3.0.3 preserves post-round tails.** Event/replay windows for non-final
  rounds now run until the next round starts, while `rounds.endTick` remains the
  result-decision tick.
- **v3.0.2 adds held utility state.** `player-economies.json` can carry
  freeze-time grenade inventory, and `replay.json` can carry per-frame held
  grenades so replay UIs can show utility after throws or drops.
- **`playerIndex` is the canonical player reference.** `steamId64` appears only
  in `players.json`; every other file references the row index.
- **Team and side are derived, not repeated.** Event rows no longer carry
  `teamKey` or `side`; consumers derive them from `players` + `rounds`.
- **`replay.json` is the unified state stream.** The old `positions-1s.json`
  path is gone; replay now carries position, view angles, HP, armor, money,
  equipment value, active weapon, place name, flash, and flags.
- **Columnar streams are integer-only.** Positions, angles, money, and equipment
  values are stored as compact integer arrays; high-frequency streams use delta
  encoding where appropriate.
- **`duels.json` is available for research exports.** It stores full-tick combat
  windows around kill/damage anchors for reaction-time and duel analysis.
- **The reference exporter is part of this repository.** `cs2df` exports,
  validates, batch-processes demos, and writes per-demo performance reports.

## Quick Start: Export a Demo

Download a prebuilt `cs2df` binary from [GitHub Releases](https://github.com/Starfie1d1272/cs2-demo-format/releases)
(macOS Apple Silicon, Linux x64, Windows x64) or build from source with `cargo build --release -p cs2df`.

```bash
# Standard export: required files + shots.json + replay.json + weapons.json
cs2df export match.dem

# Multi-part GOTV recording (HLTV split demos) — merged into one ZIP
cs2df export match-p1.dem match-p2.dem

# Research export: also includes full-tick duels.json windows
cs2df export match.dem --research

# Validate any 3.0, 3.1 or 3.2 ZIP
cs2df validate match.zip --strict
```

Batch export a directory of demos:

```bash
cs2df export-batch ./demos --workers 4 --descriptive
```

`export-batch` writes one ZIP per `.dem` plus `report.json` with per-demo
duration, output size, compression level, throughput, and stage timings. The
default ZIP compression level is `3`, chosen as a practical speed/size balance;
use `--compress-level 6` or `--compress-level 9` when smaller ZIPs matter more
than export time.

## Quick Start: Consume a Package

The root entry (`cs2-demo-format`) exports compiled ESM Zod schemas, types, and
pure decoders with only `zod` as a peer dependency (no ZIP dependency is
installed).

Starting in `v6.0.0`, `jszip` is an optional peer dependency: consumers using
the `cs2-demo-format/parser` subpath must explicitly install `jszip`:

```bash
npm install cs2-demo-format zod jszip
```

TypeScript consumers can use the bundled strict parser (accepts `Uint8Array`,
including Node.js `Buffer`, or `ArrayBuffer`):

```ts
import { openDemoPackage, decodeReplayTrack } from "cs2-demo-format/parser";
import { readFileSync } from "node:fs";

const pkg = await openDemoPackage(readFileSync("match.zip"));
const players = await pkg.read("players");
console.log(pkg.manifest.schemaVersion, pkg.status("replay"));

const replay = await pkg.read("replay");
const track = replay?.rounds[0]?.players[0];
if (replay && track) {
  const view = decodeReplayTrack(track, replay, players);
  console.log(view.player.name, view.x[0], view.weapon[0]);
}
```

`parseDemoPackage(bytes)` is equivalent to `(await openDemoPackage(bytes)).readAll()`.
For plain JSON, import `consumerManifestSchema`, `parseDemoFile` and track decoders
from `cs2-demo-format/consumer` without installing JSZip. See the
[field contract](./docs/field-contract.md) for units, statuses and error phases.

Non-TypeScript consumers should validate against [`spec/`](./spec/), which is
generated from the same canonical Zod schemas.

## Example Export

[`fixtures/v3-mid/`](./fixtures/v3-mid/) is a checked-in v3 research fixture:

- Map: `de_anubis`
- Formal rounds: `21`
- Profile: `--research`
- Files: all required files plus `shots.json`, `replay.json`, and `duels.json`
- Schema version: `cs2-demo-format/3.0`

This fixture is intentionally useful as a first inspection target:

```bash
pnpm validate:fixtures
cat fixtures/v3-mid/manifest.json
cat fixtures/v3-mid/match.json
```

The largest files are the columnar streams (`replay.json` and `duels.json`),
which show the real shape and scale of a v3 export.

## Contract Guarantees

A conformant v3 package guarantees:

- Exports use `cs2-demo-format/3.2`. Strict validators accept 3.0, 3.1 and 3.2. The TS reader tolerates additive optional fields and files in 3.x.
- `players.json` row order is normative; that row index is `playerIndex`.
- `roundNumber` starts at `1` and only covers formal rounds.
- Event `roundNumber` values exist in `rounds.json`.
- Required files and required fields are present.
- JSON contains no bare `NaN`, `Infinity`, or `-Infinity`.
- Columnar arrays in a track have matching lengths.
- Delta-encoded arrays decode by prefix sum.
- Package-level QA checks catch common cross-file mismatches.

For damage/ADR, economy classification, KAST, clutch, replay, and duel-window
semantics, use [`docs/field-contract.md`](./docs/field-contract.md) as the
source of truth.

## Repository Map

| Path | Purpose |
|---|---|
| [`schemas/index.ts`](./schemas/index.ts) | Canonical Zod schemas, TypeScript types, and decode helpers. |
| [`spec/`](./spec/) | Generated JSON Schema files for non-TypeScript consumers. |
| [`parser/index.ts`](./parser/index.ts) | Reference TypeScript ZIP parser and schema validator. |
| [`crates/cs2df/`](./crates/cs2df/) | Pure-Rust reference exporter and validator CLI (`cs2df`). |
| [`docs/field-contract.md`](./docs/field-contract.md) | File-by-file field semantics and calculation rules. |
| [`fixtures/`](./fixtures/) | Golden v3 fixture plus legacy history fixture. |
| [`CHANGELOG.md`](./CHANGELOG.md) | Release history. |

After any schema change, run:

```bash
pnpm check:versions
pnpm gen:schema
pnpm typecheck
pnpm validate:fixtures
```

## Known Implementations

- **Reference producer:** [`crates/cs2df`](./crates/cs2df/)
- **Producer / toolkit:** [`cs2-demo-analysis-kit`](https://github.com/Starfie1d1272/cs2-demo-analysis-kit)
- **Consumer:** [`RivalHub`](https://github.com/Starfie1d1272/RivalHub)
- **Original event-extraction provenance:**
  [`DrEAmSs59/CS2-insight-agent`](https://github.com/DrEAmSs59/CS2-insight-agent),
  ported with the author's permission.

## Versioning

This package follows [Semantic Versioning](https://semver.org/).

- **Major:** required files, required fields, field removals, or semantic changes.
- **Minor:** additive optional files, optional fields, or generated schemas.
- **Patch:** documentation, validation tooling, or exporter fixes that do not
  change the ZIP contract.

Release tags use `vX.Y.Z` format.
Before tagging, run `pnpm check:versions` so `package.json`,
`crates/cs2df/Cargo.toml`, and `schemas/index.ts` stay aligned.

## License

MIT
