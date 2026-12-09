# 回合与经济统计构建（rounds.rs）

<cite>
**本文档引用的文件**   
- [crates/cs2df/src/rounds.rs](file://crates/cs2df/src/rounds.rs)
- [crates/cs2df/src/enums.rs](file://crates/cs2df/src/enums.rs)
- [crates/cs2df/src/parse.rs](file://crates/cs2df/src/parse.rs)
- [crates/cs2df/src/package.rs](file://crates/cs2df/src/package.rs)
- [crates/cs2df/src/events.rs](file://crates/cs2df/src/events.rs)
- [crates/cs2df/src/streams.rs](file://crates/cs2df/src/streams.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构定位](#项目结构定位)
3. [核心数据结构](#核心数据结构)
4. [RoundModel 构造函数与查询方法](#roundmodel-构造函数与查询方法)
5. [回合标记解析算法 resolve_round_attempts](#回合标记解析算法-resolve_round_attempts)
6. [build_rounds：从时间线到经济行与模型](#build_rounds从时间线到经济行与模型)
7. [队伍阵营确定逻辑](#队伍阵营确定逻辑)
8. [跨模块依赖关系](#跨模块依赖关系)
9. [性能考量](#性能考量)
10. [故障排查指南](#故障排查指南)
11. [总结](#总结)

## 引言
`crates/cs2df/src/rounds.rs` 是 CS2DemoFormat 解析管线中“回合时间线重建”与“回合级数据构建”的核心实现。它负责把底层 Demo 中的三类回合标记（start、freeze_end、end）、队伍样本采样、玩家信息合并成两种产出：一是序列化的回合行 `Vec<RoundRow>`，二是可供后续事件归类的时间索引模型 `RoundModel`。本文面向贡献者，解释每个结构的业务语义、状态机的恢复语义、负 tick 的回退规则、以及最终输出字段含义。

## 项目结构定位
`rounds.rs` 位于 `cs2df` crate 的 `src` 目录，不持有 I/O、网络或 GUI 依赖，只依赖 `enums.rs` 中的类型与 `serde`。它被以下模块消费：

- `package.rs`：作为包构建入口调用 `build_rounds`，随后把 `RoundModel` 喂给击杀、炸弹、投掷物等事件的聚合函数。
- `parse.rs`：负责解析原始 GameEvent，填充 `RoundMarkerRow`、`SideSampleRow`、`PlayerInfoRow`。
- `events.rs`：通过 `RoundModel::round_for_event` 把非回合专属事件归属到某回合。
- `streams.rs`：在流式回放场景中使用 `RoundModel` 做事件归属校验。

```mermaid
graph TB
    Parse["解析层 parse.rs"] --> RoundRust["回合构建 rounds.rs"]
    Package["包构建 package.rs"] --> RoundRust
    RoundRust --> Enums["枚举 enums.rs"]
    RoundRust --> Package
    Package --> Events["事件聚合 events.rs"]
    Package --> Streams["流式回放 streams.rs"]
    Events --> RoundModel["RoundModel 查询"]
    Streams --> RoundModel
```

**图表来源**
- [rounds.rs:226-281](file://crates/cs2df/src/rounds.rs#L226-L281)
- [package.rs:22-235](file://crates/cs2df/src/package.rs#L22-L235)
- [events.rs:245-250](file://crates/cs2df/src/events.rs#L245-L250)
- [streams.rs:345](file://crates/cs2df/src/streams.rs#L345)

## 核心数据结构
本节说明所有公开导出的输入、窗口与输出结构，以及它们如何映射 CS2 Demo 语义。

| 结构 | 关键字段 | 业务语义 |
| --- | --- | --- |
| `RoundMarkerRow` | `tick`、`total_rounds_played`、`winner`、`reason_str`、`reason_num` | 一条来自 Demo 原子的回合标记。`tick` 是该标记的时间戳；`total_rounds_played` 是 Demo 侧“已完成局数”，因此 start/冻结结束对应的实际局号需要加 1，而 end 已表示完成局号。`winner` 仅在 end 时有效。 |
| `SideSampleRow` | `tick`、`total_rounds_played`、`steamid`、`team_num` | 采样到的阵营片段，用于还原某一局的 T/CT 分配；当 `expected_tick <= 16` 时使用历史总回合号 + 1 去匹配当前局。 |
| `PlayerInfoRow` | `steamid`、`name`、`team_num`、`crosshair_code` | 玩家初始身份表，用于回退阵营推断；SteamID 必须经过 `valid_sid64` 校验才被计入多数决。 |
| `RoundWindow` | `round_number`、`start_tick`、`freeze_end_tick`、`end_tick`、`next_start_tick` | 一个回合的完整时间窗。`next_start_tick` 保存下一条记录的 start 时刻，便于构造 event 归属边界。 |
| `RoundRow` | `round_number`、`start_tick`、`freeze_end_tick`、`end_tick`、`team_a_side`、`team_b_side`、`team_a_score_before`、`team_b_score_before`、`team_a_economy`、`team_b_economy`、`winner_team_key`、`winner_side`、`end_reason` | 序列化输出的回合行，使用 `#[serde(rename_all = "camelCase")]`，因此 JSON 字段名统一为 camelCase。 |
| `RoundModel` | `windows`、`side_map`、`by_round`、`event_end_by_round`、`sorted_starts`、`sorted_windows` | 查询索引：按局号哈希、按开始时刻排序、以及每局可用于 `<= end` 的事件归属上限。 |

**章节来源**
- [rounds.rs:8-49](file://crates/cs2df/src/rounds.rs#L8-L49)
- [rounds.rs:121-139](file://crates/cs2df/src/rounds.rs#L121-L139)

### RoundMarkerRow 字段语义
`RoundMarkerRow` 是最原始的同步点。三条路径分别注入 start、freeze_end、end：

- start：`total_rounds_played` 尚未计入新回合，因此 `number = total_rounds_played + 1`。
- freeze_end：同样处于“尚未计入”的阶段，`number = total_rounds_played + 1`。
- end：回合已结束，`number = total_rounds_played`。这是本函数最容易混淆之处，也是后续 `kind != 2` 分支存在的理由。

**章节来源**
- [rounds.rs:8-16](file://crates/cs2df/src/rounds.rs#L8-L16)
- [rounds.rs:176](file://crates/cs2df/src/rounds.rs#L176)

### RoundWindow 字段语义
`RoundWindow` 表达“这一局从哪里开始、冻结何时结束、何时结束、下一局从哪里开始”。其中 `next_start_tick` 允许上游提供比 next round 更保守的上界，例如某些 replay 会在下一个 start 之前就给出一个明确的结束边界。这种双源取 min 的策略使 `event_end_by_round` 尽量紧，避免把下一局事件误入上一局。

**章节来源**
- [rounds.rs:33-41](file://crates/cs2df/src/rounds.rs#L33-L41)

### RoundModel 字段语义
| 字段 | 类型 | 用途 |
| --- | --- | --- |
| `windows` | `Vec<RoundWindow>` | 保持构造顺序，便于测试对比 |
| `side_map` | `HashMap<(i64, TeamKey), Side>` | 缓存某局 TeamA / TeamB 的实际持枪阵营，供击杀、炸弹、投掷物查询 |
| `by_round` | `HashMap<i64, RoundWindow>` | `window_for_round` 与 `has_round` 的主键索引 |
| `event_end_by_round` | `HashMap<i64, i64>` | 该局可接受事件的最大 tick，即 `min(next_start_tick, window.next_start_tick) - 1`；无下一条时用 `window.end_tick` |
| `sorted_starts` | `Vec<i64>` | 仅 start 时刻升序列表，用于 `partition_point` 二分查找 |
| `sorted_windows` | `Vec<RoundWindow>` | 与 `sorted_starts` 一一对应，按 `start_tick` 排序 |

**章节来源**
- [rounds.rs:42-50](file://crates/cs2df/src/rounds.rs#L42-L50)

## RoundModel 构造函数与查询方法

### new(windows, side_map) 内部步骤
构造函数不修改输入切片所有权，而是克隆并排序，以同时保留原始顺序与查找所需顺序。其关键步骤包括：

1. 用窗口数量预分配 `by_round`，逐条插入 `round_number → RoundWindow`。
2. 克隆窗口并按 `start_tick` 排序得到 `ordered`；提取 `sorted_starts`。
3. 遍历有序窗口，对每条计算：
   - `next_start` 取下一条 `ordered[i+1].start_tick`。
   - 若 `w.next_start_tick` 存在且与下一条 `start_tick` 同为 `Some`，则取两者较小值。
   - 若最终 `next_start` 仍为 `None`，退化为 `w.end_tick`。
   - `event_end = next_start - 1`；写入 `event_end_by_round[round_number]`。
4. 构造结果，将 `ordered` 赋给 `sorted_windows`。

这一步把“哪段时间内的事件属于哪一局”的问题转化为 O(1) 可查的边界表。

```mermaid
flowchart TD
    Start(["new 进入"]) --> BuildByRound["按 round_number 建立 by_round 索引"]
    BuildByRound --> Sort["按 start_tick 排序得到 ordered"]
    Sort --> ExtractStarts["提取 sorted_starts"]
    ExtractStarts --> Loop{"按 index 遍历"}
    Loop --> GetNext["读取下一条 start_tick"]
    GetNext --> Optional{"own next_start_tick 存在?"}
    Optional -->|是| MinTick["next_start = min(下一条.start_tick, own.next_start_tick)"]
    Optional -->|否| KeepNext["保留下一条 start_tick"]
    MinTick --> DecideEnd["无 next_start 时用 end_tick 作为上界"]
    KeepNext --> DecideEnd
    DecideEnd --> Emit["event_end_by_round[round_number] = event_end"]
    Emit --> Next{"是否还有下一项?"}
    Next -->|是| Loop
    Next -->|否| Return["返回 RoundModel"]
```

**图表来源**
- [rounds.rs:52-79](file://crates/cs2df/src/rounds.rs#L52-L79)

### 查询方法

| 方法 | 签名语义 | 返回值 | 说明 |
| --- | --- | --- | --- |
| `window_for_round` | 传入 `round_number` | `Option<&RoundWindow>` | `by_round` 直接命中；不存在返回 `None` |
| `has_round` | 传入 `round_number` | `bool` | 判断该回合是否在 `windows` 中被成功构建 |
| `event_end_tick` | 传入 `round_number` | `Option<i64>` | 返回 `event_end_by_round` 中的事件归属上限 |
| `round_for_tick` | 传入绝对 `tick` | `Option<i64>` | 先用 `partition_point(|&s| s <= tick)` 找候选位置，然后检查 `start_tick <= tick <= event_end` |
| `round_for_event` | 传入 `tick`、`total_rounds_played` | `Option<i64>` | `tick > 0` 走普通查找；否则退回 `total_rounds_played + 1`，负数不再继续下探 |

#### round_for_tick 的二分查找语义
`partition_point` 返回第一个不满足 `s <= tick` 的位置，因此 `idx` 就是“小于等于 tick 的数量”。由于数组升序，前 `idx` 个元素满足条件，最后一个可能是候选窗口，即 `sorted_windows[idx - 1]`。若 `idx == 0`，说明所有 start 都大于 `tick`，没有更早开始的回合，返回 `None`。

这个实现的复杂度是 O(log n) 的分割点查找加上 O(1) 边界判断；整体比对线性扫描更高效。

#### round_for_event 的负 tick 语义
CS2 demo 中部分事件在冻结期发生，其 tick 为 0 或负值。此时无法落到任意 start ≥ 1 的窗口，因此代码回退到“已完成的下一局编号”。例如 `total_rounds_played == 4` 表示已经打完第 1~4 局，那么这条发生在冻结期的事件应该归属第 5 局，即 `fallback = 4 + 1 = 5`。若回退结果为 0 或更小，则放弃归属。

```mermaid
flowchart TD
    Entry(["round_for_event(tick, total_rounds_played)"]) --> CheckPos{"tick > 0 ?"}
    CheckPos -->|是| FindTick["调用 round_for_tick"]
    CheckPos -->|否| Fallback["fallback = total_rounds_played + 1"]
    Fallback --> ValidFB{"fallback > 0 ?"}
    ValidFB -->|是| ReturnFB["返回 fallback"]
    ValidFB -->|否| NoneReturn["返回 None"]
    FindTick --> Out(["返回 Option<i64>"])
    ReturnFB --> Out
    NoneReturn --> Out
```

**图表来源**
- [rounds.rs:105-119](file://crates/cs2df/src/rounds.rs#L105-L119)

**章节来源**
- [rounds.rs:52-119](file://crates/cs2df/src/rounds.rs#L52-L119)
- [rounds.rs:82-104](file://crates/cs2df/src/rounds.rs#L82-L104)

## 回合标记解析算法 resolve_round_attempts
`resolve_round_attempts(round_starts, round_freeze_ends, round_ends)` 把三个独立时间线统一成一个带 kind 的标记序列，然后按状态机处理。

### 标记合并与过滤
1. 先把三类输入合并成 `(tick, kind, &RoundMarkerRow)`，其中 `kind` 取值：
   - `0`：start
   - `1`：freeze_end
   - `2`：round_end
2. 过滤掉 `row.tick <= 0` 的记录。
3. 以 `(tick, kind)` 为主次关键字升序排序。这样同一时刻先处理 start，再 freeze_end，最后 end。

### 撤销语义 rolled_back
维护三张状态表：

- `starts: HashMap<i64, i64>`：每局当前“最靠后”的 start 时刻。
- `freezes: HashMap<i64, i64>`：每局当前的 freeze_end。
- `completed: BTreeMap<i64, (RoundWindow, RoundMarkerRow, Side)>`：已完成的回合，按局号有序。

当新的 start 到达时：

1. 若 `starts[number]` 已经是本次 tick，视为重复并跳过。
2. 收集所有 `n >= number` 的已完成局与临时记录，将它们从 `completed`、`starts`、`freezes` 中移除——这就是“后续 start 覆盖前面未完成记录”的撤销语义，常用于 demo 重放、restart 或延迟重播导致的时间线回溯。
3. 写入新的 `starts[number] = tick`，并清理该局的旧 freeze。

### 三种 case 的状态转换

#### kind=0：start
执行撤销语义后，记录当前 start。注意这里也会删除同局号的旧 freeze，保证新的 start 到来时不携带过期冻结信息。

#### kind=1：freeze_end
直接写入 `freezes[number] = tick`；不会改变 `started` 状态，因为 start 与 freeze_end 可能因乱序而来。

#### kind=2：round_end
1. 从 `row.winner` 转小写后匹配 `Side::T` 或 `Side::Ct`；不支持的值会跳过本条结束记录。
2. 如果这条 end 早于（或等于）本局 freeze_end，忽略这条 end；这是防止“早于冻结结束就结束”的不合法数据污染回合。
3. 使用 `demo_starts.partition_point(|&s| s <= tick)` 找到 tick 之后的下一条 start。该 `next_start` 即为本轮的下一个真实 start，而非全局窗口上的 `next_start_tick`——这说明 `demo_starts` 才是驱动边界的权威序列。
4. 构造 `RoundWindow { round_number, start_tick, freeze_end_tick, end_tick, next_start_tick }`。
5. 把三元组插入 `completed`。

```mermaid
flowchart TD
    Start(["遍历统一标记序列"]) --> NumCalc["计算 number<br/>start/freeze_end 时 +1，end 时不加"]
    NumCalc --> ZeroCheck{"number <= 0 ?"}
    ZeroCheck -->|是| Skip["跳过"]
    ZeroCheck -->|否| KindSwitch{"kind ?"}
    KindSwitch -->|"0 start"| Rollback["撤销 n >= number 的 completed/starts/freezes"]
    Rollback --> InsertStart["starts[number] = tick<br/>clear freezes[number]"]
    KindSwitch -->|"1 freeze_end"| InsertFreeze["freezes[number] = tick"]
    KindSwitch -->|"2 round_end"| WinnerParse["winner 字符串转 Side"]
    WinnerParse --> EarlyCheck{"tick <= freeze ?"}
    EarlyCheck -->|是| Skip
    EarlyCheck -->|否| NextStart["按 demo_starts 查找下一条 start"]
    NextStart --> Window["构造 RoundWindow 并插入 completed"]
    InsertStart --> End(["继续"])
    InsertFreeze --> End
    Window --> End
    Skip --> End
```

**图表来源**
- [rounds.rs:149-224](file://crates/cs2df/src/rounds.rs#L149-L224)
- [rounds.rs:154-176](file://crates/cs2df/src/rounds.rs#L154-L176)

**章节来源**
- [rounds.rs:149-224](file://crates/cs2df/src/rounds.rs#L149-L224)

## build_rounds：从时间线到经济行与模型
`build_rounds` 是回合构建的最终装配器，接收六类输入，返回 `(Vec<Rolling Roun Row>, RoundModel)`。

### 函数签名与参数
- `round_starts: &[RoundMarkerRow]`
- `round_freeze_ends: &[RoundMarkerRow]`
- `round_ends: &[RoundMarkerRow]`
- `round_side_samples: &[SideSampleRow]`
- `player_info: &[PlayerInfoRow]`
- `team_map: &HashMap<u64, TeamKey>`

返回元组左半部分是 `out`，右半部分是 `RoundModel::new(windows, side_map)`。

### 装配流程
1. 初始化两个累积计分 `team_a_score`、`team_b_score` 与空输出、`side_map`、`windows`。
2. 调用 `resolve_round_attempts` 得到按局号有序的回合尝试。
3. 遍历每个尝试：
   - 计算该局的队伍阵营：调用 `sides_for_round`，并把结果写入 `side_map[(n, TeamKey::TeamA)]` 与 `[(n, TeamKey::TeamB)]`。
   - 根据 winner_side 决定 `winner_team_key`。
   - 仅当 `window.start_tick > 0 && fz_tick > 0` 时才追加一行 `RoundRow`。
   - `team_a_score_before` / `team_b_score_before` 表示该回合开始前两队的已有比分，因此 `RoundRow` 的追加顺序决定了分数累计语义。
   - 把 `window` 推入 `windows`。
   - 更新对应队伍的累计计分。
4. 返回 `(out, RoundModel::new(windows, side_map))`。

### 输出字段的 JSON 命名
`RoundRow` 标注了 `#[serde(rename_all = "camelCase")]`，因此：

| 字段 | camelCase 名称 |
| --- | --- |
| `round_number` | `roundNumber` |
| `start_tick` | `startTick` |
| `freeze_end_tick` | `freezeEndTick` |
| `end_tick` | `endTick` |
| `team_a_side` | `teamASide` |
| `team_b_side` | `teamBSide` |
| `team_a_score_before` | `teamAScoreBefore` |
| `team_b_score_before` | `teamBScoreBefore` |
| `team_a_economy` | `teamAEconomy` |
| `team_b_economy` | `teamBEconomy` |
| `winner_team_key` | `winnerTeamKey` |
| `winner_side` | `winnerSide` |
| `end_reason` | `endReason` |

### economy 取值策略
当前实现将所有回合的行经济类型设为 `EconomyType::Semi`。真正细粒度的队伍经济由 `package.rs` 中的 `build_economies` 在外部流水线另行构建；这里的 `team_a_economy` / `team_b_economy` 是占位语义，供下游 schema 保持稳定性。

**章节来源**
- [rounds.rs:226-281](file://crates/cs2df/src/rounds.rs#L226-L281)
- [enums.rs:114-132](file://crates/cs2df/src/enums.rs#L114-L132)

### package.rs 中的消费方式
`package.rs` 在包构建阶段调用 `build_rounds`，拿到 `rounds` 与 `round_model` 后依次构建击杀、炸弹、投掷物、伤害、闪光盲视、枪械与射击统计。其中经济的构建也接收 `rounds`，用于把玩家级经济快照聚合到回合级。

```mermaid
sequenceDiagram
    participant Pkg as "package.rs"
    participant Rounds as "rounds.rs build_rounds"
    participant Resolve as "rounds.rs resolve_round_attempts"
    participant Events as "events.rs"
    participant Streams as "streams.rs"

    Pkg->>Rounds: "build_rounds(...)"
    Rounds->>Resolve: "resolve_round_attempts(starts, freeze, ends)"
    Resolve-->>Rounds: "Vec<Attempt>"
    Rounds->>Rounds: "sides_for_round(...) 生成 RoundRow 与 windows"
    Rounds-->>Pkg: "(Vec<RoundRow>, RoundModel)"
    Pkg->>Events: "build_kills/damages/weapons/blinds 使用 RoundModel"
    Pkg->>Streams: "流式回放使用 RoundModel"
```

**图表来源**
- [package.rs:235-307](file://crates/cs2df/src/package.rs#L235-L307)
- [rounds.rs:226-281](file://crates/cs2df/src/rounds.rs#L226-L281)

**章节来源**
- [package.rs:22-235](file://crates/cs2df/src/package.rs#L22-L235)
- [package.rs:235-307](file://crates/cs2df/src/package.rs#L235-L307)

## 队伍阵营确定逻辑
队伍阵营有两种来源：优先从采样数据推断，否则按 CS2 默认换边规则回退。

### sampled_side_for_round
1. 以 `freeze_end_tick + 16` 作为期望采样 tick；当该值 ≤ 16 时改用 `total_rounds_played + 1 == round_number` 的历史回退匹配。
2. 对每个 `SideSampleRow`：
   - tick 校验失败则跳过。
   - SteamID 必须通过 `valid_sid64`。
   - 必须在 `team_map` 中存在。
   - `team_num` 只接受 2(T) 或 3(CT)。
3. 分别累加 TeamA/T、TeamA/CT、TeamB/T、TeamB/CT 计数。
4. 通过 `majority_side` 决定每队阵营：平票返回 `None`；否则取 T 或 CT。
5. 主决策顺序为：双方都能定且不同 → 一方能定另一队反向 → 都不行 → `None`。

### sides_for_round 的回退规则
- 若有明确采样结果，直接返回。
- 否则调用 `starting_side_by_team(player_info, team_map)` 得到初始阵营。
- 第 1~12 局使用初始阵营。
- 第 13~24 局交换两侧。
- 第 25 局起按 `(round_number - 25) / 3` 的 block 奇偶决定，奇偶交替以保证加时赛换边对称性。

**章节来源**
- [rounds.rs:284-361](file://crates/cs2df/src/rounds.rs#L284-L361)
- [rounds.rs:363-402](file://crates/cs2df/src/rounds.rs#L363-L402)

## 跨模块依赖关系
`rounds.rs` 被多个下游模块引用，主要依赖方向如下：

```mermaid
graph LR
    Rounds["rounds.rs"] --> Enums["enums.rs"]
    Parse["parse.rs"] --> Rounds
    Package["package.rs"] --> Rounds
    Events["events.rs"] --> Rounds
    Streams["streams.rs"] --> Rounds
```

**图表来源**
- [rounds.rs:1-4](file://crates/cs2df/src/rounds.rs#L1-L4)
- [events.rs:9](file://crates/cs2df/src/events.rs#L9)
- [streams.rs:7](file://crates/cs2df/src/streams.rs#L7)
- [package.rs:22](file://crates/cs2df/src/package.rs#L22)
- [parse.rs:27](file://crates/cs2df/src/parse.rs#L27)

`valid_sid64` 还被 `events.rs` 复用，说明它是全仓的 SteamID 安全解析入口。

**章节来源**
- [events.rs:98-118](file://crates/cs2df/src/events.rs#L98-L118)
- [rounds.rs:140-147](file://crates/cs2df/src/rounds.rs#L140-L147)

## 性能考量
- `resolve_round_attempts` 先将三类标记合并为一个向量，再排序。时间复杂度为 `O(n log n)`，空间为三者之和。由于 Demo 回合数通常远小于事件数，这个代价可以接受。
- `RoundModel::new` 中 `by_round`、`event_end_by_round` 均使用 `with_capacity` 预分配窗口长度，避免扩容开销。
- `sorted_starts` 提供 `partition_point` 二分查找，把 `round_for_tick` 的对数级查找与 O(1) 边界比较组合，适合高频事件归类。
- `BTreeMap<i64, ...>` 用于 `completed`，保证按局号有序，以便 `rolled_back` 的批量清除稳定。
- 阵营判定中的计数使用原生 usize，避免装箱；`player_info` 与 `round_side_samples` 都是借用迭代，不复制数据。

**章节来源**
- [rounds.rs:52-79](file://crates/cs2df/src/rounds.rs#L52-L79)
- [rounds.rs:149-224](file://crates/cs2df/src/rounds.rs#L149-L224)
- [rounds.rs:284-361](file://crates/cs2df/src/rounds.rs#L284-L361)

## 故障排查指南

### tick 为 0 的标记被过滤
解析时只对 `tick > 0` 的记录加入 `markers`。因此 tick 为零或负的 start/freeze_end 不会被纳入状态机，也就不会产生 `RoundWindow`。排查时应确认上游 Demo 事件是否确实产生了正 tick；若只有零值 tick，则不会有回合窗口产生。

**章节来源**
- [rounds.rs:154-173](file://crates/cs2df/src/rounds.rs#L154-L173)

### total_rounds_played 溢出保护
`round_for_event` 在 `tick <= 0` 时使用 `total_rounds_played + 1`。若 `total_rounds_played` 接近 `i64::MAX`，加法会溢出。此外，回退值不大于 0 时会返回 `None`，因此极端情况下事件会被丢弃而不是错误归属。对于超大时长 demo，建议在上游确保 `total_rounds_played` 符合正常范围。

**章节来源**
- [rounds.rs:105-119](file://crates/cs2df/src/rounds.rs#L105-L119)

### negative tick 的事件归属异常
负 tick 事件不会落入任何正 start 窗口，会回退到 `total_rounds_played + 1`。这适用于“回合刚开始的冻结期”语义；但如果下游希望这些事件归属到上一局，就需要调整回退策略或提前修正事件 tick。排查时可打印 `round_for_event` 的 `tick` 与 `total_rounds_played` 来验证。

**章节来源**
- [rounds.rs:105-119](file://crates/cs2df/src/rounds.rs#L105-L119)
- [events.rs:249-250](file://crates/cs2df/src/events.rs#L249-L250)

### 后续 start 覆盖未完成的 round
`resolve_round_attempts` 在收到新的 start 时，会把所有 `n >= number` 的已完成、未完成记录和 freeze 全部撤销。这意味着：当 demo 出现 restart、replay 跳跃或时间线回退时，旧回合记录会被自动丢弃。若观察到回合“突然消失”，通常是撤销语义生效的结果，不是 bug。

**章节来源**
- [rounds.rs:193-206](file://crates/cs2df/src/rounds.rs#L193-L206)

### 冻结结束缺失时的 end_tick 取值
当 end 早于 freeze 时，该 end 会被直接跳过。若整局都没有合法的 freeze_end，则 `fz_tick == 0`，进而导致 `build_rounds` 中的 `if window.start_tick > 0 && fz_tick > 0` 条件不成立，整局不会输出 `RoundRow`。这是防止不完整回合污染产出的设计；排查时应检查对应回合的 freeze 标记是否存在且为正 tick。

**章节来源**
- [rounds.rs:200-220](file://crates/cs2df/src/rounds.rs#L200-L220)
- [rounds.rs:250-278](file://crates/cs2df/src/rounds.rs#L250-L278)

### 回合结束后产生的 event 归属
`RoundModel.event_end_by_round` 使用 `next_start - 1` 或 `end_tick` 作为归属上限。因此回合结束后、下一条 start 之前的事件会归属上一条回合。若出现“结束后的死亡被记入上一局”的现象，这正是预期行为；若不希望如此，需要在上游对事件 tick 进行后向裁剪。

**章节来源**
- [rounds.rs:52-79](file://crates/cs2df/src/rounds.rs#L52-L79)

### valid_sid64 数值范围校验
`valid_sid64` 要求值落在区间 `[10_000_000_000_000_000, 100_000_000_000_000_000)`。不在该区间的值会返回 `None`，从而让对应玩家不参与阵营多数决。跨模块共享的原因是 SteamID 在不同环节可能被填充为无效值；统一集中在此处校验可降低各处的防御成本。

**章节来源**
- [rounds.rs:140-147](file://crates/cs2df/src/rounds.rs#L140-L147)
- [events.rs:114-118](file://crates/cs2df/src/events.rs#L114-L118)

## 总结
`rounds.rs` 实现了从三类原子标记到可用回合时间线的完整重建：

- 数据结构方面，`RoundMarkerRow`、`SideSampleRow`、`PlayerInfoRow`、`RoundWindow`、`RoundModel`、`RoundRow` 分别承担原始标记、采样身份、玩家清单、时间窗、查询索引与序列化输出职责。
- 构造过程通过排序、双源 next_start 求最小、`end_tick` 回退、`event_end_by_round` 建表，把归属问题降维为 O(1) 查询。
- 解析算法用 `(tick, kind)` 排序统一三路标记，并用 `HashMap`/`BTreeMap` 维护 start、freeze、completed 三元状态，支持 start 撤销与非法 early end 抑制。
- 最终输出通过 `sides_for_round` 优先采样、次要回退默认换边规则确定 T/CT 分配，并通过 `RoundRow` 的 camelCase 字段暴露给下游。

贡献者在扩展经济聚合、事件归属或 demo 重放兼容时，建议优先理解 `resolve_round_attempts` 的撤销语义与 `RoundModel` 的 `event_end_by_round` 边界，这两处是大多数异常行为的根源。