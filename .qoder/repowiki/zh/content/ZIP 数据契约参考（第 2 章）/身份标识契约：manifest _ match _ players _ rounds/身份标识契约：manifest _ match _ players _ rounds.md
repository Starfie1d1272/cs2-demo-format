# 身份标识契约：manifest / match / players / rounds

<cite>
**本文档引用的文件**
- [schemas/index.ts](file://schemas/index.ts)
- [spec/manifest.schema.json](file://spec/manifest.schema.json)
- [spec/match.schema.json](file://spec/match.schema.json)
- [spec/players.schema.json](file://spec/players.schema.json)
- [spec/rounds.schema.json](file://spec/rounds.schema.json)
- [scripts/gen-json-schema.ts](file://scripts/gen-json-schema.ts)
- [crates/cs2df/src/rounds.rs](file://crates/cs2df/src/rounds.rs)
- [scripts/validate-fixtures.ts](file://scripts/validate-fixtures.ts)
- [fixtures/de_ancient-2026-05-17/manifest.json](file://fixtures/de_ancient-2026-05-17/manifest.json)
- [fixtures/v3-mid/manifest.json](file://fixtures/v3-mid/manifest.json)
- [fixtures/de_ancient-2026-05-17/players.json](file://fixtures/de_ancient-2026-05-17/players.json)
- [fixtures/README.md](file://fixtures/README.md)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
   - [Manifest — 包清单契约](#manifest--包清单契约)
   - [Match — 比赛元信息契约](#match--比赛元信息契约)
   - [Players — 玩家身份契约](#players--玩家身份契约)
   - [Rounds — 回合契约与时间约束](#rounds--回合契约与时间约束)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本章节聚焦 cs2-demo-format v3 包的四个「身份标识契约」核心文件，它们是整个 demo 导出包的锚点：`manifest.json` 声明包结构与版本、`match.json` 描述整场比赛的比分与时长、`players.json` 给出玩家 ID 与阵营归属（并作为全包的行号引用基表）、`rounds.json` 提供每回合的时间窗口与胜负语义。这四个文件之间的引用方式被统一定义在 `schemas/index.ts` 中，并通过 `gen-json-schema.ts` 生成语言无关的 `spec/*.schema.json` 供非 TypeScript 工具消费。理解这四者及其字段约束，是消费任何事件文件（kills、damages、shots 等）的前提。

## 项目结构

下图展示了与本章节相关的路径组织：Schema 定义集中在 `schemas/index.ts`，JSON Schema 产物位于 `spec/`，生产端的 Rust 实现位于 `crates/cs2df/src/rounds.rs`，验证器位于 `scripts/validate-fixtures.ts`，样例包位于 `fixtures/`。

```mermaid
graph TB
    subgraph "Schema 源"
        S["schemas/index.ts<br/>Zod 主契约"]
    end
    subgraph "JSON Schema 产物"
        SM["spec/manifest.schema.json"]
        SMT["spec/match.schema.json"]
        SP["spec/players.schema.json"]
        SR["spec/rounds.schema.json"]
    end
    subgraph "代码生成"
        G["scripts/gen-json-schema.ts"]
    end
    subgraph "生产端"
        R["crates/cs2df/src/rounds.rs<br/>RoundModel / RoundRow"]
    end
    subgraph "验证与示例"
        V["scripts/validate-fixtures.ts"]
        FV["fixtures/v3-mid/"]
        FL["fixtures/de_ancient-2026-05-17/"]
    end

    S --> SM
    S --> SMT
    S --> SP
    S --> SR
    G --> SM
    G --> SMT
    G --> SP
    G --> SR
    R --> SR
    V --> SP
    V --> SR
    FV --> SM
    FL --> SM
```

**图表来源**
- [schemas/index.ts:1-60](file://schemas/index.ts#L1-L60)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [crates/cs2df/src/rounds.rs:1-50](file://crates/cs2df/src/rounds.rs#L1-L50)
- [scripts/validate-fixtures.ts:1-60](file://scripts/validate-fixtures.ts#L1-L60)

**本节来源**
- [schemas/index.ts:1-60](file://schemas/index.ts#L1-L60)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)

## 核心组件

四个契约的关系可以用以下序列图表示，体现消费者从 manifest 出发、经 match/players/rounds 建立身份解析能力的典型流程。

```mermaid
sequenceDiagram
    participant C as "消费者/验证器"
    participant M as "manifest.json"
    participant P as "players.json"
    participant Mt as "match.json"
    participant R as "rounds.json"

    C->>M: 读取 schemaVersion / files
    M-->>C: 文件键 → 相对路径映射
    C->>P: 按 files.players 路径加载
    P-->>C: 玩家行数组（steamId64 + teamKey）
    C->>Mt: 按 files.match 路径加载
    Mt-->>C: 队伍名称与最终比分
    C->>R: 按 files.rounds 路径加载
    R-->>C: 回合行数组（roundNumber + 时间窗口 + 队伍朝向）
    C->>C: 建立 playerIndex → player 索引<br/>并校验 ticks 顺序
```

**图表来源**
- [specs/manifest.schema.json](file://spec/manifest.schema.json)
- [specs/players.schema.json](file://spec/players.schema.json)
- [specs/match.schema.json](file://spec/match.schema.json)
- [specs/rounds.schema.json](file://spec/rounds.schema.json)

**本节来源**
- [schemas/index.ts:1-60](file://schemas/index.ts#L1-L60)
- [scripts/validate-fixtures.ts:1-60](file://scripts/validate-fixtures.ts#L1-L60)

## 详细组件分析

### Manifest — 包清单契约

`manifest.json` 是整个包的导航表。它的 `files` 字段是一个字符串到相对路径的映射，规定了压缩包内每个逻辑文件的存储位置；其余顶层字段则声明格式版本、生产者、解析器与 demo 基本信息。

#### 字段定义

| 字段名 | 类型 | 必填 | 枚举值 | 业务约束 |
|---|---|---|---|---|
| `schemaVersion` | string | 是 | `"cs2-demo-format/3.0"`、`"cs2-demo-format/3.1"` | 用于区分 v3.0 与 v3.1，验证器会用它过滤遗留 fixture |
| `exporter.name` | string | 是 | 无 | 产生该包的 exporter 名称，长度 ≥ 1 |
| `exporter.version` | string | 是 | 无 | exporter 版本号，长度 ≥ 1 |
| `parser.name` | string | 是 | 无 | demo 解析器名称，长度 ≥ 1 |
| `parser.version` | string | 是 | 无 | 解析器版本号，长度 ≥ 1 |
| `demo.hash` | string \| null | 是 | 正则 `^[a-fA-F0-9]{64}$` 或 null | 原始 .dem 文件的 SHA-256（16 进制），可能为 null |
| `demo.sourceFileName` | string \| null | 是 | 无 | 原始 .dem 文件名，可为 null |
| `mapName` | string | 是 | 无 | 地图名称，长度 ≥ 1，与 `match.mapName` 保持一致 |
| `tickrate` | number | 是 | 正整数（≥ 1） | Demo tickrate，与 `match.tickrate` 一致 |
| `exportedAt` | string | 是 | 无 | 导出时间戳字符串，长度 ≥ 1 |
| `files` | object | 是 | 见下 | 所有已声明文件键均为必填（除标记可选的） |

#### `files` 各键及映射约束

`files` 中的 key 由 `SCHEMAS_BY_KEY` 与 `manifestSchema` 共同驱动，键名即 JSON 文件内的顶级对象键名，value 为相对于 `manifest.json` 所在目录的相对路径。

| 键 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `match` | string | 是 | `match.json` 的文件路径 |
| `players` | string | 是 | `players.json` 的文件路径 |
| `rounds` | string | 是 | `rounds.json` 的文件路径 |
| `playerStats` | string | 是 | 玩家统计列 |
| `playerEconomies` | string | 是 | 玩家经济列 |
| `kills` | string | 是 | 击杀事件 |
| `damages` | string | 是 | 伤害事件 |
| `blinds` | string | 是 | 致盲事件 |
| `bombs` | string | 是 | 炸弹事件 |
| `grenades` | string | 是 | 手雷事件 |
| `clutches` | string | 是 | 残局事件 |
| `shots` | string | 否（v3.0 起默认包含） | 枪声流 |
| `replay` | string | 否 | 回放流 |
| `duels` | string | 否 | 对决流 |
| `weapons` | string | 否（v3.1+） | 地面武器生命周期事件 |

**约束要点：**
- 除 `shots`、`replay`、`duels`、`weapons` 外，其余 key 为必需；`additionalProperties: false` 禁止未注册键。
- 验证器要求 `REQUIRED_KEYS` 集合（不含可选键）全部存在于 `files` 中。
- 对于已声明但磁盘上不存在的路径，必需键视为错误、可选键降级提示。
- 路径为相对路径，验证器会与 `demoDir` 拼接后检测 `existsSync`。

#### Schema 生成来源

`schemas/index.ts` 中的 `manifestSchema` 是唯一权威定义；`scripts/gen-json-schema.ts` 使用 `z.toJSONSchema(schema, { target: 'draft-7', io: 'input' })` 将其编译为 `spec/manifest.schema.json`。注意 `io: 'input'` 意味着生成的 JSON Schema 以输入校验为前提，因此布尔型与默认值填充会被剥离，仅保留对实际字段的校验约束。

```mermaid
flowchart TD
    A["schemas/index.ts<br/>manifestSchema (Zod)"] --> B["scripts/gen-json-schema.ts<br/>z.toJSONSchema(io: 'input')"]
    B --> C["spec/manifest.schema.json<br/>JSON Schema draft-7"]
    C --> D["非 TS 工具链<br/>Python jsonschema / pydantic"]
```

**图表来源**
- [schemas/index.ts:100-170](file://schemas/index.ts#L100-L170)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)

**本节来源**
- [schemas/index.ts:100-170](file://schemas/index.ts#L100-L170)
- [spec/manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [scripts/validate-fixtures.ts:20-70](file://scripts/validate-fixtures.ts#L20-L70)

### Match — 比赛元信息契约

`match.json` 描述一场比赛的全局元信息：地图、tickrate、总时长、服务器名称以及两队的名称与最终比分。其中 `teamA` / `teamB` 均携带 `teamKey`，用于和 `rounds` 中的 `winnerTeamKey` 交叉印证。

#### 字段定义

| 字段名 | 类型 | 必填 | 枚举值 | 业务约束 |
|---|---|---|---|---|
| `mapName` | string | 是 | 无 | 地图名称，长度 ≥ 1，需与 `manifest.mapName` 一致 |
| `tickrate` | number | 是 | 正整数（≥ 1） | 与 `manifest.tickrate` 一致 |
| `durationSeconds` | number | 是 | 正值（> 0） | 比赛持续秒数，含 Overtime |
| `serverName` | string \| null | 是 | 无 | 可空的服务端名称 |
| `source` | string | 是 | 无 | 数据来源标签，长度 ≥ 1 |
| `teamA.teamKey` | string | 是 | `"teamA"`、`"teamB"` | 队伍标识 |
| `teamA.name` | string \| null | 是 | 无 | 队伍名称，可为 null |
| `teamA.score` | number | 是 | 非负整数（≥ 0） | 队伍 A 的最终比分 |
| `teamB.teamKey` | string | 是 | `"teamA"`、`"teamB"` | 队伍标识 |
| `teamB.name` | string \| null | 是 | 无 | 队伍名称，可为 null |
| `teamB.score` | number | 是 | 非负整数（≥ 0） | 队伍 B 的最终比分 |

**业务含义要点：**
- `score` 是整场比赛的最终比分，用于渲染记分板；它不等同于某一支队伍在某个具体 `rounds` 行里的 `teamAScoreBefore` / `teamBScoreBefore`。
- `teamKey` 与 `rounds.winnerTeamKey` 保持同一命名空间。
- `teamA` / `teamB` 的顺序固定，消费者不能把 `teamKey` 当作唯一判据。

**本节来源**
- [schemas/index.ts:160-185](file://schemas/index.ts#L160-L185)
- [spec/match.schema.json:1-97](file://spec/match.schema.json#L1-L97)

### Players — 玩家身份契约

`players.json` 是一个玩家行数组。它是整个包中 `playerIndex` 行号的权威基表：除了本文件自身之外的其他文件通过 `playerIndex` 引用这里的行号。同时，17 位 `steamId64` 仅在此文件中出现，其他文件一律使用 `playerIndex` 间接引用。

#### 字段定义

| 字段名 | 类型 | 必填 | 枚举值 | 业务约束 |
|---|---|---|---|---|
| `steamId64` | string | 是 | 正则 `^\d{17}$` | 仅在此文件出现；跨包需按 `steamId64` 做玩家实体等价匹配 |
| `name` | string | 是 | 无 | 玩家昵称，长度 ≥ 1 |
| `teamKey` | string | 是 | `"teamA"`、`"teamB"` | 所属队伍；决定 `teamByIndex[i]` |
| `crosshairCode` | string \| null | 否 | CSGO-... | 共享准星码；v3.0 可为空，v3.1+ 通常填充 |

#### 行号语义与跨文件引用

- 数组顺序即为规范排序：`playerIndex` 即数组下标。验证器用 `teamByIndex = players.map(p => p.teamKey)` 快速取队。
- 约定推荐按 `teamKey` 然后 `steamId64` 稳定排序，但不强制。
- 其他文件中的 `playerIndex` 必须满足 `0 <= value < nPlayers`，越界视为 QA 错误。
- 需要玩家实体的消费者应维护 `playerIndex → steamId64` 的映射，再通过 `steamId64` 进行跨包等价比较。

**本节来源**
- [schemas/index.ts:185-215](file://schemas/index.ts#L185-L215)
- [spec/players.schema.json:1-36](file://spec/players.schema.json#L1-L36)
- [scripts/validate-fixtures.ts:220-260](file://scripts/validate-fixtures.ts#L220-L260)

### Rounds — 回合契约与时间约束

`rounds.json` 是一个完全反范式的回合行数组，每一行对应一局比赛中的一个 round。它是派生 per-round 侧向查找（`playerIndex → teamKey → teamASide/teamBSide`）的源数据。

#### 字段定义

| 字段名 | 类型 | 必填 | 枚举值 | 业务约束 |
|---|---|---|---|---|
| `roundNumber` | number | 是 | 正整数（≥ 1） | 回合编号，要求连续（1..N） |
| `startTick` | number | 是 | 正整数（≥ 1） | 回合开始 tick |
| `freezeEndTick` | number | 是 | 正整数（≥ 1） | 冻结结束 tick |
| `endTick` | number | 是 | 正整数（≥ 1） | 回合结束 tick |
| `teamASide` | string | 是 | `"t"`、`"ct"` | A 队在当前回合的阵营 |
| `teamBSide` | string | 是 | `"t"`、`"ct"` | B 队在当前回合的阵营；须与 `teamASide` 不同 |
| `teamAScoreBefore` | number | 是 | 非负整数（≥ 0） | 本回合开始前 A 队得分 |
| `teamBScoreBefore` | number | 是 | 非负整数（≥ 0） | 本回合开始前 B 队得分 |
| `teamAEconomy` | string | 是 | `"pistol"`、`"eco"`、`"semi"`、`"force"`、`"full"` | A 队本回合经济类型 |
| `teamBEconomy` | string | 是 | `"pistol"`、`"eco"`、`"semi"`、`"force"`、`"full"` | B 队本回合经济类型 |
| `winnerTeamKey` | string | 是 | `"teamA"`、`"teamB"` | 获胜队伍标识 |
| `winnerSide` | string | 是 | `"t"`、`"ct"` | 获胜方阵营 |
| `endReason` | string | 是 | `"t_win"`、`"ct_win"`、`"target_bombed"`、`"bomb_defused"`、`"time_ran_out"` | 回合结束原因 |

#### 时间顺序约束

- 必须满足 `startTick ≤ freezeEndTick ≤ endTick`（严格地说，校验器要求 `startTick < freezeEndTick && freezeEndTick <= endTick`）。
- `startTick` 与 `freezeEndTick` 之间为玩家准备期（冻结期），`freezeEndTick` 到 `endTick` 为实际玩法阶段。
- 如果存在下一回合，事件的“末尾边界”取 `nextRound.startTick - 1`；否则取当前行的 `endTick`。这条规则决定了事件采样流（如 shots/replay/duels）的事件窗上下界。
- `roundNumber` 必须是从 1 开始的连续整数。

#### 取值范围与派生逻辑

- 经济与经济汇总：单玩家的 `type` 取自 `economyTypeSchema`（`pistol/eco/semi/force/full`）；队伍级的 `teamAEconomy/teamBEconomy` 取自 `teamEconomyTypeSchema`，本质是五名玩家类型的多数票。手枪局（第 2 / 14 局且上一局手枪局胜者）归类为 `"full"`，其“赢了手枪局”的上下文隐含在 `roundNumber` 与上一行的 `winnerTeamKey` 中。
- 队伍朝向推导：`teamASide/teamBSide` 不是简单交替——当缺少直接采样时，回退到根据第一局初始阵营推导的规则：≤ 12 局与初始相同，13–24 局互换，加时区按 `(roundNumber - 25) / 3` 的奇偶块交换。

#### 回合重启/恢复修复与最终计分时间线的影响

在 `crates/cs2df/src/rounds.rs` 中，`resolve_round_attempts` 将三种 marker 事件（开始、冻结结束、结束）归一化为有序时间轴上的标记序列，并按 `total_rounds_played + 偏移` 计算行号：

- 对 `kind == 0`（开始标记）：若同回合已有相同 start_tick 则跳过重复；同时会把已完成回合表中 `number` 及之后的条目全部回滚（`rolled_back`），从而保证一次“回合重新开始”会撤销后续未完成的状态。
- 对 `kind == 1`（冻结结束标记）：记录该回合的冻结时间，供后续判断“在冻结前结束的回合不计入”。
- 对 `kind == 2`（结束标记）：只有 `tick > freeze` 时才计入，避免冻结期间误报结束；随后通过 `partition_point` 找到下一个 demo start，得到 `next_start_tick`，构造 `RoundWindow` 插入 `completed`。
- `build_rounds` 中对 `window.start_tick > 0 && fz_tick > 0` 的行才写入输出，并将当前累积 `team_a_score` / `team_b_score` 写入 `teamAScoreBefore` / `teamBScoreBefore`，并在写出后按 `winner_key` 递增。
- `RoundModel::new` 在构造 `event_end_by_round` 时，对每一窗口计算 `event_end = next_start ? ns - 1 : w.end_tick`，并与 `next_start_tick` 取最小值，这正是“最终计分时间线保留规则”的落点：即使 demo 里最后一个 tick 没有显式结束标记，事件末尾仍被限制在真实可用窗口内。

```mermaid
flowchart TD
    S(["收到 marker 事件"]) --> SORT["按 tick 升序排序<br/>并加入 kind 优先级"]
    SORT --> LOOP{"遍历每个 marker"}
    LOOP --> K0{"kind == 0 (start)?"}
    K0 -->|是| DO0["重复检查 & 回滚完成表 >= number<br/>记录 starts[number]=tick"]
    K0 -->|否| K1{"kind == 1 (freeze end)?"}
    K1 -->|是| DO1["记录 freezes[number]=tick"]
    K1 -->|否| K2{"kind == 2 (end)?"}
    K2 -->|是| CHECK["tick <= freeze? 跳过<br/>否则查 next_start 构造 RoundWindow"]
    K2 -->|否| SKIP["忽略"]
    DO0 --> LOOP
    DO1 --> LOOP
    CHECK --> COMMIT["completed.insert(number, window, end, winner_side)"]
    COMMIT --> LOOP
    SKIP --> LOOP
```

**图表来源**
- [crates/cs2df/src/rounds.rs:200-250](file://crates/cs2df/src/rounds.rs#L200-L250)
- [crates/cs2df/src/rounds.rs:250-310](file://crates/cs2df/src/rounds.rs#L250-L310)

**本节来源**
- [schemas/index.ts:215-260](file://schemas/index.ts#L215-L260)
- [spec/rounds.schema.json:1-113](file://spec/rounds.schema.json#L1-L113)
- [crates/cs2df/src/rounds.rs:1-120](file://crates/cs2df/src/rounds.rs#L1-L120)
- [crates/cs2df/src/rounds.rs:250-402](file://crates/cs2df/src/rounds.rs#L250-L402)
- [scripts/validate-fixtures.ts:175-215](file://scripts/validate-fixtures.ts#L175-L215)

## 依赖关系分析

下面这张图展示了身份标识层与事件层之间的引用方向：所有事件层文件均通过 `playerIndex` 指向 `players.json`，并通过 `roundNumber` 指向 `rounds.json`。

```mermaid
graph LR
    MAN["manifest.json"]
    MAT["match.json"]
    PLA["players.json<br/>steamId64 基表"]
    RND["rounds.json<br/>回合时间窗口"]
    KIL["kills.json"]
    DAM["damages.json"]
    BLI["blinds.json"]
    BOM["bombs.json"]
    GRE["grenades.json"]
    CLU["clutches.json"]
    ECO["player-economies.json"]
    STA["player-stats.json"]

    MAN --> MAT
    MAN --> PLA
    MAN --> RND
    KIL --> PLA
    KIL --> RND
    DAM --> PLA
    DAM --> RND
    BLI --> PLA
    BLI --> RND
    BOM --> PLA
    BOM --> RND
    GRE --> PLA
    GRE --> RND
    CLU --> PLA
    CLU --> RND
    ECO --> PLA
    ECO --> RND
    STA --> PLA
```

**图表来源**
- [scripts/validate-fixtures.ts:220-260](file://scripts/validate-fixtures.ts#L220-L260)
- [scripts/validate-fixtures.ts:150-200](file://scripts/validate-fixtures.ts#L150-L200)

**本节来源**
- [scripts/validate-fixtures.ts:150-260](file://scripts/validate-fixtures.ts#L150-L260)

## 性能考量

- **行号引用优于 ID 查找**：由于 `playerIndex` 直接是数组下标，跨文件解析时无需哈希或线性扫描，可直接 `O(1)` 定位。
- **完全反范式**：`rounds.json` 与 `player-economies.json` 各自独立保存派生结果，省去了运行时 join 的开销，代价是数据冗余。
- **Delta 编码**：高频流字段采用前缀和形式的 delta 编码，显著压缩体积，消费者需按文档用运行前缀和还原。
- **只读 Schema**：`jsonSchema` 使用 `io: 'input'` 生成，避免了 Zod 默认值填充阶段的开销，校验只做最小必要断言。

[本节为通用指导，不涉及具体文件分析]

## 故障排查指南

常见 QA 报错及其定位方法：

| 现象 | 触发位置 | 处理方式 |
|---|---|---|
| `rounds.json: roundNumber must be continuous from 1` | `validate-fixtures.ts` 的 `roundNumbers` 排序比对 | 检查是否有缺失或重复的 `roundNumber` |
| `teamASide and teamBSide must differ` | 同上 | 修正回合队伍朝向推导 |
| `startTick < freezeEndTick <= endTick` 违反 | 同上 | 检查 `startTick` / `freezeEndTick` / `endTick` 是否错位 |
| `xxx.json reference roundNumber not present in rounds.json` | 事件文件引用检查 | 补齐对应回合或裁剪事件 |
| `playerIndex X is not a valid players.json index` | 所有含 playerIndex 的文件 | 检查 players 数组大小与 index 范围 |
| `team AEconomy` 不在枚举中 | Schema 校验 | 使用 `pistol/eco/semi/force/full` |
| `endReason` 非法 | Schema 校验 | 使用 `t_win/ct_win/target_bombed/bomb_defused/time_ran_out` |
| `healthDamage must equal min(healthDamageRaw, victimHealthBefore)` | damages QA | 修正 damage 计算链路 |

此外，legacy fixture（如 `de_ancient-2026-05-17`，其 `schemaVersion` 为 `cs2-demo-format/1.0`）会被验证器跳过，不会参与 v3 校验。

**本节来源**
- [scripts/validate-fixtures.ts:60-120](file://scripts/validate-fixtures.ts#L60-L120)
- [scripts/validate-fixtures.ts:175-260](file://scripts/validate-fixtures.ts#L175-L260)
- [fixtures/README.md:1-47](file://fixtures/README.md#L1-L47)

## 结论

`manifest` / `match` / `players` / `rounds` 四个契约共同构成了 cs2-demo-format 包的锚点体系：`manifest` 负责导航与版本，`match` 给出全局比分快照，`players` 是唯一玩家身份基表（`steamId64` 独占、`playerIndex` 作为行号基准），`rounds` 则以 `roundNumber` + 时间窗口（`startTick` / `freezeEndTick` / `endTick`）加上队伍朝向与经济语义，为所有事件文件提供时间维度的上下文。`schemas/index.ts` 作为单一事实来源，经由 `gen-json-schema.ts` 产出 `spec/*.schema.json`，配合 `validate-fixtures.ts` 的跨文件 QA 规则，保证了身份层的一致性与可演进性。

[本节为总结性内容，不涉及具体文件分析]