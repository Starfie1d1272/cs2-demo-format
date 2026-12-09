# 事件行类型与 PlayerDirectory 索引结构

<cite>
**本文档引用的文件**
- [events.rs](file://crates/cs2df/src/events.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [lib.rs](file://crates/cs2df/src/lib.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：最小可运行示例](#附录最小可运行示例)

## 简介

本文件（`crates/cs2df/src/events.rs`）是 CS2 演示解析管线中「事件数据模型」的核心定义层。它承担两方面的职责：

1. **结构化输出类型**：把从 DEMO 协议第二遍（second_pass / collect_data）抽取出来的原始事件行（以 `*RawRow` 命名、未加 `Serialize` 的传输态中间结构）转成带 JSON 序列化约定、字段语义清晰、类型安全的输出态行（`*Row`），例如 `KillRow`、`DamageRow`、`BlindRow`、`BombRow`、`GrenadeRow`、`WeaponSpanRow`、`ClutchRow`、`EconomyRow`、`PlayerStatsRow`，以及跨文件共享的 `Pos3`、`PlayerRow`、`PlayerDirectory`、`TeamMatchInfo`、`MatchRow`。
2. **玩家索引构建**：通过 `build_players` 与 `PlayerDirectory` 在 O(n) 时间内建立 `steam_id64 → player_index` 与 `steam_id64 → TeamKey` 两张哈希表，使得所有下游 `build_*` 函数都能用 `Option<u64>` 直接查表拿到 `usize` 引用，从而保持调用端代码简洁且不暴露内部 sid 数值。

本文面向理解该数据模型与跨文件引用机制的贡献者，逐一解释辅助函数、位置结构、玩家索引、回合窗口守卫逻辑，以及全部 `*RawRow` 到 `*Row` 的转换映射，并给出排障建议与最小示例。

## 项目结构

该模块位于 `crates/cs2df/src/` 下，是一个独立的库 crate，由顶层 `lib.rs` 重新导出关键符号，对外部（如 `parse.rs`、`main.rs`、`merge.rs`、`streams.rs`、`validate.rs`）提供服务。

```mermaid
graph TB
    subgraph "cs2df crate"
        Lib["lib.rs<br/>重导出公共 API"]
        Events["events.rs<br/>事件行 + PlayerDirectory"]
        Rounds["rounds.rs<br/>RoundModel / RoundRow / PlayerInfoRow"]
        Enums["enums.rs<br/>TeamKey / GrenadeType / BombEventKind"]
        Batch["batch.rs"]
        Merge["merge.rs"]
        Streams["streams.rs"]
        Main["main.rs"]
    end

    Lib --> Events
    Lib --> Rounds
    Lib --> Enums
    Events --> Rounds
    Events --> Enums
    Batch --> Events
    Streams --> Events
    Merge --> Events
    Main --> Events
```

**图表来源**
- [events.rs:1-12](file://crates/cs2df/src/events.rs#L1-L12)
- [lib.rs](file://crates/cs2df/src/lib.rs)

**章节来源**
- [events.rs:1-12](file://crates/cs2df/src/events.rs#L1-L12)
- [lib.rs](file://crates/cs2df/src/lib.rs)

## 核心组件

本节聚焦文件中真正决定数据模型稳定性的四个基石元素：**取值规整化函数**、**三维位置结构**、**玩家记录**、**玩家索引目录**。它们共同构成「输入校验 → 数值稳定 → 去重排序 → 双哈希表建索引」这条主线。

### 取值规整化函数：`round_ties_even_i64` 与 `round_f64`

这两个内联函数是整套事件数据的「数值安全阀」。CS2 原始 tick/坐标/伤害值可能来源于协议层缺失或损坏的数据位，因此出现非有限浮点（`NaN` / `±Inf`）是可能的。

| 函数 | 签名 | 行为 | 设计意图 |
| --- | --- | --- | --- |
| `round_ties_even_i64` | `(v: f64) -> i64` | 非有限值返回 `0`；否则执行银行家舍入（四舍六入五成双）后转为 `i64` | 把所有「无法表示的数值」收敛为确定的零，避免下游整数字段收到垃圾值 |
| `round_f64` | `(v: f64, decimals: u32) -> f64` | 非有限值返回 `0.0`；否则按指定小数位数做银行家舍入并截断 | 保证 JSON 中的浮点字段不会出现 `.nan`/`.inf`，同时把重复尾数统一 |

两者的**数值稳定化目标**是一致的：让同一份输入永远产生完全相同的输出。这对测试断言（fixtures 对比）、JSON Schema 校验、以及「同场比赛多次解析结果一致」的要求至关重要。

复用位置举例：

- `Pos3::from_opts` / `from_opts_nullable`：对 x/y/z 逐个调用 `round_ties_even_i64`，确保位置坐标一定是有限整数。
- `build_blinds`：对 `blind_duration` 先限制上限 6.0，再经 `round_f64(dur, 3)` 得到 `duration_seconds`。
- `build_match`：当 demo header 无 `playback_time` 时，用 `round_f64(last_tick / tickrate, 1)` 推算时长。
- `build_player_stats`：统计类汇总后，`adr`、`kast`、`average_utility_damage_per_round`、`enemy_flash_duration_seconds`、`team_flash_duration_seconds` 全部通过 `round_f64` 输出。

**章节来源**
- [events.rs:13-27](file://crates/cs2df/src/events.rs#L13-L27)
- [events.rs:73-93](file://crates/cs2df/src/events.rs#L73-L93)

### 三维位置结构：`Pos3` 及两个构造器

`Pos3` 是最基础的定位类型，三个坐标都是 `i64`，并通过 `#[serde(rename_all = "camelCase")]` 序列化为 `x`/`y`/`z`。

两个构造器的语义差异是本模块最容易踩坑的地方：

| 构造器 | 返回类型 | 空值传播语义 | 典型使用场景 |
| --- | --- | --- | --- |
| `from_opts(x, y, z)` | `Self`（非空） | 每个分量独立过滤非有限值，缺省回退为 `0`；**永不返回 None** | 期望「至少部分位置有意义」的场景：击杀受害者的命中点、武器跨度起止点、炸弹事件位置等 |
| `from_opts_nullable(x, y, z)` | `Option<Self>` | 仅当 **x、y、z 三者全为空或非有限** 时才返回 `None`；否则补齐缺失分量为 0 并返回 `Some(...)` | 攻击者/投掷者位置这类「可能完全未知」的字段 |

关键取舍说明：

- `from_opts` 对缺失坐标默认 `0`，这是「失败快速（fail fast）」策略——如果真实坐标是 0，下游会把它当作原点，但不会静默地把整个位置丢掉。
- `from_opts_nullable` 的「三空则 None」规则，配合 `kill_position`、`attacker_position` 上 `#[serde(skip_serializing_if = "Option::is_none")]`，保证只在确实有坐标时才输出该字段，避免污染 JSON schema。

注意 `build_weapons` 中的特例：`WeaponSpanRow.start_position` 与 `end_position` 直接使用 `{ x, y, z }` 字面量构造，因为这些坐标本身已经是 `i64` 且来自解析后的固定字段，无需再做有限性检查。

**章节来源**
- [events.rs:29-72](file://crates/cs2df/src/events.rs#L29-L72)
- [events.rs:548-557](file://crates/cs2df/src/events.rs#L548-L557)
- [events.rs:1055-1062](file://crates/cs2df/src/events.rs#L1055-L1062)

### 玩家记录与跳过字段：`PlayerRow`

`PlayerRow` 是 `players.json` 中每个玩家的序列化条目，关键字段如下：

| 字段名 | 类型 | 序列化别名/注解 | 语义 |
| --- | --- | --- | --- |
| `steam_id64` | `String` | `rename = "steamId64"` | 对外暴露的玩家 64 位 SteamID 字符串，是 JSON 契约的主键 |
| `name` | `String` | 无别名 | 显示名称；为空时回退为 sid 字符串 |
| `team_key` | `TeamKey` | 无别名 | 队伍标识，用于下游团队维度聚合 |
| `crosshair_code` | `Option<String>` | 无别名 | 个人准星代码，可选 |
| `steam_id_num` | `u64` | `#[serde(skip)]` | **内部数值键，绝不输出到 JSON** |

`steam_id_num` 必须加 `#[serde(skip)]` 的原因非常明确：

1. **避免泄露**：对外 JSON 契约只接受 `steamId64` 字符串。若泄漏出 `steamIdNum` 数值，客户端需要额外处理两种表示，Schema 也会多出未知字段警告。
2. **保留索引键**：`PlayerDirectory::index_by_sid` 的 key 是 `u64`，比字符串匹配快得多。这个字段是「内部查找键」，不进入序列化边界。
3. **防重放歧义**：`steam_id64` 是对外唯一标识，`steam_id_num` 只是等价数值表达，二者强绑定但职责分离。

`team_key` 使用枚举 `TeamKey`（来自 `enums.rs`），其变体 `TeamA`/`TeamB` 参与排序与队别判定。

**章节来源**
- [events.rs:75-83](file://crates/cs2df/src/events.rs#L75-L83)

### 玩家索引目录：`PlayerDirectory`

`PlayerDirectory` 是把「玩家列表」一次性物化成两张查找表的容器：

| 字段 | 类型 | 作用 |
| --- | --- | --- |
| `rows` | `Vec<PlayerRow>` | 序列化输出的玩家行列表（即 players.json 主体） |
| `index_by_sid` | `HashMap<u64, usize>` | steam_id64 数值键 → 该行在 rows 中的下标 |
| `team_by_sid` | `HashMap<u64, TeamKey>` | steam_id64 数值键 → 所属队伍 |

`new(rows)` 的建表过程是一次遍历 O(n)，预先分配容量 `rows.len()` 避免 rehash，然后对每一行把 `r.steam_id_num` 同时插入两张表。这里的关键约定是：**`rows` 的顺序决定了 `playerIndex` 的值**——下标就是 `playerIndex`。

三个查找接口的返回值语义：

| 方法 | 参数 | 返回类型 | 语义 |
| --- | --- | --- | --- |
| `idx(sid)` | `Option<u64>` | `Option<usize>` | 先经 `valid_sid64` 拦截非法侧号，再用 sid 查 `index_by_sid`；sid 无效或不在表中返回 `None` |
| `team(sid)` | `Option<u64>` | `Option<TeamKey>` | 同上前置校验后查 `team_by_sid` |
| `team_of_index(idx)` | `usize` | `TeamKey` | **直接解引用** `rows[idx].team_key`，不校验范围；调用方必须先确保 idx 有效 |

`valid_sid64` 的两处拦截含义不同：

- 在 `idx` / `team` 中，它是**防御性拦截**：上游传 `None` 或超出 64 位 SteamID 范围（`[10_000_000_000_000_000, 100_000_000_000_000)`）时直接短路为 `None`，调用方只需 `match` 或 `if let` 丢弃无效事件。
- 在 `team_of_index` 中**没有校验**，因为此时已经拿到的是「确定有效的下标」——它常用于「已知某行的队伍」（例如判定点位、阵营碰撞），绕过 HashMap 查询以获得更快的路径。

参数类型差异的工程意义：

- 接受 `Option<u64>` 的参数（如 `idx`）对应「上游可能缺少侧号」的事件源，调用方负责决定是否丢弃该行。
- 接受裸 `usize` 的参数（如 `team_of_index`）对应「已确认有效」的上下文，追求极致内联效率（方法标注了 `#[inline]`）。

**章节来源**
- [events.rs:85-115](file://crates/cs2df/src/events.rs#L85-L115)
- [rounds.rs:139-146](file://crates/cs2df/src/rounds.rs#L139-L146)

## 架构总览

下图展示了从原始玩家信息到输出行的完整构建流水线，以及 `PlayerDirectory` 作为中央索引如何被各 `build_*` 函数共用。

```mermaid
flowchart LR
    Input["PlayerInfoRow[]<br/>player_info 输入"] --> BuildPlayers["build_players"]
    BuildPlayers --> Seen{"seen HashSet<br/>去重"}
    Seen --> Filter{"valid_sid64 通过?"}
    Filter --> TeamCheck{"team_num 为 2 或 3?"}
    TeamCheck --> Sort{"按 (team_key, steam_id_num)<br/>稳定排序"}
    Sort --> Dir["PlayerDirectory<br/>rows + index_by_sid + team_by_sid"]

    DeathRawRow["DeathRawRow[]"] --> K["build_kills(players, round_model)"]
    HurtRawRow["HurtRawRow[]"] --> D["build_damages(players, round_model)"]
    BlindRawRow["BlindRawRow[]"] --> B["build_blinds(players, round_model)"]
    BombRawEvent["BombRawEvent[]"] --> BM["build_bombs(players, round_model)"]
    GrenadeThrowRaw[] --> G["build_grenades(...)"]
    WeaponSpanRaw[] --> W["build_weapons(players, round_model)"]

    K --> Stats["build_player_stats(...)"]
    D --> Stats
    B --> Stats
    BM --> Stats
    G --> Stats
    W --> Stats
    Stats --> StatsOut["PlayerStatsRow[]"]
```

**图表来源**
- [events.rs:116-153](file://crates/cs2df/src/events.rs#L116-L153)
- [events.rs:300-380](file://crates/cs2df/src/events.rs#L300-L380)
- [events.rs:452-500](file://crates/cs2df/src/events.rs#L452-L500)
- [events.rs:1588-1615](file://crates/cs2df/src/events.rs#L1588-L1615)

## 详细组件分析

### build_players：去重、过滤、命名回退与稳定排序

`build_players(player_info: &[PlayerInfoRow]) -> PlayerDirectory` 是整条链路的入口函数，它的流程严格而可预测：

1. **初始化**：创建 `seen` `HashSet<u64>` 与 `out` `Vec<PlayerRow>`。
2. **逐行处理**：
   - 用 `valid_sid64(r.steamid)` 过滤掉侧号缺失或范围非法的行；
   - 用 `seen.insert(sid)` 去重——第一次出现的玩家胜出，后续同名侧号行被忽略；
   - `team_num` 只接受 `Some(2)` 映射到 `TeamKey::TeamA`、`Some(3)` 映射到 `TeamKey::TeamB`，其余全部 `continue` 丢弃；
   - 名称取 `r.name` 的 `Option<&str>`，经 `filter(|n| !n.is_empty())` 去掉空串，未命中则回退为 `sid.to_string()`；
   - 构造 `PlayerRow` 并压入 `out`，其中 `steam_id_num` 保存原始 `u64`。
3. **稳定排序**：按 `(team_key, steam_id_num)` 升序比较。`std::slice::sort_by` 是稳定排序，因此在同一 `team_key` 内相同 `steam_id_num` 的行保持输入相对顺序；由于 `seen` 去重保证了 `steam_id_num` 唯一，这等价于「先按队伍分组，组内按侧号升序」。
4. **建目录**：`PlayerDirectory::new(out)` 一次性产出 `rows`、`index_by_sid`、`team_by_sid`。

**为什么稳定顺序决定下游 `playerIndex` 引用语义？**

下游所有 `*Row` 中的 `*index` 字段（如 `killer_index`、`victim_index`）本质就是 `rows` 的下标。如果排序不稳定，同一个玩家在不同次解析中可能落到不同的下标，导致 `players.json` 的排列顺序变化、JSON Schema diff 告警、以及依赖下标的消费端错乱。稳定排序把这些不确定性收束进 `steam_id_num` 这一确定性键上。

```mermaid
flowchart TD
    Start(["build_players(player_info)"]) --> Loop{"遍历每行 r"}
    Loop --> Sid{"valid_sid64(r.steamid)?"}
    Sid -->|否| Loop
    Sid -->|是| Seen{"seen.insert(sid) 成功?"}
    Seen -->|否| Loop
    Seen -->|是| Team{"team_num 为 2/3 ?"}
    Team -->|否| Loop
    Team -->|是| Name{"r.name 非空?"}
    Name -->|是| Push["构造 PlayerRow 并 push"]
    Name -->|否| PushSid["name = sid 字符串"] --> Push
    Push --> Loop
    Loop -->|结束| Sort["sort_by(team_key, steam_id_num)"]
    Sort --> New["PlayerDirectory::new(out)"]
    New --> End(["返回 PlayerDirectory"])
```

**图表来源**
- [events.rs:116-153](file://crates/cs2df/src/events.rs#L116-L153)

**章节来源**
- [events.rs:116-153](file://crates/cs2df/src/events.rs#L116-L153)

### active_event_round_number：回合窗口守卫

`active_event_round_number(round_model, tick, total_rounds_played) -> Option<i64>` 是所有需要「归属到某回合」的事件的统一入口。守卫逻辑依次检查四道屏障：

```mermaid
flowchart TD
    Enter(["tick, total_rounds_played"]) --> A["round_model.round_for_event(tick, total_rounds_played)"]
    A --> Has{"has_round(n)?"}
    Has -->|否| None(["返回 None"])
    Has -->|是| B["round_model.window_for_round(n)"]
    B --> Win{"window 存在?"}
    Win -->|否| None
    Win -->|是| C["round_model.event_end_tick(n)"]
    C --> Ev{"event_end 存在?"}
    Ev -->|否| None
    Ev -->|是| Check{"tick < freeze_end_tick || tick > event_end?"}
    Check -->|是| None
    Check -->|否| Return(["返回 n"])
```

**图表来源**
- [events.rs:242-262](file://crates/cs2df/src/events.rs#L242-L262)

四条守卫的含义：

| 屏障 | 失败原因 | 后果 |
| --- | --- | --- |
| `round_for_event` | tick 不属于任何已知回合 | 事件直接丢弃 |
| `has_round` | 回合编号无效 | 事件丢弃 |
| `window_for_round` | 窗口元数据缺失 | 事件丢弃 |
| `freeze_end_tick` / `event_end` | tick 落在冻结期之前或回合结束后 | 事件丢弃 |

这套守卫确保**同一行事件在不同次解析时不会产生漂移**——只要回合时间线不变，事件就归属同一 `round_number`。

**章节来源**
- [events.rs:242-262](file://crates/cs2df/src/events.rs#L242-L262)

### 事件行的统一约定

所有输出行都遵循同一套约定：`round_number: i64`、`tick: i64` 开头，便于下游按回合与时间戳聚合；除特别说明外，`#[serde(rename_all = "camelCase")]` 控制键名风格。

#### KillRow

| 字段 | 类型 | 来源列 / 计算方式 |
| --- | --- | --- |
| `round_number` | `i64` | `active_event_round_number(...)` |
| `tick` | `i64` | `DeathRawRow.tick` |
| `killer_index` | `Option<usize>` | `players.idx(attacker_steamid)` |
| `victim_index` | `usize` | `players.idx(user_steamid)` |
| `assister_index` | `Option<usize>` | `players.idx(assister_steamid)` |
| `flash_assister_index` | `Option<usize>` | 当 `assistedflash` 时为 `assister_index`，否则 `None` |
| `weapon` | `String` | `DeathRawRow.weapon`，空串则丢弃该行 |
| `killer_active_weapon` | `Option<String>` | `normalize_weapon_name(attacker_active_weapon)` |
| `victim_active_weapon` | `Option<String>` | `normalize_weapon_name(user_active_weapon)` |
| `headshot` | `bool` | `DeathRawRow.headshot` |
| `flash_assist` | `bool` | `assistedflash && flash_assister_idx.is_some()` |
| `trade_kill` | `bool` | `annotate_trades` 回溯填充，初始 `false` |
| `trade_death` | `bool` | `annotate_trades` 回溯填充，初始 `false` |
| `through_smoke` | `bool` | `DeathRawRow.thrusmoke` |
| `no_scope` | `bool` | `DeathRawRow.noscope` |
| `penetrated_objects` | `i64` | `DeathRawRow.penetrated` |
| `killer_position` | `Option<Pos3>` | `Pos3::from_opts_nullable(attacker_x, attacker_y, attacker_z)` |
| `victim_position` | `Pos3` | `Pos3::from_opts(user_x, user_y, user_z)` |
| `killer_blinded` | `Option<bool>` | `DeathRawRow.attackerblind` |

**补充流程：交易击杀标记**

`build_kills` 先用 `round_model.side_map.contains_key(&(n, victim_team))` 过滤掉非本场玩家产生的死亡事件，然后调用 `annotate_trades`。后者按 `(round_number, tick)` 排序，再对每次敌方击杀向前线性扫描，在 `6 * max(tickrate, 1)` tick 窗口内寻找「受害者反过来击杀了原击杀者」的情况，同时设置 `trade_kill` 与 `trade_death`。

```mermaid
sequenceDiagram
    participant Src as "DeathRawRow[]"
    participant Builder as "build_kills"
    participant Dir as "PlayerDirectory"
    participant RM as "RoundModel"
    participant Annot as "annotate_trades"

    Src->>Builder: 逐行提交
    Builder->>RM: active_event_round_number(tick)
    RM-->>Builder: Some(n) 或 None
    alt n 有效
        Builder->>Dir: idx(user_steamid)
        Dir-->>Builder: victim_idx
        Builder->>Dir: team_of_index(victim_idx)
        Dir-->>Builder: team_key
        Builder->>RM: side_map.contains((n, team_key))
        RM-->>Builder: true/false
        Builder->>Dir: idx(attacker/assister)
        Builder->>Annot: sort & annotate_trades(kills, players, window)
        Annot->>Dir: team_of_index(killer/victim)
        Dir-->>Annot: team_key
        Annot-->>Builder: 已标记 trade_kill/trade_death
    else 回合无效
        Builder->>Builder: continue 丢弃
    end
```

**图表来源**
- [events.rs:296-330](file://crates/cs2df/src/events.rs#L296-L330)
- [events.rs:332-380](file://crates/cs2df/src/events.rs#L332-L380)

#### DamageRow

| 字段 | 类型 | 来源列 / 计算方式 |
| --- | --- | --- |
| `round_number` | `i64` | `active_event_round_number(...)` |
| `tick` | `i64` | `HurtRawRow.tick` |
| `attacker_index` | `Option<usize>` | `players.idx(attacker_steamid)` |
| `victim_index` | `usize` | `players.idx(user_steamid)` |
| `weapon` | `String` | `HurtRawRow.weapon`，空串丢弃 |
| `hitgroup` | `&'static str` | `normalize_hitgroup(hitgroup)` |
| `health_damage` | `i64` | `raw_dmg.max(0).min(health_before)`，累计衰减 |
| `health_damage_raw` | `i64` | 原始 `dmg_health`，不做裁剪 |
| `armor_damage` | `i64` | `dmg_armor` |
| `victim_health_before` | `i64` | 回合内累计剩余生命（初值 100） |
| `victim_armor_after` | `i64` | `armor.min(100)` |
| `attacker_position` | `Option<Pos3>` | `Pos3::from_opts_nullable(...)` |
| `victim_position` | `Pos3` | `Pos3::from_opts(...)` |

**健康值衰减建模**：`remaining_health` 以 `(round_number, victim_index)` 为键维护累计剩余生命，每次伤害先取 `max(0).min(health_before)` 保证非负且不超过当前剩余，再把差额写回。这防止了重复扣血导致的负值与超限。

#### BlindRow

| 字段 | 类型 | 来源列 / 计算方式 |
| --- | --- | --- |
| `round_number` | `i64` | `active_event_round_number(...)` |
| `tick` | `i64` | `BlindRawRow.tick` |
| `flash_id` | `Option<String>` | 外部 `flash_lookup`（`(round_number, tick)` 映射） |
| `flasher_index` | `usize` | `players.idx(attacker_steamid)` |
| `flashed_index` | `usize` | `players.idx(user_steamid)` |
| `duration_seconds` | `f64` | `blind_duration.is_finite()` 时 `min(6.0)` 再 `round_f64(_, 3)` |

#### BombRow

| 字段 | 类型 | 来源列 / 计算方式 |
| --- | --- | --- |
| `round_number` | `i64` | `round_model.round_for_event(...)` |
| `tick` | `i64` | `BombRawEvent.tick` |
| `type` | `BombEventKind` | `BombRawEvent.kind`，别名 `type` |
| `site` | `Option<&'static str>` | `bomb_site_from_place(...)`，若无则回退 `round_site[(n)]` |
| `actor_index` | `Option<usize>` | `players.idx(user_steamid)` |
| `position` | `Pos3` | `Pos3::from_opts(user_x, user_y, user_z)` |

**站点回填机制**：首次遇到 `Planted` 事件时把 `(round_number, site)` 记入 `round_site`；对 PlantAbort / Planted / DefuseBegin / DefuseAbort / Defused / Exploded 这六种「站点相关」类型，若当前位置解析失败则查回填表。

#### GrenadeRow

| 字段 | 类型 | 来源列 / 计算方式 |
| --- | --- | --- |
| `round_number` | `i64` | `round_model.round_for_event(...)` |
| `grenade_id` | `Option<String>` | 投掷记录的 `(entity_id)-(tick)` 拼接；未命中投掷者为 detonation entity_id 拼接 |
| `throw_tick` | `i64` | 匹配的投掷 tick，否则为 detonation tick |
| `effect_tick` | `i64` | 爆炸检测 tick |
| `destroy_tick` | `Option<i64>` | 投掷记录中的 destroy_tick（烟雾弹恒为 `None`），或在 Molotov 附近找最近的 expire tick，或按 smoke entity_id 取首个超界 expire |
| `entity_id` | `Option<i64>` | 爆炸 entity_id，**`#[serde(skip)]` 不输出** |
| `grenade` | `GrenadeType` | 投掷类型 |
| `thrower_index` | `usize` | `players.idx(thrower_sid)` |
| `throw_position` | `Pos3` | 投掷位置 |
| `effect_position` | `Pos3` | 爆炸位置 |
| `fire_points` | `Option<Vec<Pos3>>` | Molotov/Incendiary 的火场多边形点集 |

**火场点集匹配策略（两阶段）**：

- Pass A：**实体 ID 直连**——同一 `round_number` 内用 `entity_id` 精确匹配，tick 差 ≤ 96 且更靠近的胜。
- Pass B：**时空回退**——同一 `round_number`、投掷者一致、tick 差 ≤ 96、质心距离平方 ≤ 512×512，以 `(dt, d2)` 二元组评分取最优。

Molotov 的 `destroy_tick` 还会用最近的后置 `InfernoFireRaw.fire_points` 更新，并在结尾统一把临时 `entity_id` 置 `None`。

#### WeaponSpanRow

| 字段 | 类型 | 来源列 / 计算方式 |
| --- | --- | --- |
| `round_number` | `i64` | `round_model.round_for_tick(start_tick)` |
| `entity_id` | `i64` | `WeaponSpanRaw.entity_id` |
| `weapon` | `String` | `normalize_weapon_name(...)`，`c4` 被跳过 |
| `start_tick` | `i64` | `WeaponSpanRaw.start_tick` |
| `end_tick` | `i64` | `WeaponSpanRaw.end_tick` |
| `previous_owner_index` | `Option<usize>` | `players.idx(prev_owner_steamid)` |
| `start_position` | `Pos3` | 字面量构造（已是 i64） |
| `end_position` | `Pos3` | 字面量构造（已是 i64） |

**窗口双重校验**：要求 `start_tick ≥ freeze_end_tick` 且 `end_tick ≤ event_end`，并且 `start_tick ≤ end_tick`，保证起止 tick 与位置同源。

#### ClutchRow

| 字段 | 类型 | 来源列 / 计算方式 |
| --- | --- | --- |
| `round_number` | `i64` | 轮次编号 |
| `tick` | `i64` | 触发时刻 |
| `clutcher_index` | `usize` | 单人存活者下标 |
| `opponent_count` | `usize` | 对方存活人数 |
| `won` | `bool` | `winner_team_key == 自己的队伍` |
| `survived` | `bool` | 该下标不在本轮死亡集合中 |
| `kill_count` | `usize` | 随后击杀数 capped 到 5 |

**检测算法**：先按回合分组 kills，再按 tick 排序，逐步推进「死亡集合」，对每个时刻检查「己方存活=1 且对方存活>0」的局势；若该下标未被标记过才计入，并统计其之后对敌方的击杀数。

#### EconomyRow

| 字段 | 类型 | 来源列 / 计算方式 |
| --- | --- | --- |
| `round_number` | `i64` | 冻结结束 tick 对应的轮次 |
| `player_index` | `usize` | `players.idx(steamid)` |
| `start_money` | `i64` | `start_balance` |
| `money_spent` | `i64` | `cash_spent_this_round` |
| `equipment_value` | `i64` | `current_equip_value` |
| `type` | `EconomyType` | `classify_inventory` 分类 + 投票表决 |
| `has_armor` | `bool` | `armor > 0` |
| `has_helmet` | `bool` | `has_helmet` |
| `has_defuse_kit` | `bool` | `has_defuser` |
| `primary_weapon` | `Option<String>` | `classify_inventory` 主武器 |
| `secondary_weapon` | `Option<String>` | `classify_inventory` 副武器 |
| `grenade_count` | `usize` | 手雷数量 |
| `grenades` | `Vec<GrenadeType>` | 手雷类型列表 |

**经济类型判定优先级**：第 1 / 13 轮恒为 `Pistol`；装备价值 ≥ 4000 为 `Full`；花费 < 1000 且装备 < 1000 为 `Eco`；`start_money > 0` 且 `spent/start >= 0.80` 为 `Force`；余下为 `Semi`。团队层面用 `ECO_ORDER` 数组上的计数投票取最高票，并列时取最靠前的类型，空集合回退 `Semi`。手枪决胜局（第 2 / 14 轮）的获胜方强制覆盖为 `Full`，但不影响玩家级 `eco_type` 输出。

#### PlayerStatsRow

这是一个纯汇总型输出结构，字段分为四类：**计数类**（kills/deaths/assists/headshot_count/first_kill_count/first_death_count/trade_kill_count/trade_death_count/no_scope_kill_count/wallbang_kill_count/collateral_kill_count/bomb_plant_count/bomb_defuse_count 等）、**KAST 类**（rounds/kast_rounds/kast）、**团队闪烁类**（enemy_flash_duration_seconds/team_flash_duration_seconds）、**平均值类**（damage_health/damage_armor/utility_damage/ad/kast/average_utility_damage_per_round）。

`StatsAccum` 持有 `PlayerStatsRow` 副本和四个 `HashSet<i64>`（含击杀轮次、含死亡轮次、含助攻轮次、被交易轮次），在 `build_player_stats` 中被按 `players.rows.len()` 预分配。统计过程中：

- 每次击杀累加 `deaths` 并把轮次写入 `rounds_with_death`，区分 `combat_death_count` 与 `bomb_death_count`；
- 对敌方击杀累加 `kills`、`headshot_count`、`no_scope_kill_count`、`wallbang_kill_count`，并用 `(killer_index, round_number)` 归一化 `kills_per_round` 以统计 one/two/three/four/five kill；
- 队友间击伤在 `build_player_stats` 末尾被显式排除（`atk == victim` 或同队），保证 damage 统计只计对位伤害；
- 闪光事件按对手/队友分流到两个 duration 字段；
- KAST 由四组轮集联合推导；最终 `adr`、`kast`、`average_utility_damage_per_round`、`enemy_flash_duration_seconds`、`team_flash_duration_seconds` 全部经 `round_f64` 归一化。

**全部 `*RawRow` → `*Row` 转换关系一览**

| 传输态 Raw Row | 输出态 Row | 构建函数 |
| --- | --- | --- |
| `DeathRawRow` | `KillRow` | `build_kills` |
| `HurtRawRow` | `DamageRow` | `build_damages` |
| `BlindRawRow` | `BlindRow` | `build_blinds` |
| `BombRawEvent` | `BombRow` | `build_bombs` |
| `GrenadeThrowRaw` / `GrenadeDetonationRaw` / `GrenadeExpireRaw` / `InfernoFireRaw` | `GrenadeRow` | `build_grenades` |
| `WeaponSpanRaw` | `WeaponSpanRow` | `build_weapons` |
| `KillRow` + `RoundRow` | `ClutchRow` | `build_clutches` |
| `EconomyRawRow` | `EconomyRow` | `build_economies` |
| 上述全部产物 | `PlayerStatsRow` | `build_player_stats` |

**章节来源**
- [events.rs:264-330](file://crates/cs2df/src/events.rs#L264-L330)
- [events.rs:332-380](file://crates/cs2df/src/events.rs#L332-L380)
- [events.rs:382-470](file://crates/cs2df/src/events.rs#L382-L470)
- [events.rs:472-545](file://crates/cs2df/src/events.rs#L472-L545)
- [events.rs:547-605](file://crates/cs2df/src/events.rs#L547-L605)
- [events.rs:606-980](file://crates/cs2df/src/events.rs#L606-L980)
- [events.rs:982-1090](file://crates/cs2df/src/events.rs#L982-L1090)
- [events.rs:1092-1160](file://crates/cs2df/src/events.rs#L1092-L1160)
- [events.rs:1162-1340](file://crates/cs2df/src/events.rs#L1162-L1340)
- [events.rs:1588-2040](file://crates/cs2df/src/events.rs#L1588-L2040)

### TeamMatchInfo 与 MatchRow：比赛级输出

`TeamMatchInfo` 表示一支队伍的赛季信息，包含 `team_key`、`name`（可选）、`score`。

`MatchRow` 是单场比赛的根对象，字段包括 `map_name`、`tickrate`、`duration_seconds`、`server_name`、`source`（恒为 `"demo"`）、`team_a`、`team_b`。

`build_match` 的填充逻辑：

- 分数通过 `rounds` 中 `winner_team_key == TeamKey::TeamA/B` 的行计数得出；
- 队伍名称优先取自传入参数，其次回退到 `header.get("team_name_t")` / `"team_name_ct"`，trim 后空串丢弃；
- 地图名优先 `header.map_name`，空串回退 `"unknown"`；
- 服务器名为 `header.server_name` 的 trim 结果（可选）；
- 时长优先取 `header.playback_time`（需为有限数），为 0 时用 `max(end_tick) / tickrate` 推算并保留一位小数，最终不大于 0 时强制为 1.0。

**章节来源**
- [events.rs:155-200](file://crates/cs2df/src/events.rs#L155-L200)
- [events.rs:202-240](file://crate/cs2df/src/events.rs#L202-L240)

## 依赖关系分析

```mermaid
classDiagram
    class Pos3 {
        +i64 x
        +i64 y
        +i64 z
        +from_opts(x, y, z) Self
        +from_opts_nullable(x, y, z) Option~Self~
    }

    class PlayerRow {
        +String steam_id64
        +String name
        +TeamKey team_key
        +Option~String~ crosshair_code
        +u64 steam_id_num
    }

    class PlayerDirectory {
        +Vec~PlayerRow~ rows
        +HashMap~u64,usize~ index_by_sid
        +HashMap~u64,TeamKey~ team_by_sid
        +new(rows) PlayerDirectory
        +idx(sid) Option~usize~
        +team(sid) Option~TeamKey~
        +team_of_index(i) TeamKey
    }

    class TeamMatchInfo {
        +TeamKey team_key
        +Option~String~ name
        +i64 score
    }

    class MatchRow {
        +String map_name
        +i64 tickrate
        +f64 duration_seconds
        +Option~String~ server_name
        +str source
        +TeamMatchInfo team_a
        +TeamMatchInfo team_b
    }

    class KillRow {
        +i64 round_number
        +i64 tick
        +Option~usize~ killer_index
        +usize victim_index
        +Option~usize~ assister_index
        +Option~usize~ flash_assister_index
        +String weapon
        +Option~String~ killer_active_weapon
        +Option~String~ victim_active_weapon
        +bool headshot
        +bool flash_assist
        +bool trade_kill
        +bool trade_death
        +bool through_smoke
        +bool no_scope
        +i64 penetrated_objects
        +Option~Pos3~ killer_position
        +Pos3 victim_position
        +Option~bool~ killer_blinded
    }

    class DamageRow {
        +i64 round_number
        +i64 tick
        +Option~usize~ attacker_index
        +usize victim_index
        +String weapon
        +str hitgroup
        +i64 health_damage
        +i64 health_damage_raw
        +i64 armor_damage
        +i64 victim_health_before
        +i64 victim_armor_after
        +Option~Pos3~ attacker_position
        +Pos3 victim_position
    }

    class BlindRow {
        +i64 round_number
        +i64 tick
        +Option~String~ flash_id
        +usize flasher_index
        +usize flashed_index
        +f64 duration_seconds
    }

    class BombRow {
        +i64 round_number
        +i64 tick
        +BombEventKind type
        +Option~str~ site
        +Option~usize~ actor_index
        +Pos3 position
    }

    class GrenadeRow {
        +i64 round_number
        +Option~String~ grenade_id
        +i64 throw_tick
        +i64 effect_tick
        +Option~i64~ destroy_tick
        +Option~i64~ entity_id
        +GrenadeType grenade
        +usize thrower_index
        +Pos3 throw_position
        +Pos3 effect_position
        +Option~Vec~Pos3~~ fire_points
    }

    class WeaponSpanRow {
        +i64 round_number
        +i64 entity_id
        +String weapon
        +i64 start_tick
        +i64 end_tick
        +Option~usize~ previous_owner_index
        +Pos3 start_position
        +Pos3 end_position
    }

    class ClutchRow {
        +i64 round_number
        +i64 tick
        +usize clutcher_index
        +usize opponent_count
        +bool won
        +bool survived
        +usize kill_count
    }

    class EconomyRow {
        +i64 round_number
        +usize player_index
        +i64 start_money
        +i64 money_spent
        +i64 equipment_value
        +EconomyType type
        +bool has_armor
        +bool has_helmet
        +bool has_defuse_kit
        +Option~String~ primary_weapon
        +Option~String~ secondary_weapon
        +usize grenade_count
        +Vec~GrenadeType~ grenades
    }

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
        +usize vs_one_count..vs_five_lost_count
        +usize kast_rounds
        +usize flash_assist_count
        +f64 enemy_flash_duration_seconds
        +f64 team_flash_duration_seconds
        +usize combat_death_count
        +usize bomb_death_count
        +f64 adr
        +f64 kast
        +f64 average_utility_damage_per_round
    }

    PlayerRow --> Pos3 : "使用"
    PlayerDirectory --> PlayerRow : "持有"
    PlayerDirectory --> TeamKey : "持有"
    KillRow --> Pos3 : "使用"
    DamageRow --> Pos3 : "使用"
    BombRow --> Pos3 : "使用"
    GrenadeRow --> Pos3 : "使用"
    WeaponSpanRow --> Pos3 : "使用"
    MatchRow --> TeamMatchInfo : "持有"
    PlayerStatsRow --> TeamKey : "引用队伍"
```

**图表来源**
- [events.rs:29-153](file://crates/cs2df/src/events.rs#L29-L153)
- [events.rs:155-200](file://crates/cs2df/src/events.rs#L155-L200)
- [events.rs:296-380](file://crates/cs2df/src/events.rs#L296-L380)
- [events.rs:382-545](file://crates/cs2df/src/events.rs#L382-L545)
- [events.rs:547-1090](file://crates/cs2df/src/events.rs#L547-L1090)
- [events.rs:1092-1160](file://crates/cs2df/src/events.rs#L1092-L1160)
- [events.rs:1162-1340](file://crates/cs2df/src/events.rs#L1162-L1340)
- [events.rs:1588-2040](file://crates/cs2df/src/events.rs#L1588-L2040)

耦合关系要点：

- `events.rs` 依赖 `rounds.rs` 的 `valid_sid64`、`PlayerInfoRow`、`RoundModel`；反向依赖不存在，符合分层设计。
- `events.rs` 依赖 `enums.rs` 的 `TeamKey`、`GrenadeType`、`BombEventKind`、`EconomyType`、`Side` 以及若干归一化函数。
- 所有 `build_*` 函数都以 `&PlayerDirectory` 为形参之一，形成**中心辐射**调用形态：解析管线一次 `build_players`，然后逐个喂给 `build_kills`/`build_damages`/`build_blinds`/`build_bombs`/`build_grenades`/`build_weapons`。
- `build_player_stats` 汇聚全部产物再次扫描，是唯一对 `PlayerDirectory` 做 `rows` 迭代（而非哈希查找）的位置，因为它需要按 `team_key` 分组。

**章节来源**
- [events.rs:1-12](file://crates/cs2df/src/events.rs#L1-L12)
- [events.rs:116-153](file://crates/cs2df/src/events.rs#L116-L153)
- [rounds.rs:139-146](file://crates/cs2df/src/rounds.rs#L139-L146)

## 性能考量

- **O(n) 建索引**：`PlayerDirectory::new` 一次遍历完成两张哈希表构造，`HashMap::with_capacity(rows.len())` 避免扩容开销。
- **`#[inline]` 热点**：`round_ties_even_i64`、`round_f64`、`idx`、`team`、`team_of_index` 均内联，减少间接调用成本。这些函数在每帧、每行都会被反复调用。
- **`HashMap` 查找替代 `Vec` 扫描**：`idx` / `team` 提供 O(1) 的 sid→index/team 映射；`team_of_index` 则是 O(1) 的直接数组访问。
- **排序次数克制**：`build_kills` 的 trade 标记前只排序一次（`(round_number, tick)`）；`build_damages` 对输入排序以顺次递减生命值；`build_weapons` 按 `(round_number, start_tick, entity_id)` 排序以保证确定性。
- **内存局部性**：`ClutchRow` 的 `kills_by_round`、`team_a_players`/`team_b_players`、`dead` 等临时集合都在函数栈上分配，避免频繁堆分配。
- **避免重复计算**：`remaining_health` 的 `(round_number, victim_index)` 键避免了跨轮次的生命值混淆。
- **`round_f64` 的乘除法代价**：它在循环体内被大量调用，但由于只做 `powi` + `round` + 除法，现代 CPU 下开销可控；若未来成为瓶颈，可用查表或近似替换。

**章节来源**
- [events.rs:13-27](file://crates/cs2df/src/events.rs#L13-L27)
- [events.rs:85-115](file://crates/cs2df/src/events.rs#L85-L115)
- [events.rs:332-380](file://crates/cs2df/src/events.rs#L332-L380)
- [events.rs:382-470](file://crates/cs2df/src/events.rs#L382-L470)

## 故障排查指南

### 问题一：playerIndex 引用失效

**现象**：输出 JSON 中某个 `*index` 字段为 `None`，或下游按索引访问 `rows[i]` 时 panic。

**根因排查清单**：

1. **未先构建 `PlayerDirectory`**：`build_kills` 等函数接收 `&PlayerDirectory`，若在调用前未 `build_players`，传入的空目录会导致 `idx` 查不到任何侧号，进而 `continue` 丢弃整行，表现为「没有任何击杀」。
2. **`sid` 不匹配**：`valid_sid64` 只放行 `[10^16, 10^17)` 范围内的值。若上游侧号为 `None`、`0` 或大于等于 `10^17`，会静默被丢弃。检查 `player_info` 中的 `steamid` 列是否正确填充。
3. **排序变化**：`rows` 顺序决定了 `playerIndex`。若新增了对 `rows` 的手动重排而未重建 `PlayerDirectory`，`index_by_sid` 与 `rows` 将不一致。**正确做法**：始终用 `PlayerDirectory::new` 或 `build_players` 生成目录。
4. **`team_of_index` 越界**：该方法不做边界检查。若传入的下标来自已删除的 `rows` 或手动计算的错误偏移，会 panic。应改用 `idx`。

### 问题二：crosshair_code 与 steam_id_num 混淆导致 JSON 污染

**现象**：`players.json` 中出现意料之外的 `steamIdNum` 字段，或 `crosshairCode` 被误当作侧号。

**根因**：

- `steam_id_num` 字段标注了 `#[serde(skip)]`，理论上不会输出；但如果有人改成了 `#[serde(skip_serializing_if = "Option::is_none")]` 或直接暴露该字段，JSON 就会多出 `steamIdNum`。请确认注释保留原样。
- `crosshair_code` 是 `Option<String>`，仅在玩家提供非空准星码时输出；不要用它代替 `steamId64` 做身份关联。

### 问题三：pos 可选字段误用 from_opts_nullable 造成空位置歧义

**现象**：输出中 `killerPosition` 偶尔出现而 `victimPosition` 从未为空，但业务上二者都应被视为「可能丢失」。

**根因**：

- `from_opts_nullable` 在 **三者全空** 时才返回 `None`，只要有任意一个分量非空就补 0 后返回 `Some`。对于「整点可能整体丢失」的语义，这是期望行为（例如投掷者位置缺失但其他传感器提供了碎片信息）。
- 但对于「整点不可信」的场景，应当先在外层判断后再选择 `from_opts_nullable`，或自行包装一层「全部缺失才 None」的判断。
- 反之，`from_opts` 永不返回 `None`，若调用方把它当成可选值处理，就必须接受其永远为实值的语义。

**章节来源**
- [events.rs:29-93](file://crates/cs2df/src/events.rs#L29-L93)
- [events.rs:116-153](file://crates/cs2df/src/events.rs#L116-L153)
- [rounds.rs:139-146](file://crates/cs2df/src/rounds.rs#L139-L146)

## 结论

`events.rs` 以极简的接口封装了相当复杂的语义：**数值稳定化**（`round_ties_even_i64`/`round_f64`）、**位置构造双模式**（`from_opts`/`from_opts_nullable`）、**玩家去重与稳定排序**（`build_players`）、**双哈希索引**（`PlayerDirectory`）、**回合窗口守卫**（`active_event_round_number`）以及一套完整的 `*RawRow` → `*Row` 转换矩阵。

贡献者在修改时应牢记三条原则：

1. **新字段优先加 `#[serde(rename_all = "camelCase")]` 族注解**，不要引入小写字段名破坏契约。
2. **对外暴露的唯一身份用字符串侧号 `steam_id64`，内部查找键用 `u64`**，并确保 `#[serde(skip)]` 不被误删。
3. **所有可能为空的 sid 都用 `valid_sid64` 包裹**，所有可能为空的坐标根据语义选择 `from_opts` 还是 `from_opts_nullable`。

---

## 附录：最小可运行示例

下面给出一个「手动 `build_players` 后，用 `idx`/`team`/`team_of_index` 完成从 `attacker_steamid` 到 `killer_index` 查表」的最小骨架。它复用了本模块的公开符号，展示了标准调用顺序。

```rust
// 假设已经在 crates/cs2df 工作区中编译此 crate
use cs2df::{
    events::{build_players, PlayerRow, PlayerDirectory},
    rounds::PlayerInfoRow,
    enums::TeamKey,
};

fn main() {
    // 第一步：准备 PlayerInfoRow 输入（通常来自 parse.rs 的提取）
    let player_info = vec![
        PlayerInfoRow {
            steamid: Some(76_561_198_000_000_001),
            name: Some("Alpha".to_string()),
            team_num: Some(2),
            crosshair_code: Some("code_A".to_string()),
        },
        PlayerInfoRow {
            steamid: Some(76_561_198_000_000_002),
            name: None,          // name 为空时会回退为侧号字符串
            team_num: Some(3),
            crosshair_code: None,
        },
        PlayerInfoRow {
            steamid: Some(76_561_198_000_000_003), // team_num 不是 2 或 3，会被丢弃
            name: Some("Beta".to_string()),
            team_num: Some(4),
            crosshair_code: None,
        },
    ];

    // 第二步：构建玩家目录（去重 + 过滤 + 排序 + 建索引）
    let dir = build_players(&player_info);

    // 第三步：用 steam_id 查 table index
    let attacker_sid = Some(76_561_198_000_000_001u64);
    if let Some(killer_index) = dir.idx(attacker_sid) {
        // 第四步：用索引反查队伍（不经过 HashMap）
        let killer_team = dir.team_of_index(killer_index);
        assert_eq!(killer_team, TeamKey::TeamA);

        // 第五步：用另一个 sid 查另一队的 index
        let victim_sid = Some(76_561_198_000_000_002u64);
        if let Some(victim_index) = dir.idx(victim_sid) {
            println!(
                "attacker sid {} -> killer_index {}, victim sid {} -> victim_index {}",
                attacker_sid.unwrap(), killer_index,
                victim_sid.unwrap(), victim_index
            );

            // 第六步：验证 team 查询
            let victim_team = dir.team(victim_sid);
            assert_eq!(victim_team, Some(TeamKey::TeamB));
        }
    }

    // 第七步：查看对外序列化结果（players.json 的内容）
    for row in &dir.rows {
        // steam_id_num 不会出现在序列化输出中
        println!(
            "steamId64={} name={} team_key={:?} crosshair_code={:?}",
            row.steam_id64, row.name, row.team_key, row.crosshair_code
        );
    }
}
```

这段代码展示了以下关键要点：

- `build_players` 是唯一合法的目录来源；不要手动构造 `PlayerDirectory`。
- `idx` 接受 `Option<u64>`，失败返回 `None`，调用方必须用 `if let` 或 `match` 处理。
- `team_of_index` 接受裸 `usize`，前提是下标有效；否则应改用 `team`。
- `team` 同样接受 `Option<u64>`，返回 `Option<TeamKey>`。
- 序列化产物不含 `steamIdNum`，只含 `steamId64`、`name`、`teamKey`、`crosshairCode`。

**章节来源**
- [events.rs:116-153](file://crates/cs2df/src/events.rs#L116-L153)
- [events.rs:85-115](file://crates/cs2df/src/events.rs#L85-L115)
- [rounds.rs:25-30](file://crates/cs2df/src/rounds.rs#L25-L30)