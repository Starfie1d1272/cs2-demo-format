# cs2-demo-format

**语言：** [English](./README.md) | 简体中文

`cs2-demo-format` 是一个严格、实现中立的 Counter-Strike 2 demo 解析结果 ZIP
数据合同。

它不是 demo parser、评分模型、回放播放器或 Web 应用。它是这些工具可以共享的
数据层：一个 producer 导出合法 ZIP，多个 consumer 就能校验、查看、回放、评分或
研究同一场比赛，而不用互相复制私有数据结构。

## 为什么需要这个格式

原始 `.dem` 文件很难直接消费。demo parser 能暴露有用数据，但下游项目通常都会
重复定义自己的 rounds、players、kills、damages、economy、replay 和派生统计结构。

本仓库定义这层共享结构：

- **ZIP 包结构**：解析后的 CS2 demo 数据如何组织。
- **Zod schema + TypeScript 类型**：供 JS/TS consumer 使用。
- **生成的 JSON Schema**：供 Python、Go、Rust 等非 TS 工具使用。
- **严格 parser 和 validator**：坏包应明确失败，而不是静默进入分析链路。
- **参考 Rust exporter**：`cs2df` 可把 `.dem` 导出成 v3 ZIP。
- **轻量 Rust 读取库**（[`cs2df-reader`](./crates/cs2df-reader/README.md)），支持选择性读取 3.x ZIP、共享生产端数据类型及核心索引。
- **真实 v3 fixture**：不导出 demo 也能直接查看格式样例。

合同本身位于 [`schemas/index.ts`](./schemas/index.ts) 和生成的
[`spec/*.schema.json`](./spec/)；任何 producer 只要输出合法包即符合规范。

## v3 ZIP 里有什么

