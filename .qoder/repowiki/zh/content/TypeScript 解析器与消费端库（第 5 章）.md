# TypeScript 解析器与消费端库（第 5 章）

<cite>
**本文档引用的文件**
- [package.json](file://package.json)
- [parser/index.ts](file://parser/index.ts)
- [schemas/index.ts](file://schemas/index.ts)
- [README.md](file://README.md)
- [scripts/gen-json-schema.ts](file://scripts/gen-json-schema.ts)
- [scripts/check-versions.ts](file://scripts/check-versions.ts)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排除指南](#故障排除指南)
9. [结论](#结论)

## 简介

本仓库 `cs2-demo-format` 定义了 CS2（Counter-Strike 2）演示文件的 **实现无关的、基于 ZIP 的数据契约**：一组 JSON 文件、JSON Schema、Zod schema 与 TypeScript 类型。TypeScript 侧同时提供了“参考解析器”——一个严格、向前兼容的 ZIP 读取器与列式整数流解码器，供消费端直接 `import` 使用。

需要注意的关键点：

- 它 **不是** demo 解析器、评分模型、回放播放器或 Web 应用；它是这些工具之间的共享数据层。生产者输出合法的 ZIP，消费端可以校验、检查、回放、打分或研究同一场比赛，而不必互相复制私有数据结构。
- ZIP 包由 `manifest.json` 与 manifest 中声明的 JSON 文件组成，分为四大类：匹配身份（match/players/rounds）、事件（kills/damages/blinds/bombs/grenades/clutches）、聚合（player-stats/player-economies）、流（shots/replay/duels）。
- `schemas/index.ts` 是 Zod schema 的唯一真相来源；`spec/*.schema.json` 由该定义生成，供 Python/Go/Rust 等非 TS 工具链使用。

本节仅做概览性介绍，不直接分析具体源码文件，因此不提供章节来源。

## 项目结构

从 npm 发布与模块导出的角度，关键入口如下：

| 路径 | 角色 |
|---|---|
| `schemas/index.ts` | Zod schema 唯一真相来源；同时导出所有 `type` 别名与 flag 常量，并暴露 `SCHEMAS_BY_KEY` 与 `FILE_SCHEMAS` 映射表 |
| `parser/index.ts` | 参考解析器：`parseDemoPackage()` + `decodeTrackFrames()`；重导出 `decodeDelta` 与 `FLAG_*` 常量 |
| `spec/*.schema.json` | 由 Zod 生成的 JSON Schema，供非 TS 工具链 |
| `scripts/gen-json-schema.ts` | 把 `schemas/index.ts` 中的 Zod schema 转成 draft-7 JSON Schema 到 `spec/` |
| `package.json` | 定义 `main`、`types`、`exports`、`files`，约束发布范围与模块映射 |

```mermaid
graph TB
    subgraph "npm 发布物"
        PKG["package.json"]
        SCHEMA["schemas/index.ts"]
        PARSER["parser/index.ts"]
        SPEC["spec/*.schema.json"]
    end
    subgraph "脚本"
        GEN["scripts/gen-json-schema.ts"]
        VER["scripts/check-versions.ts"]
    end

    PKG -->|"exports: '.' → schemas/index.ts"| SCHEMA
    PKG -->|"exports: './parser' → parser/index.ts"| PARSER
    SCHEMA -->|"z.toJSONSchema(..., target:'draft-7')"| SPEC
    GEN --> SCHEMA
    GEN --> SPEC
    VER --> PKG
    VER -->|"读取 crates/cs2df/Cargo.toml"| PKG
    VER -->|"正则匹配头部版本"| SCHEMA
    PARSER --> SCHEMA
```

**图表来源**
- [package.json:1-67](file://package.json#L1-L67)
- [parser/index.ts:1-227](file://parser/index.ts#L1-L227)
- [schemas/index.ts:1-727](file://schemas/index.ts#L1-L727)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)

### package.json 导出结构与发布范围

`package.json` 中：

- `main` 与 `types` 均指向 `schemas/index.ts`，使普通 Node 引入和 TS 类型推断都落在 schema 层。
- `exports` 暴露两个路径：
  - `"."` → `./schemas/index.ts`
  - `"./parser"` → `./parser/index.ts`
- `files` 列表控制实际发布物：`schemas/`、`parser/`、`spec/`、`docs/`，以及 `README.md`、`README.zh-CN.md`、`CHANGELOG.md`。**注意：未包含 `crates/` 与 `scripts/`**，因此运行时消费者不会拿到 Rust crate 源码与构建脚本。
- 运行时依赖只有 `jszip`（ZIP 读写）与 Zod peerDependency（≥4.6.6），保证依赖体积小。

**章节来源**
- [package.json:1-67](file://package.json#L1-L67)

## 核心组件

解析器与消费端库的核心是三个东西：**schema 层**（`schemas/index.ts`）、**解析器层**（`parser/index.ts`）、**代码生成管线**（`scripts/gen-json-schema.ts` + `scripts/check-versions.ts`）。

### schema 层职责

`schemas/index.ts` 承担以下职责：

1. **类型与 schema 定义**：为每个 zip 文件定义 Zod schema（`manifestSchema`、`matchSchema`、`playerRowSchema`、`roundRowSchema`、`playerStatsRowSchema`、`playerEconomyRowSchema`、`killRowSchema`、`damageRowSchema`、`blindRowSchema`、`bombRowSchema`、`clutchRowSchema`、`grenadeRowSchema`、`shotTrackSchema`、`replayPlayerTrackSchema`、`replayProjectileSchema`、`replayRoundSchema`、`replaySchema`、`duelAnchorSchema`、`duelPlayerTrackSchema`、`duelWindowSchema`、`duelsSchema`、`weaponSpanRowSchema`）。
2. **辅助 primitive**：`steamId64Schema`（17 位数字串）、`teamKeySchema`（`teamA`/`teamB`）、`sideSchema`（`t`/`ct`）、`economyTypeSchema`、`teamEconomyTypeSchema`、`endReasonSchema`、`bombEventTypeSchema`、`grenadeTypeSchema`、`hitgroupSchema`、`vec3Schema`、`nonNegInt`/`positiveInt`/`nonNegNumber`/`percentage`/`weaponString` 等。
3. **索引数组**：`intArray`（整型 per-frame 数组）、`deltaIntArray`（delta 编码整型数组）、`dictIndexArray`（字典索引数组，`-1` 表示 none/unknown）。
4. **映射表**：`SCHEMAS_BY_KEY` 把 manifest key 字符串映射到对应 schema，另以 `FILE_SCHEMAS` 别名保留向后兼容。
5. **导出工具函数**：`decodeDelta()` —— delta 编码前缀和还原；`FLAG_*` 九位标志位常量。
6. **导出 type 别名**：通过 `z.infer<typeof X>` 向消费者暴露强类型。

### 解析器层职责

`parser/index.ts` 承担：

1. **`parseDemoPackage(buffer)`**：用 `jszip` 解压 ZIP，校验 `manifest.json`，再按 manifest.files 逐个解析并校验文件内容。
2. **向前兼容逻辑 `loosenSchema()`**：递归剥离 `.strict()`，把可选未知字段与未注册 manifest key 放行，从而容忍未来 `3.<minor>`。
3. **`ConsumerManifest` / `ParsedDemoPackage`**：消费端使用的宽泛类型（`schemaVersion` 被收窄为字面量模板类型，`files.*` 可选键与已知键并用）。
4. **`decodeTrackFrames()`**：对 replay/duels player track 进行 decodeDelta + coordScale/angleScale 换算，产出 `DecodedTrackFrame[]`。
5. **重导出 `decodeDelta` 与 `FLAG_*`**：让消费者从 `cs2-demo-format/parser` 单一入口获取全部 API。

**章节来源**
- [schemas/index.ts:1-727](file://schemas/index.ts#L1-L727)
- [parser/index.ts:1-227](file://parser/index.ts#L1-L227)

## 架构总览

```mermaid
graph LR
    A["消费者代码<br/>readFileSync(...)"] --> B["parseDemoPackage()<br/>JSZip.loadAsync + JSON.parse"]
    B --> C["consumerManifestSchema<br/>regex: cs2-demo-format/3.\\d+"]
    B --> D["CONSUMER_SCHEMAS_BY_KEY<br/>loosenSchema(原 schema)"]
    D --> E["逐文件 z.parse(raw)"]
    E --> F["返回 ParsedDemoPackage"]
    F --> G["decodeDelta()"]
    G --> H["decodeTrackFrames()<br/>coordScale / angleScale"]
    F --> I["FLAG_* 常量<br/>bitfield 判断"]
```

**图表来源**
- [parser/index.ts:1-227](file://parser/index.ts#L1-L227)
- [schemas/index.ts:1-727](file://schemas/index.ts#L1-L727)

## 详细组件分析

### `parseDemoPackage()` 接口文档

#### 签名

```ts
async function parseDemoPackage(buffer: Buffer | ArrayBuffer): Promise<ParsedDemoPackage>
```

参数说明：

| 参数 | 类型 | 说明 |
|---|---|---|
| `buffer` | `Buffer \| ArrayBuffer` | 完整的 ZIP 二进制内容（来自文件系统、网络、内存缓冲区均可） |

返回值 `ParsedDemoPackage` 包含：

| 字段 | 类型 | 说明 |
|---|---|---|
| `manifest` | `ConsumerManifest` | 放宽版的 manifest，`schemaVersion` 被收窄为 `` `cs2-demo-format/3.${number}` `` |
| `files` | 对象 | 键为 manifest.key，值为经 schema 校验后的数据 |
| `files.match` | `Match` | 必填 |
| `files.players` | `PlayerRow[]` | 必填 |
| `files.rounds` | `RoundRow[]` | 必填 |
| `files.playerStats` | `PlayerStatsRow[]` | 必填 |
| `files.playerEconomies` | `PlayerEconomyRow[]` | 必填 |
| `files.kills` | `KillRow[]` | 必填 |
| `files.damages` | `DamageRow[]` | 必填 |
| `files.blinds` | `BlindRow[]` | 必填 |
| `files.bombs` | `BombRow[]` | 必填 |
| `files.grenades` | `GrenadeRow[]` | 必填 |
| `files.clutches` | `ClutchRow[]` | 必填 |
| `files.shots` | `Shots \| undefined` | 可选 |
| `files.replay` | `Replay \| undefined` | 可选 |
| `files.duels` | `Duels \| undefined` | 可选 |
| `files.weapons` | `WeaponSpanRow[] \| undefined` | 可选（3.1+） |

注意：虽然 TypeScript 类型里 `files.*` 大多写为 `?` 可选，但解析流程会强制把 manifest 中已声明且已注册的 key 填入；若某个 key 在 manifest 中缺失，会在循环中抛错。

#### 异常行为与 schema 校验失败语义

抛出错误的场景共有三处，均为 `Error` 实例：

| 触发条件 | 错误信息特征 |
|---|---|
| ZIP 中缺少 `manifest.json` | `ZIP is missing manifest.json` |
| manifest 文件中某 key 对应的文件不存在 | `ZIP is missing file: <filename> (key: <key>)` |
| 任意文件的 JSON 内容不符合 schema | 由 Zod 抛出格式校验错误 |

此外，`consumerManifestSchema` 会对 `schemaVersion` 执行 `/^cs2-demo-format\/3\.\d+$/` 正则校验，并把原始字符串转换为 `` `cs2-demo-format/3.${number}` `` 字面量类型；若版本字符串不匹配该模式也会抛错。

`parseDemoPackage` 的注释明确描述为：“If the ZIP is malformed, missing required files, or fails schema validation.” 即：**任何结构损坏、必需文件缺失或校验失败都会立即中断，不会静默返回部分结果**。

#### 前端兼容（loosenSchema）

`loosenSchema(schema)` 是向前兼容的核心：

1. 递归遍历 Zod schema 树，对 `object` 形状逐个 field 调用自身，对 `array` 通过 `clone` 替换 `element`，对 `optional`/`nullable`/`default` 分别处理内层类型并重新拼装。
2. 最终目标是**剥离所有 `.strict()` 调用**，使得“未知字段不再导致校验失败”。
3. 随后在两个位置复用：
   - `consumerManifestSchema = loosenSchema(manifestSchema).extend({...})`：额外把 `schemaVersion` 换成允许任意 `3.<minor>` 的正则，并把 `files` 换成 `catchall(z.string().min(1))`，允许未来 manifest 新增**可选**文件 key。
   - `CONSUMER_SCHEMAS_BY_KEY = Object.fromEntries(Object.entries(SCHEMAS_BY_KEY).map(([k,s]) => [k, loosenSchema(s)]))`：对所有已知 key 的 schema 做同样处理。

#### loosenSchema 的前向兼容边界

这是理解本库行为的重要边界：

- **容忍**：未来 `3.<minor>` 中新增的**可选对象字段**（含嵌套对象）、manifest 中新增的**可选文件 key**。
- **不承诺无条件包容**：对已有枚举（enum）**新增取值**不做宽容——因为 enum 本身仍由 Zod 硬编码。如果将来 v3.x 给 `hitgroupSchema`、`bombEventTypeSchema`、`grenadeTypeSchema`、`teamKeySchema` 等 enum 加入新取值，而 schema 未更新，解析就会失败。换言之，**只容忍“字段级”加法，不承诺“值级”加法**。

```mermaid
flowchart TD
    Start(["parseDemoPackage 开始"]) --> LoadZIP["JSZip.loadAsync(buffer)"]
    LoadZIP --> FindManifest{"存在 manifest.json ?"}
    FindManifest -->|否| ThrowM["抛出 'ZIP is missing manifest.json'"]
    FindManifest -->|是| ParseManifest["JSON.parse + consumerManifestSchema.parse"]
    ParseManifest --> ValidateVer{"schemaVersion 匹配 3.\\d+ ?"}
    ValidateVer -->|否| ThrowV["Zod 校验失败"]
    ValidateVer -->|是| LoopFiles["遍历 manifest.files"]
    LoopFiles --> HasFile{"ZIP 中存在该文件 ?"}
    HasFile -->|否| ThrowF["抛出 'ZIP is missing file: ...'"]
    HasFile -->|是| HasSchema{"CONSUMER_SCHEMAS_BY_KEY 中登记 ?"}
    HasSchema -->|否| Skip["跳过未注册可选 key（向前兼容）"]
    HasSchema -->|是| ParseFile["JSON.parse + schema.parse(raw)"]
    ParseFile --> NextFile{"还有下一个 key ?"}
    Skip --> NextFile
    NextFile -->|是| LoopFiles
    NextFile -->|否| Return(["返回 { manifest, files }"])
    ThrowM --> End(["结束"])
    ThrowV --> End
    ThrowF --> End
    Return --> End
```

**图表来源**
- [parser/index.ts:100-200](file://parser/index.ts#L100-L200)

**章节来源**
- [parser/index.ts:100-200](file://parser/index.ts#L100-L200)
- [schemas/index.ts:1-727](file://schemas/index.ts#L1-L727)

### `decodeDelta()` 接口文档

#### 签名与语义

```ts
function decodeDelta(deltas: readonly number[]): number[]
```

算法是经典的**前缀和还原**（running prefix sum）：

- `stored[0]` 是绝对值 `v[0]`
- `stored[i] = v[i] − v[i−1]`（i ≥ 1）
- 还原即累加：`out[i] = out[i-1] + deltas[i]`

时间复杂度 **O(n)**，空间复杂度 **O(n)**（显式分配输出数组）。输入不修改，`readonly` 保护避免副作用。

#### 入参数组形态

所有“标注为 delta”的流字段都是 `deltaIntArray`，即 `z.array(z.number().int())`。典型字段包括：

- `shots.track.x/y/z/tick/yaw/pitch`
- `replayPlayerTrack.x/y/z/yaw/pitch/money/equipValue`
- `replayProjectile.x/y/z`
- `duelPlayerTrack.x/y/z/yaw/pitch`

`replayPlayerTrack.hp`、`armor`、`flash`、`flags`、`place`、`weapon`、`ammo` 属于**纯整数数组**（`intArray`），**不进行** delta 解码。

#### 出参与 schema 注释的对齐关系

- schema 注释（JSDoc）里每行都注明了是否 `delta`、单位（game units / degrees × angleScale / seconds / tenths of a second），以及是否 3.1+ 新增。
- `decodeTrackFrames(track, round, meta)` 把这些注释转化为真实数值：坐标乘以 `meta.coordScale`，角度除以 `meta.angleScale`，tick 用 `round.startTick + i * round.tickStep` 推导，flash 除以 10 换算回秒，hp 直接使用。

#### 复杂度与安全假设

面向专家需明确的假设：

1. **假设 delta 值能无损落回安全整数区间**：累加中间过程不溢出 JS Number 的安全整数范围（2^53-1）。若坐标单位极大或 frameCount 极大，可能产生舍入误差甚至 Infinity。
2. **假设数组长度一致**：`decodeTrackFrames` 内部依据 `round.frameCount` 循环，要求 x/y/z/yaw/pitch/hp/flash 等字段长度等于 `frameCount`。schema 层虽各自约束 `intArray`/`deltaIntArray`，但跨列长度一致性依赖 producer 契约。
3. **假设 dead/disconnected 帧有重复策略**：replay schema 注释写明，当玩家死亡或断线（`flags` 的 alive 位为 0）时 per-frame 值未指定；producer 应当重复上一个存活值，以便 delta 流保持紧凑。
4. **假设 `coordScale` / `angleScale` 为正整数**：这两个字段都被约束为 `positiveInt`，不会出现除以零。

```mermaid
flowchart TD
    In(["decodeDelta(input)"]) --> NewArr["out = new Array(input.length)"]
    NewArr --> InitAcc["acc = 0; i = 0"]
    InitAcc --> Loop{"i < input.length ?"}
    Loop -->|否| Ret(["返回 out"])
    Loop -->|是| Add["acc += input[i]"]
    Add --> Store["out[i] = acc"]
    Store --> Inc["i++"]
    Inc --> Loop
```

**图表来源**
- [schemas/index.ts:700-715](file://schemas/index.ts#L700-L715)

**章节来源**
- [schemas/index.ts:1-727](file://schemas/index.ts#L1-L727)
- [parser/index.ts:200-227](file://parser/index.ts#L200-L227)

### 类型与 flag 常量导出清单

消费者可以从两个入口拿到类型与常量。下表汇总全部对外可见的类型别名与标志位。

#### 类型别名（来自 `schemas/index.ts`，经 `parser/index.ts` 间接重导出或直引）

| 类型 | 定义位置 | 用途 |
|---|---|---|
| `Manifest` | `manifestSchema` | ZIP manifest 完整结构 |
| `TeamSummary` | `teamSummarySchema` | 队伍比分摘要 |
| `Match` | `matchSchema` | 比赛元信息 |
| `PlayerRow` | `playerRowSchema` | players.json 单行 |
| `RoundRow` | `roundRowSchema` | rounds.json 单行 |
| `PlayerStatsRow` | `playerStatsRowSchema` | player-stats.json 单行 |
| `PlayerEconomyRow` | `playerEconomyRowSchema` | player-economies.json 单行 |
| `KillRow` | `killRowSchema` | kills.json 单行 |
| `DamageRow` | `damageRowSchema` | damages.json 单行 |
| `BlindRow` | `blindRowSchema` | blinds.json 单行 |
| `BombRow` | `bombRowSchema` | bombs.json 单行 |
| `ClutchRow` | `clutchRowSchema` | clutches.json 单行 |
| `GrenadeRow` | `grenadeRowSchema` | grenades.json 单行 |
| `ShotTrack` | `shotTrackSchema` | shots.json 单个 track |
| `Shots` | `shotsSchema` | shots.json 完整结构 |
| `ReplayPlayerTrack` | `replayPlayerTrackSchema` | replay.json 单个 player track |
| `ReplayProjectile` | `replayProjectileSchema` | replay.json 投掷弹轨迹 |
| `ReplayRound` | `replayRoundSchema` | replay.json 单轮 |
| `Replay` | `replaySchema` | replay.json 完整结构 |
| `DuelAnchor` | `duelAnchorSchema` | duels.json 锚点 |
| `DuelPlayerTrack` | `duelPlayerTrackSchema` | duels.json 单个 player track |
| `DuelWindow` | `duelWindowSchema` | duels.json 单个窗口 |
| `Duels` | `duelsSchema` | duels.json 完整结构 |
| `WeaponSpanRow` | `weaponSpanRowSchema` | weapons.json 单行 |
| `DecodedTrackFrame` | `parser/index.ts` | `decodeTrackFrames()` 的单帧输出 |
| `ParsedDemoPackage` | `parser/index.ts` | `parseDemoPackage()` 返回类型 |
| `ConsumerManifest` | `parser/index.ts` | 宽松版 manifest（`schemaVersion` 为 `3.<n>` 字面量） |

#### 标志位常量（来自 `schemas/index.ts`）

| 常量 | 值 | 含义 |
|---|---|---|
| `FLAG_ALIVE` | 1 | 存活 |
| `FLAG_HAS_BOMB` | 2 | 携带炸弹 |
| `FLAG_HAS_DEFUSE_KIT` | 4 | 持有拆包器 |
| `FLAG_HAS_HELMET` | 8 | 佩戴头盔 |
| `FLAG_IS_SCOPED` | 16 | 开镜 |
| `FLAG_IS_WALKING` | 32 | 行走 |
| `FLAG_IS_AIRBORNE` | 64 | 在空中 |
| `FLAG_IS_DUCKING` | 128 | 蹲伏 |
| `FLAG_IS_IN_RELOAD` | 256 | 换弹中 |

这些常量通过 `parser/index.ts` 顶部的 `export { FLAG_* } from '../schemas/index.js'` 直接透传出去，因此从 `cs2-demo-format/parser` 导入即可使用。

```mermaid
classDiagram
    class Manifest {
        +string schemaVersion
        +Exporter exporter
        +Parser parser
        +Demo demo
        +string mapName
        +number tickrate
        +string exportedAt
        +Record~string,string~ files
    }
    class Match {
        +string mapName
        +number tickrate
        +number durationSeconds
        +string serverName
        +string source
        +TeamSummary teamA
        +TeamSummary teamB
    }
    class PlayerRow {
        +string steamId64
        +string name
        +string teamKey
        +string crosshairCode
    }
    class RoundRow {
        +number roundNumber
        +number startTick
        +number freezeEndTick
        +number endTick
        +string teamASide
        +string teamBSide
        +number teamAScoreBefore
        +number teamBScoreBefore
        +string teamAEconomy
        +string teamBEconomy
        +string winnerTeamKey
        +string winnerSide
        +string endReason
    }
    class DecodedTrackFrame {
        +number tick
        +number x
        +number y
        +number z
        +number yaw
        +number pitch
        +number hp
        +number flash
    }
    class ParsedDemoPackage {
        +ConsumerManifest manifest
        +Object files
    }
    class DecodeHelpers {
        +decodeDelta(deltas) number[]
        +decodeTrackFrames(track, round, meta) DecodedTrackFrame[]
        +FLAG_ALIVE
        +FLAG_HAS_BOMB
        +FLAG_HAS_DEFUSE_KIT
        +FLAG_HAS_HELMET
        +FLAG_IS_SCOPED
        +FLAG_IS_WALKING
        +FLAG_IS_AIRBORNE
        +FLAG_IS_DUCKING
        +FLAG_IS_IN_RELOAD
    }
    ParsedDemoPackage --> Manifest : "包含"
    ParsedDemoPackage --> Match : "files.match"
    ParsedDemoPackage --> PlayerRow : "files.players[]"
    ParsedDemoPackage --> RoundRow : "files.rounds[]"
    DecodeHelpers --> DecodedTrackFrame : "返回"
```

**图表来源**
- [schemas/index.ts:120-727](file://schemas/index.ts#L120-L727)
- [parser/index.ts:1-227](file://parser/index.ts#L1-L227)

**章节来源**
- [schemas/index.ts:1-727](file://schemas/index.ts#L1-L727)
- [parser/index.ts:1-227](file://parser/index.ts#L1-L227)

### 与 Rust 侧 zod ↔ JSON Schema 管线的一致性承诺

管道整体链路如下：

1. **单一定义源**：`schemas/index.ts` 中的 Zod schema 是唯一真相（Canonical）。其文件头注释明确写着：“`schemas/index.ts` is the single source of truth; JSON Schema files in `spec/` are generated from these definitions.”
2. **生成**：`scripts/gen-json-schema.ts` 导入 `SCHEMAS_BY_KEY` 与 `manifestSchema`，逐项调用 `z.toJSONSchema(schema, { target: 'draft-7', io: 'input' })`，写入 `spec/<key>.schema.json`。`io: 'input'` 是关键——因为它保证 schema 反映的是**输入契约**（Zod 填充默认值之前的形态），与 wire 协议对齐，而不是与运行时解构结果对齐。
3. **版本同步检查**：`scripts/check-versions.ts` 会依次读取 `package.json`、`crates/cs2df/Cargo.toml`、`schemas/index.ts`，正则匹配各处的版本号并比较一致性；任一不一致则 `process.exit(1)`。这确保了 **npm 包版本、Rust crate 版本、schema 头部注释版本三者必须保持一致**。
4. **多语言消费**：生成的 `spec/*.schema.json` 被非 Node 生态（Python jsonschema/pydantic、Go、Rust 等）消费，从而实现“TS 的消费者用 Zod 校验，其他语言的消费者用 JSON Schema 校验”，双方共享同一套契约。

```mermaid
sequenceDiagram
    participant Dev as "开发者"
    participant Schema as "schemas/index.ts"
    participant Gen as "gen-json-schema.ts"
    participant Spec as "spec/*.schema.json"
    participant Check as "check-versions.ts"
    participant Cargo as "crates/cs2df/Cargo.toml"

    Dev->>Schema: 修改 Zod schema
    Dev->>Gen: pnpm gen:schema
    Gen->>Schema: 导入 SCHEMAS_BY_KEY / manifestSchema
    Gen->>Spec: z.toJSONSchema(target:'draft-7', io:'input')
    Spec-->>Gen: JSON Schema 文件
    Gen-->>Dev: 写出 spec/*.schema.json
    Dev->>Check: pnpm check:versions
    Check->>Cargo: 读取 version 字段
    Check->>Schema: 正则匹配头部 (vX.Y.Z)
    Check-->>Dev: 版本一致或未匹配则报错
```

**图表来源**
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)
- [schemas/index.ts:1-20](file://schemas/index.ts#L1-L20)

**章节来源**
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)

### 消费端典型用法：读 ZIP → parseDemoPackage → decodeDelta 解码 replay 坐标

面向新手需要解释的核心理念是：**为什么必须先 parse 再 decode？**

- `parseDemoPackage()` 做的是 **结构 + 约束校验**：确保 ZIP 格式合法、`manifest.json` 存在、每个文件都存在、每个字段符合 schema 规定。它返回的对象已经是“可信的”结构。
- `decodeDelta()` 做的是 **数值还原**：它不负责校验数组长度、也不负责缩放单位换算，只做前缀和还原。真正的物理意义（游戏坐标、角度、tick）要配合 `manifest.tickrate`、`replay.meta.sampleRate`、`replay.meta.coordScale` / `angleScale` 才能解释。
- 因此顺序必须是先 parse（建立可信骨架），再 decode（把 delta 压缩表达展开成可渲染/可分析的逐帧序列）。

推荐的端到端流程（不涉及具体代码内容，只给出步骤）：

1. 用 `readFileSync("match.zip")`（或其他任意 `Buffer | ArrayBuffer` 来源）得到 ZIP 二进制。
2. 调用 `await parseDemoPackage(buffer)`，得到 `ParsedDemoPackage`。
3. 从 `pkg.manifest.schemaVersion` 确认主版本，从 `pkg.manifest.mapName` 取地图名。
4. 从 `pkg.files.replay`（若存在）中取出 `rounds[0].players[0]` 这样的 track。
5. 对 `track.x` 调用 `decodeDelta(...)` 得到绝对横坐标数组；对 `y`、`z`、`yaw`、`pitch`、`money`、`equipValue` 做同样的操作。
6. 若需渲染坐标，再用 `decodeTrackFrames(track, round, meta)`，自动完成 tick 推演、`coordScale`、`angleScale` 与 flash 单位换算，直接得到 `DecodedTrackFrame[]`。
7. 若需解析 `flags` 列，用 `FLAG_*` 常量做位掩码判断（如 `flag & FLAG_ALIVE`）。

```mermaid
sequenceDiagram
    participant Consumer as "消费者代码"
    participant FS as "fs.readFileSync"
    participant Parser as "parseDemoPackage"
    participant ZIP as "JSZip"
    participant Decode as "decodeDelta / decodeTrackFrames"

    Consumer->>FS: readFileSync("match.zip")
    FS-->>Consumer: Buffer
    Consumer->>Parser: await parseDemoPackage(Buffer)
    Parser->>ZIP: loadAsync(buffer)
    ZIP-->>Parser: ZIP 对象
    Parser->>Parser: JSON.parse manifest.json
    Parser->>Parser: consumerManifestSchema.parse(...)
    Parser->>Parser: 对每个 manifest.files 键调用 schema.parse
    Parser-->>Consumer: ParsedDemoPackage
    Consumer->>Decode: decodeDelta(track.x)
    Decode-->>Consumer: 绝对坐标数组
    Consumer->>Decode: decodeTrackFrames(track, round, meta)
    Decode-->>Consumer: DecodedTrackFrame[]
```

**图表来源**
- [parser/index.ts:100-227](file://parser/index.ts#L100-L227)
- [schemas/index.ts:451-727](file://schemas/index.ts#L451-L727)

**章节来源**
- [parser/index.ts:100-227](file://parser/index.ts#L100-L227)

## 依赖关系分析

```mermaid
graph LR
    Parser["parser/index.ts"] --> Schemas["schemas/index.ts"]
    Parser --> JSZip["jszip (运行时代码依赖)"]
    Schemas --> Zod["zod (peerDependency >=4.6.6)"]
    Parser --> Zod
    Gen["scripts/gen-json-schema.ts"] --> Schemas
    Ver["scripts/check-versions.ts"] --> Pkg["package.json"]
    Ver --> Cargo["crates/cs2df/Cargo.toml"]
    Ver --> Schemas
    Schemas --> Spec["spec/*.schema.json"]
```

**图表来源**
- [parser/index.ts:1-227](file://parser/index.ts#L1-L227)
- [schemas/index.ts:1-727](file://schemas/index.ts#L1-L727)
- [package.json:1-67](file://package.json#L1-L67)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)

**耦合度分析**

- `parser/index.ts` 对 `schemas/index.ts` 强依赖（import 了几乎所有类型、schema、`SCHEMAS_BY_KEY` 与 `decodeDelta`），对 `jszip` 弱依赖（仅在运行时加载 ZIP）。
- `schemas/index.ts` 对 `zod` 强依赖，但**不反向**被 Rust crate 引用（Rust 侧由 `cs2df` crate 独立维护其 own 导出逻辑）；两者通过 JSON Schema 与 schemaVersion 字符串对齐，而非编译期引用，形成松耦合。
- `scripts/gen-json-schema.ts` 对 `schemas/index.ts` 强依赖，是单向桥接（TS → JSON Schema）。
- `scripts/check-versions.ts` 对 `package.json`、`Cargo.toml`、`schemas/index.ts` 都有读取依赖，是横向一致性守卫。

**潜在环路**：无循环依赖。`schemas/index.ts` 不 import parser；`parser/index.ts` 单向 import schemas。

**外部依赖风险**：
- `jszip` 用于 ZIP 解析，是唯一的运行时代码依赖。
- `zod` 作为 peerDependency 出现在 `package.json` 中（`>=4.6.6 <5`），意味着消费者需自行安装同版本族 Zod，避免同一进程出现多份 Zod 实例导致校验行为差异。

**章节来源**
- [package.json:1-67](file://package.json#L1-L67)
- [parser/index.ts:1-227](file://parser/index.ts#L1-L227)
- [schemas/index.ts:1-727](file://schemas/index.ts#L1-L727)

## 性能考量

关于 `decodeDelta()` 本身的性能特征：

- **时间复杂度 O(n)**：单次线性扫描，无嵌套循环。
- **空间复杂度 O(n)**：每次调用分配一个新数组；对高分辨率全 tick stream（full-tick replay / duels）会产生与帧数成正比的分配。消费端若需流式处理，应自行按需释放引用。
- **缓存友好**：顺序访问、连续写入，对现代 CPU 预取友好。
- **无分支优化收益区**：循环体简单算术，易于 JIT 优化。

与解析阶段的成本对比：

- `parseDemoPackage()` 主要开销在 ZIP 解压（`JSZip.loadAsync`）、`JSON.parse` 多次调用、以及每个文件的 Zod 校验。其中校验是最耗时的部分，尤其是大数组的 `intArray`/`deltaIntArray` 元素级别逐元素检查。
- 由于 `parseDemoPackage` 是**失败即中断**，遇到非法字节序较早的文件时会很快失败，避免后续不必要开销。

建议的实践：

1. 只在首次消费时 `parse`，之后缓存 `ParsedDemoPackage` 结果。
2. 对 `decodeDelta` 的结果按需取用，避免构造完整 `DecodedTrackFrame[]`（例如只需要某一帧的 x/y/z）。
3. 对高频率 stream（duels full-tick、replay 8 Hz）优先使用 `decodeTrackFrames`，它把 scale 换算与 tick 推演集中在一次循环中，比消费者逐列二次遍历更高效。
4. 批量消费多个包时，复用 `JSZip` 配置与避免 GC 抖动。

本节为通用性能指导，不针对具体源码行进行分析，因此不提供章节来源。

## 故障排除指南

### 常见问题与定位思路

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| `ZIP is missing manifest.json` | ZIP 不是合规导出包，或被误裁剪 | 确认 ZIP 根目录存在 `manifest.json` |
| `ZIP is missing file: xxx (key: yyy)` | manifest 声明了文件但 ZIP 里不存在 | 对照 `manifest.files` 与 ZIP 实际条目 |
| Zod 校验报错（非明确提示） | 字段类型不符、缺失必填项 | 对照 `schemas/index.ts` 中对应 schema 的定义 |
| `schemaVersion` 校验失败 | 版本字符串不匹配 `cs2-demo-format/3.\d+` | 检查 manifest 的 `schemaVersion` 是否为 `3.x` |
| 旧包解析后字段为 `undefined` | 该字段在 3.0 中不存在、在 3.1 才新增 | 对可选字段做 `?.` 访问；3.1+ 字段见 schema JSDoc |
| 枚举字段校验失败 | 新版枚举新增了取值而 schema 未更新 | loosenSchema **不** 宽容枚举值变化，需更新 schema |
| `decodeDelta` 结果全为相同值 | 输入本就是全 0 delta 流或已退化 | 检查上游 producer 是否错误地写入了绝对值而非 delta |
| 坐标缩放异常 | 使用了错误的 `coordScale` / `angleScale` | 从 `replay.meta` 或 `shots.meta` 取值 |

### decodeDelta 常见陷阱

1. **不要把平铺数组误当 delta 数组解码**：`hp`、`armor`、`flash`、`flags`、`place`、`weapon`、`ammo` 是纯数组，直接解码会得到累加的荒谬结果。
2. **length 不一致会导致越界**：`decodeTrackFrames` 按 `round.frameCount` 循环；若某列更短，会读到 `undefined`，乘除后得到 `NaN`。消费端应提前断言长度一致。
3. **dead 帧的值语义未定义**：schema 注释指出 dead/disconnected 帧的 per-frame 值未指定；delta 流在此处只是“尽可能紧凑”，不保证物理正确。
4. **精度丢失**：`accuracyPenalty`、`recoilIdx`、`ammo` 等为 3.1+ 新增，若在老包中缺失则为 `undefined`；`decodeTrackFrames` 未包含它们，消费端需自行处理。

**章节来源**
- [parser/index.ts:100-227](file://parser/index.ts#L100-L227)
- [schemas/index.ts:451-727](file://schemas/index.ts#L451-L727)

## 结论

`cs2-demo-format` 的 TypeScript 解析器与消费端库围绕一个清晰的设计原则组织：**把“结构契约”与“数值解码”分离**。

- `schemas/index.ts` 提供 Zod schema + TypeScript 类型 + delta 解码 + flag 常量，是契约的唯一真相来源，并通过 `z.toJSONSchema({target:'draft-7', io:'input'})` 生成 JSON Schema，让 Rust、Python、Go 等非 TS 工具链也能消费同一份契约。
- `parser/index.ts` 提供的 `parseDemoPackage()` 负责 ZIP 读取、manifest 校验与逐文件 schema 校验，并以 `loosenSchema()` 在前端兼容层面容忍未来 `3.<minor>` 的可选字段与未注册可选 manifest key；同时明确声明**不承诺对已有枚举值的无条件包容**。
- `decodeDelta()` 以 O(n) 时间、O(n) 空间完成 delta 编码的前缀和还原，配合 `decodeTrackFrames()` 完成 tick 推演、`coordScale`/`angleScale` 缩放与 flash 单位换算。

面向新手，记住一个简单口诀：**先 parse 建骨架（合法性），再 decode 还原数值（物理意义），最后用 `FLAG_*` 解读位域。** 面向专家，记住三个约束：**解码只做加法、长度一致由 producer 保证、dead 帧语义未定义——任何跨列假设都必须显式断言。**

本仓库通过 `scripts/check-versions.ts` 把 npm、Rust crate 与 schema 头部版本锁定为同一份，再通过 `gen-json-schema.ts` 把 Zod 契约派生为 JSON Schema，形成闭环：改一处 schema，三处同步，其余生态自动受益。