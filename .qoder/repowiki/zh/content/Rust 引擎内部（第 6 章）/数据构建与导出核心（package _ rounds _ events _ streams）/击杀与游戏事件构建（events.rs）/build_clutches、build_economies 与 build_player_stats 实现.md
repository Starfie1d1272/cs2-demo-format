# build_clutches、build_economies 与 build_player_stats 实现

<cite>
**本文档引用的文件 **
- [events.rs](file://crates/cs2df/src/events.rs)
- [stats_tests.rs](file://crates/cs2df/tests/stats_tests.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构定位](#项目结构定位)
3. [核心数据结构与行类型](#核心数据结构与行类型)
4. [build_clutches：残局判定算法](#build_clutches残局判定算法)
5. [build_economies：经济分类与投票聚合](#build_economies经济分类与投票聚合)
6. [build_player_stats：派生指标聚合](#build_player_stats派生指标聚合)
7. [依赖关系分析](#依赖关系分析)
8. [性能特征与注意事项](#性能特征与注意事项)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 简介

本文件聚焦 `crates/cs2df/src/events.rs` 中的三个导出构建函数，它们负责把 CS2 演示解析出的原始事件转化为面向分析的统计行。需要特别关注的目标是：

1. `build_clutches`：在回合击杀序列中识别“单人存活对敌方多人”的 clutch 时刻，并统计后续击杀数。
2. `build_economies`：将玩家经济原始记录映射为个人经济行，再通过团队投票与规则强写确定每队每回合的团队经济类型。
3. `build_player_stats`：汇总击杀、辅助、爆弹、闪光、伤害、clutch 等事件，计算 34 个字段及若干归一化比例指标。

本文面向希望理解残局判定边界、经济分类决策优先级以及派生指标分母约定（以 `total_rounds.max(1)` 为分母）的贡献者，提供逐字段语义与测试断言含义。

## 项目结构定位

三个函数位于解析结果的后处理层，输入来自 `csgoproto`、`demoparser` 与前序构建阶段：

- `RoundModel` 与 `RoundRow` 提供 `freeze_end_tick`、`end_tick`、`team_a_side` / `team_b_side`、`winner_team_key` 等回合元数据。
- `PlayerDirectory` 维护按 `steam_id_num` 到切片索引的映射，以及 `steam_id_num → team_key` 查询。
- `ClutchRow`、`EconomyRawRow`、`EconomyRow`、`PlayerStatsRow` 是导出层的中间与最终行类型。
- `StatsAccum` 是每个玩家在增量阶段的内部累加结构，由 `StatsAccum::new(idx, total_rounds)` 构造。

```mermaid
graph TB
    Parse["演示与原始事件"] --> BuildClutches["build_clutches"]
    Parse --> BuildEconomies["build_economies"]
    Parse --> BuildStats["build_player_stats"]
    RoundModel["RoundModel 与 RoundRow"] --> BuildClutches
    RoundModel --> BuildEconomies
    RoundModel --> BuildStats
    PlayerDir["PlayerDirectory"] --> BuildClutches
    PlayerDir --> BuildEconomies
    PlayerDir --> BuildStats
    BuildClutches --> ClutchRows["ClutchRow 向量"]
    BuildEconomies --> EconomyRows["EconomyRow 向量<br/>并修改 rounds 队伍经济字段"]
    BuildStats --> StatsRows["PlayerStatsRow 向量"]
    ClutchRows --> BuildStats
```

**图示来源 **
- [events.rs:1070-1160](file://crates/cs2df/src/events.rs#L1070-L1160)
- [events.rs:1250-1530](file://crates/cs2df/src/events.rs#L1250-L1530)
- [events.rs:1650-2031](file://crates/cs2df/src/events.rs#L1650-L2031)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)

## 核心数据结构与行类型

### clutch 相关行

`ClutchRow` 表达一次被识别为 clutch 的时刻语义：

| 字段 | 类型 | 语义 |
|---|---|---|
| `round_number` | `i64` | clutch 触发时刻所属回合编号。 |
| `tick` | `i64` | 让己方仅剩一名存活者的那个死亡事件的 tick。 |
| `clutcher_index` | `usize` | 当时成为唯一存活者的玩家在该队内的索引。 |
| `opponent_count` | `usize` | 该时刻对方存活人数；正常情况通常 ≥ 1，OT 中可能大于 5。 |
| `won` | `bool` | 回合最终获胜队伍是否为该 clutch 所在队伍。 |
| `survived` | `bool` | clutch 玩家是否出现在本轮结束前的受害者集合之外。 |
| `kill_count` | `usize` | 当前时刻之后该玩家造成的对方击杀数，再执行 `min(5)`。 |

其中 `survived` 判断使用 `active_kills` 收集的全部受害者集合 `round_dead`，而不是遍历后的已死集合；因此它反映的是“本轮结束前谁曾经死去”。这一点在“赢了但最后死于爆炸物”的分支中表现明显。

### 经济相关行

`EconomyRawRow` 是解析阶段的单条记录：包含 `tick`、可选 `steamid`、本轮花费、当前装备价值、起始余额、护甲、头盔、拆包器与武器清单。`EconomyRow` 则是对每条有效记录的规范化输出：

| 字段 | 类型 | 语义 |
|---|---|---|
| `round_number` | `i64` | 通过 `freeze_tick_to_round.get(&r.tick).unwrap_or(0)` 落点得到的回合编号。 |
| `player_index` | `usize` | `players.idx(r.steamid)` 的切片索引；失败时记录丢弃。 |
| `start_money` | `i64` | 来源于 `start_balance`。 |
| `money_spent` | `i64` | 来源于 `cash_spent_this_round`。 |
| `equipment_value` | `i64` | 来源于 `current_equip_value`。 |
| `type` | `EconomyType` | 由 `economy_type(...)` 或强制逻辑写出。 |
| `has_armor` | `bool` | `armor > 0`。 |
| `has_helmet` | `bool` | 来自 `has_helmet`。 |
| `has_defuse_kit` | `bool` | 来自 `has_defuser`。 |
| `primary_weapon` | `Option<String>` | 由 `classify_inventory` 拆解的主武器。 |
| `secondary_weapon` | `Option<String>` | 由 `classify_inventory` 拆解的副武器。 |
| `grenade_count` | `usize` | `classify_inventory` 返回的手雷数量。 |
| `grenades` | `Vec<GrenadeType>` | `classify_inventory` 拆解出的手雷种类列表。 |

### 玩家统计行

`PlayerStatsRow` 共包含 34 个统计字段，可分为基础击杀死亡类、标记计数类、爆破操作类、对位数类、KAST 与闪光类、死亡拆分类，以及四个归一化比例字段：

| 字段组 | 字段名 | 主要用途 |
|---|---|---|
| 基础 | `player_index`、`rounds`、`kills`、`deaths`、`assists` | 玩家身份、回合总数、击杀、死亡、助攻。 |
| 伤害 | `damage_health`、`damage_armor`、`utility_damage` | 健康值伤害、护甲伤害、工具伤害。 |
| 标记击杀 | `headshot_count`、`no_scope_kill_count`、`wallbang_kill_count`、`collateral_kill_count` | 爆头、盲射、穿透、批量击杀。 |
| 交易 | `trade_kill_count`、`trade_death_count` | 是否附带交易标记。 |
| 回合内击杀数量档位 | `one_kill_count`、`two_kill_count`、`three_kill_count`、`four_kill_count`、`five_kill_count` | 同一回合对同一目标方向的击杀数分段。 |
| 爆破 | `bomb_plant_count`、`bomb_defuse_count` | 埋包与拆包。 |
| 对位 | `vs_one_*`、`vs_two_*`、`vs_three_*`、`vs_four_*`、`vs_five_*` 各 3 项 | clutch 的对方存活规模及胜负细分。 |
| KAST 与闪光 | `kast_rounds`、`flash_assist_count`、`enemy_flash_duration_seconds`、`team_flash_duration_seconds` | KAST 命中回合数与闪光时长。 |
| 死亡拆分 | `combat_death_count`、`bomb_death_count` | 玩家 vs 玩家死亡与自杀/环境死亡拆分。 |
| 归一化比例 | `adr`、`kast`、`average_utility_damage_per_round` | 以 `total_rounds.max(1)` 为分母并按指定小数位舍入。 |

`StatsAccum` 在 `new(idx, total_rounds)` 中一次性初始化全部 34 个字段为安全默认值，并额外持有 `rounds_with_kill`、`rounds_with_death`、`rounds_with_assist`、`rounds_traded` 四个回合集合，用于 KAST 合并计算。

**本节来源 **
- [events.rs:1085-1160](file://crates/cs2df/src/events.rs#L1085-L1160)
- [events.rs:1250-1340](file://crates/cs2df/src/events.rs#L1250-L1340)
- [events.rs:1547-1645](file://crates/cs2df/src/events.rs#L1547-L1645)
- [events.rs:1655-1765](file://crates/cs2df/src/events.rs#L1655-L1765)

## build_clutches：残局判定算法

### 输入契约

`build_clutches(kills, rounds, players)` 不直接读取 demo 时间线，而是接收：

1. 按回合分组后的 `KillRow` 列表；
2. `RoundRow` 列表，提供每回合的 `end_tick` 与 `winner_team_key`；
3. `PlayerDirectory`，提供 `team_of_index` 与 `idx` 查找。

函数对外输出 `Vec<ClutchRow>`，不修改 `rounds`。

### 关键预处理

算法先按 `round_number` 建立 `kills_by_round` 哈希表，并在进入回合循环后从原表移除该回合条目。对每个回合，它筛选所有 `tick <= round.end_tick` 的击杀，按 `tick` 排序，同时预计算本轮全部受害者集合 `round_dead`。

此外还预先将 `players.rows` 划分为 `team_a_players` 与 `team_b_players` 两个索引集合。这一划分基于 `PlayerRow.team_key` 而非 `KillRow` 中携带的队伍信息，因此要求调用方保证 `PlayerDirectory` 中的队伍标签与真实对位一致。

### 单次迭代状态

外层遍历每回合的 `active_kills`，内层维护一个逐步扩大的 `dead` 集合。对当前击杀 `(kill_pos, k)`：

1. 把 `k.victim_index` 加入 `dead`；
2. 重新计算 `a_alive`、`b_alive`；
3. 对两支队伍分别尝试 clutch 判定。

### 5vN 判定条件

对某支队伍要构成 clutch，必须满足：

- `own_alive.len() != 1` 时跳过，即己方仅有一名存活者；
- `opp_alive.is_empty()` 时跳过，即对手至少有一人存活；
- 已通过 `clutch_detected` 去重当前 `clutcher_index`，避免同一回合对同一防守者重复输出。

### `kill_count`、`opponent_count`、`won` 与 `survived`

| 计算项 | 实现方式 |
|---|---|
| `opponent_count` | 即当前时刻的 `opp_alive.len()`。 |
| `kill_count` | 取 `active_kills[kill_pos + 1..]` 中 killer 为该玩家且攻击者为敌方的击杀数，随后调用 `min(5)`。 |
| `won` | 比较 `rnd.winner_team_key == team_key`，表示该玩家所在的队伍最终赢得此局。 |
| `survived` | 判断 `!round_dead.contains(&idx)`，也就是该玩家在整轮中被击倒过与否。 |

`kill_count.min(5)` 的存在说明即使 clutcher 在本回合制造了更多击杀，报告上限也被限制为 5；这是为了把产出统一映射进后续 `vs_*_count` 的 1—5 区间，防止更大击杀序列继续向下扩展。

```mermaid
flowchart TD
    Start(["build_clutches 入口"]) --> GroupBy["按回合编号分组击杀"]
    GroupBy --> ForEachRound{"还有未处理回合？"}
    ForEachRound -->|否| End(["返回 ClutchRow 向量"])
    ForEachRound -->|是| FilterEnd["筛选 tick 不超过 end_tick 的击杀"]
    FilterEnd --> SortByTick["按 tick 升序排序"]
    SortByTick --> ComputeDead["计算本轮完整受害者集合"]
    ComputeDead --> IterateKill{"还有本轮待检查击杀？"}
    IterateKill -->|否| NextRound["进入下一回合"]
    IterateKill -->|是| AddToDead["把 victim 加入 dead 集合"]
    AddToDead --> AliveSets["计算双方存活玩家索引"]
    AliveSets --> TryTeamA{"己方存活恰为一且对方存活多于零？"}
    TryTeamA -->|否| IterateKill
    TryTeamA -->|是| CheckDedup{"该 clutcher_index 已在本回合检出？"}
    CheckDedup -->|是| IterateKill
    CheckDedup -->|否| CountAfter["统计 kill_pos 之后的自身击杀数"]
    CountAfter --> Clamp["kill_count = min(count, 5)"]
    Clamp --> PushRow["写入 ClutchRow"]
    PushRow --> IterateKill
    NextRound --> ForEachRound
```

**图示来源 **
- [events.rs:1090-1160](file://crates/cs2df/src/events.rs#L1090-L1160)

**本节来源 **
- [events.rs:1085-1160](file://crates/cs2df/src/events.rs#L1085-L1160)
- [stats_tests.rs:100-145](file://crates/cs2df/tests/stats_tests.rs#L100-L145)

### clutch 测试断言要点

`stats_tests.rs` 中的 `clutch_setup` 先产生三枚敌方击杀与三枚同 tick 附近的防守方清场击杀，再让 A 队在后续击杀 B 队成员。配合 `clutches_cover_won_lost_and_survived_died_quadrants`，测试覆盖以下组合：

1. 第 1 局：clutch 获胜且幸存。
2. 第 2 局：clutch 获胜，但 clutcher 之后死于爆炸物，此时 `survived` 应为假。
3. 第 3 局：clutch 发生时存活，但回合最终输掉。
4. 第 4 局：clutch 被剩余敌人终结。

测试也确认 `vs_*_won_count` 与 `vs_*_lost_count` 之和等于对应规模计数。

## build_economies：经济分类与投票聚合

### 常量与判定函数的优先级

`ECO_ORDER` 定义了五类经济的下标顺序：Pistol、Eco、Semi、Force、Full。这个顺序有两个含义：一是多数票平票时选择较小下标，即倾向低消费方向；二是作为空输入的降级兜底分支。

`economy_type(money_spent, start_money, equipment_value, round_number)` 严格按以下分支顺序求值：

1. 若 `is_pistol_round(round_number)`，返回 `Pistol`；
2. 若 `equipment_value >= 4000`，返回 `Full`；
3. 若 `money_spent < 1000` 且 `equipment_value < 1000`，返回 `Eco`；
4. 若 `start_money > 0` 且 `money_spent / start_money >= 0.80`，返回 `Force`；
5. 否则返回 `Semi`。

注意第二条在第三条之前：高装备价值会优先掩盖低花费，因此即使 `money_spent < 1000`，只要 `equipment_value ≥ 4000` 就会被归为 Full。

`is_pistol_round(round_number)` 只接受 1 和 13；`is_pistol_conversion_round(round_number, team_key, round_1_winner, round_13_winner)` 只在 2 号回合作战队为第 1 局胜者时生效，或在 14 号回合作战队为第 13 局胜者时生效。

### 多数表决算法

`team_economy_vote(types)` 的行为如下：

- 输入为空时返回 `Semi`；
- 用长度为 5 的计数器按 `ECO_ORDER` 位置累计每种经济类型的出现次数；
- 只计入存在于 `ECO_ORDER` 的类型，否则该项不计票；
- 取 `counts.iter().max()` 得到最高票数；
- 从小到大扫描 `counts`，首个达到最高票数的下标对应的 `ECO_ORDER[i]` 即为结果；
- 若 `counts` 全空，回退为 `Semi`。

由于扫描顺序由低到高，平票自然偏向 Pistol、Eco、Semi、Force、Full 中排在前面的低消费分类。

### 第一阶段：逐条归类到冻结结束时刻

`build_economies` 的第一个阶段遍历 `economy_raw`：

1. 用 `round_model.windows` 构建 `freeze_tick_to_round`，把每个回合的 `freeze_end_tick` 映射到 `round_number`；
2. 用 `freeze_tick_to_round.get(&r.tick).unwrap_or(0)` 找到记录归属；
3. 若结果 ≤ 0，直接 `continue`；
4. 用 `players.idx(r.steamid)` 查找玩家索引，找不到则丢弃该条；
5. 通过 `players.team_of_index(idx)` 得到队伍键；
6. 若 `round_model.side_map` 不含 `(n, key)`，丢弃该条；
7. 用 `economy_type(...)` 计算个人经济类型；
8. 用 `classify_inventory(&r.inventory)` 拆解主副武器与手雷；
9. 立即推入 `out` 得到 `EconomyRow`；
10. 把 `eco_type` 追加到 `team_round_types[(round_number, team_key)]`。

需要注意：第一阶段已经写入个人 `EconomyRow.eco_type`，第二阶段不会改动这些行的 `eco_type`，只改写 `rounds` 的 `team_a_economy` 与 `team_b_economy`。这是一个容易混淆的关键行为。

### 第二阶段：回合级团队经济与 pistol 强制覆盖

第二阶段遍历可变的 `rounds`：

1. 若回合号为 1 或 13，强制把两队的经济设为 `Pistol`，然后 `continue`；
2. 否则对 TeamA：
   - 若是 pistol conversion round，设置 `team_a_economy = Full`；
   - 否则从 `team_round_types` 取出该队该回合的 `types` 向量，传入 `team_economy_vote`。
3. 再对 TeamB 做相同分支。

因此，conversion round 只影响该队，另一队仍保持其投票结果。这也解释了测试 `pistol_conversion_overrides_team_votes_but_keeps_player_types`：虽然第二轮的 TeamA 被强写为 Full，第一号玩家的 `EconomyRow.eco_type` 仍是半起。

```mermaid
flowchart TD
    Start(["build_economies 入口"]) --> FreezeMap["构建 freeze_tick_to_round"]
    FreezeMap --> RawLoop{"还有经济原始记录？"}
    RawLoop -->|是| MapRound["freeze_tick_to_round 查找回合"]
    MapRound --> RoundOK{"回合编号大于零？"}
    RoundOK -->|否| RawLoop
    RoundOK --> FindPlayer["players.idx 查找玩家"]
    FindPlayer --> PlayerOK{"找到玩家？"}
    PlayerOK -->|否| RawLoop
    PlayerOK --> SideCheck{"side_map 存在该队对该回合侧向？"}
    SideCheck -->|否| RawLoop
    SideCheck --> Classify["economy_type 与 classify_inventory"]
    Classify --> WriteRow["写入 EconomyRow"]
    WriteRow --> VotePush["记录 team_round_types"]
    VotePush --> RawLoop
    RawLoop -->|否| ProcessRounds["遍历 rounds 写入队伍经济"]
    ProcessRounds --> PistolCheck{"是第 1 或 13 局？"}
    PistolCheck -->|是| ForcePistol["两队均设为 Pistol"]
    PistolCheck -->|否| ConvCheck{"是 pistol conversion round？"}
    ConvCheck -->|是| ForceFull["队伍设为 Full"]
    ConvCheck -->|否| VoteUse["用 team_economy_vote 投票结果"]
    ForcePistol --> NextRound["处理下一回合"]
    ForceFull --> NextRound
    VoteUse --> NextRound
    NextRound --> End(["返回 EconomyRow 向量"])
```

**图示来源 **
- [events.rs:1250-1530](file://crates/cs2df/src/events.rs#L1250-L1530)

### 回合 9 与 27 的预期行为

`complete_samples_keep_team_votes_in_regulation_and_overtime` 创建回合 9、10、25、26、27，但没有为 9 和 27 生成任何 `economy_raw`。第一阶段对这两回合的调用会产生 `round_number == 0`，进而 `if n <= 0 { continue }`，所以：

- 10、25、26 号回合获得完整的 `EconomyRow` 输出；
- 9、27 号回合没有任何 `EconomyRow` 输出，断言 `economy_rows.iter().all(|row| !matches!(row.round_number, 9 | 27))` 成立；
- 9 号和 27 号的团队经济未被 `team_round_types` 更新；
- 第二阶段的回合没有完成队伍侧向映射时的 `side_map` 校验，因此这两回合仍保持构造时的 `Semi`。

这个用例最重要的语义是：缺少样本的常规赛与加时首局不应污染团队投票结果，也不应被误写成其他经济分类。

### 转换局的“覆盖但不替换”语义

测试 `pistol_conversion_overrides_team_votes_but_keeps_player_types` 要求：

1. 第 2 局 TeamA 的经济必须是 `Full`；
2. 第 14 局 TeamB 的经济必须是 `Full`；
3. 第 2 局玩家 0 的个人 `EconomyRow.type` 仍为 `Semi`；
4. 第 14 局玩家 5 的个人 `EconomyRow.type` 仍为 `Semi`；
5. 总共仍只有 4 行 `EconomyRow`。

这验证了两点：强制逻辑只写 `RoundRow.team_*_economy`，不回填已有 `EconomyRow`；conversion round 只影响自己一方，另一方仍走投票。

**本节来源 **
- [events.rs:1340-1530](file://crates/cs2df/src/events.rs#L1340-L1530)
- [events.rs:1800-1975](file://crates/cs2df/src/events.rs#L1800-L1975)

## build_player_stats：派生指标聚合

### 参数与初始化

`build_player_stats` 接收：

- `bomb_events`：埋包与拆包事件；
- `players`：玩家目录；
- `round_model`：回合模型，用于回合归属判断与侧向查询；
- `rounds`：用于计算 `total_rounds` 与参与 KAST 全集集合；
- `kills`：击杀流；
- `blinds`：闪光遮蔽；
- `damages`：伤害明细；
- `clutches`：由 `build_clutches` 产出的 clutch 行。

第一步取 `total_rounds = rounds.len()`，然后用 `0..players.rows.len()` 为每位玩家初始化 `StatsAccum::new(i, total_rounds)`。这个 `total_rounds` 会被写入每个 `PlayerStatsRow.rounds`，也是后续三个比例字段的分母基量。

### 击杀分类与基础字段

函数定义 `is_player_kill`，条件是 `killer_index.is_some_and(|ki| ki != victim_index)`；而 `is_enemy_kill` 在此基础上进一步要求 `killer_index` 与 `victim_index` 属于不同队伍。

对于每次击杀：

- `deaths += 1`，并把 `round_number` 加入 `rounds_with_death`；
- 若 `is_player_kill`，则 `combat_death_count += 1`；
- 否则 `bomb_death_count += 1`；
- 若为敌方击杀，则 attacker 的 `kills += 1`、`rounds_with_kill.insert(n)`；
- 爆头增加 `headshot_count`；
- 无瞄标志增加 `no_scope_kill_count`；
- `penetrated_objects != 0` 时增加 `wallbang_kill_count`；
- 用 `(killer_index, round_number)` 累计 `kills_per_round`，供后面的 1v1 至 5v5 档统计使用。

### 辅助与交易标记

- 当 `k.trade_kill` 为真且 `killer_index` 存在时，attacker 的 `trade_kill_count += 1`；
- 当 `k.trade_death` 为真时，victim 的 `trade_death_count += 1`，并将 `rounds_with_death` 之外的 `rounds_traded.insert(n)`；
- 若 `is_player_kill` 且存在 `assister_index`，则 `assists += 1`，`rounds_with_assist.insert(n)`；
- 若 `flash_assist` 为真且 `flash_assister_index` 存在，则对应玩家 `flash_assist_count += 1`。

这里的关键点是：自杀和炸包死亡虽然仍记 `deaths`，但由于 `is_player_kill` 为假，不会增加任何 `assists` 或 `flash_assist_count`。测试 `suicide_and_environment_deaths_isolate_first_death_and_assists` 显式断言了 `first_death_count` 与 `assists` 不会被污染。

### 批量击杀：`collateral_kill_count`

第二阶段用 `(killer_index, tick)` 累计 enemy kill 数量。如果某一 tick 内同一攻击者造成的对方击杀数 ≥ 2，就把该 tick 的全部数量加到 `collateral_kill_count`。

这意味着 `collateral_kill_count` 是按 tick 维度统计“同一时刻发生的多个敌方击杀”，而不是按整个回合计数。测试 `team_kills_do_not_count_for_attacker_but_still_count_as_deaths` 中，第 100 tick 处有两个敌方击杀，因此断言值为 2，且总 `kills` 为 3，包含 1 个队友击杀在内。

### 回合内击杀档位

`kills_per_round` 的值为玩家在同一回合内击杀的敌方次数。按照 1、2、3、4、≥5 的 match arm 写入对应的 `one_kill_count` 至 `five_kill_count`。

### 爆弹事件

仅处理 `BombEventKind::Planted` 与 `BombEventKind::Defused`。若事件能被 `round_model.round_for_event(tick, total_rounds_played)` 成功映射到 `round_model.has_round(n)` 的真实回合，则对 `r.user_steamid` 查表并增加 `bomb_plant_count` 或 `bomb_defuse_count`。这一层避免了把回放元数据或未知回合的事件错误计入玩家统计。

### 首杀与首死

先把全部 `KillRow` 按 `tick` 升序排序，再用两个哈希表记录：

- 每回合第一个 enemy kill 的 `killer_index`；
- 每回合第一个击杀事件的 `victim_index`。

前者对应 `first_kill_count`，后者对应 `first_death_count`。由于遍历是按全局 tick 递增的顺序进行，并使用 `or_insert` 保留首次命中，因此相同 tick 内的击杀取决于迭代顺序；这是评估稳定性时需要留意的一点。

注意 `first_death_count` 的初始插入使用的是整个击杀流的第一个 victim，而不仅仅是 enemy kill。不过测试 `suicide_and_environment_deaths_isolate_first_death_and_assists` 期望玩家 9 的首死为 0，因为实际样例中玩家 9 先自杀、再炸死，而玩家 5 是首轮首个敌方 victim。

### 伤害与工具伤害

`damages` 遍历中忽略三种情况：

- `attacker_index` 不存在；
- `atk == victim_index`；
- `players.team_of_index(atk) == players.team_of_index(d,victam_index)`。

符合条件的非友军伤害才会累计到 `damage_health` 与 `damage_armor`。

工具伤害只统计四种武器：`hegrenade`、`inferno`、`molotov`、`incendiary`，并且只累加 `health_damage`，不累加护甲伤害。

### KAST 判定集合

KAST 的基数集是所有 `round_number` 的唯一集合。对每个回合，如果下列任一条件为真，就加入 `kast`：

- `rounds_with_kill.contains(&rn)`；
- `rounds_with_assist.contains(&rn)`；
- `!rounds_with_death.contains(&rn)`；
- `rounds_traded.contains(&rn)`。

也就是说，KAST 可以等价理解为“有击杀 OR 有助攻 OR 未死亡 OR 交易死亡”。`rounds_traded` 中的回合即使该玩家确实死亡，也会被宽松地算作 KAST 的一部分，这正是文档提示中的宽松偏差来源。

### clutch 到对位统计

对每个 `ClutchRow`，取 `c.opponent_count.min(5)`：

- 1 对应 `vs_one_count`、`vs_one_won_count`、`vs_one_lost_count`；
- 2 对应 `vs_two_*`；
- 3 对应 `vs_three_*`；
- 4 对应 `vs_four_*`；
- 5 对应 `vs_five_*`；
- 其余值直接丢弃。

`won` 决定胜/负子计数；失败或不满足任一分片时，只增加主计数而不增加胜负子字段。这就是 OT 中可能出现 `opponent_count > 5` 时这些 clutch 不被计入任何 `vs_*` 的原因。

### 归一化指标与分母约定

三段最后统一除以 `denom = total_rounds.max(1) as f64`：

| 字段 | 分子 | 分母 | 小数位 |
|---|---|---|---|
| `adr` | `damage_health` | `total_rounds.max(1)` | 2 |
| `kast` | `kast_rounds / denom × 100` | `total_rounds.max(1)`，再乘 100 | 3 |
| `average_utility_damage_per_round` | `utility_damage` | `total_rounds.max(1)` | 2 |
| `enemy_flash_duration_seconds` | 累计时长 | 不除，仅舍入 | 3 |
| `team_flash_duration_seconds` | 累计时长 | 不除，仅舍入 | 3 |

舍入统一通过 `round_f64(v, decimals)`，它对非有限浮点数返回 `0.0`，从而避免 NaN 或 Infinity 流入输出。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Builder as "build_player_stats"
    participant Stats as "StatsAccum 向量"
    participant Kills as "击杀流"
    participant Damage as "伤害流"
    participant Bomb as "爆弹事件"
    participant Model as "RoundModel"
    participant Clutches as "ClutchRow 向量"

    Caller->>Builder: "传入全部事件与回合"
    Builder->>Stats: "为每个玩家构造 StatsAccum::new"
    Builder->>Stats: "累积 deaths、combat/bomb 死亡、kill/assist"
    Builder->>Kills: "按 (killer_index, tick) 累计批量击杀"
    Builder->>Kills: "按全局 tick 排序并提取 first kills/deaths"
    Builder->>Kills: "按 (killer_index, round_number) 计算档位"
    Builder->>Damage: "累计 health/armour/utility 伤害"
    Builder->>Bomb: "验证回合有效性后统计 plant/defuse"
    Model-->>Builder: "提供 has_round 与回合映射"
    Builder->>Clutches: "按 opponent_count.min(5) 分发 vs_* 计数"
    Builder->>Stats: "合并 rounds_with_* 集合并计算 KAST"
    Builder->>Stats: "ADR、KAST%、平均工具伤害按 max(total,1) 归一化"
    Stats-->>Caller: "PlayerStatsRow 向量"
```

**图示来源 **
- [events.rs:1765-2031](file://crates/cs2df/src/events.rs#L1765-L2031)

**本节来源 **
- [events.rs:1547-1760](file://crates/cs2df/src/events.rs#L1547-L1760)
- [events.rs:1765-2031](file://crates/cs2df/src/events.rs#L1765-L2031)
- [stats_tests.rs:1-100](file://crates/cs2df/tests/stats_tests.rs#L1-L100)

## 依赖关系分析

三个函数之间并非完全独立。`build_player_stats` 显式接收 `clutches` 参数，因此通常应在 `build_clutches` 之后调用，以保证 `vs_*_count` 正确填写。而 `build_economies` 则通过可变借用 `rounds` 直接改写队伍经济类型，其输入 `RoundModel` 与 `RoundRow` 来自回合解析阶段。

```mermaid
graph LR
    Demos["CS2 演示与原始事件"] --> KillRows["KillRow"]
    Demos --> EconRaw["EconomyRawRow"]
    Demos --> Damages["DamageRow"]
    Demos --> Blinds["BlindRow"]
    Demos --> BombEvents["BombRawEvent"]
    RoundModel["RoundModel 与 RoundRow"] --> Clutch["build_clutches"]
    RoundModel --> Eco["build_economies"]
    RoundModel --> Stats["build_player_stats"]
    PlayerDir["PlayerDirectory"] --> Clutch
    PlayerDir --> Eco
    PlayerDir --> Stats
    Clutch --> Stats
    Clutch --> ClutchOut["ClutchRow"]
    EconRaw --> Eco
    Eco --> RoundsMod["修改 RoundRow 队伍经济"]
    KillRows --> Stats
    Blinds --> Stats
    Damages --> Stats
    BombEvents --> Stats
    ClutchOut --> Stats
```

**图示来源 **
- [events.rs:1070-1160](file://crates/cs2df/src/events.rs#L1070-L1160)
- [events.rs:1250-1530](file://crates/cs2df/src/events.rs#L1250-L1530)
- [events.rs:1765-2031](file://crates/cs2df/src/events.rs#L1765-L2031)

## 性能特征与注意事项

| 组件 | 时间复杂度 | 空间与实现注意点 |
|---|---|---|
| `build_clutches` | 按每回合的击杀数线性扫描，`active_kills` 上子段过滤导致最坏接近平方；可用滑动窗口优化但会增加可读性成本。 | `kills_by_round`、`team_a_players`、`team_b_players`、`dead`、`round_dead`、`clutch_detected`。 |
| `build_economies` 第一阶段 | 与 `economy_raw` 长度线性相关。 | `freeze_tick_to_round`、`team_round_types`、`out`。 |
| `build_economies` 第二阶段 | 与 `rounds` 长度线性相关。 | 对每个回合最多读取两队的投票向量。 |
| `build_player_stats` 第一轮 | 与 `kills` 长度线性相关。 | `kills_per_round` 保存每个攻击者在每回合的击杀频数。 |
| `build_player_stats` 批量击杀 | 再遍历一次 `kills`。 | 使用 `(killer_index, tick)` 作为复合 key。 |
| 首杀首死 | 对 `kills` 做一次按 `tick` 排序。 | 最坏 `O(K log K)`，其中 `K` 为击杀数。 |
| 伤害与闪光 | 与 `damages`、`blinds` 长度线性相关。 | 不做排序，只做哈希查找。 |
| KAST | 对所有回合与玩家做一次枚举。 | `kast` 临时集合在每玩家重置。 |

整体上看，三个函数都避免在热路径上使用嵌套多层搜索。代价是在 `build_clutches` 中对 `kill_pos + 1..` 的 slice 迭代会产生多次遍历，这在长回合击杀流中值得单独关注。

另外，`round_f64` 会把非有限值转换为 `0.0`，因此 `total_rounds` 为 0 时 `denom = 1.0`，使 `adr`、`kast`、`average_utility_damage_per_round` 稳定为 `0.0`，不会出现除零。

## 常见问题排查

### clutch 在 OT 中 `opponent_count > 5`

当加时局防守方仍仅剩一人，而进攻方有多于五人时，`opp_alive.len()` 会超过 5。此时：

- `ClutchRow.opponent_count` 会如实大于 5；
- `ClutchRow.kill_count` 本身不受该分支限制，只受 `.min(5)` 控制；
- 但在 `build_player_stats` 中使用 `c.opponent_count.min(5)` 后，大于 5 的值会落入默认分支，不进 `vs_*_count`。

因此 OT clutch 仍会输出，但不贡献 `vs_one_*` 到 `vs_five_*` 系列指标。若下游 JSON schema 假定 clutch 一定对应某个 `vs_n` 区间，需要显式增加 `other_vs_count` 或放宽约束。

### 玩家不在 `PlayerDirectory` 中导致统计缺失

`PlayerDirectory::idx` 使用 `valid_sid64` 过滤非法 `steamId`，再通过 `index_by_sid` 查找；失败返回 `None`。这意味着：

- `build_economies` 中 `players.idx(r.steamid)` 返回 `None` 会丢弃整条经济原始记录，不会产生 `EconomyRow`；
- `build_player_stats` 中炸弹操作同样用 `players.idx(r.user_steamid)` 查找，失败即不统计。

如果某局统计看起来比预期稀疏，应首先检查 `PlayerDirectory` 是否包含该 `steam_id_num`。

### 经济投票平票时的默认选择

`team_economy_vote` 遇到空输入时返回 `Semi`，并用 `counts.iter().copied().max().unwrap_or(0)` 保护空计数。平票时按 `ECO_ORDER` 下标从小到大挑选，因此偏好低消费：

- Pistol < Eco < Semi < Force < Full；
- 平票不会落到 `Force` 或 `Full`，除非该类别拥有严格最大票数；
- 空队伍无样本时，团队经济由第二阶段的其他分支或默认值决定：若该回合不是 pistol 也不是 conversion round，`team_round_types` 中没有该键也不会执行 `else if let Some(types) = ...`，因此 `team_a_economy`、`team_b_economy` 保留构造时的初始值。

### KAST 统计因 traded 带来宽松偏差

只要 `rounds_traded` 含有某回合，该回合就会无条件计入 KAST，即使该玩家本局确实死亡。这对交易频繁的残局场景会使 KAST 偏高，属于有意放宽的近似策略。

### 经济强制覆盖不改变个人行

pistol 回合和 pistol conversion round 只会写 `RoundRow.team_*_economy`。因此：

- 第 1 和第 13 回合的两队 `team_*_economy` 必为 Pistol；
- 第 2 或 第 14 回合中获胜方队伍被强写为 Full；
- 对应的 `EconomyRow[type]` 仍由第一阶段 `economy_type` 决定；
- 如果没有对应队伍的原始记录，该行根本不会出现在 `EconomyRow` 输出中。

### 回合 9 与 27 无经济样本

这两个回合既没有 `economy_raw`，也没有在 `side_map` 中参与合法队伍侧向判断。因此第二阶段不会给它们设置新值，保持构造时的 `Semi`。若上游 `RoundRow` 默认值改变，这一测试结果也会随之变化。

### 自杀与环境死亡的副作用

`is_player_kill` 对 `killer_index == victim_index` 返回假，于是：

- `combat_death_count` 不增加；
- `bomb_death_count` 增加；
- 不会增加 `assists` 或 `flash_assist_count`；
- 不参与 `first_kill_count`，但仍可能作为 `first_death_count` 的最早 victim。

若业务逻辑期望“自杀不算战斗死亡”，此行为符合要求；若期望环境死亡进入 `combat_death_count`，则需要修改 `is_player_kill` 或新增区分分支。

## 结论

`build_clutches`、`build_economies` 与 `build_player_stats` 共同承担从事件到分析行的三次重要转化：

1. clutch 判定以“己方存活恰好一人且对方存活不止一人”为核心条件，并通过本轮结束后 `round_dead` 区分 won 与 survived，用 `kill_count.min(5)` 固定观测范围。
2. 经济分类采用明确的五条优先级分支；个人经济行在第一阶段写入，团队经济类型在第二阶段通过 `ECO_ORDER` 加权多数表决得出，并对 pistol 与 conversion round 进行定向强写；无样本回合不会污染默认值。
3. 玩家统计以 `total_rounds.max(1)` 为统一分母，先按事件源增量累积 34 个原始字段，再在最后统一归一化 KAST、ADR 与平均工具伤害。

贡献者在新增分支时应当优先同步四类内容：字段语义说明、`StatsAccum::new` 初始化、现有单元测试断言，以及下游 JSON schema 的取值约束。尤其要注意 clutch 在 OT 中的异常规模、玩家字典缺失导致的静默丢弃、经济投票平票的低消费偏好，以及 KAST 中 `traded` 带来的宽松假设。