v3 包是一个 ZIP，包含 `manifest.json` 以及 manifest 声明的 JSON 文件。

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
├── shots.json      可选
├── replay.json     可选
└── duels.json      可选，research profile
```

文件分为四组：

| 分组 | 文件 | 作用 |
|---|---|---|
| 比赛身份 | `manifest`, `match`, `players`, `rounds` | 稳定的比赛、玩家、队伍、阵营和回合时间线事实。 |
| 事件 | `kills`, `damages`, `blinds`, `bombs`, `grenades`, `clutches` | 正式回合事件行，使用 `playerIndex` 引用玩家。 |
| 聚合 | `player-stats`, `player-economies` | 每名玩家整场统计和逐回合经济快照。 |
| 流数据 | `shots`, `replay`, `duels` | 开枪事件、8 Hz 回放、满 tick 交火窗口的列式整数流。 |

每个字段和计算规则见 [`docs/field-contract.md`](./docs/field-contract.md)。

## 版本亮点

- **v6.2.0 提供通用数据 SDK。** 使用 [model 入口](./docs/data-model.md) 查询统一事实、按需数据流与版本感知的观测字段；ZIP 格式保持不变。
  历史数据中结果 tick 跨越下一回合起点时，按需诊断会报告该矛盾，原始事实与事件窗口边界保持不变。

- **v6.1.0 支持按需读取与 3.2 文件头证据。** `manifest.demo.headerBuildNumber` 和
  `patchVersion` 是 Demo 原始整数。没有独立 Steam 发行证据时，`gameBuild` 为
  `null`。使用严格枚举的应用应先升级读取器，再切换导出器。
- **v6.0.0 发布标准编译 ESM + `.d.ts`，并将 `jszip` 改为可选 peer 依赖。**
  根入口仅依赖 `zod`（不再安装 ZIP 库）；使用 `cs2-demo-format/parser` 的消费方需
  显式安装 `jszip`，入参支持 `Uint8Array`（含 `Buffer`）或 `ArrayBuffer` 且无需
  `@types/node`。ZIP 线级格式保持 `cs2-demo-format/3.1`；`cs2df` 仅随仓规同步版本号，
  无 Rust 导出行为变更。
- **v5.0.2 按回合结果确定手枪局队伍经济。** R1/R13 双方均为 `pistol`；
  手枪局胜方在 R2/R14 固定为 `full`，即使缺少选手经济采样也能确定分类。
- **v5.0.1 统一敌方击杀统计和残局口径。**
  残局存活和击杀数以回合结束时为准。
- **v5.0.0 正式切换纯 Rust `cs2df` 单二进制并升级至 `cs2-demo-format/3.1`。**
  移除旧 Python 实现，通过 GitHub Releases 提供 macOS Apple Silicon / Linux x64 /
  Windows x64 预编译二进制；新增 `3.1` 高信息密度扩展，并将 TypeScript 消费端
  升级为 `3.x` 前向兼容。
- **v4.0.0 升级至 Zod 4 与 Python >= 3.14 工具链。** 迁移原生 Zod 4 schema
  与 `z.toJSONSchema`，将整数校验收紧为 JS 安全整数范围；ZIP 协议版本仍为
  `"cs2-demo-format/3.0"`，继续与 `3.x` 导出和消费端互通。
- **v3.1.1 修复回合重开与回档恢复。** 保留最终计分时间线，过滤被
  重开/回档作废尝试的事件。
- **v3.1.0 支持多段 demo 合并。** 把分段 GOTV 录像（`…-p1.dem …-p2.dem`）
  传给 `cs2df export`，会合并成一个连贯的 v3 ZIP；tick 时间线自动对齐，
  recording resume 附近产生的重复回合事件会被自动过滤。
- **v3.0.4 修复 replay 持包状态。** `flags & 2` 改为从逐帧采样的玩家
  inventory 推导，包括新回合自动分配 C4 且没有 pickup 事件的情况。
- **v3.0.2 增加 held utility 状态。** `player-economies.json` 可携带
  freeze-time 手雷清单，`replay.json` 可携带逐帧手持手雷状态，replay UI
  可以展示投掷/丢弃后的道具情况。
- **`playerIndex` 是标准玩家引用。** `steamId64` 只出现在 `players.json`，
  其他文件引用玩家行号。
- **队伍和阵营通过推导得到。** 事件行不再重复 `teamKey` 或 `side`，consumer 从
  `players` + `rounds` 推导。
- **v3.0.3 保留 post-round 尾段。** 非最终回合的事件/replay 窗口延伸到下一回合
  开始前；`rounds.endTick` 仍表示胜负判定 tick。
- **`replay.json` 是统一状态流。** 旧 `positions-1s.json` 被移除；replay 包含
  位置、视角、血量、护甲、金钱、装备价值、当前武器、区域名、闪光和 flags。
- **列式流只存整数。** 位置、角度、金钱和装备价值均为紧凑整数数组；高频流在适合
  的地方使用差分编码。
- **`duels.json` 支持 research 导出。** 它保存 kill/damage 附近的满 tick 交火窗口，
  可用于反应时间和 duel 分析。
- **本仓库包含参考 exporter。** `cs2df` 支持导出、校验、批量处理 demo，并写出
  每场 demo 的性能报告。

## 快速开始：导出 demo

从 [GitHub Releases](https://github.com/Starfie1d1272/cs2-demo-format/releases) 下载对应平台
（macOS Apple Silicon / Linux x64 / Windows x64）的 `cs2df` 单二进制，或从源码编译
`cargo build --release -p cs2df`：

```bash
# 标准导出：必需文件 + shots.json + replay.json + weapons.json
cs2df export match.dem

# 多段 GOTV 录像（HLTV 分段 demo）— 合并为一个 ZIP
cs2df export match-p1.dem match-p2.dem

# Research 导出：额外包含满 tick duels.json
cs2df export match.dem --research

