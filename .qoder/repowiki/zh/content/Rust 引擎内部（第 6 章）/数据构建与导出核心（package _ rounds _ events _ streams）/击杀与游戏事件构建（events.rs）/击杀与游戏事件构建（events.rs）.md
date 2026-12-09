# 击杀与游戏事件构建（events.rs）

<cite>
**本文档引用的文件**
- [events.rs](file://crates/cs2df/src/events.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [lib.rs](file://crates/cs2df/src/lib.rs)
- [Cargo.toml](file://crates/cs2df/Cargo.toml)
</cite>

## 目录

1. [简介](#简介)
2. [模块结构与职责边界](#模块结构与职责边界)
3. [公共函数签名总表](#公共函数签名总表)
4. [辅助取整与坐标语义](#辅助取整与坐标语义)
5. [玩家集合与索引结构](#玩家集合与索引结构)
6. [比赛元数据构建](#比赛元数据构建)
7. [击杀链构建](#击杀链构建)
8. [伤害记录构建](#伤害记录构建)
9. [闪光命中构建](#闪光命中构建)
10. [手雷与燃烧物生命周期](#手雷与燃烧物生命周期)
11. [武器持有窗口](#武器持有窗口)
12. [残局识别](#残局识别)
13. [个人经济与回合经济分类](#个人经济与回合经济分类)
14. [玩家综合统计](#玩家综合统计)
15. [数据流与依赖关系](#数据流与依赖关系)
16. [性能特性与建议](#性能特性与建议)
17. [常见问题排查](#常见问题排查)
18. [结论](#结论)

## 简介

`events.rs` 是 `cs2df` crate 的核心事件构建层。它不负责解析原始 demo，而是接收上游解析阶段产出的中间行：死亡、受伤、闪光、炸弹、手雷、武器持有和经济样本，再把它们组织成面向下游 JSON schema 的序列化输出。

该模块承担三类主要责任：

- **时间归属**：把 tick 映射为具体回合编号，并判断事件是否落在活动回合范围内。
- **玩家关联**：通过 `PlayerDirectory` 把 Steam ID 转换为稳定的内部玩家索引，同时保留队别信息。
- **行为推导**：在原始事件基础上推导补枪、残局、KAST、ADR、平均utility伤害等派生指标。

所有 `build_*` 函数的输入均来自上层解析结果，输出则是可直接序列化为 match、players、rounds、kills、damages、blinds、grenades、weapons、clutches、playerEconomies、playerStats 等 schema 的结构体。

**Section sources**
- [events.rs:1-200](file://crates/cs2df/src/events.rs#L1-L200)
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)

## 模块结构与职责边界

```mermaid
graph TB
    subgraph "上游中间数据结构"
        Deaths["DeathRawRow"]
        Hurts["HurtRawRow"]
        Blinds["BlindRawRow"]
        Bombs["BombRawEvent"]
        Throws["GrenadeThrowRaw"]
        Detonations["GrenadeDetonationRaw"]
        Expires["GrenadeExpireRaw"]
        FirePoints["InfernoFireRaw"]
        Spans["WeaponSpanRaw"]
        Econ["EconomyRawRow"]
    end

    subgraph "事件构建层 events.rs"
        BuildKills["build_kills"]
        BuildDamages["build_damages"]
        BuildBlinds["build_blinds"]
        BuildBombs["build_bombs"]
        BuildGrenades["build_grenades"]
        BuildWeapons["build_weapons"]
        BuildClutches["build_clutches"]
        BuildEconomies["build_economies"]
        BuildStats["build_player_stats"]
    end

    subgraph "共享基础设施"
        PlayerDir["PlayerDirectory"]
        RoundModel["RoundModel"]
        Pos3["Pos3"]
        Enums["TeamKey / GrenadeType / EconomyType"]
    end

    subgraph "下游结构化输出"
        KillRows["KillRow"]
        DamageRows["DamageRow"]
        BlindRows["BlindRow"]
        BombRows["BombRow"]
        GrenadeRows["GrenadeRow"]
        WeaponRows["WeaponSpanRow"]
        ClutchRows["ClutchRow"]
        EconRows["EconomyRow"]
        StatsRows["PlayerStatsRow"]
    end

    Deaths --> BuildKills
    Hurts --> BuildDamages
    Blinds --> BuildBlinds
    Bombs --> BuildBombs
    Throws --> BuildGrenades
    Detonations --> BuildGrenades
    Expires --> BuildGrenades
    FirePoints --> BuildGrenades
    Spans --> BuildWeapons
    Econ --> BuildEconomies

    BuildKills --> KillRows
    BuildDamages --> DamageRows
    BuildBlinds --> BlindRows
    BuildBombs --> BombRows
    BuildGrenades --> GrenadeRows
    BuildWeapons --> WeaponRows
    BuildClutches --> ClutchRows
    BuildEconomies --> EconRows
    BuildStats --> StatsRows

    BuildKills --> PlayerDir
    BuildKills --> RoundModel
    BuildDamages --> PlayerDir
    BuildDamages --> RoundModel
    BuildBlinds --> PlayerDir
    BuildBlinds --> RoundModel
    BuildBombs --> PlayerDir
    BuildBombs --> RoundModel
    BuildGrenades --> PlayerDir
    BuildGrenades --> RoundModel
    BuildWeapons --> PlayerDir
    BuildWeapons --> RoundModel
    BuildClutches --> PlayerDir
    BuildClutches --> RoundModel
    BuildEconomies --> PlayerDir
    BuildEconomies --> RoundModel
    BuildStats --> PlayerDir
    BuildStats --> RoundModel

    Pos3 --> BuildKills
    Pos3 --> BuildDamages
    Pos3 --> BuildBlinds
    Pos3 --> BuildBombs
    Pos3 --> BuildGrenades
    Pos3 --> BuildWeapons
    Enums --> RoundModel
    Enums --> PlayerDir
```

**图示来源**
- [events.rs:201-719](file://crates/cs2df/src/events.rs#L201-L719)
- [events.rs:719-1214](file://crates/cs2df/src/events.rs#L719-L1214)
- [events.rs:1214-1716](file://crates/cs2df/src/events.rs#L1214-L1716)
- [events.rs:1717-2063](file://crates/cs2df/src/events.rs#L1717-L2063)
- [rounds.rs:1-200](file://crates/cs2df/src/rounds.rs#L1-L200)

本模块通过 `use` 引入外部能力：

| 名称 | 作用 |
|---|---|
| `crate::enums::{..., TeamKey, GrenadeType, EconomyType, ...}` | 队别、手雷类型、经济类型的稳定枚举 |
| `crate::rounds::{valid_sid64, PlayerInfoRow, RoundModel, RoundRow}` | Steam ID 校验、回合模型与回合行列 |
| `std::collections::{HashMap, HashSet}` | 查找表和去重集合 |
| `serde::Serialize` | 结构化输出字段序列化 |

**Section sources**
- [events.rs:1-10](file://crates/cs2df/src/events.rs#L1-L10)

## 公共函数签名总表

下表给出全部 `build_*` 函数的输入输出对应关系。

| 构建函数 | 输入参数 | 返回类型 | 下游产出 |
|---|---|---|---|
| `build_players(player_info)` | 原始玩家信息行数组 | `PlayerDirectory` | players.json 基础行与索引 |
| `build_match(header, tickrate, team_a_name_opt, team_b_name_opt, rounds)` | 服务端头、tickrate、队名、回合行 | `MatchRow` | match.json |
| `build_kills(deaths, players, round_model, tickrate)` | 死亡原始行、玩家目录、回合模型、tickrate | `Vec<KillRow>` | kills.json |
| `annotate_trades(kills, players, trade_window_ticks)` | 击杀数组引用、玩家目录、补枪窗口 | `()` | 原地标记 `trade_kill` / `trade_death` |
| `build_damages(hurts, players, round_model)` | 受伤原始行、玩家目录、回合模型 | `Vec<DamageRow>` | damages.json |
| `build_blinds(blinds, players, round_model, flash_lookup)` | 闪光原始行、玩家目录、回合模型、flash 字典 | `Vec<BlindRow>` | blinds.json |
| `build_bombs(bomb_events, players, round_model)` | 炸弹事件、玩家目录、回合模型 | `Vec<BombRow>` | bombs.json |
| `build_grenades(throws, detonations, inferno_expires, smoke_expires, inferno_fires, players, round_model)` | 投掷、爆炸、过期、火焰点数、玩家目录、回合模型 | `Vec<GrenadeRow》` | grenades.json |
| `build_weapons(spans, players, round_model)` | 武器跨度、玩家目录、回合模型 | `Vec<WeaponSpanRow>` | weapons.json |
| `build_clutches(kills, rounds, players)` | 击杀行、回合行、玩家目录 | `Vec<ClutchRow》` | clutches.json |
| `build_economies(economy_raw, players, round_model, rounds)` | 经济样本、玩家目录、回合模型、可变回合行引用 | `Vec<EconomyRow》` | playerEconomies.json，并回填 team_a_economy / team_b_economy |
| `build_player_stats(bomb_events, players, round_model, rounds, kills, blinds, damages, clutches)` | 炸弹事件、玩家目录、回合模型、回合行、击杀、闪光、伤害、残局 | `Vec<PlayerStatsRow>` | playerStats.json |

其中 `team_a_name_opt` / `team_b_name_opt` 是可选队名，回退到 header 中的 `team_name_t` / `team_name_ct`；若仍为空则不写入该队的 name 字段。

**Section sources**
- [events.rs:63-200](file://crates/cs2df/src/events.rs#L63-L200)
- [events.rs:201-260](file://crate s/cs2df/src/events.rs#L201-L260)
- [events.rs:298-420](file://crates/cs2df/src/events.rs#L298-L420)
- [events.rs:520-620](file://crates/cs2df/src/events.rs#L520-L620)
- [events.rs:620-719](file://crates/cs2df/src/events.rs#L620-L719)
- [events.rs:719-1214](file://crates/cs2df/src/events.rs#L719-L1214)
- [events.rs:1214-1716](file://crates/cs2df/src/events.rs#L1214-L1716)
- [events.rs:1717-2063](file://crates/cs2df/src/events.rs#L1717-L2063)

## 辅助取整与坐标语义

### 非有限值归零

`round_ties_even_i64(v: f64) -> i64` 首先检查 `!v.is_finite()`：当输入为 `NaN`、`+inf`、`-inf` 时直接返回 `0`，否则调用 Rust 标准的“四舍六入五成双”取整并转为 `i64`。

这解决了 demo 事件中常见位置异常值导致的数值污染。

### 小数位精度截断

`round_f64(v: f64, decimals: u32) -> f64` 同样先判断非有限值并返回 `0.0`，随后按位数计算缩放因子：

- 把 `v * 10^decimals` 进行四舍六入五成双。
- 再除以相同缩放因子还原数量级。

该函数被多处用作稳定输出：闪光持续时间保留 3 位小数，`build_match` 时长向下推导后保留 1 位小数，最终 ADR、KAST、平均每回合 utility 伤害和两次闪光持续时长都使用 `round_f64(..., 2/3)`。

```mermaid
flowchart TD
    Start(["浮点输入 v"]) --> Finite{"is_finite ?"}
    Finite -->|"否"| Zero["返回 0 或 0.0"]
    Finite -->|"是"| Factor["计算 10^decimals"]
    Factor --> Scale["乘以缩放因子"]
    Scale --> Round["四舍六入五成双"]
    Round --> Restore["除以缩放因子"]
    Restore --> End(["返回截断结果"])
    Zero --> End
```

[此图为概念流程图，不直接映射具体代码结构]

`Pos3::from_opts` 与 `Pos3::from_opts_nullable` 是这两个取整函数的主要使用者。前者把所有空值或非有限值统一替换为 `0`，后者在三者全为空时返回 `None`，否则至少有一个非空轴才构造有效 `Pos3`。

| 构造方法 | 空值传播语义 | 适用场景 |
|---|---|---|
| `Pos3::from_opts(x, y, z)` | 空值或非有限 → `0` | 受害者终态、炸弹 Actor 位置 |
| `Pos3::from_opts_nullable(x, y, z)` | 三轴全空或非有限 → `None` | 攻击者位置、武器持有端点 |

**Section sources**
- [events.rs:12-47](file://crates/cs2df/src/events.rs#L12-L47)
- [events.rs:201-235](file://crates/cs2df/src/events.rs#L201-L235)

## 玩家集合与索引结构

### PlayerRow 与不可序列化 ID

`PlayerRow` 保存对外暴露字段：

| 字段 | 类型 | 说明 |
|---|---|---|
| `steamId64` | `String` | 向外的 64 位 Steam ID 字符串表示 |
| `name` | `String` | 显示名，空名回退为 `steamId64` 字符串 |
| `team_key` | `TeamKey` | 队伍标识 |
| `crosshair_code` | `Option<String>` | 准星码，可为空 |
| `steam_id_num` | `u64` | 仅用于内部查找，带 `#[serde(skip)]` |

`steam_id_num` 用 `#[serde(skip)]` 的关键原因是：对外契约只应暴露 `steamId64` 字符串。数字形式虽可逆，但可能违反最小泄露原则，且与 JSON 字段命名不一致。

### PlayerDirectory

`PlayerDirectory` 由三部分组成：

- `rows`：已排序的玩家行列。
- `index_by_sid`：从 `u64` Steam ID 查 `usize` 内部索引。
- `team_by_sid`：从 `u64` Steam ID 查 `TeamKey`。

构造函数 `new(rows)` 以两遍插入构建两个 HashMap，容量预设为 rows 长度。查找接口如下：

| 方法 | 语义 |
|---|---|
| `idx(sid)` | 先经 `valid_sid64` 过滤非法值，再从 `index_by_sid` 取内部索引，失败返回 `None` |
| `team(sid)` | 同样先校验，再从 `team_by_sid` 取队别 |
| `team_of_index(i)` | 基于已验证的内部索引直接读取 `rows[i].team_key`，不做二次查找 |

这种设计让常规流程中“玩家存在性检查 + 队别读取”的热点路径只发生一次哈希查找。

### build_players 的去重与过滤

`build_players` 的行为包含五个关键步骤：

1. 跳过无效 Steam ID。
2. 用 `HashSet` 去重重复 ID。
3. 仅接受 `team_num` 为 `2` 或 `3` 的行；其他值直接跳过，不会成为自由人记录。
4. 空 name 回退为 `steamId64.to_string()`。
5. 先按 `TeamKey` 排序，再按 `steam_id_num` 排序，最后交给 `PlayerDirectory::new` 建立索引。

这种稳定排序保证同一队伍内玩家顺序确定性，从而让 `PlayerDirectory.index_by_sid`、`team_by_sid` 以及 `build_clutches` 中通过固定 offset 分配的 index 在不同 demo 间保持相对稳定。

```mermaid
flowchart LR
    Info["PlayerInfoRow"] --> Valid{"valid_sid64 ?"}
    Valid -->|"否"| Drop1["丢弃"]
    Valid -->|"是"| Seen{"首次出现 ?"}
    Seen -->|"否"| Drop2["去重丢弃"]
    Seen -->|"是"| Team{"team_num == 2 或 3 ?"}
    Team -->|"否"| Drop3["丢弃"]
    Team -->|"是"| Row["构造 PlayerRow"]
    Row --> Sort["按队别、SID 排序"]
    Sort --> Dir["PlayerDirectory.new"]
```

[此图为概念流程图，不直接映射具体代码结构]

**Section sources**
- [events.rs:49-136](file://crates/cs2df/src/events.rs#L49-L136)

## 比赛元数据构建

`build_match` 的职责是把服务端的 header、tickrate、回合结果汇总为 `MatchRow`。其核心计算包括：

| 输出字段 | 数据来源 |
|---|---|
| `map_name` | header 的 `map_name`，trim 后为空使用 `"unknown"` |
| `server_name` | header 的 `server_name`，trim 后为空则省略 |
| `source` | 固定为 `"demo"` |
| `duration_seconds` | header 的 `playback_time`；不足 0 则回退为最大 `end_tick / max(tickrate, 1)`，保留 1 位小数；再小于等于 0 则强制为 `1.0` |
| `team_a.name` | 显式传入值，否则回退至 header 的 `team_name_t` |
| `team_b.name` | 显式传入值，否则回退至 header 的 `team_name_ct` |
| `team_a.score` | 获胜队别为 `TeamA` 的回合数 |
| `team_b.score` | 获胜队别为 `TeamB` 的回合数 |

值得注意的是，`build_match` 返回的是 `MatchRow`，而文档目标中提到的 `team_a`、`team_b`、`score`、`map_name` 都在该结构的子结构中定义。这与 `match.json` schema 保持一致。

**Section sources**
- [events.rs:170-260](file://crates/cs2df/src/events.rs#L170-L260)

## 击杀链构建

`build_kills` 的签名是：

`build_kills(deaths: &[DeathRawRow], players: &PlayerDirectory, round_model: &RoundModel, tickrate: i64) -> Vec<KillRow>`

筛选条件按顺序为：

1. 通过 `active_event_round_number` 判定事件属于活动回合范围；
2. 受害者必须存在于玩家目录；
3. 受害者在当前回合的队别必须在 `round_model.side_map` 中；
4. `weapon` 为空则丢弃；
5. 攻击者与协助者通过 `players.idx` 转换，空值允许；
6. `flash_assist` 需要 `assistedflash` 为真且 `assister_steamid` 能成功查表。

随后调用 `annotate_trades(&mut out, players, 6 * max(tickrate, 1))`，对同回合内最多间隔 `6 × tickrate`  ticks 的攻击者-受害者配对做补枪判断：若后续击杀由前一名受害者反击完成，则两者均标记补枪关系。

```mermaid
sequenceDiagram
    participant Input as "DeathRawRow"
    participant Round as "RoundModel"
    participant Players as "PlayerDirectory"
    participant Out as "Vec KillRow"
    participant Trade as "annotate_trades"

    Input->>Round: active_event_round_number(tick, total_rounds_played)
    Round-->>Input: round_number 或 None
    Input->>Players: idx(user_steamid)
    Players-->>Input: victim_index
    Input->>Round: side_map 查询 (round_number, victim_team)
    Round-->>Input: 是否有效队伍
    Input->>Out: push KillRow
    Out->>Trade: annotate_trades(kills, players, 6*max(tickrate))
    Trade->>Players: team_of_index(...)
    Trade-->>Out: 更新 trade_kill / trade_death
```

**图示来源**
- [events.rs:298-420](file://crates/cs2df/src/events.rs#L298-L420)

`KillRow` 中的关键推导字段包括：

| 字段 | 含义 |
|---|---|
| `killer_index` | 攻击者内部索引 |
| `victim_index` | 受害者内部索引 |
| `assister_index` | 协助者 |
| `flash_assister_index` | 仅当 `assistedflash` 且协助者可定位时填写 |
| `headshot` | 爆头标记 |
| `flash_assist` | 闪光助攻需同时满足 flag 与索引 |
| `trade_kill` / `trade_death` | 补枪双向标记 |
| `penetrated_objects` | 穿透数，作为 wallbang 统计基数 |

**Section sources**
- [events.rs:298-420](file://crates/cs2df/src/events.rs#L298-L420)

## 伤害记录构建

`build_damages` 接收 `&[HurtRawRow]`，返回 `Vec<DamageRow>`。

其处理顺序为：

1. 按 tick 排序，保证同玩家的生命值轨迹有序；
2. 事件必须通过活动回合判定；
3. 受害者必须可映射为玩家；
4. 受害者队伍必须参与该回合；
5. `weapon` 不能为空；
6. 维护 `(round_number, victim_index)` 维度上的剩余生命值映射。

关键设计点是 `health_damage = raw.max(0).min(health_before)`：每次伤害不能超过该玩家在当次累积状态中的剩余血量，从而防止伤害溢出。同时输出 `health_damage_raw`，使下游仍能获得原始受击值。

| 输出字段 | 说明 |
|---|---|
| `health_damage_raw` | 原始 `dmg_health` |
| `health_damage` | 裁剪后的有效生命值伤害 |
| `armor_damage` | 防弹护甲扣除量 |
| `victim_health_before` | 本次伤害前的预估生命值 |
| `victim_armor_after` | 本次伤害后的护甲值，上限为 `100` |
| `attacker_position` | 通过 `from_opts_nullable`，空值时为 `None` |
| `victim_position` | 通过 `from_opts`，空值时为 `0` |

**Section sources**
- [events.rs:500-620](file://crates/cs2df/src/events.rs#L500-L620)

## 闪光命中构建

`build_blinds` 接收四个参数，其中 `flash_lookup: &HashMap<(i64, i64), String>` 是本模块对外约定中最容易被误解的部分。

它的键是 `(round_number, effect_tick)`，值是唯一 flash ID 字符串；`effect_tick` 即闪光爆炸生效 tick。之所以采用这种索引方式，是因为 `FlashBang` 类事件的原始行通常只记录攻击者与被闪者，没有携带 grenade entity id。真正的 grenade 实体 ID 由更上层的 grenades 构建阶段根据投掷 tick 与 entity id 生成。

因此 `build_blinds` 必须：

- 先做活动回合判定；
- 查找攻击者和被闪者的内部索引；
- 要求两支队伍都能在当前回合找到队别映射；
- 把 `blind_duration` 限制在 `[0.0, 6.0]`，非有限值变为 `0.0`；
- 用 `flash_lookup.get(&(round_number, tick))` 回填 `flash_id`；
- 把持续时间以 `round_f64(dur, 3)` 保留 3 位小数。

**collision resolution** 的含义是：如果多个 flash 在同一回合同一 tick 附近发生，仅靠 tick 无法唯一区分。由上游负责生成 `flash_lookup`，保证 `(round_number, effect_tick)` 是唯一主键；`build_blinds` 只做查表，不做模糊匹配，避免错误地把一个 flash 绑定到另一个 flash 的事件上。

```mermaid
flowchart TD
    Raw["BlindRawRow"] --> Round["active_event_round_number"]
    Round --> Attackers{"attacker 可定位 ?"}
    Attackers -->|"否"| Skip["丢弃"]
    Attackers -->|"是"| Victims{"flashed 可定位 ?"}
    Victims -->|"否"| Skip
    Victims -->|"是"| Teams{"双方队伍均有侧别映射 ?"}
    Teams -->|"否"| Skip
    Teams -->|"是"| Lookup["flash_lookup.round_number, tick"]
    Lookup --> Duration{"blind_duration 有限 ?"}
    Duration -->|"是"| Clamp["不超过 6.0"]
    Duration -->|"否"| Zero["0.0"]
    Clamp --> Build["Build BlindRow"]
    Zero --> Build
```

[此图为概念流程图，不直接映射具体代码结构]

**Section sources**
- [events.rs:620-680](file://crate s/cs2df/src/events.rs#L620-L680)

## 手雷与燃烧物生命周期

`build_grenades` 是当前逻辑最复杂的一个构建函数，其输入包括：

- 投掷事件
- 爆炸事件
- 燃烧物过期事件
- 烟雾过期事件
- 火焰区域事件
- 玩家目录
- 回合模型

### 行类型与生命周期

| 行类型 | 含义 |
|---|---|
| `GrenadeThrowRaw` | 一次投掷，含 grenade entity id、type、tick、destroy_tick、steamid、x/y/z |
| `GrenadeDetonationRaw` | 一次爆炸或触发，含 grenade type、user steamid、entity id、位置 |
| `GrenadeExpireRaw` | 过期事件，例如 molotov 烧完、smoke 散掉 |
| `InfernoFireRaw` | 一段火焰区域的多点坐标 |
| `GrenadeRow` | 最终产物，描述一次 grenade 的 throw / effect / destroy 窗口 |

### 构建流程

1. 将所有投掷事件转换为内部 `ThrowItem`，并跳过无法定位到回合的事件。
2. 按 tick 排序投掷。
3. 遍历爆炸事件：
   - 过滤非活动回合；
   - 在同回合同类型、tick 不大于爆炸 tick 的投掷中找最新者；
   - 若无法匹配，则回退到爆炸行的 x/y/z 与 entity id；
   - 烟雾手雷不继承 `destroy_tick`。
4. Molotov 若无已知 destroy，则在回合活动期内按最近未来过期事件的二维平方距离选择最近的未使用过期事件。
5. Smoke 通过 `(round_number, entity_id)` 收集所有过期 tick，选出大于 effect tick 且在事件结束前的首个 tick 作为寿命结束。
6. 火焰点数尝试两阶段绑定：
   - 阶段 A：优先使用爆炸事件的 `entity_id` 精确匹配；
   - 阶段 B：若未命中，则以火焰区质心与爆炸位置的距离判断，距离上限为 512 游戏单位，时间差上限为 96 ticks，同时尽量匹配相同投掷者。
7. 最后清空临时 `entity_id`，因为该字段仅用于内部配对。

```mermaid
flowchart TD
    Throws["投掷事件"] --> ToThrowItems["ThrowItem"]
    ThrowItems --> Sorted["按 tick 排序"]
    Detonations["爆炸事件"] --> Match{"找到匹配投掷 ?"}
    Match -->|"是"| UseThrow["使用投掷位置与 destroy_tick"]
    Match -->|"否"| Fallback["使用爆炸位置与实体ID"]
    UseThrow --> SmokeCheck{"烟雾 ?"}
    SmokeCheck -->|"是"| NoDestroy["不设 destroy_tick"]
    SmokeCheck -->|"否"| KeepDestroy["保留 destroy_tick"]
    Fallback --> FilterTick["throw_tick <= 0 则丢弃"]
    FilterTick --> Players{"投掷者可定位 ?"}
    Players -->|"否"| Drop
    Players -->|"是"| SideCheck{"队伍有侧别 ?"}
    SideCheck -->|"否"| Drop
    SideCheck -->|"是"| Output["GrenadeRow"]
    Output --> MolotovCheck{"Molotov 且无 destroy ?"}
    MolotovCheck -->|"是"| FindExpire["最近未来过期事件"]
    MolotovCheck -->|"否"| NextStep
    FindExpire --> NextStep["烟雾实体ID寿命"]
    NextStep --> InfernoMatch["火焰区两阶段绑定"]
    InfernoMatch --> ClearEntityID["清空 entity_id"]
    ClearEntityID --> Done["输出 GrenadeRow"]
```

**图示来源**
- [events.rs:719-1214](file://crates/cs2df/src/events.rs#L719-L1214)

**Section sources**
- [events.rs:719-1214](file://crates/cs2df/src/events.rs#L719-L1214)

## 武器持有窗口

`build_weapons` 接收 `&[WeaponSpanRaw]`，返回 `Vec<WeaponSpanRow>`。

每个 `WeaponSpanRaw` 已经由上游按回合开始或冻结结束切分，但本函数仍执行严格窗口校验：

1. `start_tick` 必须能映射到回合；
2. 必须能取得该回合 window；
3. 必须能取得事件结束 tick；
4. `start_tick >= freeze_end_tick`；
5. `end_tick <= event_end`；
6. `start_tick <= end_tick`；
7. 武器名必须可通过 `normalize_weapon_name` 规范化；
8. C4 直接被排除。

输出按 `(round_number, start_tick, entity_id)` 排序，保证同一回合内的武器窗口确定。

| 输出字段 | 说明 |
|---|---|
| `round_number` | 事件所属回合 |
| `entity_id` | 武器实体ID，用于跨事件关联 |
| `weapon` | 规范化的武器名 |
| `start_tick` / `end_tick` | 该玩家持有武器的时间窗 |
| `previous_owner_index` | 上一任拥有者的内部索引 |
| `start_position` / `end_position` | 快照位置坐标 |

**Section sources**
- [events.rs:1214-1290](file://crates/cs2df/src/events.rs#L1214-L1290)

## 残局识别

`build_clutches` 接收 `kills`、`rounds` 和 `players`，返回 `Vec<ClutchRow》`。

残局定义的关键是：

- 进入某次击杀后，自己队伍恰好只剩 1 人活着；
- 对手队伍至少有 1 人活着；
- 对同一个玩家只记录一次残局，即使后续还有更多击杀；
- 残局存活人数为对立面当前存活人数；
- `won` 取决于本轮获胜队别是否与残局者队别一致；
- `survived` 为 `true` 表示该玩家在本轮全部击杀中都没有死亡；
- `kill_count` 为后续对敌方击杀次数，并钳制在 5。

实现细节包括：

1. 按 round_number 分组击杀。
2. 按队伍预先分配 `team_a_players` 与 `team_b_players` 索引集合。
3. 对每轮击杀按 tick 排序，收集所有受害者。
4. 扫描击杀，逐步累加死亡集合，动态计算各自存活玩家。
5. 当己方存活数为 1 且对方存活数不为 0 时检测残局。
6. `kill_count` 通过 `active_kills[kill_pos + 1..]` 区间计数，即残局发现时刻之后的额外击杀。

```mermaid
flowchart TD
    Rounds["RoundRow"] --> Group["按回合分组 KillRow"]
    Group --> Active["过滤 tick 不超过回合结束"]
    Active --> DeadSet["累计受害者集合"]
    DeadSet --> Alive["计算双方存活玩家集合"]
    Alive --> Solo{"己方存活 == 1<br/>且敌方存活 > 0"}
    Solo -->|"否"| NextKill["下一击杀"]
    Solo -->|"是"| Record["记录 ClutchRow"]
    Record --> Killed{"之前已检测到?"}
    Killed -->|"是"| NextKill
    Killed -->|"否"| KillCount["计算后续敌方击杀数"]
    KillCount --> Update["更新 won / survived / kill_count"]
```

[此图为概念流程图，不直接映射具体代码结构]

**Section sources**
- [events.rs:1290-1370](file://crates/cs2df/src/events.rs#L1290-L1370)

## 个人经济与回合经济分类

### 个人经济分类算法

`economy_type` 的判断优先级如下：

1. 第 1 或 13 回合直接为 `Pistol`；
2. 装备价值 ≥ 4000 为 `Full`；
3. 花费 < 1000 且装备价值 < 1000 为 `Eco`；
4. 初始余额 > 0 且实际花费占初始余额比例 ≥ 80% 为 `Force`；
5. 其余情况为 `Semi`。

注意：第 4 条依赖 `start_balance > 0`，避免除法除零或误判；最终比例使用浮点比较。

### 个人经济输出

`build_economies` 的签名是：

`build_economies(economy_raw: &[EconomyRawRow], players: &PlayerDirectory, round_model: &RoundModel, rounds: &mut [RoundRow]) -> Vec<EconomyRow>`

它对每条样本做以下处理：

1. 用冻结结束 tick 倒查回合编号；
2. 找不到回合或回合编号 ≤ 0 时丢弃；
3. 玩家不存在时丢弃；
4. 队伍不在侧别映射中时丢弃；
5. 通过 `economy_type` 决定 `eco_type`；
6. 通过 `classify_inventory` 拆出主武器、副武器、手雷数量与类型列表；
7. 把 `armor > 0` 记为 `has_armor`。

### 队伍投票

`team_economy_vote(types)` 把各类型在 `ECO_ORDER` 中的位置映射为计数数组，找出最高票数，并选择最低索引的并列类型；若类型为 `Eco` / `Full` 等之外的未知值会被忽略。

### 回合经济学回填规则

`build_economies` 同时修改传入的 `rounds`：

| 回合类型 | TeamA 经济 | TeamB 经济 |
|---|---|---|
| 第 1 回合 | `Pistol` | `Pistol` |
| 第 13 回合 | `Pistol` | `Pistol` |
| 第 2 回合且第 1 回合获胜者为该队 | `Full` | 看票 |
| 第 14 回合且第 13 回合获胜者为该队 | `Full` | 看票 |
| 其他回合 | 看票 | 看票 |
| 无任何样本 | 默认 `Semi` | 默认 `Semi` |

这个设计保证了 pistol 回合不被个人样本覆盖，而加时赛第 14 回合的回攻方获得 `Full`。测试用例明确说明了这一点，并要求 `build_economies` 仍为第 2、14 回合保留玩家级 `eco_type`，仅改动回合级别的经济分类。

**Section sources**
- [events.rs:1214-1370](file://crates/cs2df/src/events.rs#L1214-L1370)
- [events.rs:1515-2063](file://crates/cs2df/src/events.rs#L1515-L2063)

## 玩家综合统计

`build_player_stats` 是当前模块最大的聚合函数，其签名是：

`build_player_stats(bomb_events, players, round_model, rounds, kills, blinds, damages, clutches) -> Vec<PlayerStatsRow>`

### 累计结构

`StatsAccum` 把单个玩家的原始计数与回合集合并在一起：

| 集合 | 用途 |
|---|---|
| `rounds_with_kill` | KAST 与 per-round kill count |
| `rounds_with_death` | KAST 与 first death |
| `rounds_with_assist` | KAST |
| `rounds_traded` | KAST 中 traded 回合 |

### 击杀统计

对每个 `KillRow`：

- 总是增加受害者 deaths 与对应回合死亡集合；
- 区分 combat death 与 bomb death；
- 若击杀者是自身以外的玩家，则视为玩家击杀；
- 只有对敌方击杀时才计入进攻方 kills、headshot、no_scope、wallbang、per-round kill count；
- 补枪击杀与补枪死亡分别累计；
- 普通助攻与闪光助攻分别累计。

### 包相关统计

只对 `Planted` 与 `Defused` 做计数，并把回合号放在有效回合后才计入。

### 首杀与首次死亡

按 tick 排序击杀：

- 每个回合的第一个敌方击杀者成为 `first_kill_count` 候选；
- 每个回合的第一个受害者成为 `first_death_count` 候选。

### 多杀与团灭

`kills_per_round` 统计每人每回合击杀数，并按 1、2、3、4、≥5 分桶。

### 多人击杀

通过 `collateral_groups` 按 `(killer_index, tick)` 聚合击杀，当同一 tick 中出现 ≥ 2 个敌方击杀，认为是一次 collateral，并累加 `collateral_kill_count`。

### 伤害统计

对 `DamageRow`：

- 忽略自伤；
- 忽略友军伤害；
- 累加健康与护甲伤害；
- 若武器名是小写的 `hegrenade`、`inferno`、`molotov`、`incendiary`，则加入 `utility_damage`。

### 闪光统计

`enemy_flash_duration_seconds` 用于不同队伍间的闪光，`team_flash_duration_seconds` 用于同队闪光。

### KAST

KAST 的回合判定是“至少满足其一”：

- 该回合有击杀；
- 该回合有助攻；
- 该回合没有死亡；
- 该回合有补枪。

### 最终比率

| 字段 | 计算方式 |
|---|---|
| `adr` | 总伤害 / total_rounds，保留 2 位小数 |
| `kast` | KAST 回合占比 × 100，保留 3 位小数 |
| `average_utility_damage_per_round` | utility 伤害 / total_rounds，保留 2 位小数 |
| `enemy_flash_duration_seconds` | 原值保留 3 位小数 |
| `team_flash_duration_seconds` | 原值保留 3 位小数 |

**Section sources**
- [events.rs:1370-1716](file://crates/cs2df/src/events.rs#L1370-L1716)

## 数据流与依赖关系

```mermaid
graph LR
    RawEvents["上游原始事件"] --> EventBuilders["events.rs build_*"]
    SubDirs["rounds.rs"] --> RoundModel["RoundModel"]
    SubDirs --> Sids["valid_sid64"]
    Enums["enums.rs"] --> Types["TeamKey / GrenadeType / EconomyType"]
    Types --> Builders
    Sids --> Builders
    RoundModel --> Builders

    Builders --> Match["MatchRow"]
    Builders --> PlayersRow["PlayerRow"]
    Builders --> KillOut["KillRow"]
    Builders --> DamageOut["DamageRow"]
    Builders --> BlindOut["BlindRow"]
    Builders --> BombOut["BombRow"]
    Builders --> GrenadeOut["GrenadeRow"]
    Builders --> WeaponOut["WeaponSpanRow"]
    Builders --> ClutchOut["ClutchRow"]
    Builders --> EcoOut["EconomyRow"]
    Builders --> StatOut["PlayerStatsRow"]

    KillsCollect["build_kills 输出"] --> Clutches["build_clutches"]
    KillsCollect --> Stats["build_player_stats"]
    DamagesCollect["build_damages 输出"] --> Stats
    BlindsCollect["build_blinds 输出"] --> Stats
    ClutchOutput["build_clutches 输出"] --> Stats
    BombsCollect["build_bombs 输出"] --> Stats
```

**图示来源**
- [events.rs:12-2063](file://crates/cs2df/src/events.rs#L12-L2063)
- [rounds.rs:1-200](file://crates/cs2df/src/rounds.rs#L1-L200)

## 性能特性与建议

现有实现已考虑以下性能模式：

| 优化点 | 实现位置 |
|---|---|
| 向量预留容量 | `PlayerDirectory::new` 按 rows 长度预分配 HashMap |
| 内联查找 | `idx`、`team`、`team_of_index` 使用 `#[inline]` |
| 非有限值快速短路 | `round_ties_even_i64`、`round_f64` 首先判断 `is_finite` |
| 排序驱动聚合 | damage 按 tick 排序，补枪窗口按 round/tick 排序，武器按 triple 排序 |
| 单次查找替代多次哈希 | `team_of_index` 接受内部索引而非再次 lookup |

需要注意的潜在瓶颈：

- `build_grenades` 中 fire_points 空间匹配是双重循环，复杂度约为 O(grenades × inferno_fires)。
- `build_player_stats` 中 `rounds_with_kill`、`rounds_with_death` 等 HashSet 在回合较多时有内存与常数开销。
- `build_players` 先 push 再 sort，而不是边迭代边排序，适合小规模玩家集；大规模 demo 应考虑增量插入策略。

建议：

- 若日志显示 `build_grenades` 耗时较高，可优先限制 fire points 过滤范围。
- `build_player_stats` 目前接受过多参数，已在注释中标记 `allow(clippy::too_many_arguments)`，重构时可改用单一上下文对象。
- `round_for_event` 中针对负 tick 返回 `total_rounds_played + 1` 属于兼容降级逻辑，新增行为应避免误用它覆盖真实回合。

**Section sources**
- [events.rs:85-136](file://crates/cs2df/src/events.rs#L85-L136)
- [events.rs:201-260](file://crates/cs2df/src/events.rs#L201-L260)
- [events.rs:360-420](file://crates/cs2df/src/events.rs#L360-L420)
- [events.rs:719-1214](file://crates/cs2df/src/events.rs#L719-L1214)
- [events.rs:1370-1716](file://crates/cs2df/src/events.rs#L1370-L1716)

## 常见问题排查

### playerIndex 引用失效

**症状**：某个伤害、击杀或经济记录的 `*_index` 为 `None` 或指向错误玩家。

**原因**：

- `PlayerDirectory` 只在 `build_players` 中由 `PlayerInfoRow` 构造。
- 若上游 `valid_sid64` 过滤过该玩家，后续任何 `players.idx(sid)` 都会返回 `None`。
- `build_players` 只接受 `team_num == 2 || team_num == 3`，其他值会被整体丢弃。
- 玩家 ID 去重后，第二次出现的同名玩家会被丢弃，可能导致后续事件找不到新实例。

**处理方法**：

1. 确认上游 `steamid` 是否在 10^13 ~ 10^16 开区间。
2. 确认队伍编号为 2 或 3。
3. 确认玩家没有被重复 ID 清理。
4. 不要把 `steam_id_num` 当作 JSON 对外字段查看。

### 跨回合事件归属错误

**症状**：事件出现在第 N 回合，但实际应为第 N-1 回合末尾。

**原因**：

- `active_event_round_number` 会拒绝发生在 `freeze_end_tick` 之前或超过 `event_end_tick` 的事件。
- `RoundModel.event_end_by_round` 会取下一个回合的开始时间与 `next_start_tick` 的最小值减一作为事件结束边界。
- 若 `next_start_tick` 缺失，则回退到 `end_tick`。
- `build_bombs` 和 `build_grenades` 使用独立于 `active_event_round_number` 的窗口判断，因此可能出现两处以略微不同规则筛除数据。

**处理方法**：

1. 检查 `round_model.event_end_tick(n)` 是否正确。
2. 检查上游注入的 `next_start_tick`。
3. 对于炸弹与手雷，优先信任各自 `window.start_tick <= tick && tick <= event_end` 的判定。
4. 不要仅依赖 `round_for_tick`，因为它是基于 `start_tick` 的二分边界，不包含冻结结束过滤。

### flash 命中与 grenade 命中区分不清

**症状**：flashes 缺少 `flash_id`，或 duration 为 0，或闪光 ID 被错误绑定到另一颗 flash。

**原因**：

- `flash_lookup` 必须以 `(round_number, effect_tick)` 为键。
- `build_blinds` 不会自行计算或猜测 flash id，只能查表。
- 如果 `effect_tick` 不等于原始爆炸 tick，就会查不到记录。
- `blind_duration` 大于 6.0 会被强制降到 6.0，非有限值变成 `0.0`。

**处理方法**：

1. 确保 grenades 构建阶段生成 `flash_lookup` 时使用爆炸 tick，而不是投掷 tick。
2. 确认 `round_number` 来自 `effect` 所在回合，而不是投掷回合。
3. 若同一 tick 有多个 flash，需要上游保证 key 唯一性。
4. 不要通过闪光时间差模糊匹配；正确做法是让上游建立 stable flash id。

**Section sources**
- [events.rs:60-136](file://crates/cs2df/src/events.rs#L60-L136)
- [events.rs:261-297](file://crates/cs2df/src/events.rs#L261-L297)
- [events.rs:620-680](file://crates/cs2df/src/events.rs#L620-L680)
- [rounds.rs:80-150](file://crates/cs2df/src/rounds.rs#L80-L150)

## 结论

`events.rs` 是 cs2df 中把中间事件转成稳定 JSON 的核心层。它的稳健性依赖三个约定：

1. 所有 tick 都要经过回合模型的时间归属和冻结边界过滤；
2. 所有玩家相关查找都要走 `PlayerDirectory`，并且先用 `valid_sid64` 防御非法 ID；
3. 所有浮点输出都要通过 `round_f64` 做有限值判断与小数位约束。

`build_players`、`build_kills`、`build_damages`、`build_blinds`、`build_bombs`、`build_grenades`、`build_weapons`、`build_clutches`、`build_economies`、`build_player_stats` 构成一条清晰的流水线：越下游的函数越依赖上游的输出质量，特别是 `round_model`、`PlayerDirectory`、`kills`、`damages`、`blinds`、`clutches` 之间的索引一致性。贡献者新增字段时，应优先考虑：

- 是否在 `round_for_event` 允许的窗口内；
- 是否会把无效 ID 或超出窗口的事件静默丢弃；
- 是否会造成玩家索引漂移；
- 是否需要为下游留出扩展接口而非强耦合。

**Section sources**
- [events.rs:12-2063](file://crates/cs2df/src/events.rs#L12-L2063)
- [rounds.rs:1-200](file://crates/cs2df/src/rounds.rs#L1-L200)