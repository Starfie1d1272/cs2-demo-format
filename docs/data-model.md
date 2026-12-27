# TypeScript data SDK

Three complementary entry points are available in the same npm package:

- `cs2-demo-format/consumer`: direct JSON validation and low-level column decoders.
- `cs2-demo-format/model`: ZIP-free model queries over validated data.
- `cs2-demo-format/parser`: ZIP reading (requires the optional peer `jszip`).

The model covers all fifteen known streams without requiring every stream to be
loaded. It preserves the official rows, including the producer's player
statistics and trade flags. It neither redefines statistics nor infers a new
event sequence, tactical state, or product-specific presentation.

```ts
import { openDemoPackage, parseDemoModel } from 'cs2-demo-format/parser';

const reader = await openDemoPackage(bytes);
const model = await reader.readModel(['players', 'rounds', 'kills', 'playerEconomies']);
const kills = model.stream('kills');
if (kills.state === 'loaded') {
  const rows = model.roundEvents(1, 'kills'); // source file order
  const player = model.playerRound(1, rows[0]?.victimIndex ?? 0);
}
// Complete strict materialization (all declared known streams):
const full = await parseDemoModel(bytes);
const issues = full.issues();
```

To build a model from JSON that has already been parsed/validated:

```ts
import { createDemoModel } from 'cs2-demo-format/model';
import { consumerManifestSchema, parseDemoFile } from 'cs2-demo-format/consumer';

const manifest = consumerManifestSchema.parse(rawManifest);
const model = createDemoModel(manifest, {
  players: parseDemoFile('players', rawPlayers),
  rounds: parseDemoFile('rounds', rawRounds),
});
```

This API reuses validated objects. Treat the model and its source arrays as
immutable. The model does not parse or clone them again.

## Queries and semantics

- `files` retains each materialized known stream; `stream(key)` discriminates
  `loaded` (including an empty array), `unloaded` (intentionally not selected),
  `missing`, and `failed` (read, JSON parse or validation error). A declared
  but missing entry has a missing state and a read error if requested.
  `readModel(keys)` reads exactly the requested keys and reports per-stream errors;
  `readModel()` attempts every known key. Existing `openDemoPackage` still
  rejects an absent required ZIP entry; `parseDemoModel` is strict about declared
  streams, like `parseDemoPackage`. Cross-stream diagnostics remain opt-in.
- `player`, `indexOfSteamId`, `round`, `teamSideOf`, `playerRound`,
  `playerStats`, and `playerEconomy` resolve identity, round side and economy.
  `createPlayerRoundIndex` exposes the same shared index for just roster/rounds.
- `events(roundNumber)` yields event references with stream key and original
  zero-based row index; grenades use their effect tick. Sorting is chronological,
  with stable source order within each stream. Across streams a same-tick order
  is only deterministic presentation order, not a physical ordering claim.
  `roundEvents(roundNumber, key)` returns source rows in file order.
  `shotTracks` and `weaponSpans` expose the corresponding raw round rows.
  `selectRoundBombLifecycle` matches the first plant and subsequent terminal
  event in one round; an optional upper plant tick bounds the match.
- `eventWindow` separates the result decision tick from the inclusive
  event end and exclusive upper bound. A non-final round ends immediately before
  the next round's start; the final round falls back to its result tick. Some historical archives record
  a result tick beyond the following round start. The model retains both original
  ticks, preserves the established event boundary, and reports
  `result_after_next_start` through opt-in diagnostics rather than failing reads.
  `roundSeconds` is relative to freeze end without rounding or clamping;
  `containsTick` and `frameTick` expose exact bounds.
- `replayRound`, `replayTrack`, `shotTrack`, `duelTrack`, and `projectile`
  retain official columnar output. Only the requested track is decoded and no
  decoded full-demo cache is retained. Optional streams are accessible after
  reading them; an absent lookup returns `undefined`. Always consult
  `stream(key)` before interpreting an empty query as an empty stream.
- `replayObservation(flags)` returns alive and nullable observed equipment/posture
  flags. An unset alive bit means dead or disconnected; other frame values are
  unspecified in that case. For 3.0, high bits 8–256 were reserved. For
  unknown future 3.x versions they are conservatively unobserved. The explicit
  3.1 and 3.2 schemas permit these observations.
  `postureObservation(flags)` applies the same version check to duel/shot flags.
  Omitted optional columns remain absent or retain their schema default
  (e.g. empty grenade inventory may mean unknown). Fields from a future schema
  which the current consumer does not understand remain outside its model API.
- `issues()` checks loaded streams for cross-stream references, duplicate
  identities, timeline/map/tickrate consistency and score/side contradictions.
  It does not revalidate columns or synthesize missing streams. If dependencies
  are unloaded, their references are not asserted as invalid.
  `invalidOptionalPlayerReference` shares the optional stream reference traversal
  for consumers which must independently degrade invalid optional data.

See [the field contract](./field-contract.md) for exact wire semantics.
