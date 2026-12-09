# players.json 与 rounds.json 契约（含 playerIndex 引用范式）

<cite>
**本文引用的文件 **
- [schemas/index.ts](file://schemas/index.ts)
- [spec/players.schema.json](file://spec/players.schema.json)
- [spec/rounds.schema.json](file://spec/rounds.schema.json)
- [crates/cs2df/src/rounds.rs](file://crates/cs2df/src/rounds.rs)
- [crates/cs2df/src/enums.rs](file://crates/cs2df/src/enums.rs)
- [fixtures/de_ancient-2026-05-17/players.json](file://fixtures/de_ancient-2026-05-17/players.json)
- [fixtures/v3-mid/players.json](file://fixtures/v3-mid/players.json)
- [scripts/gen-json-schema.ts](file://scripts/gen-json-schema.ts)
</cite>

## 目录

1. [引言](#引言)
2. [契约锚点文件总览](#契约锚点文件总览)
3. [玩家基准表：players.json](#玩家基准表playersjson)
4. [回合时间线：rounds.json](#回合时间线roundsjson)
5. [playerIndex 引用范式](#playerindex-引用范式)
6. [阵营与武器经济语义](#阵营与武器经济语义)
7. [回合重启、恢复与最终计分规则](#回合重启恢复与最终计分规则)
8. [数据流转时序](#数据流转时序)
9. [示例 JSON 片段](#示例-json-片段)
10. [验证与模式来源](#验证与模式来源)
11. [排错指南](#排错指南)
12. [总结](#总结)

## 引言

`players.json` 与 `rounds.json` 是 CS2 Demo Format 的 v3 包中两个最基础的锚点文件。前者定义本场比赛的玩家身份数组，后者记录每回合的时间点、比分、阵营与经济分类，以及胜负结果。整个数据包中的其它文件通过 `playerIndex` 引用玩家行；消费方则通过 `PlayerRow.teamKey` 与 `RoundRow.teamASide/teamBSide` 组合推导某玩家在某一回合的真实阵营归属。

本文以 TypeScript Zod 主 Schema、生成的 JSON Schema、Rust 生产者实现与参考 Fixture 为依据，统一说明以下契约：

- 玩家行字段及其必填、唯一性与可选性。
- 回合行每个字段的类型、取值集合、业务约束。
- `playerIndex` 的数组索引语义与稳定性要求。
- 由 `teamKey` 与回合队别侧向字段推导具体阵营的规则。
- 手枪局与经济分类转换语义。
- 回合重启、恢复与最终计时对 `endTick`、`winnerSide`、`endReason` 的影响。

本节为总体说明，不直接分析具体代码行，因此不附带“章节来源”。

## 契约锚点文件总览

两个核心文件都采用“数组”结构，但语义完全不同：

| 维度 | `players.json` | `rounds.json` |
|---|---|---|
| 顶层类型 | 对象数组 | 对象数组 |
| 语义 | 比赛玩家清单 | 比赛回合时间线 |
| 核心键 | `steamId64`、`name`、`teamKey`、可选 `crosshairCode` | `roundNumber`、各 Tick、`teamASide`、`teamBSide`、比分、经济、获胜信息与结束原因 |
| 行序重要性 | 行号即全局引用键 | `roundNumber` 表示逻辑顺序，行序不应假设稳定 |
| 外部引用方式 | 不作为其他文件的直接外键 | 通过 `roundNumber` 与其他事件文件关联 |
| 生成来源 | Rust 解析 demo 后输出 | Rust 按轮次窗口汇总 |
| JSON Schema | `spec/players.schema.json` | `spec/rounds.schema.json` |
| 单语源 TypeScript Schema | `schemas/index.ts` | `schemas/index.ts` |
| 测试数据 | `fixtures/de_ancient-2026-05-17/players.json`、`fixtures/v3-mid/players.json` | 本约定文档聚焦行级语义 |

```mermaid
graph TB
    Demo["游戏演示文件"]
    Parser["Rust 演示解析器"]
    Players["players.json"]
    Rounds["rounds.json"]
    OtherFiles["kills / damages / stats 等文件"]
    JSONSchema["spec/*.schema.json"]
    TypeScriptSchema["schemas/index.ts"]

    Demo --> Parser
    Parser --> Players
    Parser --> Rounds
    Parser --> OtherFiles
    TypeScriptSchema --> JSONSchema
    TypeScriptSchema --> Players
    TypeScriptSchema --> Rounds
    Players --> OtherFiles
    Rounds --> OtherFiles
```

这张图展示概念性关系：真实实现中 `manifest.json` 列出所有文件名，`schemas/index.ts` 是 Schema 主源码，`scripts/gen-json-schema.ts` 从中导出 JSON Schema，而消费者通过 JSON Schema 或 TypeScript Schema 校验数据包。

**图示来源 **
- [schemas/index.ts:1-40](file://schemas/index.ts#L1-L40)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)

**章节来源 **
- [schemas/index.ts:1-40](file://schemas/index.ts#L1-L40)
- [schemas/index.ts:200-240](file://schemas/index.ts#L200-L240)
- [spec/players.schema.json:1-36](file://spec/players.schema.json#L1-L36)
- [spec/rounds.schema.json:1-113](file://spec/rounds.schema.json#L1-L113)

## 玩家基准表：players.json

### 结构与定位

`players.json` 是一个严格对象数组。JSON Schema 中未设置 `required` 以外的默认值，并启用 `additionalProperties` 为 false。这意味着每一行只能出现 schema 声明的四个属性，且三个基础属性必须存在。TypeScript 端以 strict object 形式描述该结构。

`playerIndex` 不是 `players.json` 自身的字段。它是其他文件中用于指向该数组下标的整数引用。

### 字段清单

| 字段名 | 类型 | 必填 | 业务含义 | 特殊约束 |
|---|---|---:|---|---|
| `steamId64` | 字符串 | 是 | Steam 玩家全局标识 | 必须匹配 17 位纯数字正则 `^\d{17}$`；在本包内全局唯一 |
| `name` | 字符串 | 是 | 显示名称 | 长度至少为 1，允许任意 Unicode |
| `teamKey` | 字符串枚举 | 是 | 队伍键 | 取值 `'teamA'` 或 `'teamB'` |
| `crosshairCode` | 可空字符串 | 否 | 准星分享码 | 3.0 版本中可为 absent，3.1+ 通常有值；允许 null |

其中 `steamId64` 的正则由共享常量集中声明，并与 JSON Schema 的 pattern 保持一致。

### rows 顺序与 `playerIndex` 语义

这是本契约最重要的非数值约定：

- `players.json[0]` 是第一行，对应 `playerIndex = 0`。
- 数据包中其它文件里所有 `playerIndex`、`killerIndex`、`victimIndex`、`assisterIndex`、`flashAssisterIndex` 等引用字段，都是这个数组的下标。
- 生产者应在单个 ZIP 包内保持该数组稳定。推荐排序顺序是先按 `teamKey` 再按 `steamId64`，但规范并不强制该顺序。
- 消费者不得基于“除显式 `playerIndex` 之外”的任何隐含稳定性做判断。例如不能假定 teamA 一定排在前面，也不能假定同一队伍的固定排列位置。

当前 fixture 已体现该约定：`de_ancient` fixture 与 `v3-mid` fixture 均为十人满员数组，每人仅包含三个必需字段和一个可空准星标。

```mermaid
flowchart LR
    Start["加载 players.json"] --> ReadRows["读取数组行"]
    ReadRows --> ValidateSteam["校验 steamId64 是否为 17 位数字"]
    ValidateSteam --> SteamOk{"校验成功？"}
    SteamOk -->|否| Error["校验失败：非合法 Steam ID"]
    SteamOk -->|是| CheckRequired["校验 name 与 teamKey"]
    CheckRequired --> RequiredOk{"字段完整？"}
    RequiredOk -->|否| Missing["缺失必填字段"]
    RequiredOk --> BuildMap["构建 rowNumber 到 PlayerRow 的映射"]
    BuildMap --> IndexContract["对外暴露 playerIndex 数组下标契约"]
    Error --> End(["终止"])
    Missing --> End
    IndexContract --> End
```

[此流程图表达契约校验流程，并非绑定单一函数实现，因此不附加图示来源。]

**章节来源 **
- [schemas/index.ts:1-40](file://schemas/index.ts#L1-L40)
- [schemas/index.ts:200-210](file://schemas/index.ts#L200-L210)
- [spec/players.schema.json:1-36](file://spec/players.schema.json#L1-L36)
- [fixtures/de_ancient-2026-05-17/players.json:1-1](file://fixtures/de_ancient-2026-05-17/players.json#L1-L1)
- [fixtures/v3-mid/players.json:1-1](file://fixtures/v3-mid/players.json#L1-L1)

## 回合时间线：rounds.json

### 结构与定位

`rounds.json` 同样是严格对象数组。JSON Schema 将全部 13 个字段声明为必填，因此 v3 输出中每条回合记录都必须提供回合编号、Tick 区间、双方队伍侧向、赛前比分、经济分类、获胜方、获胜侧向与结束原因。

TypeScript 中的 RoundRow 使用 snake_case Rust 字段名经序列化后映射到 camelCase JSON 字段名。因此 schema 定义使用 `roundNumber`、`startTick`、`freezeEndTick`、`endTick`、`teamASide`、`teamBSide` 等驼峰命名。

### 逐字段语义

| 字段 | 类型 | 必填 | 取值或约束 | 业务含义 |
|---|---:|---|---|---|
| `roundNumber` | 正整数 | 是 | ≥ 1 | 从 1 递增的逻辑回合序号 |
| `startTick` | 正整数 | 是 | ≥ 1 | 回合开始的游戏 tick |
| `freezeEndTick` | 正整数 | 是 | ≥ 1 | 冻结期结束的 tick |
| `endTick` | 正整数 | 是 | ≥ 1 | 回合最终结束的有效 tick |
| `teamASide` | 字符串枚举 | 是 | `'t'` 或 `'ct'` | A 队在该回合初始所属侧 |
| `teamBSide` | 字符串枚举 | 是 | `'t'` 或 `'ct'` | B 队在该回合初始所属侧 |
| `teamAScoreBefore` | 非负整数 | 是 | ≥ 0 | 该回合开始前 A 队累计比分 |
| `teamBScoreBefore` | 非负整数 | 是 | ≥ 0 | 该回合开始前 B 队累计比分 |
| `teamAEconomy` | 字符串枚举 | 是 | pistol、eco、semi、force、full | A 队该局武器经济分类 |
| `teamBEconomy` | 字符串枚举 | 是 | pistol、eco、semi、force、full | B 队该局武器经济分类 |
| `winnerTeamKey` | 字符串枚举 | 是 | `teamA` 或 `teamB` | 本轮获胜队伍 |
| `winnerSide` | 字符串枚举 | 是 | `'t'` 或 `'ct'` | 本轮获胜方侧 |
| `endReason` | 字符串枚举 | 是 | t_win、ct_win、target_bombed、bomb_defused、time_ran_out | 回合结束原因 |

JSON Schema 对所有整型字段使用整数类型并施加最小或最大边界；正整数由 `minimum: 1` 表示，非负整数由 `minimum: 0` 表示。枚举值在 `enum` 中显式列出，额外属性被禁止。

### 时间顺序约束

从契约角度，三条整数 Tick 字段应满足：

```mermaid
flowchart LR
    StartTick["startTick"] --> FreezeEndTick["freezeEndTick"]
    FreezeEndTick --> EndTick["endTick"]
    StartTick -.->|应为小于等于| FreezeEndTick
    FreezeEndTick -.->|应为小于等于| EndTick
```

契约要求 `startTick ≤ freezeEndTick ≤ endTick`。若 producer 遇到异常事件序列（例如冻结期晚于正式结束），消费者应先校验此顺序，再决定是否把该行当作有效回合。

[此图为契约级顺序约束示意，不代表某一段具体代码；因此不附加图示来源。]

**章节来源 **
- [schemas/index.ts:220-240](file://schemas/index.ts#L220-L240)
- [spec/rounds.schema.json:1-113](file://spec/rounds.schema.json#L1-L113)
- [crates/cs2df/src/rounds.rs:140-165](file://crates/cs2df/src/rounds.rs#L140-L165)
- [crates/cs2df/src/rounds.rs:230-280](file://crates/cs2df/src/rounds.rs#L230-L280)

## playerIndex 引用范式

### 基本定义

`playerIndex` 是对 `players.json` 数组下标的非负整数引用。它本身不是玩家行内部的字段，而是跨文件的桥梁键。

TypeScript 端用一个非负整数 schema 表示它，并派生出一个可选版本供 killer 或 assister 等可能缺失的情况使用。JSON Schema 通过 `nonNegInt` 的等价表达确保其不小于 0。

### 引用方向

| 上游实体 | 引用字段 | 目标 |
|---|---|---|
| 击杀记录 | `killerIndex`、`victimIndex`、`assisterIndex`、`flashAssisterIndex` | `players.json` 的行 |
| 伤害记录 | `attackerIndex`、`victimIndex` | `players.json` 的行 |
| 回合信息 | 无直接 `playerIndex` | 由 `rounds.json` 的 `teamASide`/`teamBSide` 结合 `teamKey` 间接得到阵营 |
| 玩家经济 | `playerIndex` + `roundNumber` | `players.json` + `rounds.json` |

### 稳定性约束

1. 一个 package 内 `players.json` 的顺序必须保持稳定。
2. 推荐先按 `teamKey` 排序，再按 `steamId64` 排序，但这只是推荐，不是契约要求。
3. 消费者不得假设任何未在 schema 中承诺的隐式排序。
4. 如果消费者需要稳定的玩家顺序，应显式按 `steamId64` 或 `name` 重新排序，而不是依赖 `playerIndex`。

```mermaid
graph LR
    Rows["players.json 数组行"] --> Index0["索引 0"]
    Rows --> Index1["索引 1"]
    Rows --> IndexN["索引 n"]
    Kills["kills.json"] --> RefKill["killerIndex / victimIndex"]
    Damages["damages.json"] --> RefDamage["attackerIndex / victimIndex"]
    Stats["playerStats.json"] --> RefStat["playerIndex"]
    Economy["playerEconomies.json"] --> RefEcon["playerIndex"]
    RefKill --> Index0
    RefDamage --> Index1
    RefStat --> IndexN
    RefEcon --> IndexN
```

[此图表示跨文件引用方向，属于概念模型，不绑定具体方法调用，因此不附加图示来源。]

**章节来源 **
- [schemas/index.ts:1-40](file://schemas/index.ts#L1-L40)
- [schemas/index.ts:200-240](file://schemas/index.ts#L200-L240)

## 阵营与武器经济语义

### teamKey 与 teamASide/teamBSide 的组合推导

v3 已移除行级 `teamKey` 与 `side` 之外的冗余队伍/侧向字段，因此阵营必须由两部分共同推导：

1. 玩家所属队伍来自 `players[playerIndex].teamKey`，取值为 `teamA` 或 `teamB`。
2. 某回合双方实际侧向来自 `rounds[roundNumber].teamASide` 与 `rounds[roundNumber].teamBSide`，取值 `'t'` 或 `'ct'`。

由此可得：如果一名玩家的 `teamKey` 是 `teamA`，那么他在第 N 回合的侧向就是 `rounds[N].teamASide`；否则他就是 `rounds[N].teamBSide`。

生产者在 Rust 中同时维护玩家到队伍键、队伍键到回合侧向的映射。当没有采样到的侧向样本时，会使用首轮起始侧推断常规交替规律，并在加时赛中每三回合切换一次。

### 经济分类

`teamAEconomy` 与 `teamBEconomy` 取值如下：

| 取值 | 含义 |
|---|---|
| `pistol` | 手枪局 |
| `eco` | 经济局，经济较低 |
| `semi` | 半起，部分长枪 |
| `force` | 强起，试图购买主武器 |
| `full` | 全起，拥有步枪及主要装备 |

### 手枪局转换语义

R2 和 R14 属于手枪局转换轮。其语义是：上一轮赢得手枪局的队伍在本轮被视为“胜者轮”，其经济进入 `full`；输掉上一轮手枪的队伍由于仍较穷，归类为 `eco` 或 `force`。

上下文并不由独立字段显式保存，而是通过以下两个量推导：

- `roundNumber`：用于确定当前是否处于 R2、R14 这类转换轮。
- 上一轮的 `winnerTeamKey`：用于判断哪支队伍属于“刚赢上手枪局”。

TypeScript 注释明确说明，pistol-conversion round 中胜方被归类为 `full`，输方为 `eco` 或 `force`，且“赢上手枪”这一上下文由 `roundNumber` 与上一轮 `winnerTeamKey` 隐式给出。

### 经济分类计算辅助

Rust 实现还包含装备物品识别辅助函数，用于从库存中提取主副武器、手雷数量及类型，从而参与更细粒度的经济分析。这与团队经济分类同属经济语义体系，但团队经济分类的最终取值仍以每回合统计与手枪局转换规则为准。

**章节来源 **
- [schemas/index.ts:20-40](file://schemas/index.ts#L20-L40)
- [schemas/index.ts:220-240](file://schemas/index.ts#L220-L240)
- [crates/cs2df/src/rounds.rs:230-320](file://crates/cs2df/src/rounds.rs#L230-L320)
- [crates/cs2df/src/enums.rs:200-334](file://crates/cs2df/src/enums.rs#L200-L334)

## 回合重启、恢复与最终计分规则

### 轮次窗口与事件结束边界

Rust 中的 `RoundWindow` 保存单轮的基本时间范围：回合编号、开始 tick、冻结结束 tick、结束 tick 以及下一轮的开始 tick。`RoundModel::new` 会为每轮计算一个“事件结束 tick”。

关键规则是：

- 若无下一轮开始 tick，则本轮的事件结束 tick 使用 `endTick`。
- 若有下一轮开始 tick，则本轮的事件结束边界取两值的较小者减一。
- `round_for_tick` 只会在 `startTick ≤ tick ≤ event_end` 范围内返回本轮。

这解释了为什么 `endTick` 可能早于自然意义上的“比赛结束 tick”：一旦下一轮开始时间戳介入，上一轮的事件视图就被收紧。

```mermaid
stateDiagram-v2
    [*] --> StartTick
    StartTick --> Freeze : "冻结期"
    Freeze --> FreezingEnd : "freezeEndTick"
    FreezingEnd --> Active : "活跃战斗"
    Active --> Ended : "达到 endTick"
    Ended --> NextRound : "下一轮 startTick 到来"
    NextRound --> [*]
```

[此图为回合生命周期示意，用于帮助读者理解 tick 区间的语义划分，不绑定特定函数调用，因此不附加图示来源。]

### 重启与恢复修复

`resolve_round_attempts` 接收三类标记：

1. 回合开始标记。
2. 冻结结束标记。
3. 回合结束标记。

当检测到新的开始标记时，会清理 `number` 及以上的所有已完成轮次、开始与冻结映射。这样可以撤销之前被错误记录的后续轮，从而处理 demo 回滚或延迟事件带来的重复/冲突。完成轮次的 key 是一个 `BTreeMap`，天然支持有序迭代与删除。

若结束 tick 早于或等于冻结结束 tick，该行不会进入最终输出。这意味着“尚未真正开始的冻结结束”或“尚未产生有效对抗”的事件不会被误报告为完整回合。

### 最终计分时间与 winnerSide/endReason

`build_rounds` 按尝试轮次依次构造 `RoundRow`：

1. 从侧向样本或起始侧推断 `teamASide` 与 `teamBSide`。
2. 根据 `winner_side` 推导出 `winnerTeamKey`。
3. 写入回合行时使用当前累积比分。
4. 结束时更新对应队伍累计得分。
5. 用 normalize 函数将原始结束文本或数值代码规范化为标准原因。

`normalize_round_end_reason` 优先使用数值代码，其次按标准化后的文本匹配，最后回退为 `time_ran_out`。标准枚举包括：

- `t_win`
- `ct_win`
- `target_bombed`
- `bomb_defused`
- `time_ran_out`

因此，如果底层 event 提供无效或未知结束原因，规范输出的不是原样错误字符串，而是收敛到一个受控枚举值。这对下游消费非常关键：下游可以安全地 switch 或 enum 比较，无需处理自由文本分支。

**章节来源 **
- [crates/cs2df/src/rounds.rs:1-80](file://crates/cs2df/src/rounds.rs#L1-L80)
- [crates/cs2df/src/rounds.rs:80-140](file://crates/cs2df/src/rounds.rs#L80-L140)
- [crates/cs2df/src/rounds.rs:200-280](file://crates/cs2df/src/rounds.rs#L200-L280)
- [crates/cs2df/src/enums.rs:120-170](file://crates/cs2df/src/enums.rs#L120-L170)

## 数据流转时序

下图展示从 demo 标记到最终 `RoundRow` 的核心调用链。

```mermaid
sequenceDiagram
    participant Demo as "Demo 流"
    participant Markers as "回合标记解析"
    participant Resolve as "resolve_round_attempts"
    participant Build as "build_rounds"
    participant Side as "sides_for_round"
    participant Normalize as "normalize_round_end_reason"
    participant Output as "rounds.json"

    Demo->>Markers: "回合开始 / 冻结结束 / 结束标记"
    Markers-->>Resolve: "排序后的三类标记"
    Resolve->>Resolve: "合并、去重、回滚、构建 RoundWindow"
    Resolve-->>Build: "每轮 window、结束标记、获胜侧"
    Build->>Side: "查询本回合 teamASide / teamBSide"
    Side-->>Build: "双方回合侧向"
    Build->>Normalize: "回合结束原因"
    Normalize-->>Build: "标准 endReason"
    Build->>Output: "写出 RoundRow"
```

**图示来源 **
- [crates/cs2df/src/rounds.rs:170-280](file://crates/cs2df/src/rounds.rs#L170-L280)

这条链路保证了 `endTick`、`winnerTeamKey`、`winnerSide` 与 `endReason` 的一致性：侧向来自样本或推断，获胜队伍由获胜侧与队伍侧向决定，结束原因归一化为枚举。

## 示例 JSON 片段

### 玩家行示例

一个符合契约的最小玩家行必须包含 `steamId64`、`name`、`teamKey`。`crosshairCode` 可省略或为 null。

典型玩家行结构为：

| 字段 | 示例形态 |
|---|---|
| `steamId64` | `"76561198173950363"` |
| `name` | `"示例玩家"` |
| `teamKey` | `"teamA"` |
| `crosshairCode` | `"CSGO-..."` 或 null |

当前 fixture 中已经包含完整的 10 名玩家数组，每个条目均只包含三项必需字段。

### 回合行示例

一个符合契约的回合行必须包含全部 13 个字段，且 Tick 顺序与枚举值应符合 schema。

示例结构为：

| 字段 | 示例值 |
|---|---|
| `roundNumber` | `1` |
| `startTick` | `1` |
| `freezeEndTick` | `113` |
| `endTick` | `340` |
| `teamASide` | `"t"` |
| `teamBSide` | `"ct"` |
| `teamAScoreBefore` | `0` |
| `teamBScoreBefore` | `0` |
| `teamAEconomy` | `"pistol"` |
| `teamBEconomy` | `"pistol"` |
| `winnerTeamKey` | `"teamA"` |
| `winnerSide` | `"t"` |
| `endReason` | `"target_bombed"` |

`roundNumber` 应从 1 递增。Tick 值应遵循 `startTick ≤ freezeEndTick ≤ endTick`。比分在进入本轮时为非负整数，回合结束后由 `build_rounds` 累加至下一行的赛前比分。

**章节来源 **
- [fixtures/de_ancient-2026-05-17/players.json:1-1](file://fixtures/de_ancient-2026-05-17/players.json#L1-L1)
- [fixtures/v3-mid/players.json:1-1](file://fixtures/v3-mid/players.json#L1-L1)
- [spec/players.schema.json:1-36](file://spec/players.schema.json#L1-L36)
- [spec/rounds.schema.json:1-113](file://spec/rounds.schema.json#L1-L113)

## 验证与模式来源

本项目约定 `schemas/index.ts` 是唯一可信 Schema 主源码，`spec/` 下的 JSON Schema 文件是从该 TypeScript Schema 导出的产物。生成脚本使用 zod-to-json-schema，目标格式为 JSON Schema draft-07，并将 `io` 模式设为 input，以便在线传输前进行输入校验。

这意味着：

- 新增字段时，应优先修改 `schemas/index.ts`。
- JSON Schema 应在 CI 或发布流程中重新生成。
- 下游 Python、Go 或其他语言工具可以直接消费 `spec/players.schema.json` 与 `spec/rounds.schema.json`。

```mermaid
flowchart LR
    Typescript["schemas/index.ts"] --> Generator["gen-json-schema.ts"]
    Generator --> JsonDraft["JSON Schema draft-07"]
    JsonDraft --> SpecPlayers["spec/players.schema.json"]
    JsonDraft --> SpecRounds["spec/rounds.schema.json"]
    SpecPlayers --> Downstream["下游 JSON Schema 消费者"]
    SpecRounds --> Downstream
```

**图示来源 **
- [schemas/index.ts:1-40](file://schemas/index.ts#L1-L40)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)

**章节来源 **
- [schemas/index.ts:1-40](file://schemas/index.ts#L1-L40)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)

## 排错指南

### 常见玩家数据问题

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| `steamId64` 不符合 17 位数字 | 来自错误的 Steam 格式或非玩家实体 | 拒绝该行并记录玩家解析失败 |
| `teamKey` 不是 teamA/teamB | demo 数据异常或旧版导出残留 | 作为 invalid fixture 上报 |
| 不同文件中 `playerIndex` 不一致 | 生产者在打包过程中重组过玩家数组 | 检查 manifest 与 `players.json` 是否同步重建 |
| 某击杀找不到玩家 | `playerIndex` 越界或玩家已被过滤 | 以 `playerIndex` 为失败主因，不要降级为 anonymous player |

### 常见回合数据问题

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| `startTick > freezeEndTick` | 事件乱序或 demo 段丢失 | 先丢弃或单独标记，避免污染比分曲线 |
| `freezeEndTick > endTick` | 冻结结束后才收到结束标记 | 按契约拒绝，因为时间序不合法 |
| `teamASide == teamBSide` | 侧向采样不足或 team_map 不完整 | 使用起始侧推断，仍应保持两侧互为相反 |
| `winnerTeamKey` 与 `winnerSide` 不匹配 | 获胜侧与队伍侧向判定不一致 | 以 `winnerSide` 反推 `winnerTeamKey`，不要保留孤立列 |
| `endReason` 为未知文本 | demo 事件返回非法字符串 | 由 `normalize_round_end_reason` 归一到 `time_ran_out` |
| 相同 `roundNumber` 重复出现 | 重启/回滚导致多窗口 | 以最新窗口覆盖，并用 `event_end_by_round` 控制事件边界 |

### 对手枪局转换的经济分类检查

若观察到 R2/R14 两队经济不符合预期，应按以下顺序排查：

1. 确认 `roundNumber` 是否确实为转换轮。
2. 确认上一轮 `winnerTeamKey` 是否正确。
3. 查看 `teamAEconomy` 与 `teamBEconomy` 是否符合“胜方 full，负方 eco 或 force”的约定。
4. 若两者都是 pistol，需检查 demo 是否真的只打了一局而非两局。

### 对终局时间的敏感度

如果下游使用 `endTick` 计算回合时长或拼接 combat window，需要注意：

- 普通回合可用 `endTick - startTick` 估算。
- 遇到下一轮提前到达时，`RoundModel.event_end_tick` 会将本轮有效事件边界收缩到 `min(下一轮开始, 当前 endTick) - 1`。
- 因此跨文件时间对齐时应优先使用 `startTick`、`freezeEndTick`、`endTick`，并结合 `roundNumber` 而非绝对 tick。

**章节来源 **
- [crates/cs2df/src/rounds.rs:80-140](file://crates/cs2df/src/rounds.rs#L80-L140)
- [crates/cs2df/src/rounds.rs:230-320](file://crates/cs2df/src/rounds.rs#L230-L320)
- [crates/cs2df/src/enums.rs:120-170](file://crates/cs2df/src/enums.rs#L120-L170)
- [schemas/index.ts:220-240](file://schemas/index.ts#L220-L240)

## 总结

`players.json` 与 `rounds.json` 构成了 CS2 Demo Format v3 包中最稳定的两条坐标轴：

1. 玩家基准表提供全局唯一的 `steamId64` 与非空名字，并通过 `teamKey` 声明队伍归属；其行序在整个包内充当 `playerIndex` 引用语义。
2. 回合时间线提供不可变的逻辑回合、Tick 边界、赛前比分、队伍侧向、经济分类与获胜信息。

消费方应坚持以下原则：

- 用 `playerIndex` 查找玩家，不依赖未声明的行序。
- 用 `playerIndex → teamKey` 搭配 `roundNumber → teamASide/teamBSide` 推导精确阵营。
- 用 `roundNumber` 与上一轮 `winnerTeamKey` 理解 R2、R14 的手枪局转换语义。
- 把 Tick 解释为顺序边界，并接受 `startTick ≤ freezeEndTick ≤ endTick` 的契约。
- 把所有 `endReason` 视为受控枚举，不做自由文本匹配。
- 遇到重启或回滚，信任已合并完成的轮次窗口与事件结束边界。
- 所有 schema 变更回归到 `schemas/index.ts`，并由生成脚本更新 `spec/` 下的 JSON Schema。

以上约定使 `players.json` 与 `rounds.json` 成为可独立校验、可跨语言消费、并可从 demo 重放还原的稳定契约。