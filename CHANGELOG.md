# Changelog

All notable changes to cs2-demo-format are documented here.
Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) · [Semver](https://semver.org/)

## 6.2.0 — 2026-12-28

- `cs2-demo-format/model` adds ZIP-free queries over official facts, events, round
  windows and columnar observations, with structured stream states and cross-stream
  diagnostics. The existing consumer and parser remain compatible.
- `openDemoPackage().readModel(keys)` builds selected snapshots; `parseDemoModel`
  reads every declared known stream strictly. Wire 3.2 stays unchanged.
- The native exporter binds the round decision, winner and reason to the same
  observed start and freeze-end attempt, whether the round counter is sampled
  before or after advancing. Ambiguous completed rounds across split recordings
  are rejected rather than reassigned.
- Historical archives that contain a result at or beyond the next round start
  remain readable. Native validation reports a warning; strict validation fails.

## 6.1.0 — 2026-12-26

- `cs2df` emits wire 3.2 with nullable demo header build and patch integers.
  Steam `gameBuild` stays unknown without verified evidence. Upgrade strict
  readers before enabling the new exporter. Existing 3.0/3.1 inputs remain valid.
- `openDemoPackage` reads only selected streams. The full parser uses the same
  validation and rejects misaligned columns and invalid dictionary references.
- `cs2-demo-format/consumer` exposes ZIP-free validation and column decoders for
  replay, duels, projectiles and shots. Validated frame arrays are shared.

## 6.0.0 — 2026-12-19

### Breaking Changes

- **npm 包切换为标准编译 ESM + `.d.ts` 产物**：`main`、`types` 与 `exports` 改为指向 `dist/schemas/index.{js,d.ts}` 与 `dist/parser/index.{js,d.ts}`，发布包不再包含原始 `.ts` 源码。
- **`jszip` 改为可选 peer 依赖**：根入口（`cs2-demo-format`）仅需 `zod`，不再随包安装 `jszip` 及其传递依赖。使用 `cs2-demo-format/parser` 子入口的消费方需显式安装 `jszip@^3.10.2`（若仅需 `decodeDelta`，建议改为从根入口 `cs2-demo-format` 导入）。

### Changed

- `cs2-demo-format/parser` 的 `parseDemoPackage` 入参类型放宽为 `Uint8Array | ArrayBuffer`（Node.js `Buffer` 仍可作为 `Uint8Array` 传入），消除消费方对 `@types/node` 的类型依赖。
- `crates/cs2df` 版本按仓库一致性校验同步至 `6.0.0`，**ZIP 线级格式保持 `cs2-demo-format/3.1`，无 Rust 导出器或 schema 语义变化**。

## 5.0.2 — 2026-12-08

### Fixed

- 手枪局 R1/R13 双方队伍经济固定为 `pistol`；胜方在 R2/R14 固定为 `full`，即使缺少选手经济采样也能确定分类。其他回合仍按有效个人样本投票，无采样时保留默认值。

## 5.0.1 — 2026-12-06

### Fixed

- 玩家进攻统计和首杀、首死按敌方击杀计算。助攻要求击杀者为另一名玩家。
- 残局存活和击杀数以回合结束为界，同 tick 事件沿用原始顺序。
- 字段合同统一 `coordScale` 解码公式，并补充 3.1 可选字段。

## 5.0.0 — 2026-11-28

### Breaking Changes

- **纯 Rust `cs2df` 正式切换与移除 Python 实现**：删除 `python/`、`tools/validate.py` 与 `publish-pypi.yml`，仓库不再依赖 Python 运行时；新增三平台原生二进制 GitHub Releases 发行流水线（`aarch64-apple-darwin`、`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`）。
- **版本一致性检查 TS 化**：`pnpm check:versions` 改由 `scripts/check-versions.ts` 执行，校验 `package.json`、`crates/cs2df/Cargo.toml` 与 `schemas/index.ts` 版本一致。

### Added

- **数据合同升级至 `cs2-demo-format/3.1`**：
  - `kills.json`：新增可选 `killerBlinded?: boolean`。
  - `players.json`：新增可选 `crosshairCode?: string | null`。
  - `bombs.json`：`type` 枚举新增 `'plant_abort' | 'defuse_abort'`。
  - `replay.json`：复用 `flags` 高位 bit（`8=FLAG_HAS_HELMET`、`16=FLAG_IS_SCOPED`、`32=FLAG_IS_WALKING`、`64=FLAG_IS_AIRBORNE`、`128=FLAG_IS_DUCKING`、`256=FLAG_IS_IN_RELOAD`），新增可选 `ammo` 列（`active_weapon_ammo`）。
  - `duels.json`：新增可选 `flags` 战斗姿态位掩码列。
  - `shots.json`：新增可选 `accuracyPenalty`、`recoilIdx`、`ammo`、`flags` 列。
  - `grenades.json`：为燃烧弹/燃烧瓶（`CInferno`）新增可选 `firePoints`（去重整数世界坐标点集）。
  - `weapons.json`：新增可选地面武器观测区间文件（记录 `roundNumber`、`entityId`、`weapon`、`startTick`、`endTick`、`previousOwnerIndex`、`startPosition`、`endPosition`）。
- **TypeScript 消费端 `3.x` 前向兼容**：`parser/index.ts` 支持 `cs2-demo-format/3.x`，递归放宽消费端校验以忽略未来小版本新增的可选字段，并跳过未注册的 `manifest.files` 可选文件键。

## 4.0.0 — 2026-11-28

### Breaking Changes

- **原生 Zod 4 与工具链升级**：`schemas/` 迁移至原生 Zod 4，`cs2-demo-format` 的 `peerDependencies.zod` 调整为 `>=4.6.6 <5`；`pnpm gen:schema` 改用 Zod 4 原生 `z.toJSONSchema`（Draft-7），在生成的 `spec/*.schema.json` 中将整数校验收紧至 JavaScript 安全整数范围（`±9007199254740991`）。
- **Python 最低版本提升至 3.14**：`cs2df` 的 `requires-python` 提升至 `>=3.14`，同步升级 `pandas>=3.1.1`、`numpy>=2.5.5`、`orjson>=3.13.0`、`jsonschema>=4.26.0` 与 `demoparser2>=0.42.2`。
- **ZIP 数据合同保持 v3 兼容**：`manifest.schemaVersion` 仍为 `"cs2-demo-format/3.0"`，v3 ZIP 文件结构与字段语义完全向后兼容，可与 `3.x` 导出/消费端互通。

### Fixed

- 击杀事件按回合及 tick 稳定排序后生成补枪标记；补齐同回合、敌我与队友关系检查，避免乱序事件、自杀或队杀被关联为补枪。6 秒窗口按 demo tickrate 换算，保留最近一条队友死亡的归属规则。（#17）
- 加固发布工作流与锁定安装校验（PyPI 发布对齐 `--locked`，npm 发布前执行格式、lint 与版本一致性检查）。（#31）

## 3.1.1 — 2026-11-26

### Fixed

- Preserve completed rounds when a server restarts or restores a round.
  Keep the scoring attempt and omit events from abandoned attempts.
- Require demoparser2 0.42.2 or newer for affected Perfect World recordings.

## 3.1.0 — 2026-06-21

### Added

- **多段 demo 合并**：`cs2df export` 现接受多个 `.dem` 路径（`…-p1.dem …-p2.dem`），
  自动合并为单个 v3 ZIP。新增 `merge.py` 模块，将各段 tick 时钟对齐到全局单调时间线、
  过滤恢复录制的重叠回合事件和残留战斗事件，输出文件名自动去掉 `-pN` 后缀。
  公开新函数 `cs2df.package.export_demo_merged()`，`build_package` 流程无需修改。

### Fixed

- **教练/观察员 NaN `team_num` 崩溃**：`build_players` 现在正确跳过 `team_num` 为
  polars float NaN 的行（`int(NaN)` 会抛 `ValueError`），不再因教练席条目导致解析失败。

## 3.0.4 — 2026-06-18

### Fixed

- **replay 持包状态缺失**：`flags & 2 (hasBomb)` 改为直接从已采样的逐帧
  `inventory` 推导，不再依赖不完整的炸弹事件状态机。修复新回合自动分配 C4
  且持包者未丢包、未捡包时，整个回合 replay 缺失持包标记的问题。（#4）

## 3.0.3 — 2026-06-14

### Fixed

- **post-round 事件窗口**：非最终回合的事件、shots、replay、duels 归属窗口延伸到
  下一回合 `startTick` 前，保留 `round_end` 后到下一回合冻结期开始前的击杀、
  缴枪、捡枪和状态尾段；`rounds.endTick` 继续表示胜负判定 tick。
- **版本一致性**：`cs2df.__version__` 跟随包版本升级，并新增 `pnpm check:versions`
  防止 npm/Python/module 版本再次漏 bump。

## 3.0.2 — 2026-06-13

### Added

- **持有道具状态**：`player-economies.json.grenades` 在保留 `grenadeCount` 的同时，
  新增可选的 freeze-time 持有道具类型数组；`replay.json.players[].grenades`
  新增可选的逐帧持有道具数组，供回放/装备 UI 直接显示实际库存。旧 v3 导出包
  缺省这些字段仍合法。

## 3.0.1 — 2026-06-13

### Fixed

- **`blinds.json` 恒为空**：赛事 GOTV demo 不写入 `player_blind` 事件，回退用
  `flashbang_detonate` + `flash_duration` tick 采样重建逐人致盲行。跨验证：
  176 条重建数据与原生 `player_blind` 全部配对、时长误差 ≤0.016s。
  缺 31 条（30 条是已致盲中的重叠闪，无边际影响）。（#1）
- **`weapon_fire` velocity 永为 0**：弃用 weapon_fire event 自带的 velocity 列
  （demoparser2 在新版中不返回该列），改从 tick 数据 `velocity` 获取。（#2, 内部）
- **velocity NaN 污染**：NaN 字段改跳过而非填 0，符合 field-contract NaN→null 约定。

### Perf

- 消除 `round_for_event` 重复二分查找、`.to_dict()` 大 DF 重解析、`iterrows`
  隐式循环，单场解析时间降约 30%。
- 批量导出多 worker 并行 + 描述性文件名 + report.json。
- 批量导出压缩参数优化（ZIP_STORED → 按文件类型选 fast/medium DEFLATE）。

## 3.0.0

### Breaking

- **`playerIndex` 替代 `steamId64`**：除 `players.json` 外，所有文件的玩家引用
  改为 `players.json` 的 0-based 数组索引。17 位 steamId64 仅出现一次。
- **事件行移除 `teamKey` / `side`**：由 `players[playerIndex].teamKey` +
  `rounds[roundNumber].teamASide/teamBSide` 推导。
- **删除 `positions-1s.json`**：合并入 `replay.json`，统一为 8 Hz 列式全状态流
  （新增 pitch / armor / money / equipValue / flash / place / flags 列）。
- **`kast_rounds` → `kastRounds`**（snake_case → camelCase）。
- **`damages.victimHealthAfter` 移除**（= before − healthDamage，纯算术冗余）。
- **`damages.victimArmorBefore` 移除**（= after + armorDamage，纯算术冗余）。
- **`bombs.siteId` 移除**（与 site 冗余）。
- **`teamEconomyType` 移除 `"conversion"`**：手枪局胜方下一轮队伍经济输出
  `"full"`，conversion 语义隐含于 roundNumber 与前轮 winnerTeamKey。
- **`shots.json` 重构**：从行式改为列式（按 round/player 分组 track，差分编码）。

### Added

- **差分编码**：replay / duels / shots 中位置、角度、经济序列全部整数差分编码，
  解码用运行前缀和。
- **纯整数流**：三个高频流零浮点。角度存 `度 × angleScale`（默认 10 = 0.1°），
  闪光存 0.1 秒单位，坐标存整数游戏单位。
- **`duels.json`**：满 tick 交火窗口流，供反应时间测定。以 kill/damage 事件为锚，
  合并 `[tick − windowBeforeMs, tick + windowAfterMs]` 重叠窗口，窗口内所有存活
  玩家以原生 tickrate 采样。可选（research profile）。
- **`replay.json` 扩展**：新增 `placeDict` + `place` 列（CS2 callout 区域名），
  `equipValue` 列（装备价值），`angleScale` 元参数。`money` 列改为真正的现金余额
  （v2 positions-1s 的 money 实际存的是 equipValue）。
- **`replayPlayerTrack.flags`** 精简为 3 位：1=alive, 2=hasBomb, 4=hasDefuseKit。
- **`decodeDelta()` 解码辅助函数**，由 `schemas/index.ts` 导出，`parser/index.ts`
  再导出。
- **参考 Python 导出 CLI** (`python/src/cs2df/`)，uv 管理。向量化
  DataFrame→numpy→delta 管线、orjson 序列化、默认 deflate level 3。命令：
  `cs2df export` / `cs2df export-batch` / `cs2df validate`。hasBomb 由炸弹事件
  状态机推导（不再逐帧解析 inventory），大解析阶段性能大幅提升。
- **批量导出性能报告**：`export-batch` 写出 `report.json`，包含每场 demo 的
  成功/失败、输出大小、压缩级别、吞吐和 parse/package/write 阶段 timings。
- **批量导出失败隔离**：单个损坏 demo 或 native parser 失败记录为失败行，不再让
  整个 batch 进程 traceback 崩溃。
- **v3 golden fixture** (`fixtures/v3-mid/`)：de_anubis, 21 回合, research profile。

### Changed

- `manifest.schemaVersion` → `"cs2-demo-format/3.0"`。
- `replay.meta` 新增 `angleScale`（必填），删除 `sampleRate`、`tickrate` 仍为必填。
- `replay.projectiles` 改为必填（v2.3 为 optional）；无数据时为空数组。
- `tools/validate.py` 重写为 `cs2df validate` 薄包装。
- `scripts/validate-fixtures.ts` 适配 v3 schema + 列式流 QA。
- 所有文档更新至 v3。

## 2.3.0

### Minor Changes

- positions-1s 与 replay 补全空间/回放地基（加性、向后兼容）：

  - **positions-1s 新增 `lastPlaceName`**（可选、可空）：CS2 自带 callout 区域名，
    供 Area 占有 / 动线分析按区域聚合，免人工多边形标定。
  - **replay 每回合新增 `projectiles`**（可选）：每颗道具的逐帧飞行弧线
    （`grenade` / `throwerSteamId64` / `startTick` / `x[]`/`y[]`/`z[]`），与选手轨迹同
    时间网格对齐，供 2D 回放渲染。仅飞行段；静态烟/火效果仍在 grenades.json。

    2.3.0 之前导出的包不带这两个字段，仍合法校验。

## [2.2.0] - 2026-06-01

### Added

- Precision checks in `tools/validate.py`: float fields in vec3 objects (x/y ≤2dp, z ≤1dp),
  yaw/pitch (≤1dp), and `flashDurationRemaining` (≤1dp) are validated for parser precision
  noise. Violations are reported as errors.

### Changed

- `manifest.files.replay` and `replay` registered as an optional file key in the validator.

## [2.1.0] - 2026-06-01

### Added

- Optional `replay.json` stream and `manifest.files.replay` key: a compact, columnar,
  quantized player-movement format tuned for a 2D replay viewer. Per round, each player
  carries parallel integer arrays (`x`/`y`/`z`/`yaw`/`hp`/`weapon`/`flags`) of length
  `frameCount`; the tick of frame `i` is `startTick + i * tickStep`. Static identity
  (`steamId64`/`teamKey`/`side`) is stored once per player per round. Coordinates are
  integers in game units divided by `meta.coordScale`. `weapon` indexes a top-level
  `weaponDict`; `flags` is a per-frame bitfield (1=alive, 2=hasBomb, 4=hasDefuseKit, 8=flashed).

### Notes

- Backward compatible within format major `cs2-demo-format/2.0`: `replay.json` is optional,
  the `schemaVersion` literal is unchanged, and existing consumers ignore the new file.
  `positions-1s.json` is unchanged and remains the 1 Hz analytics/heatmap stream.

## [2.0.0] - 2026-05-31

### Changed

- Promoted the package to a strict export contract with `schemaVersion: "cs2-demo-format/2.0"`.
- Removed `"unknown"` from strict `side` values; formal round/player events must resolve to
  `"t"` or `"ct"`.
- Restricted `teamKey` to `"teamA" | "teamB"`; display names live in `match.teamA.name` and
  `match.teamB.name` and may be `null` when the demo does not provide names.
- Changed most schema fields from optional/nullable legacy columns into required strict fields.
- Made the reference parser strict: it no longer sanitizes `NaN` / `Infinity` or filters warmup
  rows after validation.
- Reworked ADR semantics: `damages.healthDamage` is capped effective damage used for ADR,
  while `damages.healthDamageRaw` stores the raw parser value.

### Added

- `docs/field-contract.md` — file-by-file strict ZIP field contract.
- Bilingual README entrypoints (`README.md` and `README.zh-CN.md`) with implementation-neutral
  positioning for producers, consumers, validators, and analysis tools.
- Formal kill duel / flash fields: `flashAssisterSteamId64`, `killerActiveWeapon`,
  `victimActiveWeapon`.
- Formal economy equipment fields: `hasArmor`, `hasHelmet`, `hasDefuseKit`, `primaryWeapon`,
  `secondaryWeapon`, `grenadeCount`.
- Formal grenade/bomb correlation fields: `grenadeId`, `destroyTick`, `siteId`.
- Formal stats fields: `flashAssistCount`, `enemyFlashDurationSeconds`,
  `teamFlashDurationSeconds`, `combatDeathCount`, `bombDeathCount`.
- Package-level QA checks in fixture and ZIP validators.
- `pnpm-workspace.yaml` build approval for `esbuild`, so pnpm validation can run without the
  local approve-builds prompt.
- `fixtures/README.md` documenting the legacy v1 fixture and v2 golden-fixture requirement.

## [1.3.0] - 2026-05-30

### Added

- `matchSchema` — contract for `match.json` (match-level summary: team names, final scores,
  map name, duration, server name, source). Match is a single object, not an array.
  Added `match` key to `SCHEMAS_BY_KEY`.
- `teamSummarySchema` — reusable sub-schema for teamA/teamB objects (`teamKey`, `name`, `score`).
- `parser/index.ts` — reference TypeScript parser (`parseDemoPackage(buffer)`) that reads a ZIP
  buffer, validates every file against `SCHEMAS_BY_KEY`, sanitizes NaN/Infinity → null, and
  filters warmup rows (roundNumber=0). Now a direct dependency of the package (`jszip`).
- `spec/*.schema.json` — 14 language-neutral JSON Schema files generated from the Zod schemas
  via `zod-to-json-schema`. Committed to the repo so non-TypeScript consumers (Python, etc.)
  can validate without any Node.js dependency.
- `fixtures/de_ancient-2026-05-17/` — golden-sample fixture from a real match. All required
  files (manifest, match, players, rounds, player-stats, player-economies, kills, damages,
  blinds, bombs, grenades, clutches) validate cleanly against `SCHEMAS_BY_KEY`.
- `scripts/gen-json-schema.ts` — regenerates `spec/*.schema.json` (`pnpm gen:schema`).
- `scripts/validate-fixtures.ts` — validates all fixtures against schemas (`pnpm validate:fixtures`).
- `FILE_SCHEMAS` re-export alias (`@deprecated`) pointing to `SCHEMAS_BY_KEY` for backward compat.

### Fixed

- `vec3Schema` — coordinate components are now `z.number().nullable()`. The exporter emits
  `NaN` for unavailable positions (e.g. spectator kills); after sanitization these become `null`.
- `playerStatsRowSchema` — corrected field names: `bombPlantCount` (was `bombPlantedCount`),
  `bombDefuseCount` (was `bombDefusedCount`). Added `kast_rounds` (raw KAST round count,
  complementary to the percentage `kast` field).

## [1.2.0] - 2026-05-30

### Added

- `economyTypeSchema` — restored `"pistol"` enum value for the first round of each half.
  `pistol` has priority 0 and is determined by round number (not equipment / money values);
  applies to round 1 and the opening round of the second half and any overtime halves.

## [1.1.0] - 2026-05-30

### Changed

- `economyTypeSchema` enum revised to `"eco" | "semi" | "force" | "full"`.
  Replaces the incorrect `"full_buy"` and `"pistol"` values from v1.0.0.
  - `full` — `equipment_value >= 4000` (AK + armor + util baseline)
  - `eco` — `money_spent < 1000` AND `equipment_value < 2000`
  - `force` — `start_money > 0` AND `money_spent / start_money > 0.75`
  - `semi` — everything else (fallback)
    Priority is evaluated in the order listed above; the first matching rule wins.
- `teamEconomySchema` typed as `economyTypeSchema.nullable()` (was `z.unknown().nullable()`).
  Team classification uses 5-player majority vote; ties resolve conservatively
  (`eco < semi < force < full`). Field remains null in current exporter output.

### Added

- `README.md` — Economy classification algorithm documented with priority table and price
  reference. `teamAEconomy / teamBEconomy` section updated (removes [TBD] status).
- `tsconfig.json` — Added missing TypeScript configuration so `pnpm typecheck` works.

## [1.0.0] - 2026-05-29

### Changed

- `schemaVersion` string renamed from `"rivalhub-demo-export/1"` to `"cs2-demo-format/1.0"`.
  Consumers should accept both strings during transition.
- `economyTypeSchema` corrected to `"eco" | "force" | "full_buy" | "pistol"` (was `"semi"/"full"`
  which did not match real exporter output).
- `playerEconomyRowSchema.type` upgraded from `nullStr` to the proper `economyTypeSchema` enum.
- `teamEconomySchema` changed from `z.unknown()` to `z.unknown().nullable()` — removes TBD
  status; field is confirmed null in current exporter and reserved for future use.

### Added

- `playerStatsRowSchema.rounds` — total map rounds (added in cs2-insight-agent v2.1.2+;
  `null` in older exports). Enables accurate per-round rate computation without fallback.
- `grenadeRowSchema` JSDoc note: `throwPosition` is `{0,0,0}` for most grenades (exporter
  limitation); use `effectPosition` for detonation point.
- `clutchRowSchema.survived` and `killCount` fields (were present in exporter output but
  missing from schema; now explicit).

## [0.1.0] - 2026-05-29

### Added

- Initial pre-release framework derived from RivalHub v1.26.x production schema
- `schemas/index.ts` — Zod schemas for all 13 file types (manifest, players, rounds,
  player-stats, player-economies, kills, damages, blinds, bombs, clutches, grenades,
  shots, positions-1s)
- `docs/zip-structure.md` — ZIP layout and file-by-file field reference
- `fixtures/` — placeholder directory for sample ZIP fixtures (to be added at v1.0.0)

### Known TBD

- `teamAEconomy` / `teamBEconomy` fields in `rounds.json` are typed as `z.unknown()`
  pending confirmation from cs2-insight-agent v1 first export
- `schemaVersion` literal (`"rivalhub-demo-export/1"`) will be renamed to
  `"cs2-demo-format/1.0"` at v1.0.0
