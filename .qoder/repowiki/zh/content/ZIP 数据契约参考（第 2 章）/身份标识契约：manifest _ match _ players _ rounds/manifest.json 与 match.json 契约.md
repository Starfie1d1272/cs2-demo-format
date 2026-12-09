# manifest.json 与 match.json 契约

<cite>
**本文档引用的文件**   
- [schemas/index.ts](file://schemas/index.ts)
- [scripts/gen-json-schema.ts](file://scripts/gen-json-schema.ts)
- [spec/manifest.schema.json](file://spec/manifest.schema.json)
- [spec/match.schema.json](file://spec/match.schema.json)
- [crates/cs2df/src/package.rs](file://crates/cs2df/src/package.rs)
- [crates/cs2df/src/events.rs](file://crates/cs2df/src/events.rs)
- [fixtures/v3-mid/manifest.json](file://fixtures/v3-mid/manifest.json)
- [fixtures/v3-mid/match.json](file://fixtures/v3-mid/match.json)
- [fixtures/de_ancient-2026-05-17/manifest.json](file://fixtures/de_ancient-2026-05-17/manifest.json)
- [fixtures/de_ancient-2026-05-17/match.json](file://fixtures/de_ancient-2026-05-17/match.json)
- [README.md](file://README.md)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构中的定位](#项目结构中的定位)
3. [契约总览](#契约总览)
4. [Manifest — ZIP 索引入口](#manifest--zip-索引入口)
5. [Match — 比赛顶层元数据](#match--比赛顶层元数据)
6. [JSON Schema 生成流程与一致性要求](#json-schema-生成流程与一致性要求)
7. [最小可验证示例片段](#最小可验证示例片段)
8. [Rust 写入逻辑与契约的对齐关系](#rust-写入逻辑与契约的对齐关系)
9. [校验与常见问题排查](#校验与常见问题排查)
10. [结论](#结论)

## 引言

`manifest.json` 和 `match.json` 是 CS2 Demo Format v3 ZIP 包的顶部元数据：前者是整个包的文件索引，后者是本次比赛的身份、时长、服务器来源以及两队汇总信息。消费端不应直接猜测 ZIP 内部布局，而应首先读取 `manifest.json`，再根据其中字段定位 `match.json`、`players.json` 与各事件流文件。

本仓库把 Zod TypeScript 类型作为权威定义，再通过脚本导出为独立的 JSON Schema 文件。因此理解这两个文件的完整规则时，需要同时看三处：TypeScript Zod 定义、生成的 `spec/*.schema.json`，以及 Rust 参考实现写入 ZIP 的逻辑。

## 项目结构中的定位

ZIP 包的根目录由 `manifest.json` 声明；`match.json` 通过 `files.match` 被引用。两个文件都在 `spec/` 目录下有对应的 JSON Schema 版本，分别由 `schemas/index.ts` 中的 Zod 定义生成。

```mermaid
graph TB
    Manifest["manifest.json<br/>ZIP 索引"]
    MatchFile["match.json<br/>比赛顶层元数据"]
    PlayersFile["players.json"]
    RoundsFile["rounds.json"]
    StatsFiles["player-stats.json / player-economies.json"]
    EventFiles["kills / damages / blinds / bombs / grenades / clutches"]
    StreamFiles["shots / replay / duels"]
    SchemasTs["schemas/index.ts<br/>Zod 权威定义"]
    JsonSchema["spec/*.schema.json<br/>跨语言 JSON Schema"]

    SchemasTs --> JsonSchema
    Manifest --> MatchFile
    Manifest --> PlayersFile
    Manifest --> RoundsFile
    Manifest --> StatsFiles
    Manifest --> EventFiles
    Manifest --> StreamFiles
    SchemasTs --> Manifest
    SchemasTs --> MatchFile
```

**图表来源**
- [schemas/index.ts:100-200](file://schemas/index.ts#L100-L200)
- [spec/manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)
- [spec/match.schema.json:1-97](file://spec/match.schema.json#L1-L97)
- [crates/cs2df/src/package.rs:300-380](file://crates/cs2df/src/package.rs#L300-L380)

## 契约总览

| 层面 | 文件 | 职责 |
|---|---|---|
| 包索引 | `manifest.json` | 声明 schema 版本、导出工具、解析器、Demo 哈希、地图名称、tickrate、导出时间，以及每个逻辑文件在 ZIP 中的相对路径。 |
| 比赛元数据 | `match.json` | 声明比赛地图名称、tickrate、总时长、可选服务器名称、数据来源，以及 `teamA` 与 `teamB` 两支队伍的汇总对象。 |
| 权威类型 | `schemas/index.ts` | 维护 Zod 约束，是 TypeScript、消费者代码和 JSON Schema 的共同源头。 |
| 跨语言契约 | `spec/*.schema.json` | 由脚本从 Zod 生成，供 Python、Go、Rust、Java 等非 TypeScript 工具使用。 |

**章节来源**
- [README.md:10-50](file://README.md#L10-L50)
- [README.md:50-100](file://README.md#L50-L100)

## Manifest — ZIP 索引入口

### 顶层字段约束

`manifest.json` 的 Zod 定义位于 `schemas/index.ts`，并使用 `.strict()`，因此 `spec/manifest.schema.json` 中整个对象的 `additionalProperties` 为 `false`。JSON Schema 顶层 `required` 要求以下字段存在：`schemaVersion`、`exporter`、`parser`、`demo`、`mapName`、`tickrate`、`exportedAt`、`files`。

| 字段 | 类型约束 | 是否必填 | 规则说明 |
|---|---|---|---|
| `schemaVersion` | 枚举字符串 | 必填 | 只允许 `cs2-demo-format/3.0` 或 `cs2-demo-format/3.1`。当前 Rust 常量默认使用 `3.1`，但消费者仍需兼容 `3.0`。 |
| `exporter.name` | 非空字符串 | 必填 | 标识打包者工具名。 |
| `exporter.version` | 非空字符串 | 必填 | 导出工具版本，通常来自构建期包版本。 |
| `parser.name` | 非空字符串 | 必填 | 标记解析层名称。 |
| `parser.version` | 非空字符串 | 必填 | 解析器版本。 |
| `demo.hash` | 可为 null 的 64 位十六进制字符串 | 必填 | 正则要求字符集合为 `a-fA-F0-9` 且长度严格为 64；可以是 JSON 中的 `null`。 |
| `demo.sourceFileName` | 可为 null 的字符串 | 必填 | 原始 demo 文件名，可以为 null。 |
| `mapName` | 非空字符串 | 必填 | 地图名称。 |
| `tickrate` | 正整数 | 必填 | Zod 定义为至少为 1 的整数；JSON Schema 显示为整型且下界为 1，同时最大值为 JavaScript 安全整数上限 `9007199254740991`。 |
| `exportedAt` | 非空字符串 | 必填 | 导出时刻字符串，Rust 中使用 RFC 3339。 |
| `files` | 严格对象 | 必填 | 见下节 `files` 映射约定。 |

`exporter`、`parser`、`demo` 三个子对象也都带有 `.strict()`，因此不允许出现 `name`/`version`/`hash`/`sourceFileName` 之外的额外属性。

**章节来源**
- [schemas/index.ts:100-180](file://schemas/index.ts#L100-L180)
- [spec/manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)

### files 对象的映射约束

`files` 是 `manifest.json` 中最关键的结构：它以逻辑键到 ZIP 内相对路径字符串的形式描述包内容。该对象同样使用 `.strict()`，所以 `spec/manifest.schema.json` 中其 `additionalProperties` 为 `false`。

#### 强制文件键

以下 11 个键必须出现在 `files` 中，且值必须是长度至少为 1 的字符串：

| `files` 键 | 语义 |
|---|---|
| `match` | `match.json` 的路径。 |
| `players` | 玩家行列表的路径。 |
| `rounds` | 回合时间线路径。 |
| `playerStats` | 每名玩家的综合统计路径。 |
| `playerEconomies` | 每回合队伍经济快照路径。 |
| `kills` | 击杀事件行。 |
| `damages` | 伤害事件行。 |
| `blinds` | 闪光弹致盲事件行。 |
| `bombs` | C4 投放、安放、起爆与拆弹事件。 |
| `grenades` | 手雷投掷与效果事件。 |
| `clutches` | 残局生存结果事件。 |

#### 可选文件键

以下 4 个键仅在对应数据可用或启用研究导出时才出现：

| `files` 键 | 语义 | 条件 |
|---|---|---|
| `shots` | 开火列式轨迹。 | 生产方可选择性生成。 |
| `replay` | 统一回放状态流。 | 生产方可选择性生成。 |
| `duels` | 全 tick 战斗窗口。 | 研究配置导出时使用。 |
| `weapons` | 地面武器生命周期状态变更事件。 | 当前规范文档标注为 3.1+ 新增，生产方仅在非空时加入。 |

Rust 侧实际写入顺序固定先填充 11 个强制项，随后只在数据存在时添加 `shots`、`replay`、`duels` 和 `weapons`。

```mermaid
flowchart TD
    Start(["开始构建 manifest.files"]) --> Required["插入 11 个强制逻辑键"]
    Required --> CheckShots{"shots 是否存在？"}
    CheckShots -->|是| AddShots["插入 shots 键"]
    CheckShots -->|否| SkipShots["跳过 shots"]
    AddShots --> CheckReplay{"replay 是否存在？"}
    SkipShots --> CheckReplay
    CheckReplay -->|是| AddReplay["插入 replay 键"]
    CheckReplay -->|否| SkipReplay["跳过 replay"]
    AddReplay --> CheckDuels{"duels 是否存在？"}
    SkipReplay --> CheckDuels
    CheckDuels -->|是| AddDuels["插入 duels 键"]
    CheckDuels -->|否| SkipDuels["跳过 duels"]
    AddDuels --> CheckWeapons{"weapons 是否为非空？"}
    SkipDuels --> CheckWeapons
    CheckWeapons -->|是| AddWeapons["插入 weapons 键"]
    CheckWeapons -->|否| SkipWeapons["跳过 weapons"]
    AddWeapons --> End(["返回 files 映射"])
    SkipWeapons --> End
```

**图表来源**
- [crates/cs2df/src/package.rs:300-370](file://crates/cs2df/src/package.rs#L300-L370)

**章节来源**
- [schemas/index.ts:140-180](file://schemas/index.ts#L140-L180)
- [spec/manifest.schema.json:110-179](file://spec/manifest.schema.json#L110-L179)
- [crates/cs2df/src/package.rs:300-370](file://crates/cs2df/src/package.rs#L300-L370)

### manifest.json 的消费顺序

消费端应当遵循以下顺序：

1. 打开 ZIP 并读取根目录中的 `manifest.json`。
2. 校验 `schemaVersion`，确认属于 `cs2-demo-format/3.0` 或 `cs2-demo-format/3.1`。
3. 从 `tickrate` 获得全局 tickrate。
4. 从 `files.match` 读取 `match.json`。
5. 从 `files.players` 读取玩家索引。
6. 按 `files` 中声明的其他逻辑键逐一加载所需文件。
7. 如果某个可选文件不存在，不应视为错误，而应根据功能需求决定是否降级。

**章节来源**
- [README.md:120-160](file://README.md#L120-L160)
- [spec/manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)

## Match — 比赛顶层元数据

### 顶层字段

`match.json` 的 Zod 定义位于 `schemas/index.ts`，整个对象同样使用 `.strict()`，所以 `spec/match.schema.json` 的顶层 `additionalProperties` 为 `false`。JSON Schema 的 `$schema` 指向 draft-07 规范位置。

| 字段 | 类型约束 | 是否必填 | 规则说明 |
|---|---|---|---|
| `mapName` | 非空字符串 | 必填 | 比赛使用的地图名称。 |
| `tickrate` | 正整数 | 必填 | 与 manifest 一致，取值至少为 1，且 JSON Schema 上界为 `9007199254740991`。 |
| `durationSeconds` | 数字 | 必填 | 比赛总时长，严格大于 0。 |
| `serverName` | 可为 null 的字符串 | 必填 | 服务器名称，可以为 JSON `null`。 |
| `source` | 非空字符串 | 必填 | 数据来源标签，常见值为 `demo`。 |
| `teamA` | `TeamSummary` 对象 | 必填 | A 队汇总。 |
| `teamB` | `TeamSummary` 对象 | 必填 | B 队汇总。 |

### teamSummarySchema 嵌套对象

`teamA` 与 `teamB` 共享同一个 `TeamSummary` 类型，其结构如下：

| 字段 | 类型约束 | 是否必填 | 规则说明 |
|---|---|---|---|
| `teamKey` | `'teamA' \| 'teamB'` | 必填 | 表示当前对象代表哪一队。 |
| `name` | 可为 null 的字符串 | 必填 | 队伍显示名称，可以为 null。 |
| `score` | 非负整数 | 必填 | 最终比分，取值区间为 0 到 `9007199254740991`。 |

命名一致性要求是：

- `teamA` 对象的 `teamKey` 应为 `teamA`。
- `teamB` 对象的 `teamKey` 应为 `teamB`。
- 虽然 JSON Schema 仅用枚举限制字面量值而不自动检查父级键名，但契约层面要求这两个字段的命名与其 `teamKey` 保持一致。

`TeamSummary` 本身也使用 `.strict()`，因此不允许向 `teamA` 或 `teamB` 添加多余字段。

**章节来源**
- [schemas/index.ts:180-200](file://schemas/index.ts#L180-L200)
- [spec/match.schema.json:1-97](file://spec/match.schema.json#L1-L97)

### Match 在数据流中的角色

`build_match` 从解析头、全局 tickrate、队伍名称候选、回合模型中计算 `mapName`、`tickrate`、队伍名称及双方比分，并把结果写进 `match.json`。Rust 侧 `MatchMeta` 还会缓存这些字段，用于外部报告或其他上层调用。

```mermaid
sequenceDiagram
    participant Parser as "CS2 Demo 解析"
    participant BuildMatch as "build_match"
    participant RoundModel as "Round 模型"
    participant Package as "package.rs 写入"
    participant Zip as "ZIP 输出"

    Parser->>BuildMatch: "提供 header、tickrate、队伍名称"
    BuildMatch->>RoundModel: "统计 roundNumber 对应的胜负分数"
    RoundModel-->>BuildMatch: "teamA_score 与 teamB_score"
    BuildMatch-->>Package: "{ mapName, tickrate, teamA, teamB }"
    Package->>Zip: "序列化 match.json"
```

**图表来源**
- [crates/cs2df/src/events.rs:172-240](file://crates/cs2df/src/events.rs#L172-L240)
- [crates/cs2df/src/package.rs:260-320](file://crates/cs2df/src/package.rs#L260-L320)
- [crates/cs2df/src/package.rs:380-420](file://crates/cs2df/src/package.rs#L380-L420)

**章节来源**
- [crates/cs2df/src/events.rs:150-250](file://crates/cs2df/src/events.rs#L150-L250)
- [crates/cs2df/src/package.rs:240-340](file://crates/cs2df/src/package.rs#L240-L340)

## JSON Schema 生成流程与一致性要求

### 生成输入

`scripts/gen-json-schema.ts` 从 `schemas/index.ts` 导入 `SCHEMAS_BY_KEY` 和 `manifestSchema`，构造条目列表后逐个调用 `z.toJSONSchema`。关键字段包括：

- `target: 'draft-07'`：输出的 JSON Schema 符合 draft-07。
- `io: 'input'`：基于输入校验语义生成，而非 Zod 默认的输出 schema。
- 输出路径为 `./spec/<key>.schema.json`。

### 输出文件

每个 key 对应一个文件，目前与 manifest 和 match 相关的是：

- `spec/manifest.schema.json`
- `spec/match.schema.json`

### 修改 Zod 后必须重新生成

因为 JSON Schema 是生成产物，手动编辑 `spec/` 会在下次执行生成命令时被覆盖。正确流程是：

1. 编辑 `schemas/index.ts` 中的 Zod 定义。
2. 运行生成脚本。
3. 让脚本写出新的 `spec/*.schema.json`。
4. 提交生成的 JSON Schema 文件。
5. 如已有 fixture，则运行校验任务确保现有示例仍然有效。

```mermaid
flowchart LR
    Zod["schemas/index.ts<br/>Zod 权威定义"] --> Generator["scripts/gen-json-schema.ts"]
    Generator --> Draft["z.toJSONSchema<br/>target: draft-07<br/>io: input"]
    Draft --> Spec["spec/manifest.schema.json"]
    Draft --> MatchSpec["spec/match.schema.json"]
    Spec --> Consumers["Python、Go、Rust 等消费端"]
    MatchSpec --> Consumers
```

**图表来源**
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [schemas/index.ts:1-30](file://schemas/index.ts#L1-L30)

**章节来源**
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [schemas/index.ts:1-30](file://schemas/index.ts#L1-L30)

## 最小可验证示例片段

### 最小 manifest 结构要点

一个最小可用的 v3 manifest 必须包含：

- `schemaVersion` 为 `cs2-demo-format/3.0` 或 `cs2-demo-format/3.1`。
- 完整的 `exporter` 与 `parser` 对象，各自包含 `name` 和 `version`。
- `demo` 对象，`hash` 为 null 或 64 位十六进制字符串。
- 非空的 `mapName`、`tickrate`、`exportedAt`。
- `files` 中至少包含 11 个强制键。

仓库中的 v3 示例 fixture 展示了 `cs2-demo-format/3.0` 的典型 layout：它包含所有强制文件键、`shots`、`replay` 和 `duels`。

**章节来源**
- [fixtures/v3-mid/manifest.json](file://fixtures/v3-mid/manifest.json)
- [spec/manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)

### 最小 match 结构要点

最小 `match.json` 必须包含：

- 非空 `mapName`。
- 正数 `tickrate`。
- 正数 `durationSeconds`。
- 可为 null 的 `serverName`。
- 非空 `source`。
- `teamA` 与 `teamB` 两个 `TeamSummary`。
- 每个 `teamKey` 与所属对象字段保持一致。
- `score` 为非负整数，不超过 `9007199254740991`。

`de_ancient` fixture 给出了带中文服务器名与不同比分的合法实例。

**章节来源**
- [fixtures/v3-mid/match.json](file://fixtures/v3-mid/match.json)
- [fixtures/de_ancient-2026-05-17/match.json](file://fixtures/de_ancient-2026-05-17/match.json)
- [spec/match.schema.json:1-97](file://spec/match.schema.json#L1-L97)

## Rust 写入逻辑与契约的对齐关系

### manifest 写入字段

Rust 中的 `Manifest` 结构体被序列化为 `camelCase`，与 TypeScript 契约一一对应：

| Rust 字段 | JSON 键 | 对齐说明 |
|---|---|---|
| `schema_version` | `schemaVersion` | 常量 `SCHEMA_VERSION` 为 `cs2-demo-format/3.1`。 |
| `exporter` | `exporter` | 由 `ToolVersion` 承载 `name` 与 `version`。 |
| `parser` | `parser` | 由 `ToolVersion` 承载解析器名称与版本。 |
| `demo` | `demo` | 由 `DemoRef` 承载 `hash` 与 `source_file_name`。 |
| `map_name` | `mapName` | 优先取解析头中的地图名，否则回退为 `unknown`。 |
| `tickrate` | `tickrate` | 来自解析后的 tickrate。 |
| `exported_at` | `exportedAt` | 由 `Utc::now().to_rfc3339()` 生成。 |
| `files` | `files` | 初始填充 11 个强制键，再追加可选键。 |

demo hash 的生成逻辑区分两种情况：单文件时直接计算其 SHA-256；多部分 demo 时对多个分片依次 update，成功时合并输出 64 位十六进制哈希，否则保持 null。这使 `demo.hash` 与契约要求的 64 位十六进制或 null 保持一致。

**章节来源**
- [crates/cs2df/src/package.rs:20-40](file://crates/cs2df/src/package.rs#L20-L40)
- [crates/cs2df/src/package.rs:120-160](file://crates/cs2df/src/package.rs#L120-L160)
- [crates/cs2df/src/package.rs:320-380](file://crates/cs2df/src/package.rs#L320-L380)

### match 写入字段

`build_match` 产出 `match.json` 内容，而 package 层负责将其与 `manifest.json`、`players.json`、各事件文件一同写入 ZIP。写入顺序为：先写 `manifest.json`，再写 `match.json`，之后按逻辑顺序写入其他文件。

| JSON 字段 | Rust 来源 | 对齐说明 |
|---|---|---|
| `mapName` | 解析头中的地图名 | 与 manifest 中的 `mapName` 同源。 |
| `tickrate` | 全局 tickrate | 与 manifest tickrate 一致。 |
| `durationSeconds` | 由回合时间计算得出 | 要求为正数，供消费方判断比赛跨度。 |
| `serverName` | 可选队伍名称参数 | 可为 null。 |
| `source` | 导出上下文 | 常用值为 `demo`。 |
| `teamA.teamKey` | 固定为 `teamA` | 命名与键名保持一致。 |
| `teamB.teamKey` | 固定为 `teamB` | 命名与键名保持一致。 |
| `teamA.score` / `teamB.score` | 回合胜负统计 | 受安全整数范围约束。 |

### ZIP 写入时序

```mermaid
sequenceDiagram
    participant Producer as "Reference Exporter"
    participant Hasher as "SHA-256 计算"
    participant Package as "build_package_streaming"
    participant ZipWriter as "zip.ZipWriter"
    participant File as "磁盘 ZIP 文件"

    Producer->>Hasher: "计算单文件或合并多个 demo 哈希"
    Hasher-->>Producer: "64 位十六进制或 null"
    Producer->>Package: "传入 parsed data 与 export options"
    Package->>Package: "构建 players、rounds、事件与 match"
    Package->>Package: "填充 manifest.files"
    Package->>ZipWriter: "写入 manifest.json"
    ZipWriter->>File: "持久化第一份索引"
    Package->>ZipWriter: "写入 match.json"
    ZipWriter->>File: "持久化比赛元数据"
    Package->>ZipWriter: "按需写入其余逻辑文件"
    ZipWriter->>File: "完成 ZIP 封装"
```

**图表来源**
- [crates/cs2df/src/package.rs:120-160](file://crates/cs2df/src/package.rs#L120-L160)
- [crates/cs2df/src/package.rs:380-480](file://crates/cs2df/src/package.rs#L380-L480)

## 校验与常见问题排查

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| `manifest.json` 校验失败并提示不允许的属性 | 使用了 `.strict()`，但 JSON 中存在 `files` 或其他子对象之外的未知字段。 | 移除 `schemaVersion`、`exporter`、`parser`、`demo`、`mapName`、`tickrate`、`exportedAt`、`files` 之外的字段。 |
| `files` 中出现未声明键 | Zod 使用 `strict()`，但手工添加了新键。 | 只有契约明确允许的键才可存在；如需扩展，应先更新 Zod 并重新生成 JSON Schema。 |
| `demo.hash` 不是 64 位十六进制 | 哈希不完整、大小写不规范或长度错误。 | 使用 SHA-256 的 64 位十六进制小写或大写形式；允许为 `null`。 |
| `tickrate` 为 0 或非整数 | 违反正整数约束。 | 将 tickrate 设为至少为 1 的整数，并确保不超过安全整数上限。 |
| `durationSeconds` 为 0 或负数 | 比赛长度为 0 或反向赋值。 | 保证其为严格正数。 |
| `score` 超出上限 | 数值超过 `9007199254740991`。 | 对输出侧做边界截断或在契约升级时显式讨论上限策略。 |
| `teamA.teamKey` 与 `teamB.teamKey` 不匹配 | 手写 JSON 或上游序列化出错。 | 使 `teamA.teamKey` 为 `teamA`、`teamB.teamKey` 为 `teamB`。 |
| JSON Schema 与 TypeScript 类型不一致 | 修改了 `schemas/index.ts` 但未重新生成 `spec/`。 | 运行 `scripts/gen-json-schema.ts`，不要手工编辑 `spec/*.schema.json`。 |
| 缺少可选文件导致消费失败 | 生产者没有生成 `shots`、`replay`、`duels` 或 `weapons`。 | 消费端应对这些可选键做空处理，不应视其为致命错误。 |

**章节来源**
- [schemas/index.ts:100-200](file://schemas/index.ts#L100-L200)
- [spec/manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)
- [spec/match.schema.json:1-97](file://spec/match.schema.json#L1-L97)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [crates/cs2df/src/package.rs:300-420](file://crates/cs2df/src/package.rs#L300-L420)

## 结论

`manifest.json` 是 v3 ZIP 包的唯一索引入口，消费端必须先读取它才能可靠地解析后续文件；`match.json` 则集中表达比赛身份、tickrate、时长、来源和两支队伍汇总。两者的权威约束定义在 `schemas/index.ts`，JSON Schema 只是生成产物，任何修改都应回到 Zod 定义并重新生成 `spec/*.schema.json`。Rust 参考实现的写入逻辑已经与 Zod 约束对齐：它为 `schemaVersion`、`exporter`、`parser`、`demo.hash`、`demo.sourceFileName`、`mapName`、`tickrate`、`exportedAt` 和全部 `files` 逻辑键填充值，并在数据存在时才加入可选流文件。

生产方应保证字段命名、可选性、数值范围与 JSON Schema 完全一致；消费方应将 `schemaVersion`、`tickrate` 和 `files` 作为入口，并把 `shots`、`replay`、`duels`、`weapons` 当作可选择的能力，从而实现稳定、可演进且跨语言的 CS2 demo 数据契约。