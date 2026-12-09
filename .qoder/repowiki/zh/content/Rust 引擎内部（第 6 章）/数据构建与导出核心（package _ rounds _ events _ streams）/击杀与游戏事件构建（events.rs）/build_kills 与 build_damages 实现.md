# build_kills 与 build_damages 实现

<cite>
**本文档引用的文件**
- [events.rs](file://crates/cs2df/src/events.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [stats_tests.rs](file://crates/cs2df/tests/stats_tests.rs)
- [test-parser.ts](file://scripts/test-parser.ts)
- [trade-ordering-fix.md](file://docs/trade-ordering-fix.md)
</cite>

## 目录

1. [目标与适用范围](#目标与适用范围)
2. [核心输入输出结构](#核心输入输出结构)
3. [build_kills 逐字段映射](#build_kills-逐字段映射)
4. [回合归属的双重检查机制](#回合归属的双重检查机制)
5. [位置字段：from_opts_nullable 与 from_opts](#位置字段from_optsnullable-与-from_opts)
6. [annotate_trades 补枪标记算法](#annotate_trades-补枪标记算法)
7. [build_damages 伤害累计逻辑](#build_damages-伤害累计逻辑)
8. [测试验证思路](#测试验证思路)
9. [常见问题与排查要点](#常见问题与排查要点)
10. [行为总览图](#行为总览图)

### 目标与适用范围

本文聚焦 `crates/cs2df/src/events.rs` 中两个把原始 Demo 事件转换为分析行文件的转换器：

| 函数 | 输入 | 主要职责 | 输出 |
|---|---|---|---|
| `build_kills` | 击杀死亡流、玩家目录、回合模型、全局 tickrate | 筛选有效回合、解析攻击者与被攻击者索引、规范化武器和标志位、执行补枪归因 | `Vec<KillRow>` |
| `build_damages` | 受伤流、玩家目录、回合模型 | 按 tick 排序并维护每回合每玩家的剩余血量，裁剪实际健康伤害与护甲数值 | `Vec<DamageRow>` |

两者共享以下约束：

- 必须先通过 `active_event_round_number` 判定事件所属回合。
- 必须通过 `PlayerDirectory` 完成 SteamID 到内部索引及阵营的映射。
- 不能仅依赖 `total_rounds_played` 做回合编号，还必须校验该回合在 `RoundModel.side_map` 中存在，并且受害者队伍确实参与本回合。
- 武器名为空的事件会被直接丢弃，而不仅仅是武器字段为空字符串。

**本节为总体说明，不直接分析特定代码行。**

### 核心输入输出结构

#### 死亡与击杀映射

`DeathRawRow` 是解析器暴露的原始死亡事件；`KillRow` 是最终写入 kills 数据流的语义行。

| `DeathRawRow` 字段 | `KillRow` 字段 | 转换规则 |
|---|---|---|
| `tick` | `tick` | 原样保留 |
| `total_rounds_played` | 不参与输出 | 仅用于 `active_event_round_number` 与 `round_for_event` 回退 |
| `user_steamid` | `victim_index` | 经 `players.idx` 映射，失败则丢弃整行 |
| `attacker_steamid` | `killer_index` | 可为 `None`；自杀时保留空值，队杀仍生成击杀行 |
| `assister_steamid` | `assister_index` | 可为 `None`；空值表示无助攻 |
| `assistedflash` | `flash_assist` | 为真且 `assister_index` 存在时才置真 |
| `assistedflash` | `flash_assister_index` | 为真时才使用助攻击杀者索引，否则为 `None` |
| `thrusmoke` | `through_smoke` | 原样传递 |
| `noscope` | `no_scope` | 原样传递 |
| `penetrated` | `penetrated_objects` | 原样作为穿透数 |
| `headshot` | `headshot` | 原样传递 |
| `weapon` | `weapon` | 空武器行被丢弃 |
| `attacker_active_weapon` | `killer_active_weapon` | 经 `normalize_weapon_name` 处理，可为空字符串 |
| `user_active_weapon` | `victim_active_weapon` | 经 `normalize_weapon_name` 处理，可为空字符串 |
| `attackerblind` | `killer_blinded` | 可选布尔值，默认不包含 |
| `attacker_x/y/z` | `killer_position` | 可空三坐标 |
| `user_x/y/z` | `victim_position` | 不可空三坐标 |

需要注意 `team_match` 的归属逻辑发生在字段赋值之前：若受害者未进入玩家目录，或受害者在当前回合没有已知的阵营，该行不会进入输出向量。这意味着 `KillRow.victim_index` 始终是有意义的数组下标，而 `killer_index` 仍可能为 `None`。

**节内来源**
- [events.rs:244-260](file://crates/cs2df/src/events.rs#L244-L260)
- [events.rs:262-325](file://crates/cs2df/src/events.rs#L262-L325)
- [events.rs:310-362](file://crates/cs2df/src/events.rs#L310-L362)

#### 受伤与伤害映射

| `HurtRawRow` 字段 | `DamageRow` 字段 | 转换规则 |
|---|---|---|
| `tick` | `tick` | 原样保留 |
| `user_steamid` | `victim_index` | 经 `players.idx` 映射，失败则丢弃 |
| `attacker_steamid` | `attacker_index` | 可为 `None` |
| `weapon` | `weapon` | 空武器行丢弃 |
| `hitgroup` | `hitgroup` | 经 `normalize_hitgroup` 归一化为静态文本 |
| `dmg_health` | `health_damage` | 经上限裁剪后写入 |
| `dmg_health` | `health_damage_raw` | 保留未经裁剪的原始值 |
| `dmg_armor` | `armor_damage` | 原值写入；另有 `victim_armor_after` 做 100 上限保护 |
| `armor` | `victim_armor_after` | 取 `min(100)` |
| `remaining_health` 状态 | `victim_health_before` | 按 `(回合号, 受害者索引)` 维护的生命值快照 |
| `attacker_x/y/z` | `attacker_position` | 可空位置 |
| `user_x/y/z` | `victim_position` | 强制位置，缺失时三个坐标均为 `0` |

**节内来源**
- [events.rs:407-419](file://crates/cs2df/src/events.rs#L407-L419)
- [events.rs:421-441](file://crates/cs2df/src/events.rs#L421-L441)
- [events.rs:443-497](file://crates/cs2df/src/events.rs#L443-L497)

### build_kills 逐字段映射

`build_kills` 的完整签名为：

```text
build_kills(deaths: &[DeathRawRow], players: &PlayerDirectory, round_model: &RoundModel, tickrate: i66) -> Vec<KillRow>
```

其行为可分为四个阶段。

第一阶段是回合过滤。任何不能成功进入活动回合区间的事件都会被跳过。第二阶段是玩家索引查找：受害者必须出现在 `PlayerDirectory`，否则事件不再参与后续处理。第三阶段是阵营检查：如果 `round_model.side_map` 中没有当前回合号加受害者队伍的条目，该行也不会加入结果。第四阶段才是字段映射和武器名规范化。

武器规范化由 `normalize_weapon_name` 负责，但空武器会先于其调用发生——只要 `r.weapon` 解析后的字符串为空，整个 `DeathRawRow` 即被丢弃。换言之，死亡原因类事件如果没有武器名字段，不会被记为击杀，也不会产生 `penetrated_objects`、`headshot`、`through_smoke` 等击杀级标志。

辅助相关字段存在“条件成立 + 映射成功”的双重要求。仅当 `assistedflash` 为真时才会尝试将 `assister_index` 同时写入 `flash_assister_index`；只有两者都为真，`flash_assist` 才被置真。这一点与 `assister_index` 不同：即使没有有效助攻玩家，`assister_index` 仍可保持 `None`，而击杀行仍然创建。

初始化时为每条击杀设置 `trade_kill = false` 和 `trade_death = false`。这些派生标记不在本轮构建过程中计算，而是在遍历结束后统一交给 `annotate_trades`。

**本节包含对具体实现的直接分析。**

**节内来源**
- [events.rs:262-325](file://crates/cs2df/src/events.rs#L262-L325)
- [events.rs:310-362](file://crates/cs2df/src/events.rs#L310-L362)
- [enums.rs:1-10](file://crates/cs2df/src/enums.rs#L1-L10)

### 回合归属的双重检查机制

回合归属并非单靠 `round_model.round_for_tick(tick)` 完成。`active_event_round_number` 在获得候选回合 `n` 后还会执行三项检查。

首先是 `has_round(n)`。即使 tick 落在某个窗口内，若该回合号不存在于初始窗口表，也会返回 `None`。这用于避免把无法建立完整回合元数据的事件纳入统计。

其次是从 `window_for_round(n)` 取出回合边界。最后是活动结束边界检查：事件必须位于冻结结束 tick 之后，且不晚于本回合的活动结束 tick。

对于伤害计算，同一套双重检查同样适用。`build_damages` 对每个 `HurtRawRow` 都先获取回合号，再查找受害者索引，最后用 `side_map.contains_key(&(n, vic_team))` 确认受害者在该回合具有已知队伍。

这一设计保证：

- 伤害与击杀只计入有明确回合边界的战斗阶段。
- 不受冻结期前、回合间隙、赛后世界事件影响。
- 不因 `total_rounds_played` 漂移而出现错误回合号。
- 能拒绝尚未建立阵营映射的玩家所在事件。

```mermaid
flowchart TD
    Start["开始处理原始事件"] --> TickCheck["读取 tick 与 total_rounds_played"]
    TickCheck --> RoundCandidate["round_for_event 获得候选回合号"]
    RoundCandidate --> HasRound{"回合存在于 side_map ?"}
    HasRound -->|否| Drop["丢弃事件"]
    HasRound -->|是| WindowRead["读取回合窗口与活动结束边界"]
    WindowRead --> FreezeCheck{"tick 是否在<br/>冻结期后且活动期内 ?"}
    FreezeCheck -->|否| Drop
    FreezeCheck --> SideCheck{"受害者队伍<br/>是否存在 ?"}
    SideCheck -->|否| Drop
    SideCheck --> FieldMap["继续完成索引与字段映射"]
    FieldMap --> Output["加入输出向量"]
```

**图表来源**
- [events.rs:244-260](file://crates/cs2df/src/events.rs#L244-L260)
- [events.rs:310-362](file://crates/cs2df/src/events.rs#L310-L362)
- [events.rs:443-497](file://crates/cs2df/src/events.rs#L443-L497)
- [rounds.rs:74-132](file://crates/cs2df/src/rounds.rs#L74-L132)

### 位置字段：from_opts_nullable 与 from_opts

位置构造有两个版本，区别在于“完全没有位置信息”时应如何表达。

`Pos3::from_opts_nullable` 对每个通道单独判断有效性。只有当 x、y、z 全部缺失或均非有限值时，才返回 `None`。若至少有一个坐标可用，则返回完整 `Pos3`，并把无效坐标当作 `0` 参与四舍六入。

`Pos3::from_opts` 则始终返回确定对象。它会过滤掉非有限值，并在缺失时使用 `0` 填充。因此 `victim_position` 一定存在，其缺省值为三维零向量。

选择这种差异的原因是语义清晰性：

- 攻击者位置常来自网络属性，可能在回放帧中不可用。此时使用 `None` 可以让下游消费者区分“位置缺失”和“位置为零”。
- 受害者位置对应死亡瞬间的角色位置，下游统计通常必须提供确定性基准；使用零向量比完全缺少该字段更适合序列化与分析工具链。

两处位置构造都会经过有限值过滤与四舍六入。这意味着任意非有限坐标都不会把 `NaN` 传入输出层，但会静默降为 `0`。如果下游比较位置是否相等，应把 `None`、`(0,0,0)` 和真实坐标视为三种不同状态。

**节内来源**
- [events.rs:30-59](file://crates/cs2df/src/events.rs#L30-L59)
- [events.rs:354-356](file://crates/cs2df/src/events.rs#L354-L356)
- [events.rs:490-492](file://crates/cs2df/src/events.rs#L490-L492)

### annotate_trades 补枪标记算法

`annotate_trades` 的参数由 `build_kills` 统一提供，其中时间窗口的长度为：

```text
trade_window_ticks = 6 * max(1, tickrate)
```

该函数的核心目标是识别最近一次的敌方击杀是否为补枪。实现采用稳定的三步策略。

第一步是对整个击杀数组按 `(round_number, tick)` 进行稳定排序。相同回合内的相同 tick 不会改变相对顺序；跨回合时，回合号优先决定位置。这与上游 Demo 事件既不能假设按 tick 单调、也不能跨回合乱序的现实一致。

第二步是在每次扫描前清空 `trade_kill` 与 `trade_death`。增量计算的必要性来源于排序本身：排序可能把同回合内较晚发生的击杀移到较早击杀前面，也可能重新排列历史 ZIP 中原本相邻的击杀。若不清空历史值，已经由旧顺序设置的标记会被误带进新结果。

第三步是对每条敌杀向前线性搜索合法补枪。搜索时必须满足：

1. 仍在同回合内。
2. 时间差非负。
3. 时间差不超过 `trade_window_ticks`。
4. 待候选击杀同样是敌杀。
5. 待候选击杀的攻击者，恰好是当前击杀的受害者。
6. 当前击杀者与其受害者属于同队。

一旦找到最近一条合法前置击杀，就标记当前击杀为补枪击杀，并把那条前置击杀标记为补枪死亡。搜索在第一次命中后立即中断，因此每个补枪关联以“最近”的敌人优先。

特别需要注意的是循环中 `j > 0` 的条件。由于扫描从 `i` 的前一个位置开始并持续递减，`j > 0` 意味着最多可以移动到索引 `0`；当 `j == 0` 时循环不会进入下一次迭代，从而不会越界访问 `kills[-1]`。

```mermaid
flowchart TD
    Enter["开始标注补枪"] --> Sort["按回合号和 tick 稳定排序"]
    Sort --> Clear["清零 trade_kill 与 trade_death"]
    Clear --> LoopStart{"还有未处理的击杀吗 ?"}
    LoopStart -->|否| Done(["输出修改后的击杀数组"])
    LoopStart --> CheckEnemy{"当前击杀为敌方击杀吗 ?"}
    CheckEnemy -->|否| LoopStart
    CheckEnemy -->|是| ScanStart["从前一个击杀开始 j = i - 1"]
    ScanStart --> JCheck{"j >= 0 ?"}
    JCheck -->|否| NextKill["处理下一条击杀"]
    NextKill --> LoopStart
    JCheck --> RangeCheck{"仍在同回合?<br/>delta 非负且<= trade_window ?"}
    RangeCheck -->|否| Decrement["继续向前寻找"]
    Decrement --> JCheck
    RangeCheck -->|是| EnemyCheck{"候选击杀也是敌杀 ?"}
    EnemyCheck -->|否| Decrement
    EnemyCheck -->|是| VictimMatch{"候选攻击者<br/>等于当前击杀的受害者 ?"}
    VictimMatch -->|否| Decrement
    VictimMatch -->|是| TeamCheck{"双方阵营互换 ?"}
    TeamCheck -->|否| Decrement
    TeamCheck -->|是| Mark["标记 trade_kill 与 trade_death"]
    Mark --> NextKill
```

**图表来源**
- [events.rs:364-405](file://crates/cs2df/src/events.rs#L364-L405)
- [events.rs:310-362](file://crates/cs2df/src/events.rs#L310-L362)
- [enums.rs:1-28](file://crates/cs2df/src/enums.rs#L1-L28)

补枪标记的关键结论是：它只修正布尔标记，不增删击杀行。因此，队杀、自杀、无攻击者死亡、无武器的死亡行仍会在输出中，只是不具备补枪属性；统计层需要分别解释 `killer_index.is_none()`、队伍关系、回合归属及 `trade_*` 标志。文档中也指出，现有 ZIP 中的重复死亡事件由原始数据来源决定，排序修复不会删除这些重复记录，只会消除错误的跨回合、负时间差补枪关联。

**本节包含对具体实现的直接分析。**

**节内来源**
- [events.rs:310-362](file://crates/cs2df/src/events.rs#L310-L362)
- [events.rs:364-405](file://crates/cs2df/src/events.rs#L364-L405)
- [trade-ordering-fix.md:1-49](file://docs/trade-ordering-fix.md#L1-L49)

### build_damages 伤害累计逻辑

`build_damages` 的签名为：

```text
build_damages(hurts: &[HurtRawRow], players: &PlayerDirectory, round_model: &RoundModel) -> Vec<DamageRow>
```

它接收的伤害流不是天然有序事件，因此第一步是把引用切片复制到 `sorted`，然后按 `tick` 升序排序。这里复制是为了避免破坏调用方传入的数组顺序。

伤害累计的核心是一个哈希表：

```text
remaining_health: HashMap<(round_number, victim_index), i64>
```

其键组合保证每个回合内每个玩家拥有独立的生命值轨迹。初始值插入为 `100`，代表该回合首次出现的受害者以满血起点接受本次伤害。

处理流程如下：

1. 通过 `active_event_round_number` 排除不属于活动回合的事件。
2. 查找受害者索引，失败则丢弃。
3. 检查 `side_map` 中该回合与受害者队伍是否存在条目，不存在则丢弃。
4. 解析武器名；为空时丢弃整条伤害记录。
5. 读取或初始化解到的 `health_before`。
6. 计算 `raw_dmg.max(0).min(health_before)`，得到裁剪后的健康伤害。
7. 用 `health_before - health_dmg` 更新剩余生命值。
8. 计算 `armor.min(100)`，防止溢出到超出合理范围的护甲值。
9. 写入 `health_damage`、`health_damage_raw`、`victim_health_before`、`victim_armor_after` 等字段。

`health_damage_raw` 的意义非常重要。它记录的是协议或解析层报告的健康伤害原始值，便于诊断以下问题：

- 解析器给出大于角色当前生命值的伤害。
- 多段伤害合并后的累积结果与实际存活血量不一致。
- 护甲或特殊减伤使 `health_damage` 远小于 `dmg_health`。
- 上游 tick 乱序导致 `health_before` 取值偏差。

下游不应只用 `health_damage` 反推“原始面板伤害”，也不应只对比 `health_damage` 与 `health_damage_raw` 判断数据异常，因为正常游戏状态中二者本就经常不同。正确的做法是同时检查三者，并结合 `victim_health_before` 还原生命周期。

关于 `armor_damage` 的边界：`DamageRow.armor_damage` 是 `dmg_armor` 的直接拷贝，没有额外裁剪。真正受 `min(100)` 限制的是 `victim_armor_after`。这意味着如果上游出现异常高的护甲伤害，`armor_damage` 可能大于 `victim_armor_after`，这是预期行为而非实现缺陷。

```mermaid
flowchart TD
    Input["读取 HurtRawRow"] --> Sort["按 tick 排序"]
    Sort --> TickFilter{"回合号有效 ?"}
    TickFilter -->|否| Skip["丢弃"]
    TickFilter --> PlayerFilter{"受害者索引存在 ?"}
    PlayerFilter -->|否| Skip
    PlayerFilter --> SideFilter{"回合与受害者队伍<br/>在 side_map 中 ?"}
    SideFilter -->|否| Skip
    SideFilter --> WeaponFilter{"武器名不为空 ?"}
    WeaponFilter -->|否| Skip
    WeaponFilter --> Lookup["查找 (回合号, 受害者索引)<br/>的剩余血量"]
    Lookup --> Init["缺失则设为 100"]
    Init --> Clip["裁剪健康伤害<br/>max(0).min(health_before)"]
    Clip --> Update["写入 remaining_health"]
    Update --> Armor["armor 上限 100"]
    Armor --> Emit["构造 DamageRow"]
    Emit --> Output["追加输出列表"]
```

**图表来源**
- [events.rs:407-419](file://crates/cs2df/src/events.rs#L407-L419)
- [events.rs:421-441](file://crates/cs2df/src/events.rs#L421-L441)
- [events.rs:443-497](file://crates/cs2df/src/events.rs#L443-L497)
- [enums.rs:112-134](file://crates/cs2df/src/enums.rs#L112-L134)

**本节包含对具体实现的直接分析。**

**节内来源**
- [events.rs:443-497](file://crates/cs2df/src/events.rs#L443-L497)
- [enums.rs:112-134](file://crates/cs2df/src/enums.rs#L112-L134)

### 测试验证思路

Rust 测试位于 `stats_tests.rs`，TypeScript 测试位于 `scripts/test-parser.ts`。两套测试关注点不同，但都可以用来验证 `build_kills` 与 `build_damages` 的行为契约。

#### Rust 测试的使用方式

`stats_tests.rs` 使用内联构造函数构造十名玩家，前五名为 `TeamA`，后五名为 `TeamB`，SteamID 基于固定基底递增。随后使用小写 `kill` 与 `round` 辅助函数构造击杀与回合。

这个设计适合断言三类行为：

1. **队杀不计为进攻击杀，但仍记录防守方战斗死亡**。
   攻击者对同队玩家造成击杀时，受害者的 `deaths`、`combat_death_count` 增加，但攻击者不得增加 `headshot_count`、`no_scope_kill_count`、`wallbang_kill_count`、`collateral_kill_count` 等攻击侧指标。
2. **自杀与环境死亡不影响进攻方的首次击杀和助攻统计**。
   当受害者既非敌方击杀目标时，应把死亡归类为非战斗死亡；助攻者和闪击助攻计数不应因此增加。
3. **残局分类覆盖获胜、阵亡、幸存、战败四种情况**。

`kill` 构造器默认把 `trade_kill` 与 `trade_death` 设为 `false`，因此纯 Rust 测试不需要关心 `annotate_trades` 的顺序副作用。真正依赖 `annotate_trades` 的行为应由集成路径验证；文档也指出补枪标记的可靠前提包括稳定的 `(round_number, tick)` 顺序与六秒窗口。

#### TypeScript 测试的使用方式

`scripts/test-parser.ts` 负责消费打包后的 ZIP 产品，而非直接调用 Rust 转换函数。它的主要职责是断言 schema 兼容性与关键顶层字段的可见性，例如：

- `manifest.schemaVersion`。
- `files.players.length` 与 `files.rounds.length`。
- `replay.rounds`、武器、爆炸物与新增可选字段。
- 未知字段的向前兼容性。

因此它对 `build_kills` / `build_damages` 的验证方式是间接的：如果这两个函数输出的 kills 或 damages 不符合 schema 定义，ZIP 产品在 TypeScript 层解析时会失败；如果导出数量、武器名字符集、布尔字段位置发生变化，也会在 JSON 层暴露出来。

建议新增行为断言时的优先顺序：

1. 先用 Rust 单元测试断言单个 `DeathRawRow` → `KillRow` 或 `HurtRawRow` → `DamageRow` 的字段映射。
2. 再用集成测试用已知 demo 的 deaths/hurts 流，统计 kills/damages 的数量和关键行。
3. 用 `test-parser.ts` 断产出 ZIP 仍满足当前 schema 的版本约束。
4. 对于补枪和 tick 顺序问题，优先复用 `trade-ordering-fix.md` 中描述的已观察事件，而不是凭空假设跨回合关联。

**本节包含对具体测试文件的直接分析。**

**节内来源**
- [stats_tests.rs:1-200](file://crates/cs2df/tests/stats_tests.rs#L1-L200)
- [test-parser.ts:1-144](file://scripts/test-parser.ts#L1-L144)

### 常见问题与排查要点

| 现象 | 可能原因 | 定位方式 |
|---|---|---|
| 同一回合内出现多次相同 victim 死亡 | 原始解析流保留了重复 `player_death` 事件 | 检查上游 deaths 数组长度、`total_rounds_played` 与 tick；注意排序修复只调整标记，不删除重复事件 |
| 补枪标记出现在跨回合事件中 | 未排序、未在淘汰时间窗口内、或团队关系校验失败 | 核对 `(round_number, tick)` 稳定性、`trade_window_ticks` 与 `enemy_kill` 定义 |
| OT 局补枪表现异常 | 回合号与 tick 未按 `(round_number, tick)` 排序 | 查看 `annotate_trades` 的排序与窗口中断条件 |
| `damage < raw` | `health_damage` 被裁剪到当前剩余生命值之下 | 同时打印 `health_damage`、`health_damage_raw`、`victim_health_before` 与 `remaining_health` 映射 |
| `damage` 远大于 `dmg_health` | 不可能由当前实现发生；应怀疑上游数据或下游累加 | 检查 `HealthDamageRow` 是否被聚合脚本再次求和 |
| tick 乱序导致 `remaining_health` 下降过快 | `HurtRawRow` 未被统一按 tick 排序，或下游重新排序 | 确认调用的是按 tick 排序的副本，而不是原地重排 |
| `armor_damage > victim_armor_after` | 上游护甲伤害超限，而仅对 `armor` 做了 `min(100)` | 对比 `dmg_armor`、`armor`、`victim_armor_after` |
| 无武器死亡不计入击杀 | 空武器行在进入字段映射前已被丢弃 | 检查原始 weapon 字段是否为空字符串或 `None` |
| 自杀或队杀的 `killer_index` 为 `None` | `attacker_steamid` 不存在或未通过 `valid_sid64` | 这是预期语义，不应自动改为受害者索引 |
| 位置为 `null` 但受害者位置仍为零 | 攻击者位置缺失触发 `from_opts_nullable`；受害者触发 `from_opts` | 不要只判 `Option::is_some()`，还要检查 `x/y/z` 是否全为零 |
| 残局统计异常 | `build_player_stats` 依赖的 kills 已排序或被补枪标记污染 | 在补枪标注前后分别保存中间向量，便于比对 |
| Flash 助攻未生效 | `assistedflash` 为真但 `assister_index` 为 `None` | 检查 `assister_steamid` 是否可通过 `players.idx` 解析 |

关于 tick 乱序的具体排查步骤建议为：

1. 提取所有 `HurtRawRow.tick`，观察最大值与最小值的分布，以及是否存在明显的时间回退。
2. 对比 `active_event_round_number` 的返回值，看回退区域是否集中在全回合结束边界附近。
3. 打印 `(回合号, 受害者索引)` 对应的 `remaining_health` 插入与更新序列。
4. 确认下游没有对 `build_damages` 的返回值再次进行不稳定排序。
5. 如问题只出现在部分 demo，优先检查 demo 分片合并、片段排序与 `demoparser` 的事件输出顺序，而不是立即修改伤害裁剪公式。

**本节包含对具体实现的直接分析。**

**节内来源**
- [events.rs:244-260](file://crates/cs2df/src/events.rs#L244-L260)
- [events.rs:310-362](file://crates/cs2df/src/events.rs#L310-L362)
- [events.rs:364-405](file://crates/cs2df/src/events.rs#L364-L405)
- [events.rs:443-497](file://crates/cs2df/src/events.rs#L443-L497)
- [trade-ordering-fix.md:1-49](file://docs/trade-ordering-fix.md#L1-L49)

### 行为总览图

下图展示从原始解析行到分析行，再到补枪标注与回合过滤的整体调用链。

```mermaid
graph TB
    DeathRaw["DeathRawRow 死亡流"] --> BuildKills["build_kills"]
    HurtRaw["HurtRawRow 受伤流"] --> BuildDamages["build_damages"]
    BuildKills --> FilterRound["active_event_round_number"]
    BuildDamages --> FilterRound
    FilterRound --> PlayerDir["PlayerDirectory 索引与队伍映射"]
    PlayerDir --> Weapons["normalize_weapon_name"]
    BuildKills --> AnnotateTrades["annotate_trades"]
    AnnotateTrades --> KillRow["KillRow 输出"]
    BuildDamages --> HitGroup["normalize_hitgroup"]
    HitGroup --> RemainingHealth["remaining_health<br/>回合号加受害者索引"]
    RemainingHealth --> DamageRow["DamageRow 输出"]
    PlayerDir --> SideMap["RoundModel.side_map"]
```

**图表来源**
- [events.rs:244-260](file://crates/cs2df/src/events.rs#L244-L260)
- [events.rs:310-362](file://crates/cs2df/src/events.rs#L310-L362)
- [events.rs:364-405](file://crates/cs2df/src/events.rs#L364-L405)
- [events.rs:443-497](file://crates/cs2df/src/events.rs#L443-L497)
- [rounds.rs:74-132](file://crates/cs2df/src/rounds.rs#L74-L132)

综合而言，`build_kills` 主要负责“谁在哪次有效击杀事件中被记录”，`annotate_trades` 负责“这次击杀是否与最近一次敌我互换的死亡构成补枪”，而 `build_damages` 负责“同一回合内每份受伤事件对健康伤害、护甲与剩余血量的语义化裁剪”。两者的共同前提是事件必须属于活动回合、受害者必须具有可识别队伍，并且武器名必须非空；它们的区别在于，伤害路径引入了按 tick 排序与逐事件的生命值状态机，因此更容易受上游 tick 顺序影响，也更需要通过 `health_damage_raw` 与 `victim_health_before` 联合诊断。