# 校验任意 3.0 / 3.1 / 3.2 导出包
cs2df validate match.zip --strict
```

批量导出一个 demo 目录：

```bash
cs2df export-batch ./demos --workers 4 --descriptive
```

`export-batch` 会为每个 `.dem` 写出一个 ZIP，并额外生成 `report.json`，包含每场
demo 的耗时、输出大小、压缩级别、吞吐和阶段 timings。默认 ZIP 压缩级别是 `3`，
这是速度和体积之间的实测折中；如果更在意体积，可显式使用 `--compress-level 6`
或 `--compress-level 9`。

## 快速开始：消费导出包

根入口（`cs2-demo-format`）导出编译后的 ESM Zod schema、类型与纯解码工具，
peer 依赖仅包含 `zod`（不会安装任何 ZIP 库）。

自 `v6.0.0` 起，`jszip` 改为可选 peer 依赖；使用 `cs2-demo-format/parser`
子入口的消费方需要显式安装 `jszip`：

```bash
npm install cs2-demo-format zod jszip
```

TypeScript consumer 可以使用内置严格 parser（支持 `Uint8Array`，含 Node.js
`Buffer`，以及 `ArrayBuffer`）：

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

`parseDemoPackage(bytes)` 等价于 `(await openDemoPackage(bytes)).readAll()`。
只处理 JSON 时可从 `cs2-demo-format/consumer` 导入 `consumerManifestSchema`、
`parseDemoFile` 和轨迹解码函数，无需安装 JSZip。状态、错误阶段和单位见
[字段合同](./docs/field-contract.md)。

非 TypeScript consumer 使用 [`spec/`](./spec/) 中的 JSON Schema；它们由同一份
canonical Zod schema 生成。

## 示例导出

[`fixtures/v3-mid/`](./fixtures/v3-mid/) 是仓库内置的 v3 research fixture：

- 地图：`de_anubis`
- 正式回合：`21`
- profile：`--research`
- 文件：所有必需文件 + `shots.json`、`replay.json`、`duels.json`
- schema version：`cs2-demo-format/3.0`

它适合用作第一份可检查样例：

```bash
pnpm validate:fixtures
cat fixtures/v3-mid/manifest.json
cat fixtures/v3-mid/match.json
```

最大的文件是列式流（`replay.json` 和 `duels.json`），能展示 v3 导出的真实结构和规模。

## 合同保证

合法 v3 包保证：

- 导出版本为 `cs2-demo-format/3.2`，严格校验器兼容 3.0、3.1、3.2，TS 读取器接受 3.x 的可选扩展。
- `players.json` 行序是规范；行号即 `playerIndex`。
- `roundNumber` 从 `1` 开始，只覆盖正式回合。
- 事件里的 `roundNumber` 必须存在于 `rounds.json`。
- 必需文件和必需字段必须存在。
- JSON 不包含裸 `NaN`、`Infinity` 或 `-Infinity`。
- 同一 columnar track 内数组长度一致。
- delta 数组用前缀和解码。
- package-level QA 会检查常见跨文件不一致。

伤害/ADR、经济分类、KAST、残局、replay 和 duel-window 语义以
[`docs/field-contract.md`](./docs/field-contract.md) 为准。

## 仓库结构

| 路径 | 作用 |
|---|---|
| [`schemas/index.ts`](./schemas/index.ts) | canonical Zod schema、TypeScript 类型和解码 helper。 |
| [`spec/`](./spec/) | 供非 TypeScript consumer 使用的生成 JSON Schema。 |
| [`parser/index.ts`](./parser/index.ts) | 参考 TypeScript ZIP parser 和 schema validator。 |
| [`crates/cs2df/`](./crates/cs2df/) | 纯 Rust 参考 exporter / validator CLI（`cs2df`）。 |
| [`docs/field-contract.md`](./docs/field-contract.md) | 按文件说明字段语义和计算规则。 |
| [`fixtures/`](./fixtures/) | v3 golden fixture 和历史 legacy fixture。 |
| [`CHANGELOG.md`](./CHANGELOG.md) | 发布历史。 |

schema 变更后运行：

```bash
pnpm check:versions
pnpm gen:schema
pnpm typecheck
pnpm validate:fixtures
```

## 已知实现

- **参考 producer：** [`crates/cs2df`](./crates/cs2df/)
- **Producer / toolkit：** [`cs2-demo-analysis-kit`](https://github.com/Starfie1d1272/cs2-demo-analysis-kit)
- **Consumer：** [`RivalHub`](https://github.com/Starfie1d1272/RivalHub)
- **原始事件提取出处：**
  [`DrEAmSs59/CS2-insight-agent`](https://github.com/DrEAmSs59/CS2-insight-agent)，
  经原作者授权移植。

## 版本规则

本包遵循 [Semantic Versioning](https://semver.org/)。

- **Major：** 必需文件、必需字段、字段删除或语义变化。
- **Minor：** 新增可选文件、可选字段或生成 schema。
- **Patch：** 不改变 ZIP 合同的文档、校验工具或 exporter 修复。

发布 tag 使用 `vX.Y.Z` 格式。
打 tag 前运行 `pnpm check:versions`，确保 `package.json`、
`crates/cs2df/Cargo.toml` 和 `schemas/index.ts` 一致。

## License

MIT
