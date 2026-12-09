# `build_blinds` 与 `build_bombs` 实现

<cite>
**本文档引用的文件**
- [events.rs](file://crates/cs2df/src/events.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [lib.rs](file://crates/cs2df/src/lib.rs)
- [blinds.schema.json](file://spec/blinds.schema.json)
- [bombs.schema.json](file://spec/bombs.schema.json)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构定位](#项目结构定位)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本文件聚焦 `crates/cs2df/src/events.rs` 中两个关键的构建函数：`build_blinds` 与 `build_bombs`。前者负责把原始闪光弹命中行（`BlindRawRow`）转换为带玩家索引、持续秒数与 grenade id 的 `BlindRow`；后者负责把炸弹事件（`BombRawEvent`）转换为带站点、actor、坐标的 `BombRow`。

这两个函数是 CS2 演示解析管线中"事件 → 结构化行"转换层的核心环节，其正确性直接决定下游（如统计聚合、JSON Schema 校验）输出的准确性。贡献者在修改时，需要特别留意以下要点：

- **flash_lookup 的来源契约**：`build_blinds` 不自行建立 `(round_number, effect_tick)` 到 grenade_id 的映射，而是由调用方（`build_grenades`）通过 `HashMap<(i64, i64), String>` 传入。该映射的键是 `(轮次编号, 爆炸效果 tick)`，值是该次投掷产生的 grenade_id（形如 `"entityId-tick"`），用于区分本次闪爆究竟是 HE、烟雾、闪光还是 decoy。
- **回合窗口守卫**：两个函数都依赖 `RoundModel` 的 `round_for_event` / `window_for_round` / `event_end_tick` 三重判定，把位于 freezetime 之前或 round event 结束之后的事件静默丢弃。
- **站点推断的双重策略**：`build_bombs` 使用第一遍遍历收集 Plant 事件的站点进 `round_site`，第二遍做站点强依赖判断失败时回退读取。

## 项目结构定位

`events.rs` 承担"原始事件记录 → 序列化的业务行"转换职责，与同目录下的 `rounds.rs`（回合模型）、`enums.rs`（枚举与站点映射）、`parse.rs`（解析器入口）紧密协作。下图展示 `events.rs` 在模块中的位置及其关键导出类型之间的关系。

```mermaid
graph TB
    subgraph "cs2df 源码"
        events["events.rs<br/>build_blinds / build_bombs"]
        rounds["rounds.rs<br/>RoundModel / RoundRow"]
        enums["enums.rs<br/>BombEventKind / bomb_site_from_place"]
        parse["parse.rs<br/>调用 build_grenades / build_blinds / build_bombs"]
    end

    parse --> events
    events --> rounds
    events --> enums
    events -.->|"构建 flash_lookup"| events
```

**图表来源**
- [events.rs:1-10](file://crates/cs2df/src/events.rs#L1-L10)
- [events.rs:517-560](file://crates/cs2df/src/events.rs#L517-L560)
- [events.rs:582-640](file://crates/cs2df/src/events.rs#L582-L640)

**章节来源**
- [events.rs:1-15](file://crates/cs2df/src/events.rs#L1-L15)
- [events.rs:508-560](file://crates/cs2df/src/events.rs#L508-L560)
- [events.rs:559-640](file://crates/cs2df/src/events.rs#L559-L640)

## 核心组件

### `BlindRow` 与 `BlindRawRow`

`BlindRawRow` 是解析层产出的原始行，包含 `tick`、`total_rounds_played`、`attacker_steamid`、`user_steamid`、`blind_duration`。`BlindRow` 是序列化输出，包含 `round_number`、`tick`、`flash_id`、`flasher_index`、`flashed_index`、`duration_seconds`。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `round_number` | `i64` | 经 `round_model.round_for_event` 推导出的轮次编号 |
| `tick` | `i64` | 原始命中时刻 tick |
| `flash_id` | `Option<String>` | 由 `flash_lookup` 查得的 grenade_id（可为 None） |
| `flasher_index` | `usize` | 攻击方玩家在 `PlayerDirectory.rows` 中的下标 |
| `flashed_index` | `usize` | 被闪光击中的玩家在 `PlayerDirectory.rows` 中的下标 |
| `duration_seconds` | `f64` | 保留 3 位小数的闪目持续时间（秒） |

**章节来源**
- [events.rs:498-515](file://crates/cs2df/src/events.rs#L498-L515)

### `BombRawEvent` 与 `BombRow`

`BombRawEvent` 是原始炸弹事件记录，携带 `kind`（`BombEventKind`）、`tick`、`total_rounds_played`、`user_steamid`、`user_x/y/z`、`user_last_place_name`。`BombRow` 是序列化输出，关键字段为 `round_number`、`tick`、`event_type`、`site`、`actor_index`、`position`。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `round_number` | `i64` | 经 `round_for_event` 推导出的轮次编号 |
| `tick` | `i64` | 原始事件 tick |
| `event_type` | `BombEventKind` | 序列化为 JSON 字段 `"type"`（见下方技术说明） |
| `site` | `Option<&'static str>` | `"a"` / `"b"` 或 `None` |
| `actor_index` | `Option<usize>` | 操作方的 `PlayerDirectory` 下标 |
| `position` | `Pos3` | 坐标三元组，非法浮点降级为 0 |

**章节来源**
- [events.rs:559-586](file://crates/cs2df/src/events.rs#L559-L586)

### 辅助结构体

- `TeamMatchInfo` / `MatchRow`：比赛级元数据聚合。
- `PlayerRow` / `PlayerDirectory`：玩家目录，提供 `idx(sid)`、`team(sid)`、`team_of_index(idx)` 三项查询，内部维护 `index_by_sid` 与 `team_by_sid` 两张哈希表，构造时去重并按团队与 SID 排序。
- `round_ties_even_i64` / `round_f64`：数值取整工具，非有限值统一返回 0，避免 NaN/Inf 污染下游 JSON。

**章节来源**
- [events.rs:56-108](file://crates/cs2df/src/events.rs#L56-L108)
- [events.rs:244-256](file://crates/cs2df/src/events.rs#L244-L256)

## 架构总览

下图展示 `build_blinds` 与 `build_bombs` 在整个"原始行 → 业务行"流水线中的位置。注意 `build_grenades` 的输出会反向作为 `build_blinds` 的输入（通过 `flash_lookup` 注入），这构成了一个跨函数的隐式依赖链路。

```mermaid
sequenceDiagram
    participant Parser as "parse.rs"
    participant Grenade as "build_grenades"
    participant Blind as "build_blinds"
    participant Bomb as "build_bombs"
    participant Model as "RoundModel"
    participant Players as "PlayerDirectory"

    Parser->>Grenade: 投掷 + 爆炸 + 过期事件集
    Grenade->>Grenade: 匹配 throw/detonation / 关联 entity_id
    Grenade-->>Parser: Vec<GrenadeRow>
    Note over Parser,Grenade: 同时产出 (round,effect_tick) -> grenade_id 映射

    Parser->>Blind: blinds[], players, round_model, flash_lookup
    Blind->>Blind: active_event_round_number(tick)
    Blind->>Players: idx(attacker / user)
    Blind->>Players: team_of_index()
    Blind->>Blind: side_map 双向校验
    Blind->>Blind: lookup flash_id by (round,tick)
    Blind-->>Parser: Vec<BlindRow>

    Parser->>Bomb: bomb_events[], players, round_model
    Bomb->>Model: round_for_event / window_for_round / event_end_tick
    Bomb->>Bomb: 第一遍收集 Planted 站点至 round_site
    Bomb->>Bomb: 第二遍 site_from_place 强依赖回退
    Bomb-->>Parser: Vec<BombRow>
```

**图表来源**
- [events.rs:517-560](file://crates/cs2df/src/events.rs#L517-L560)
- [events.rs:582-640](file://crates/cs2df/src/events.rs#L582-L640)
- [events.rs:700-900](file://crates/cs2df/src/events.rs#L700-L900)

## 详细组件分析

### `build_blinds` 的实现逻辑

#### 签名与输入产出

函数签名为 `build_blinds(blinds: &[BlindRawRow], players: &PlayerDirectory, round_model: &RoundModel, flash_lookup: &HashMap<(i64, i64), String>) -> Vec<BlindRow>`。

参数含义：

- `blinds`：解析层按 tick 顺序收集的原始闪光行。
- `players`：全局玩家目录，提供 sid→下标 与 sid→队伍 查询。
- `round_model`：回合时间窗口模型，提供轮次编号与事件边界。
- `flash_lookup`：由 `build_grenades` 提前建立的 `(round_number, effect_tick)` → `grenade_id` 映射。

返回值：过滤后生成的 `Vec<BlindRow>`，保持入参相对顺序（即按原始 `blinds` 的 tick 递增顺序）。

#### 逐条处理流水线

下图给出单条 `BlindRawRow` 的处理决策路径。

```mermaid
flowchart TD
    Start(["进入 build_blinds"]) --> TickRound["active_event_round_number(tick)"]
    TickRound --> RoundValid{"轮次有效?"}
    RoundValid -->|否| Skip["跳过该行"]
    RoundValid -->|是| AttackerIdx["players.idx(attacker_steamid)"]
    AttackerIdx --> AttackerValid{"攻击方玩家存在?"}
    AttackerValid -->|否| Skip
    AttackerValid -->|是| UserIdx["players.idx(user_steamid)"]
    UserIdx --> UserValid{"受闪玩家存在?"}
    UserValid -->|否| Skip
    UserValid -->|是| Teams["取两方队伍 key"]
    Teams --> SideMap{"round_model.side_map 中双方都存在?"}
    SideMap -->|否| Skip
    SideMap -->|是| DurCalc["盲视时长计算"]
    DurCalc --> Lookup["flash_lookup.get(&(n, r.tick))"]
    Lookup --> Push["压入 BlindRow"]
    Push --> End(["下一条"])
```

**图表来源**
- [events.rs:517-560](file://crates/cs2df/src/events.rs#L517-L560)

#### 角色推导（attacker → flasher，user → flashed）

对每条行执行两步查找：

1. `players.idx(r.attacker_steamid)` 得到 `flasher_idx`。
2. `players.idx(r.user_steamid)` 得到 `flashed_idx`。

两者任一缺失即整体 `continue` 跳过该行——这是"数据不完整则丢弃而非猜测"的设计哲学。随后通过 `players.team_of_index(flasher_idx)` / `team_of_index(flashed_idx)` 取得双方队伍键，并校验 `round_model.side_map.contains_key(&(n, flasher_team))` 与 `contains_key(&(n, flashed_team))` 必须同时成立。这一步保证：**即使某侧阵容缺失（例如 demo 未记录该玩家），也不会产生跨侧/无归属的异常命中记录**。

#### 时长计算与截断

时长计算采用"先判断再截断"的策略：若 `r.blind_duration.is_finite()` 为真，则 `r.blind_duration.min(6.0)`，即上限 6.0 秒；否则（NaN/Inf）置为 `0.0`。最终结果经 `round_f64(dur, 3)` 保留 3 位小数（非有限值归零）。

这一设计对应实际引擎行为：某些客户端 tickrate 下的系统误差会导致 `blind_duration` 异常放大（如出现 9s+ 的值），截断到 6.0 可让下游统计（如"被闪次数""平均闪目时长"）不被脏值拉偏。

**章节来源**
- [events.rs:517-560](file://crates/cs2df/src/events.rs#L517-L560)
- [events.rs:20-26](file://crates/cs2df/src/events.rs#L20-L26)

#### `flash_lookup` 为何必须由 `build_grenades` 提前建立

`flash_lookup` 的键是 `(round_number, effect_tick)`，值是 grenade 的实体 id 拼接后的字符串（形如 `format!("{id}-{}", tick)`，详见 `build_grenades` 中对 `ThrowItem.eid` 与 `detonate_entity_id.map(|id| format!("{id}-{}", r.tick))` 的处理）。

之所以要求**调用方**（即 `parse.rs` 中调用 `build_grenades` 的位置）建立该映射并注入，原因在于：

1. **一次遍历即可建立**：`build_grenades` 在遍历 `grenade_detonations` 时已经拥有完整的 `effect_tick`（即 detonation tick）以及与之匹配的 throw 记录，此时正是填充 `(round, effect_tick) → grenade_id` 的最佳时机，无需额外倒排。
2. **业务语义绑定 grenade 类型**：`BlindRow.flash_id` 承载了"这次闪爆到底是 HE / Smoke / Flashbang / Decoy"的信息。同一个 `(round, tick)` 可以只命中一个条目，因此可以用它唯一标识一次投掷。消费端拿到 `flash_id` 后，若要区分类型，需要结合 `GrenadeRow.grenade` 字段（因为 `BlindRow` 本身不携带 grenade 枚举，只持有 id 字符串）；这就是为什么文档强调"**此时 `flash_id` 来自 lookup 但仍需在消费端按 grenade_type 判断**"。

**本节无单独章节来源**（已在上一节引用 `build_blinds` 原文）

#### 典型误判场景与防御建议

由于 `BlindRow` 只持 `flash_id` 而不持 `GrenadeType`，当某次 `Detonation` 是 `Decoy`（假雷）或 `Smoke`（烟雾）时，`build_blinds` 仍可能生成一行（因为 `BlindRawRow` 与 `DetonationRaw` 是两条独立原始流，命中判定发生在更上游）。此时若消费端仅凭 `flash_id` 的存在与否来判断"是否被闪光闪到"，就会把 decoy/smoke 误判为闪光。

防御建议：消费端应先用 `flash_lookup` 反查该 `(round, tick)` 对应的 grenade 类型是否为 `Flashbang`，再决定是否计入"闪光命中"计数。

### `build_bombs` 的双遍算法与站点推断

#### 第一段：站点收集（Plant 专属）

第一次遍历仅关心 `BombEventKind::Planted`：

- 用 `round_model.round_for_event(r.tick, r.total_rounds_played)` 推导出轮次编号 `n`。
- 用 `bomb_site_from_place(r.user_last_place_name.as_deref())` 推断站点。
- 两者均非 None 时，写入 `round_site.insert(rn, st)`。

这个 `round_site: HashMap<i64, &'static str>` 是本轮后续所有站点强依赖事件的回退字典。

#### 第二段：三重窗口守卫 + 站点强依赖

第二次遍历对每个 `BombRawEvent` 依次执行：

1. `round_model.round_for_event(...)` → `n`（无效则丢弃）。
2. `round_model.window_for_round(n)` → `window`（不存在则丢弃）。
3. `round_model.event_end_tick(n)` → `event_end`（不存在则丢弃）。
4. **窗口守卫**：`if r.tick < window.freeze_end_tick || r.tick > event_end { continue; }` —— 落在 freezetime 内或 event 结束之后的炸弹事件被静默丢弃。

随后判断：

- `is_round_site_type = matches!(r.kind, PlantAbort | Planted | DefuseBegin | DefuseAbort | Defused | Exploded)`。
- 优先用 `bomb_site_from_place(r.user_last_place_name.as_deref())` 直接推断站点。
- 若推断为 None 且属于站点强依赖事件，则回退 `round_site.get(&n).copied()`。

最后统一写入 `BombRow`，并以 `(round_number, tick)` 排序收尾。

#### `event_type` 字段序列化为 `"type"` 的技术原因

`BombRow` 的 `event_type` 字段上标注了 `#[serde(rename = "type")]`。原因是：

- `type` 是 Rust 语言的关键字，不能直接用作 struct 字段名；改用 `event_type` 可在语法上合法命名。
- 但外部契约（`bombs.schema.json` 与前端/下游消费代码）约定 JSON 字段名为 `"type"`，因此必须用 `rename` 桥接。
- 这对 `enum BombEventKind` 同样适用：`enum` 的变体被 serde 默认以蛇形/小写形式序列化，而 schema 约定的字段是 `"type"`，因此需要在 `enum` 上同步配置 `#[serde(rename_all = "...")]`，否则同一行中 `event_type` 与字段名会出现不一致。

```mermaid
classDiagram
    class BombRawEvent {
        +BombEventKind kind
        +i64 tick
        +i64 total_rounds_played
        +Option~u64~ user_steamid
        +Option~f64~ user_x
        +Option~f64~ user_y
        +Option~f64~ user_z
        +Option~String~ user_last_place_name
    }

    class BombRow {
        +i64 round_number
        +i64 tick
        +BombEventKind event_type
        +Option~&str~ site
        +Option~usize~ actor_index
        +Pos3 position
    }

    class BombEventKind {
        <<enumeration>>
        PlantBegin
        PlantAbort
        Planted
        DefuseBegin
        DefuseAbort
        Defused
        Exploded
        Dropped
        PickedUp
    }

    BombRawEvent --> BombEventKind : "kind 取值"
    BombRow --> BombEventKind : "event_type 取值"
    BombRawEvent --> BombRow : "build_bombs 转换"
```

**图表来源**
- [events.rs:559-586](file://crates/cs2df/src/events.rs#L559-L586)
- [enums.rs:110-120](file://crates/cs2df/src/enums.rs#L110-L120)

**章节来源**
- [events.rs:582-640](file://crates/cs2df/src/events.rs#L582-L640)
- [enums.rs:110-120](file://crates/cs2df/src/enums.rs#L110-L120)

### `bomb_site_from_place` 的映射范围与非法降级

`bomb_site_from_place(place: Option<&str>) -> Option<&'static str>` 的实现非常收敛：

- 先把参数 `unwrap_or("")` 再做 `trim().to_ascii_lowercase()`。
- 仅匹配 `"bombsitea"` → `Some("a")` 与 `"bombsiteb"` → `Some("b")`。
- 其余一切（含 `None`、空串、大小写混杂、地图变种名称等）一律返回 `None`。

这带来两个重要特性：

1. **严格等价匹配**：不会做模糊前缀匹配，避免因拼写差异（如 `BompsiteA`）误判。
2. **失败即回退**：调用处对 `None` 的处理是分流的——对站点强依赖事件，回退到第一轮收集到的 `round_site[round_number]`；对其他事件（如 `Dropped` / `PickedUp`）则保持 `None`。

这种"先精确推断、再按业务强度回退"的两级策略，使得即便平台报来的 `user_last_place_name` 不规范（不同客户端/平台/补丁版本命名不同），只要本轮曾经成功记录过一次 Plant，`Defused` / `Exploded` 等仍能拿到正确的站点。

**章节来源**
- [enums.rs:327-334](file://crates/cs2df/src/enums.rs#L327-L334)
- [events.rs:589-626](file://crates/cs2df/src/events.rs#L589-L626)

### 输出排序与确定性

`build_bombs` 末尾显式调用 `out.sort_by_key(|b| (b.round_number, b.tick))`，保证输出对所有平台稳定一致，也便于 diff 与测试断言比较。相比之下 `build_blinds` 不做额外排序，依赖入参 `blinds` 的原始顺序（解析层已按 tick 递减排列，参见 `grep` 中对 `throws.sort_by_key(|t| t.tick)` 的模式）。

贡献者在新增 `build_blinds` 的主动重排逻辑时需格外谨慎，因为它可能打破"按 hit 发生顺序"的消费语义（例如与 `build_kills` 的 flash assist 关联）。

**章节来源**
- [events.rs:632-639](file://crates/cs2df/src/events.rs#L632-L639)
- [events.rs:758-759](file://crates/cs2df/src/events.rs#L758-L759)

## 依赖关系分析

`build_blinds` 与 `build_bombs` 共享三类外部依赖：

| 依赖 | 所在模块 | 用途 |
| --- | --- | --- |
| `RoundModel` | `rounds.rs` | `round_for_event` / `window_for_round` / `event_end_tick` / `has_round` / `side_map` |
| `PlayerDirectory` | `events.rs` | `idx` / `team` / `team_of_index` |
| `BombEventKind` / `bomb_site_from_place` | `enums.rs` | 事件类型与站点推断 |

此外还有隐式依赖链：

- `build_blinds` ←（需调用方注入）→ `flash_lookup` ← `build_grenades` 产出
- `build_bombs` 的第一遍输出 `round_site` ← 第二遍读回

```mermaid
graph LR
    rounds["rounds.rs<br/>RoundModel"] --> events["events.rs"]
    enums["enums.rs<br/>BombEventKind / bomb_site_from_place"] --> events
    build_grenades["build_grenades"] -.->|"flash_lookup"| build_blinds["build_blinds"]
    first_pass["第一遍 collect Planted"] -.->|"round_site"| second_pass["第二遍 build_bombs"]
    build_bombs["build_bombs"] --> rounds
    build_blinds --> rounds
    build_blinds --> enums
```

**图表来源**
- [events.rs:1-10](file://crates/cs2df/src/events.rs#L1-L10)
- [events.rs:517-560](file://crates/cs2df/src/events.rs#L517-L560)
- [events.rs:582-640](file://crates/cs2df/src/events.rs#L582-L640)

**章节来源**
- [events.rs:1-10](file://crates/cs2df/src/events.rs#L1-L10)
- [events.rs:517-640](file://crates/cs2df/src/events.rs#L517-L640)

## 性能考量

- **`PlayerDirectory` 构建阶段**：在 `PlayerDirectory::new` 中以 `rows.len()` 预分配哈希表容量，避免二次扩容。`build_players` 内部用 `HashSet` 做 sid 去重，并把候选列表按 `(team_key, steam_id_num)` 双键排序，使最终 `rows` 顺序确定且稳定。
- **`build_blinds` 无额外排序**：仅做 O(1) 哈希查询与两次向量 push，单次复杂度与输入行数线性相关。
- **`build_bombs` 双遍常数开销**：第一次遍历 O(n)，第二次遍历同样 O(n) 加一次整体 O(n log n) 排序，空间为 O(k)（k 为不同轮次的站点条目数，通常很小）。
- **`round_f64` / `round_ties_even_i64` 的 inline 提示**：`#[inline]` 确保高频调用的取整逻辑不引入额外函数调用开销。

贡献者在扩展时请延续"先哈希查找、后少量条件分支"的微优化风格，避免在循环内重复构建大型临时集合。

## 故障排查指南

| 现象 | 可能原因 | 排查思路 |
| --- | --- | --- |
| `flash_id` 恒为 `None` | `flash_lookup` 未注入，或调用处传入空 `HashMap` | 检查 `parse.rs` 中调用 `build_blinds` 时的第四参数；确认 `build_grenades` 已把 `detonation.tick` 作为键写出 |
| 站点为空导致下游断裂 | `plant` 事件缺失，或 `user_last_place_name` 全部无法解析 | 查看该轮的 Plant 事件数量；确认 `round_site` 是否在首轮被写入；打印 `user_last_place_name` 原始值对比 `bomb_site_from_place` 匹配 |
| flash duration 被系统放大至 >6s | 客户端/tickrate 差异导致 `blind_duration` 为非有限或被错误赋值 | 观察 `r.blind_duration.is_finite()` 分支与 `.min(6.0)` 拦截；统计分布可定位异常 tick |
| 炸弹事件出现在 freezetime 或 event_end 之后 | 属于预期行为，被窗口守卫静默丢弃 | 确认 `window.freeze_end_tick` 与 `event_end_tick`；不要为此补强回退逻辑 |
| 同一行的 `event_type` 与 JSON 字段名不一致 | `enum BombEventKind` 未设置 `rename_all`，或 `BombRow` 缺少 `#[serde(rename = "type")]` | 对比 `bombs.schema.json` 的 field name 断言 |
| 跨侧/无归属的 BlindRow | `side_map` 校验缺失 | 确认 `round_model.side_map.contains_key(&(n, team))` 两侧同时成立 |

**章节来源**
- [events.rs:517-560](file://crates/cs2df/src/events.rs#L517-L560)
- [events.rs:582-640](file://crates/cs2df/src/events.rs#L582-L640)
- [events.rs:244-256](file://crates/cs2df/src/events.rs#L244-L256)
- [events.rs:20-26](file://crates/cs2df/src/events.rs#L20-L26)

## 结论

`build_blinds` 与 `build_bombs` 是 cs2-demo-format 中"原始事件 → 业务行"转换的两个枢纽点。它们共同体现了三条工程准则：

1. **契约前置**：`flash_lookup` 由 `build_grenades` 一次性建立，避免在 `build_blinds` 中再次扫描，同时把 grenade 类型信息以 id 形式外传到消费层。
2. **窗口优先**：`active_event_round_number` 与 `round_for_event + window_for_round + event_end_tick` 三重守卫确保了所有产出行都在有效回合区间内，freezetime 与越界事件被静默丢弃。
3. **容错回退**：`bomb_site_from_place` 的精确匹配 + `round_site` 回退，让站点推断在非规范输入下仍有概率恢复；`round_f64` / `round_ties_even_i64` 的非有限值保护让数值产物永不泄漏 NaN/Inf。

贡献者若在上述三处之外改动逻辑，请务必对照本文的表格与流程图逐项自查，并通过 `tests/stats_tests.rs` 与 fixture 比对保障向后兼容。