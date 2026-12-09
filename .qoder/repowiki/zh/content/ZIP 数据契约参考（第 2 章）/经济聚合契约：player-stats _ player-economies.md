# 经济聚合契约：player-stats / player-economies

<cite>
**本文档引用的文件**
- [events.rs](file://crates/cs2df/src/events.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [package.rs](file://crates/cs2df/src/package.rs)
- [validate.rs](file://crates/cs2df/src/validate.rs)
- [stats_tests.rs](file://crates/cs2df/tests/stats_tests.rs)
- [playerStats.schema.json](file://spec/playerStats.schema.json)
- [playerEconomies.schema.json](file://spec/playerEconomies.schema.json)
- [rounds.schema.json](file://spec/rounds.schema.json)
- [match.schema.json](file://spec/match.schema.json)
- [test-parser.ts](file://scripts/test-parser.ts)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖分析](#依赖分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录](#附录)

## 引言

本章节聚焦「经济聚合契约」，即 CS2 Demo Format（cs2df）导出包中两个派生数据表的字段语义与生成规则：

- `playerStats` —— 每位选手跨回合的统计聚合行（`PlayerStatsRow`）。
- `playerEconomies` —— 每回合每位选手的经济快照行（`PlayerEconomyRow`）。

这两个表由解析后的原始事件（死亡、伤害、闪光弹、炸弹、夹击等）与回合模型（`RoundModel` / `RoundWindow`）组合而成。理解它们的字段计算公式、统计窗口以及与 `rounds.json` 的行级关系，是消费端准确使用数据的前提。

需要特别强调的是：**聚合结果在实现层面使用下划线命名的小写 Rust 字段（如 `damage_health`），但经过 serde 序列化后输出为 camelCase JSON 字段名（如 `damageHealth`）**；此外，部分字段（如 schema 中的 `adr`、`kast`、`averageUtilityDamagePerRound`）属于最终推导值，而 `stats_tests.rs` 测试文件中出现的内部追踪字段（如 `combat_death_count`、`collateral_kill_count`）属于实现细节，不一定全部存在于输出层契约中。本节会以 `schema/json` 声明与实际构建逻辑为依据进行说明。

## 项目结构

`playerStats` 与 `playerEconomies` 的生产链路涉及以下层次：

| 层级 | 职责 | 关键位置 |
| --- | --- | --- |
| 协议声明层 | 定义输出 JSON 的结构、类型与约束 | `spec/playerStats.schema.json`、`spec/playerEconomies.schema.json` |
| 枚举层 | 武器分类、经济类型、队伍侧别等基础枚举 | `crates/cs2df/src/enums.rs` |
| 回合建模层 | 从 `RoundRow[]` 构建 `RoundModel` / `RoundWindow`，决定事件归属回合与冻结期窗口 | `crates/cs2df/src/rounds.rs` |
| 事件聚合层 | 从死亡/伤害/闪光/炸弹/夹击事件构建击杀、击杀明细、统计行、经济行 | `crates/cs2df/src/events.rs` |
| 打包入口 | 将各表组装进匹配包，触发 `build_player_stats`、`build_player_economies` | `crates/cs2df/src/package.rs` |
| 校验层 | 运行时按 schema 验证产出，发现不一致时报告 | `crates/cs2df/src/validate.rs` |
| 测试层 | 断言 KAS T、first kill、trade、clutch、self/suicide death 等语义 | `crates/cs2df/tests/stats_tests.rs` |

```mermaid
graph TB
    subgraph "协议声明"
        S1["spec/playerStats.schema.json"]
        S2["spec/playerEconomies.schema.json"]
        S3["spec/rounds.schema.json"]
    end
    subgraph "枚举与基础类型"
        E["crates/cs2df/src/enums.rs"]
        R["crates/cs2df/src/rounds.rs"]
    end
    subgraph "聚合与构建"
        V["crates/cs2df/src/events.rs"]
        P["crates/cs2df/src/package.rs"]
        VA["crates/cs2df/src/validate.rs"]
    end
    subgraph "测试与脚本"
        T["crates/cs2df/tests/stats_tests.rs"]
        SP["scripts/test-parser.ts"]
    end
    S1 --> P
    S2 --> P
    S3 --> R
    E --> V
    R --> V
    R --> P
    P --> V
    P --> VA
    T --> V
    SP --> P
```

图表来源
- [package.rs:1-20](file://crates/cs2df/src/package.rs#L1-L20)
- [events.rs:1380-1760](file://crates/cs2df/src/events.rs#L1380-L1760)
- [rounds.rs:33-153](file://crates/cs2df/src/rounds.rs#L33-L153)
- [enums.rs:1-200](file://crates/cs2df/src/enums.rs#L1-L200)

## 核心组件

### PlayerStatsRow —— 选手统计聚合行

`PlayerStatsRow` 定义于 `events.rs`，并通过 `[serde(rename_all = "camelCase")]` 映射到 JSON。其字段可分为四类：

1. **身份与窗口**
   - `playerIndex`：选手在 `players.json` 中的序号（0 基）。它来源于 `StatsAccum::new(idx, total_rounds)` 初始化时的 `idx`。
   - `rounds`：该选手所属比赛中的有效回合总数，即 `rounds.json` 中 `RoundRow` 的长度。

2. **计数型指标（基于击杀/死亡/助攻/交易/炸弹/闪光）**
   - `kills`：对手击杀数（要求 `killer_index` 非空且命中敌方）。
   - `deaths`：所有死亡次数，含自身自杀与环境伤害导致的“炸弹死亡”计数分支。
   - `assists`：有效助攻数，仅在对己方造成玩家击杀的情形下累加。
   - `headshotCount` / `noScopeKillCount` / `wallbangKillCount` / `collateralKillCount`：头爆、盲狙、穿墙、团灭类击杀细分。
   - `firstKillCount` / `firstDeathCount`：回合首次击杀/首次死亡（按 tick 排序的第一条敌对记录）。
   - `tradeKillCount` / `tradeDeathCount`：补枪击杀与被补枪死亡，由 `annotate_trades` 回溯时间窗口判定。
   - `bombPlantCount` / `bombDefuseCount`：埋包/拆包次数，依据 `BombRawEvent.kind` 是否为 `Planted` / `Defused`。
   - `flashAssistCount`：闪光助攻次数（需 `flash_assist` 为真且助手指标有效）。
   - `oneKillCount` ~ `fiveKillCount`：单回合击杀数 1~≥5 的桶计数。
   - `vsOneCount` ~ `vsFiveCount` 及其 `_won_count` / `_lost_count`：1vN、2vN … 5vN 的夹击情境计数与胜负分支。
   - `combatDeathCount` / `bombDeathCount`：战斗死亡 vs 被炸弹击杀的分类（见下方 KAS T 窗口语义）。

3. **数值型衍生指标（最终以除法 + 四舍五入得出）**
   - `damageHealth`：对敌人造成的生命伤害累计；来源为 `DamageRow.health_damage` 的非零、非队友、非自伤筛选后的累加。
   - `damageArmor`：对敌人护甲伤害累计，来自 `DamageRow.armor_damage`。
   - `utilityDamage`：工具伤害（hegrenade / inferno / molotov / incendiary 类别）。
   - `enemyFlashDurationSeconds` / `teamFlashDurationSeconds`：敌方/友方闪光持续时间秒数，按队伍关系分桶累加。

4. **比率型派生指标**
   - `adr` = `damageHealth / rounds`，保留两位小数，等价于每回合平均伤害。
   - `kast` = (`kastRounds / rounds`) × 100，保留三位小数。其中 `kastRounds` 是满足以下任一条件的回合集合基数：

     ```
     有击杀  OR  有助攻  OR  未死亡  OR  在本回合发生补枪 (rounds_traded)
     ```

     因此当选手在某回合死亡但未参与击杀/助攻、也不存在补枪时，该回合不计入 KAS T。这是本契约中最重要的统计窗口规则之一。

   - `averageUtilityDamagePerRound` = `utilityDamage / rounds`，保留两位小数。

**重要说明**：schema 中声明了 `adr` / `kast` / `averageUtilityDamagePerRound` / ` KastRounds` 等字段；测试用例中引用了如 `combat_death_count`、`collateral_kill_count` 等内部计数字段用于断言中间状态。消费端应以 schema 声明为准，`combat_death_count` / `collateral_kill_count` 等行为应通过 `deaths` / `killCount` 与击杀明细表反推。

#### 统计窗口与 events.rs 构建逻辑对应

下表列出关键字段与其在 `build_player_stats` 中的赋值点：

| 字段 | 计算公式 / 判定 | 代码位置 |
| --- | --- | --- |
| `kills` | 对 `is_enemy_kill` 成立的击杀，`killer_index` 非空时 +1 | [events.rs:1520-1538](file://crates/cs2df/src/events.rs#L1520-L1538) |
| `deaths` | 每个 `KillRow` 对其 `victim_index` 累加 | [events.rs:1518-1522](file://crates/cs2df/src/events.rs#L1518-L1522) |
| `headshotCount` | 同一击杀 `k.headshot` 为真 | [events.rs:1532-1535](file://crates/cs2df/src/events.rs#L1532-L1535) |
| `noScopeKillCount` / `wallbangKillCount` | `k.no_scope` / `k.penetrated_objects != 0` | [events.rs:1536-1539](file://crates/cs2df/src/events.rs#L1536-L1539) |
| `combatDeathCount` / `bombDeathCount` | `is_player_kill` 分支为 combat，否则为 bomb | [events.rs:1524-1528](file://crates/cs2df/src/events.rs#L1524-L1528) |
| `assists` | `assister_index` 非空且击杀为玩家击杀 | [events.rs:1558-1563](file://crates/cs2df/src/events.rs#L1558-L1563) |
| `flashAssistCount` | `flash_assist` 为真且 `flash_assister_index` 有效 | [events.rs:1564-1567](file://crates/cs2df/src/events.rs#L1564-L1567) |
| `damageHealth` / `damageArmor` | 遍历 `DamageRow`，排除自伤/队友 | [events.rs:1643-1660](file://crates/cs2df/src/events.rs#L1643-L1660) |
| `utilityDamage` | 武器属 `hegrenade/inferno/molotov/incendiary` | [events.rs:1658-1662](file://crates/cs2df/src/events.rs#L1658-L1662) |
| `enemyFlashDurationSeconds` / `teamFlashDurationSeconds` | 依 `flasher_index` 与 `flashed_index` 队伍关系分桶 | [events.rs:1664-1671](file://crates/cs2df/src/events.rs#L1664-L1671) |
| `kast` / `kastRounds` | 条件合并集合求基数，再除以总回合数 | [events.rs:1674-1683](file://crates/cs2df/src/events.rs#L1674-L1683) |
| `vsOne..vsFive` 系列 | 依据 `ClutchRow.opponent_count.min(5)` 归桶 | [events.rs:1685-1731](file://crates/cs2df/src/events.rs#L1685-L1731) |
| `adr` / `kast` / `averageUtilityDamagePerRound` | `round_f64(value / denom, decimals)` | [events.rs:1734-1742](file://crates/cs2df/src/events.rs#L1734-L1742) |

#### KAS T 与 first kill / first death 的回合内时序

```mermaid
flowchart TD
    Start(["build_player_stats 开始"]) --> Init["为每名选手建 StatsAccum<br/>rows_with_kill / rows_with_death / rows_with_assist / rows_traded"]
    Init --> LoopKills["遍历 KillRow"]
    LoopKills --> IsEnemy{"是否对手击杀?"}
    IsEnemy -->|"否"| DeathOnly["victim deaths +1<br/>combat/bomb 分支"]
    IsEnemy -->|"是"| AccKill["killer kills+1<br/>插入 rounds_with_kill<br/>统计 headshot/no_scope/wallbang"]
    DeathOnly --> AssistCheck{"是否有辅助位?"}
    AccKill --> AssistCheck
    AssistCheck -->|"有"| AddAssist["assisters assists+1<br/>插入 rounds_with_assist"]
    AssistCheck -->|"无"| Collateral["收集同 tick 同击杀者数量"]
    Collateral --> BombEvents["累计埋包/拆包次数"]
    BombEvents --> FirstPass["排序 kills by tick<br/>记录首杀/首发命"]
    FirstPass --> Bucket["按 per-round kill count 归桶<br/>1/2/3/4/5+"]
    Bucket --> DamageBlind["累加伤害/工具伤害与闪光时长"]
    DamageBlind --> Kast["合并 KAS T 窗口并计算 kast"]
    Kast --> Clutches["按 opponent_count 归桶计分"]
    Clutches --> Derive["adr / kast / averageUtilityDamagePerRound"]
    Derive --> End(["返回 Vec<PlayerStatsRow>"])
```

图表来源
- [events.rs:1503-1742](file://crates/cs2df/src/events.rs#L1503-L1742)

**Section sources**
- [events.rs:1380-1760](file://crates/cs2df/src/events.rs#L1380-L1760)
- [playerStats.schema.json:1-290](file://spec/playerStats.schema.json#L1-L290)
- [validate.rs:642-665](file://crates/cs2df/src/validate.rs#L642-L665)
- [stats_tests.rs:70-170](file://crates/cs2df/tests/stats_tests.rs#L70-L170)

### PlayerEconomyRow —— 回合级个人经济快照

`PlayerEconomyRow` 描述某一回合开始时一名选手的经济状况，字段含义如下：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `roundNumber` | integer，≥ 1 | 回合编号，1 基 |
| `playerIndex` | integer，≥ 0 | 选手索引，与 `players.json` 对应 |
| `startMoney` | integer，≥ 0 | 本回合开始时的持有金钱 |
| `moneySpent` | integer，≥ 0 | 本回合已花费金额 |
| `equipmentValue` | integer，≥ 0 | 本回合结束时持有的装备总价值（含主副武器、防具、投掷物） |
| `type` | enum | 经济分类，取值 `pistol` / `eco` / `semi` / `force` / `full` |
| `hasArmor` | boolean | 是否携带护甲 |
| `hasHelmet` | boolean | 是否携带头盔 |
| `hasDefuseKit` | boolean | 是否携带拆包器 |
| `primaryWeapon` | string \| null | 主武器标准化名称（经 `normalize_weapon_name`） |
| `secondaryWeapon` | string \| null | 副武器标准化名称 |
| `grenadeCount` | integer，≥ 0 | 投掷物数量 |
| `grenades` | array of string | 投掷物列表，取自 `GrenadeType` 枚举 |

**注意**：`grenades` 在 schema 中以 `default: []` 提供默认值；若上游未能识别某条目，数组可能为空或只包含可识别项。`primaryWeapon` / `secondaryWeapon` 可为 `null`，表示当前无相应槽位物品。

#### type 与经济分类算法

`type` 的取值来源于 `EconomyType` 枚举，其在 `enums.rs` 中定义为带 `#[serde(rename_all = "lowercase")]` 的五个变体：

```rust
pub enum EconomyType {
    Pistol,
    Eco,
    Semi,
    Force,
    Full,
}
```

序列化为小写字母串，与 schema 中 `enum` 的五个取值严格对应。

#### 个人投票优先级与队伍投票优先级的合并规则

回合经济的归类首先基于 `rounds.json` 中每条 `RoundRow` 的 `team_a_economy` / `team_b_economy` 字段（两者均为 `EconomyType`）。这些值的填充发生在 `events.rs` 的子弹/投掷物购买处理分支中：

- 手枪局（第一回合及加时赛第一回合）强制设为 `Pistol`；
- 半起局（half-buy）场景直接标记为 `Full`；
- 其余情形调用 `team_economy_vote(types)`，根据该队玩家在回合内的 `EconomyType` 汇总投票。

`team_economy_vote` 的定义位于 `events.rs:1269`，其语义是“取多数票”，从而在多个玩家的购买行为分歧时得到队伍层面的统一标签。随后该值被写入对应队伍的 `team_*_economy`。

个人行最终的 `type` 则是该选手自身在该回合所属队伍的经济类型与其个人购买行为的综合：当队伍类型确定后，`PlayerEconomyRow.type` 反映该选手的实际配置落在哪个 bucket（pistol/eco/semi/force/full）。由于 `playerEconomies` 是“个人级”视图，相同 `roundNumber` 下不同 `playerIndex` 的 `type` 可以不同，这是本契约的关键设计点。

#### 手枪局到长枪局的转换语义

回合侧别在 `rounds.rs` 的窗口构建阶段切换：

- 前 13 个回合 CT 固定为一方、T 为另一方；
- 第 13 回合之后（加时）CT/T 互换。

这个切换同时影响：
- `team_a_side` / `team_b_side`；
- 胜负侧别 `winner_side` 的解释；
- 以及回合经济与手枪/长枪阶段的边界判断（`Pistol` 仅出现在真正的初始手枪局或加时起始回合）。

在 `stats_tests.rs` 中的 `economy_assignment_tests` 模块里，可以通过构造 `RoundRow` 与 `RoundWindow` 来验证这一切换行为。

```mermaid
flowchart TD
    RoundStart(["回合开始"]) --> SideCheck{"回合号 >= 13 ?"}
    SideCheck -->|"否"| KeepSide["保持初始侧别分配"]
    SideCheck -->|"是"| SwapSide["切换 CT/T 侧别"]
    KeepSide --> Vote["收集玩家购买类型"]
    SwapSide --> Vote
    Vote --> PistolCheck{"是否手枪局?"}
    PistolCheck -->|"是"| SetPistol["team_a_economy/team_b_economy = Pistol"]
    PistolCheck -->|"否"| HalfBuy{"是否半起/全起?"}
    HalfBuy -->|"是"| SetFull["设为 Full"]
    HalfBuy -->|"否"| VoteCall["team_economy_vote(types)"]
    SetPistol --> WriteRow["写入 RoundRow.team_*_economy"]
    SetFull --> WriteRow
    VoteCall --> WriteRow
    WriteRow --> PerPlayer["按个人物品清单生成 PlayerEconomyRow<br/>type 取决于个人实际装备落桶"]
```

图表来源
- [rounds.rs:33-153](file://crates/cs2df/src/rounds.rs#L33-L153)
- [events.rs:1269-1285](file://crates/cs2df/src/events.rs#L1269-L1285)

**Section sources**
- [playerEconomies.schema.json:1-100](file://spec/playerEconomies.schema.json#L1-L100)
- [enums.rs:1-200](file://crates/cs2df/src/enums.rs#L1-L200)
- [events.rs:1340-1380](file://crates/cs2df/src/events.rs#L1340-L1380)
- [rounds.rs:120-153](file://crates/cs2df/src/rounds.rs#L120-L153)

## 架构总览

从 demo 源文件到最终的 `playerStats` / `playerEconomies` JSON 的端到端流程如下：

```mermaid
sequenceDiagram
    participant CLI as "CLI / 外部调用方"
    participant Parse as "parse.rs 解析入口"
    participant Pass2 as "second_pass 事件采集"
    participant Events as "events.rs build_*"
    participant Rounds as "rounds.rs RoundModel"
    participant Package as "package.rs 打包"
    participant Validate as "validate.rs 校验"
    participant Output as "JSON 输出"

    CLI->>Parse: 读取 .dem 文件
    Parse->>Pass2: 启动二遍解析
    Pass2-->>Parse: rounds、kills、damages、blinds、clutches、bomb 事件
    Parse->>Rounds: RoundModel::new(windows, side_map)
    Rounds-->>Parse: window_for_round() 等查询
    Parse->>Events: build_kills / build_damages / annotate_trades
    Events-->>Parse: KillRow[] / DamageRow[]
    Parse->>Package: 构造 MatchRow
    Package->>Events: build_player_stats(...)
    Package->>Events: build_player_economies(...)
    Events-->>Package: PlayerStatsRow[] / PlayerEconomyRow[]
    Package->>Validate: validate_fixtures(...)
    Validate-->>Package: OK 或错误列表
    Package->>Output: 写出 JSON
```

图表来源
- [package.rs:18-30](file://crates/cs2df/src/package.rs#L18-L30)
- [events.rs:1503-1742](file://crates/cs2df/src/events.rs#L1503-L1742)
- [rounds.rs:45-82](file://crates/cs2df/src/rounds.rs#L45-L82)

## 详细组件分析

### 组件 A：PlayerStatsRow 的完整字段契约

下表把 schema 声明字段与实现中的字段一一对照，帮助消费端理解哪些字段是可承诺的接口。

| 契约字段（JSON 键） | 对应 Rust 字段 | 类型 | 计算来源 |
| --- | --- | --- | --- |
| `playerIndex` | `player_index` | integer | 构造 `StatsAccum::new` 的索引 |
| `rounds` | `rounds` | integer | `rounds.len()` |
| `kills` | `kills` | integer | 对敌方玩家击杀累加 |
| `deaths` | `deaths` | integer | 所有死亡事件 |
| `assists` | `assists` | integer | 有效助攻 |
| `damageHealth` | `damage_health` | integer | `DamageRow.health_damage` |
| `damageArmor` | `damage_armor` | integer | `DamageRow.armor_damage` |
| `adr` | `adr` | number | `damageHealth / rounds` |
| `utilityDamage` | `utility_damage` | integer | 工具有害伤害 |
| `averageUtilityDamagePerRound` | `average_utility_damage_per_round` | number | `utilityDamage / rounds` |
| `headshotCount` | `headshot_count` | integer | `headshot` |
| `firstKillCount` | `first_kill_count` | integer | 首杀归桶 |
| `firstDeathCount` | `first_death_count` | integer | 首发命归桶 |
| `tradeKillCount` | `trade_kill_count` | integer | 补枪击杀 |
| `tradeDeathCount` | `trade_death_count` | integer | 补枪死亡 |
| `kast` | `kast` | number | `kastRounds / rounds × 100` |
| `oneKillCount` | `one_kill_count` | integer | per-round kill count = 1 |
| `twoKillCount` | `two_kill_count` | integer | per-round kill count = 2 |
| `threeKillCount` | `three_kill_count` | integer | per-round kill count = 3 |
| `fourKillCount` | `four_kill_count` | integer | per-round kill count = 4 |
| `fiveKillCount` | `five_kill_count` | integer | per-round kill count ≥ 5 |
| `vsOneCount` / `vsTwoCount` … | `vs_one_count` … | integer | clutch `opponent_count` 归桶 |
| `vsOneWonCount` … / `vsFiveLostCount` … | 同上 | integer | clutch `won` 分支 |
| `bombPlantCount` | `bomb_plant_count` | integer | `BombEventKind::Planted` |
| `bombDefuseCount` | `bomb_defuse_count` | integer | `BombEventKind::Defused` |
| `wallbangKillCount` | `wallbang_kill_count` | integer | `penetrated_objects != 0` |
| `noScopeKillCount` | `no_scope_kill_count` | integer | `no_scope` |

**Section sources**
- [events.rs:1380-1435](file://crates/cs2df/src/events.rs#L1380-L1435)
- [events.rs:1503-1742](file://crates/cs2df/src/events.rs#L1503-L1742)
- [playerStats.schema.json:1-290](file://spec/playerStats.schema.json#L1-L290)

### 组件 B：PlayerEconomyRow 的完整字段契约

| 契约字段（JSON 键） | 类型 | 约束 / 说明 |
| --- | --- | --- |
| `roundNumber` | integer | minimum 1 |
| `playerIndex` | integer | minimum 0 |
| `startMoney` | integer | minimum 0 |
| `moneySpent` | integer | minimum 0 |
| `equipmentValue` | integer | minimum 0 |
| `type` | string enum | `pistol` / `eco` / `semi` / `force` / `full` |
| `hasArmor` | boolean | 必填 |
| `hasHelmet` | boolean | 必填 |
| `hasDefuseKit` | boolean | 必填 |
| `primaryWeapon` | string or null | 必填 |
| `secondaryWeapon` | string or null | 必填 |
| `grenadeCount` | integer | minimum 0，必填 |
| `grenades` | array of enum | 默认 `[]`，可选元素来自 `flashbang/smoke/molotov/incendiary/hegrenade/decoy` |

**Section sources**
- [playerEconomies.schema.json:1-100](file://spec/playerEconomies.schema.json#L1-L100)
- [enums.rs:1-200](file://crates/cs2df/src/enums.rs#L1-L200)

### 关键算法与数据流细节

#### 1) 回合归属窗口：`active_event_round_number`

`events.rs` 定义了 `active_event_round_number(round_model, tick, total_rounds_played)`，其作用是：

1. 通过 `round_model.round_for_event(tick, total_rounds_played)` 拿到候选回合号 n；
2. 校验 `round_model.has_round(n)`；
3. 取出 `window_for_round(n)`，检查 `tick` 是否在 `window.freeze_end_tick` 与 `event_end_tick(n)` 之间。

只有位于冻结期之后的事件中，才会计入该回合的击杀/伤害等统计。这保证了枪械买卖阶段产生的无关事件不会被错误归属到上一回合或下一回合。

#### 2) 补枪判定窗口：`annotate_trades`

补枪判定以 `6 * tickrate.max(1)` 作为退格窗口（ticks 量级）。对每次敌方击杀向左回溯，寻找同一回合内、时间差为正、且满足“被追打的受害者曾击杀过本轮首个对手、且攻击者与回溯对象的受害者为同队”的条件，从而标注 `trade_kill` / `trade_death`。这对 `tradeKillCount` / `tradeDeathCount` 与 KAS T 窗口都至关重要。

#### 3) 团队经济投票：`team_economy_vote`

定义于 `events.rs:1269`，接收 `&[EconomyType]` 切片（该回合各玩家的购买类型），返回一个 `EconomyType`。其语义是取多数票，用以消解队员间购买策略分歧带来的歧义，最终写入 `team_a_economy` / `team_b_economy`。

#### 4) 武器名称规范化：`normalize_weapon_name`

位于 `enums.rs`，负责把引擎产出的显示名称标准化为可比较标识：

- 去除 `weapon_` 前缀；
- 对常见武器做显式映射（如 `glock-18` → `glock`、`ak-47` → `ak47`、`m4a4` → `m4a1`、`m4a1-s` → `m4a1_silencer`）；
- 对数字字符串、`nan`/`none`/`null` 等返回 `None`；
- 失败回退到“首字符为字母、后续仅含字母/数字/下划线”的拼接形式。

这对 `PrimaryWeapon` / `SecondaryWeapon` 与伤害表中的 `weapon` 字段一致性至关重要。

**Section sources**
- [events.rs:230-260](file://crates/cs2df/src/events.rs#L230-L260)
- [events.rs:260-340](file://crates/cs2df/src/events.rs#L260-L340)
- [events.rs:1269-1285](file://crates/cs2df/src/events.rs#L1269-L1285)
- [enums.rs:220-334](file://crates/cs2df/src/enums.rs#L220-L334)

## 依赖分析

### 组件耦合关系

```mermaid
classDiagram
    class PlayerStatsRow {
        +usize player_index
        +usize rounds
        +usize kills
        +usize deaths
        +usize assists
        +i64 damage_health
        +i64 damage_armor
        +i64 utility_damage
        +usize headshot_count
        +usize first_kill_count
        +usize first_death_count
        +usize trade_kill_count
        +usize trade_death_count
        +usize no_scope_kill_count
        +usize wallbang_kill_count
        +usize collateral_kill_count
        +usize bomb_plant_count
        +usize bomb_defuse_count
        +usize one_kill_count
        +usize two_kill_count
        +usize three_kill_count
        +usize four_kill_count
        +usize five_kill_count
        +usize vs_one_count
        +f64 adr
        +f64 kast
        +f64 average_utility_damage_per_round
    }
    class PlayerEconomyRow {
        +i64 roundNumber
        +usize playerIndex
        +i64 startMoney
        +i64 moneySpent
        +i64 equipmentValue
        +string type
        +bool hasArmor
        +bool hasHelmet
        +bool hasDefuseKit
        +string primaryWeapon
        +string secondaryWeapon
        +usize grenadeCount
        +Vec~string~ grenades
    }
    class RoundWindow {
        +i64 round_number
        +i64 freeze_end_tick
        +i64 event_end_tick
        +i64 start_tick
        +i64 end_tick
    }
    class RoundModel {
        +windows: Vec~RoundWindow~
        +by_round: HashMap
        +sorted_windows: Vec~RoundWindow~
        +window_for_round(n)
        +round_for_event(tick, total)
        +has_round(n)
    }
    class EconomyType {
        <<enumeration>>
        Pistol
        Eco
        Semi
        Force
        Full
    }
    class TeamKey {
        <<enumeration>>
        TeamA
        TeamB
    }
    PlayerStatsRow --> RoundModel : "通过窗口归回合"
    PlayerEconomyRow --> EconomyType : "type 字段"
    RoundModel --> RoundWindow : "拥有"
    PlayerStatsRow --> TeamKey : "队伍侧别由关卡模型决定"
    PlayerEconomyRow --> RoundModel : "roundNumber 映射"
```

图表来源
- [events.rs:1380-1435](file://crates/cs2df/src/events.rs#L1380-L1435)
- [rounds.rs:33-153](file://crates/cs2df/src/rounds.rs#L33-L153)
- [enums.rs:1-200](file://crates/cs2df/src/enums.rs#L1-L200)

### 输入依赖链

`build_player_stats` 接收 8 个参数，构成了它的输入契约：

| 参数 | 类型 | 用途 |
| --- | --- | --- |
| `bomb_events` | `&[BombRawEvent]` | 埋包/拆包计数 |
| `players` | `&PlayerDirectory` | 玩家索引→队伍映射 |
| `round_model` | `&RoundModel` | 回合归属与冻结期窗口 |
| `rounds` | `&[RoundRow]` | 回合总数（denominator） |
| `kills` | `&[KillRow]` | 击杀/死亡/首杀/补枪基础 |
| `blinds` | `&[BlindRow]` | 闪光持续时长 |
| `damages` | `&[DamageRow]` | 伤害与工具伤害 |
| `clutches` | `&[ClutchRow]` | 1vN 情境计数 |

**Section sources**
- [events.rs:1503-1513](file://crates/cs2df/src/events.rs#L1503-L1513)
- [package.rs:272-285](file://crates/cs2df/src/package.rs#L272-L285)

## 性能考量

- **统计聚合采用单次扫描 + 哈希表**：`kills_per_round` 与 `collateral_groups` 使用 `HashMap<(usize, i64), usize>`，使每回合击杀计数与团灭判定均摊 O(1)。
- **KAS T 窗口使用集合去重**：`rounds_with_kill` / `rounds_with_death` / `rounds_with_assist` / `rounds_traded` 均为 `HashSet<i64>`，避免重复计入同一回合，保证 KAS T 正确性。
- **浮点舍入集中处理**：`round_f64` 统一处理有限性检测与偶数优先舍入，避免 NaN 污染比率字段。
- **`denylist` 路径快速跳过**：`normalize_weapon_name` 中对数字串与 `nan`/`none`/`null` 的早期返回，降低无效字符串的开销。
- **排序仅在必要时机执行**：补枪标注前的 `kills.sort_by_key((round_number, tick))` 只在一次排序内完成，随后线性回溯。

整体时间复杂度约为 O(N log N)（主要来自击杀排序），空间复杂度为 O(N)（各类哈希表与集合）。

## 故障排查指南

### 常见问题与定位线索

| 现象 | 可能原因 | 定位方式 |
| --- | --- | --- |
| `adr` 或 `kast` 为 0 或异常低 | 回合数为 0，或所有事件均未落入任何回合窗口 | 检查 `rounds.json` 长度与 `RoundWindow.freeze_end_tick` |
| KAS T 偏低且选手确实死过多 | 死亡但无击杀/助攻/补枪，该回合不出现在 KAS T 集合 | 确认 `rounds_traded` 是否正确（`trade_window_ticks`） |
| 头爆 / 盲狙 / 穿墙计数不一致 | 事件未在 `is_player_kill` 分支进入 | 核对 `KillRow.headshot` / `no_scope` / `penetrated_objects` |
| `deaths` 不为 0 但 `combat_death_count` 为 0 | 死亡来自环境或自伤 | 走 `bomb_death_count` 分支 |
| `assist` 不生效 | `assister_index` 为空或击杀不是玩家击杀 | 检查助攻来源事件 |
| `averageUtilityDamagePerRound` 偏低 | 武器未被识别为 `hegrenade/inferno/molotov/incendiary` | 核对 `DamageRow.weapon` 规范化结果 |
| `primaryWeapon` 为 null | 主武器名无法通过 `normalize_weapon_name` 映射 | 参考 `weapon_display_to_canonical` 映射表 |
| `grenades` 数组缺失或不完整 | 部分投掷物名不在 `from_inventory_item` 映射中 | 对照 `GrenadeType` 枚举 |

### 运行时校验

`validate.rs` 对 `playerStats` 输出执行字段级断言，包括：

- 校验 `kastRounds` 与 `kast` 的一致性；
- 校验 `averageUtilityDamagePerRound` 的计算方向；
- 校验 `kast` 范围 ≤ 100。

这些断言会在导出后自动运行，失败时会给出具体 label 与期望值，便于快速定位。

**Section sources**
- [validate.rs:642-665](file://crates/cs2df/src/validate.rs#L642-L665)

## 结论

`playerStats` 与 `playerEconomies` 是 cs2df 导出包的两大聚合基石：前者以「回合」为统计窗口，输出选手级别的可比指标（击杀、死亡、助攻、adr、kast、tool damage、clutch 等），后者以「回合 × 选手」为单位输出经济状态快照与 `type` 分类。二者共享同一套底层能力——`RoundModel` 的回合归属窗口、`EconomyType` 的队伍投票机制、以及 `normalize_weapon_name` 的武器标准化管线。消费端若需精确复现或解释数据，建议按本节的字段表与代码位置对照查阅，并结合 fixtures 与 `test-parser.ts` 执行端到端验证。

## 附录

### 完整 JSON 片段示例（契约示意）

以下片段用于说明字段的合法形态与取值范围，具体数值应由实际导出包生成。

**playerStats 行示例片段**

```jsonc
{
  "playerIndex": 0,
  "rounds": 24,
  "kills": 14,
  "deaths": 11,
  "assists": 7,
  "damageHealth": 2184,
  "damageArmor": 340,
  "utilityDamage": 180,
  "headshotCount": 5,
  "firstKillCount": 3,
  "firstDeathCount": 2,
  "tradeKillCount": 2,
  "tradeDeathCount": 1,
  "noScopeKillCount": 1,
  "wallbangKillCount": 0,
  "bombPlantCount": 1,
  "bombDefuseCount": 0,
  "oneKillCount": 4,
  "twoKillCount": 5,
  "threeKillCount": 3,
  "fourKillCount": 1,
  "fiveKillCount": 1,
  "vsOneCount": 1,
  "vsOneWonCount": 1,
  "vsOneLostCount": 0,
  "vsTwoCount": 1,
  "vsTwoWonCount": 0,
  "vsTwoLostCount": 1,
  "castlRound": 18,
  "flashAssistCount": 2,
  "enemyFlashDurationSeconds": 31.456,
  "teamFlashDurationSeconds": 12.100,
  "adr": 91.0,
  "kast": 75.0,
  "averageUtilityDamagePerRound": 7.5
}
```

**playerEconomies 行示例片段**

```jsonc
{
  "roundNumber": 1,
  "playerIndex": 3,
  "startMoney": 800,
  "moneySpent": 800,
  "equipmentValue": 800,
  "type": "pistol",
  "hasArmor": false,
  "hasHelmet": false,
  "hasDefuseKit": false,
  "primaryWeapon": "usp_silencer",
  "secondaryWeapon": "hkp2000",
  "grenadeCount": 0,
  "grenades": []
}
```

### events.rs 中的构建逻辑索引

| 功能 | 位置 |
| --- | --- |
| 回合归属窗口 `active_event_round_number` | [events.rs:230-260](file://crates/cs2df/src/events.rs#L230-L260) |
| 补枪标注 `annotate_trades` | [events.rs:340-420](file://crates/cs2df/src/events.rs#L340-L420) |
| 伤害构建 `build_damages` | [events.rs:480-560](file://crates/cs2df/src/events.rs#L480-L560) |
| `PlayerStatsRow` 结构与 `StatsAccum` | [events.rs:1380-1495](file://crates/cs2df/src/events.rs#L1380-L1495) |
| `build_player_stats` | [events.rs:1503-1742](file://crates/cs2df/src/events.rs#L1503-L1742) |
| 经济投票 `team_economy_vote` | [events.rs:1269-1285](file://crates/cs2df/src/events.rs#L1269-L1285) |
| 武器名规范化 `normalize_weapon_name` | [enums.rs:220-334](file://crates/cs2df/src/enums.rs#L220-L334) |
| 物品分类 `classify_inventory` | [enums.rs:200-220](file://crates/cs2df/src/enums.rs#L200-L220) |

### 可复现实验方式（fixtures）

仓库提供了可直接运行的 fixtures 与脚本，用以复现上述聚合结果：

| 资源 | 用途 |
| --- | --- |
| `fixtures/de_ancient-2026-05-17/` | 完整比赛 fixture（含 `players.json`、`rounds.json`、`manifest.json`） |
| `fixtures/v3-mid/` | 另一组 fixture（含 `player-economies.json`、`rounds.json`、`match.json`） |
| `scripts/test-parser.ts` | 对 fixture 执行端到端解析与比对 |
| `scripts/validate-fixtures.ts` | 用 schema 校验 fixture 产物 |
| `crates/cs2df/tests/stats_tests.rs` | 断言 KAS T、first kill、trade、suicide/environment death 等语义 |

推荐复现实验顺序：

1. 使用 `scripts/test-parser.ts` 针对 `fixtures/de_ancient-2026-05-17` 执行导出；
2. 用 `scripts/validate-fixtures.ts` 验证产物结构；
3. 在 `stats_tests.rs` 中加入新的夹具断言，覆盖你关心的边界情况；
4. 修改 `build_player_stats` / `team_economy_vote` 后重新跑测试，确保 `adr` / `kast` / `averageUtilityDamagePerRound` 的舍入行为不变。

**Section sources**
- [stats_tests.rs:1-200](file://crates/cs2df/tests/stats_tests.rs#L1-L200)
- [test-parser.ts](file://scripts/test-parser.ts)
- [validate.rs:642-665](file://crates/cs2df/src/validate.rs#L642-L665)