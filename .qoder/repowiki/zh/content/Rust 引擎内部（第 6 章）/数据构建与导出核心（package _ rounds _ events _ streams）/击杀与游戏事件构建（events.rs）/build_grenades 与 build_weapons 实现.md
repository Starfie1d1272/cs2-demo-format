# build_grenades 与 build_weapons 实现

<cite>
**本文档引用的文件**   
- [events.rs](file://crates/cs2df/src/events.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
</cite>

## 目录

1. [引言](#引言)
2. [相关文件与数据结构总览](#相关文件与数据结构总览)
3. `build_grenades` 函数分析](#build_grenades-函数分析)
4. 手雷生命周期关联算法](#手雷生命周期关联算法)
5. 火区定位的两步关联逻辑](#火区定位的两步关联逻辑)
6. `build_weapons` 函数分析](#build_weapons-函数分析)
7. 两函数的整体数据流](#两函数的整体数据流)
8. 依赖关系分析](#依赖关系分析)
9. 常见问题排查](#常见问题排查)
10. [结论](#结论)

## 引言

`build_grenades` 和 `build_weapons` 是 cs2demo-format 解析管线中把低层网络事件转换为结构化统计行的两个关键函数。前者负责把扔出、爆炸、失效与火焰片段等原始行组装成完整的手雷生命周期；后者负责把武器持有跨度归入正确的回合区间，并补上上一任持枪者的玩家索引。二者都强依赖 `RoundModel` 提供的轮号判定、窗口边界与回合结束时间，因此理解它们必须结合回合模型。

文档重点覆盖：

- `GrenadeThrowRaw`、`GrenadeDetonationRaw`、`GrenadeExpireRaw`、`InfernoFireRaw` 六种原始行类型的含义。
- `GrenadeRow` 输出字段语义，尤其是跳过序列化的 `entity_id`。
- 第一阶段 throw 收集与去重、第二阶段按 detonation 反向匹配的最优抛掷点选择规则。
- `destroy_tick` 对 Smoke、Molotov 与普通手雷的差异化修正。
- CInferno 火区的实体 id 优先匹配与空间—时间联合回退匹配。
- 武器跨度的三重守卫、c4 过滤、`previous_owner_index` 查找。
- 为什么武器跨度必须在抽取阶段已切分，以及常见的数据一致性问题。

**Section sources**
- [events.rs:639-707](file://crates/cs2df/src/events.rs#L639-L707)
- [rounds.rs:1-80](file://crates/cs2df/src/rounds.rs#L1-L80)

## 相关文件与数据结构总览

### 输入原始行类型

`build_grenades` 的六个参数中的前五个来自不同的原始数据源。它们共同描述一枚手雷从被抛出、到产生效果、再到被销毁或过期的全过程，而火焰片段则作为 CInferno 的独立观测附加进来。

| 类型 | 关键字段 | 职责 |
|---|---|---|
| `GrenadeThrowRaw` | `grenade_entity_id`、`grenade`、`tick`、`destroy_tick`、`steamid`、`x/y/z` | 记录一次扔出手雷的观测。`grenade` 是 `GrenadeType`，`steamid` 是抛者。 |
| `GrenadeDetonationRaw` | `tick`、`total_rounds_played`、`grenade_type`、`user_steamid`、`entity_id`、`x/y/z` | 记录一次爆炸或触发。`tick` 可为零，此时需要靠 `total_rounds_played` 回退取轮号。 |
| `GrenadeExpireRaw` | `tick`、`total_rounds_played`、`entity_id`、`x/y/z` | 记录手雷实体过期，用于 Molotov 结束燃烧与 Smoke 确定最终消失时间。 |
| `InfernoFireRaw` | `entity_id`、`start_tick`、`end_tick`、`steamid`、`fire_points` | 记录 CInferno 的火区片段，`fire_points` 提供三维坐标点集。 |
| `WeaponSpanRaw` | `entity_id`、`weapon`、`prev_owner_steamid`、起止 tick 与位置 | 武器持有跨度，已在抽取时被回合开始与冻结结束切分。 |
| `GrenadeRow` / `WeaponSpanRow` | 带 `round_number`、玩家索引、位置等 | 供 JSON 序列化输出的稳定结构。 |

其中 `GrenadeRow.entity_id` 用 `#[serde(skip)]` 标记，表示它只是算法内部的中间标识，不应进入对外发布的 Grenade 行。相反，`GrenadeRow.grenade_id` 是由 `entity_id` 与 throw/tick 拼接后的字符串，例如 `"<entity_id>-<throw_tick>"` 或 `"<entity_id>-<detonate_tick>"`，才会出现在输出中。

`WeaponSpanRow.previous_owner_index` 同样不是直接可读的 SteamID，而是通过 `PlayerDirectory.idx` 在玩家目录中查得的玩家序号。这样下游只需保存稀疏的玩家索引表，而不必为每个武器跨度重复携带 SteamID。

```mermaid
flowchart TB
    A["扔出手雷<br/>GrenadeThrowRaw"] --> B["按回合与实体+tick<br/>生成 ThrowItem"]
    C["爆炸<br/>GrenadeDetonationRaw"] --> D["反向匹配 ThrowItem"]
    E["过期<br/>GrenadeExpireRaw"] --> F["修正 destroy_tick"]
    G["火焰片段<br/>InfernoFireRaw"] --> H["与 Molotov/Incendiary 关联 fire_points"]
    I["武器跨度<br/>WeaponSpanRaw"] --> J["校验窗口后输出 WeaponSpanRow"]
    B --> K["GrenadeRow"]
    D --> K
    F --> K
    H --> K
    J --> L["武器跨度行"]
```

**Diagram sources**
- [events.rs:639-712](file://crates/cs2df/src/events.rs#L639-L712)
- [events.rs:714-1140](file://crates/cs2df/src/events.rs#L714-L1140)

**Section sources**
- [events.rs:639-707](file://crates/cs2df/src/events.rs#L639-L707)
- [events.rs:1085-1140](file://crates/cs2df/src/events.rs#L1085-L1140)

### 回合模型的关键辅助方法

`RoundModel` 是所有以 tick 为时间基的事件的公共时钟。它由回合开始、冻结结束与回合结束标记合并而成，并为每轮维护 `start_tick`、`freeze_end_tick`、`end_tick` 与 `next_start_tick`。

- `round_for_tick(tick)` 先通过排序后的 `sorted_starts` 定位可能属于哪一轮，再检查该 tick 是否落在该轮的 `[start_tick, event_end]` 窗口内。若 tick 落在间隔或下一轮开始时，会返回 `None`。
- `window_for_round(round_number)` 提供该轮的 `RoundWindow`，从而拿到 `freeze_end_tick` 与 `end_tick`。
- `event_end_tick(round_number)` 取“下一轮开始减一”，若不存在下一轮则回退到本轮 `end_tick`。这个边界常用于限制过期、伤害、武器跨度等观测的终点。
- `round_for_event(tick, total_rounds_played)` 是爆炸、过期类事件的专用入口：当 `tick > 0` 时走普通路径；否则用 `total_rounds_played + 1` 作为回退轮号。

```mermaid
flowchart TD
    Start(["传入 round_number"]) --> Window["window_for_round<br/>取 RoundWindow"]
    Window --> Has{"存在窗口?"}
    Has -->|否| None["返回 None"]
    Has -->|是| EventEnd["event_end_tick<br/>取本回合结束时间"]
    EventEnd --> Done(["返回冻结结束 tick 与事件结束 tick"])
```

**Diagram sources**
- [rounds.rs:20-118](file://crates/cs2df/src/rounds.rs#L20-L118)

**Section sources**
- [rounds.rs:20-118](file://crates/cs2df/src/rounds.rs#L20-L118)

## `build_grenades` 函数分析

### 七参数签名

```rust
pub fn build_grenades(
    grenade_throws: &[GrenadeThrowRaw],
    grenade_detonations: &[GrenadeDetonationRaw],
    inferno_expires: &[GrenadeExpireRaw],
    smoke_expires: &[GrenadeExpireRaw],
    inferno_fires: &[InfernoFireRaw],
    players: &PlayerDirectory,
    round_model: &RoundModel,
) -> Vec<GrenadeRow>
```

七个参数的分工如下：

| 参数 | 含义 |
|---|---|
| `grenade_throws` | 扔出手雷的原始观测，作为抛掷端的主集合。 |
| `grenade_detonations` | 作为驱动循环的核心；每行都代表一次可输出 grenade 生命周期的事件。 |
| `inferno_expires` | 用于修正非 Smoke 手雷的 burn 结束，特别是 Molotov。 |
| `smoke_expires` | 按 `(round_number, entity_id)` 分组后决定 Smoke 的 `destroy_tick`。 |
| `inferno_fires` | 提供 CInferno 的 `fire_points`，用于 Molotov 与 Incendiary。 |
| `players` | 提供 `idx(steamid)` 与团队查询。 |
| `round_model` | 提供轮号、窗口、冻结结束与事件结束。 |

函数内部首先构造本地 `ThrowItem` 结构，只保留 `rn`、`tick`、`destroy_tick`、`gtype`、`sid`、`eid`、`pos`。`ThrowItem.eid` 由 `grenade_entity_id` 和 throw tick 拼成 `"id-tick"` 形式，既避免同实体在不同轮或不同次扔出时碰撞，又能作为 `GrenadeRow.grenade_id` 的稳定来源。

### 第一阶段：throw 收集与过滤

对每个 `GrenadeThrowRaw`：

1. 调用 `round_model.round_for_tick(r.tick)`。若无法映射到轮号，则直接丢弃该行。
2. 计算 `eid = "{grenade_entity_id}-{r.tick}"`，即使 `grenade_entity_id` 为 `None`，也会在外部拼接时形成确定性格式。
3. 将 `destroy_tick` 大于零的转为 `Some`，否则置为 `None`。
4. 用 `valid_sid64(r.steamid)` 校验 SteamID，无效值允许保留但后续投掷者查找会失败。
5. 把坐标转成 `Pos3::from_opts`，非有限浮点数会被当作 0。
6. 全部丢入 throws 后，用 `sort_by_key(|t| t.tick)` 按 throw tick 升序排序，以便第二阶段能高效取最大 tick。

这一阶段的输出是有序抛掷候选列表，不包含最终行。

### 第二阶段：按 detonation 反向匹配

对每个 `GrenadeDetonationRaw`：

1. 调用 `round_model.round_for_event(r.tick, r.total_rounds_played)` 得到轮号 `n`。
2. 取出窗口和 `event_end`；若任一为空则继续。
3. 要求 `r.tick >= window.freeze_end_tick && r.tick <= event_end`，跳过仍在热身或已进入下一回合事件边界之外的爆炸。
4. 用 `valid_sid64(r.user_steamid)` 得到可选抛者 SID。
5. 在 throws 中筛选满足以下条件的候选：
   - `t.rn == n`，即同轮号；
   - `t.gtype == r.grenade_type`，同手雷类型；
   - `t.tick <= r.tick`，抛掷不能晚于爆炸；
   - 若 `thrower_sid` 有值，则必须 `t.sid == thrower_sid`。
6. 在候选上执行 `max_by_key(|t| t.tick)`，取抛 tick 最大者作为最优抛掷点。这保证“最近一次合法抛掷”优先。
7. 若没有匹配：
   - 抛位置改用爆炸点的 `x/y/z`；
   - `throw_tick` 设为爆炸 tick；
   - `destroy_tick` 设为 `None`；
   - `grenade_id` 使用 `detonate_entity_id` 与 `r.tick` 拼接。
8. 若 `throw_tick <= 0` 或 `r.tick <= 0`，跳过输出。
9. 用 `players.idx(thrower_sid)` 取得玩家索引；找不到就跳过该行。
10. 检查 `round_model.side_map` 中是否存在 `(n, thrower_team)`；不存在也跳过。这一步防止把无所属侧的玩家事件写入输出。
11. 对已有 `destroy_tick` 做范围校验：若 `< r.tick` 或超出 `event_end`，则重置为 `None`。
12. 构造临时 `GrenadeRow`，其中 `entity_id` 保留爆炸侧的 `entity_id`，`fire_points` 初始为 `None`。

```mermaid
flowchart TD
    R(["遍历 GrenadeDetonationRaw"]) --> N["round_for_event<br/>得到轮号"]
    N --> W["window_for_round<br/>与 event_end_tick"]
    W --> Check{"tick >= freeze_end_tick<br/>且 <= event_end?"}
    Check -->|否| Skip["丢弃该行"]
    Check -->|是| Match["在 throws 中筛选同轮、同类型、t.tick <= r.tick<br/>并在 sid 已知时严格相等"]
    Match --> Best{"找到候选?"}
    Best -->|否| Fallback["退化为爆炸点位置与爆炸 tick"]
    Best -->|是| UseMatch["使用最大 tick 的 ThrowItem"]
    UseMatch --> DestroyCheck["校验 destroy_tick 范围"]
    Fallback --> DestroyCheck
    DestroyCheck --> PlayerIdx["players.idx<br/>获取 thrower_index"]
    PlayerIdx --> SideCheck{"side_map 中存在侧? "}
    SideCheck -->|否| Skip
    SideCheck -->|是| Row["构造 GrenadeRow 并加入 out"]
```

**Diagram sources**
- [events.rs:720-820](file://crates/cs2df/src/events.rs#L720-L820)

**Section sources**
- [events.rs:714-820](file://crates/cs2df/src/events.rs#L714-L820)

## 手雷生命周期关联算法

### `destroy_tick` 的三类修正

#### 1. Smoke 强制清除

当最佳匹配来自 throw 且手雷类型为 `Smoke` 时，会把 `destroy_tick` 清空。因为烟雾的最终消失应由 `smoke_expires` 根据 `entity_id` 决定，而不是使用 throw 时猜测的 destroy tick。

#### 2. 非 Smoke 保留原值但做窗口裁剪

对于非 Smoke 手雷，如果 throw 提供了 `destroy_tick`，则保留其值，但随后统一执行：

- 小于爆炸 tick 的部分无效；
- 超过本轮 `event_end` 的部分无效。

两种情况都把 `destroy_tick` 置为 `None`。

#### 3. Molotov 额外分支

第一轮构建完成后，对所有 `Molotov` 且当前 `destroy_tick` 仍为 `None` 的手雷执行：

1. 把 `inferno_expires` 过滤进本地 `ExpireItem` 列表，仅保留能通过 `round_for_event` 映射的行且 `tick > 0` 的记录。
2. 按 expire tick 升序排序。
3. 逐条扫描 `out` 中的 Molotov。对每条候选 expire：
   - 跳过已使用的 `e.used`；
   - 要求同轮号；
   - 要求 expire tick 不小于手雷 `effect_tick`；
   - 若给出 `event_end`，expire tick 不得大于它；
   - 基于 effect position 与 expire position 计算二维欧氏距离平方；
   - 保留最小距离平方的未用条目。
4. 找到最佳后设置 `used = true` 并把 `destroy_tick` 改为该 expire tick。

注意这段代码只做最近的、在 round 内且未使用的过期点匹配，不对同一 expire 重复分配。

#### 4. Smoke 的 `smoke_lifetime` 分支

1. 遍历 `smoke_expires`，用 `round_for_event` 取轮号，同时要求 `entity_id` 存在且 `tick > 0`。
2. 按 `(round_number, entity_id)` 分组并各自排序，得到每组按时间递增的候选列表。
3. 对 `out` 中的每个 Smoke：
   - 先用 `entity_id.take()` 取出临时 `entity_id`，否则跳过；
   - 在相同轮号和相同 `entity_id` 的时间列表中找第一个 `>= effect_tick` 且不超过 `event_end` 的 expire tick；
   - 命中后立即赋值并终止搜索。

这是按“同实体”精确回放烟雾消失点的分支。

```mermaid
flowchart TD
    M(["处理 GrenadeRow.destroy_tick"]) --> IsSmoke{"是否为 Smoke?"}
    IsSmoke -->|是| Clear["强制置为 None"]
    IsSmoke -->|否| Keep["保留 throw.destroy_tick"]
    Keep --> RangeCheck{"是否 < effect_tick<br/>或 > event_end?"}
    RangeCheck -->|是| Drop["丢弃为 None"]
    RangeCheck -->|否| Leave["保留原值"]
    Clear --> MolotovCheck{"是否为 Molotov<br/>且 destroy_tick 仍为 None?"}
    Leave --> MolotovCheck
    MolotovCheck -->|否| Next["继续后续逻辑"]
    MolotovCheck -->|是| InfernoExpire["在 inferno_expires 中找最近且在 round 内的 expire"]
    InfernoExpire --> SetBurn["设置 destroy_tick = expire tick"]
    SetBurn --> SmokeBranch["按 (round_number, entity_id) 分组 smoke_expires"]
    Clear --> SmokeBranch
    Drop --> SmokeBranch
    SmokeBranch --> FindNext["取首个 >= effect_tick<br/>且不超 event_end 的 expire tick"]
    FindNext --> Assign["赋值 destroy_tick 并停止"]
    Assign --> Next
```

**Diagram sources**
- [events.rs:775-805](file://crates/cs2df/src/events.rs#L775-L805)
- [events.rs:822-915](file://crates/cs2df/src/events.rs#L822-L915)

**Section sources**
- [events.rs:775-805](file://crates/cs2df/src/events.rs#L775-L805)
- [events.rs:822-915](file://crates/cs2df/src/events.rs#L822-L915)

## 火区定位的两步关联逻辑

CInferno 的火区不会直接附带 grenade 标识，因此需要在 Pass A 与 Pass B 中完成两步关联。

### 预处理 FireItem

对每个 `InfernoFireRaw`：

1. 空 `fire_points` 直接丢弃。
2. 用 `round_model.round_for_tick(f.start_tick)` 判断属于哪一轮。
3. 求所有火点的 x、y 之和，并除以点数量得到质心 `centroid_x`、`centroid_y`。
4. 通过 `players.idx(f.steamid)` 得到 `thrower_idx`。若 `steamid` 无效，则该属性为空，Pass B 中不强制阵营比较。
5. 装入 `FireItem`，包含 `rn`、`thrower_idx`、质心、原始引用与 `used` 标志。

### Pass A：实体 id 直连

只对 `Molotov` 与 `Incendiary` 有效。条件为：

- `entity_id` 存在；
- 候选 `FireItem.rn` 与手雷同轮；
- `f.raw.entity_id == g.entity_id`；
- 时间差 `dt = |start_tick - effect_tick|` 不超过 96 tick；
- 在同一可用候选中取 `dt` 最小者。

命中后将对应 `FireItem.used = true`，并把 `raw.fire_points` 克隆进 `g.fire_points`。

### Pass B：空间—时间联合回退

只对尚未关联火区的手雷执行。条件包括：

- 手雷类型仍为 `Molotov` 或 `Incendiary`；
- `fire_points` 仍为 `None`；
- 候选未被使用且轮号相同；
- 若 `FireItem.thrower_idx` 非空，则必须等于 `g.thrower_index`；
- 时间差不超过 96 tick；
- 欧氏距离平方 `d2` 不大于 `MAX_FIRE_DIST_SQ = 512 * 512`。

比较键是元组 `(dt, d2)`：先看时间接近程度，再看空间接近程度。这个顺序意味着“时间差最小的候选优先”，仅在时间差相等的情况下才进一步看距离。

常量 `512 * 512` 是以 game unit 为单位的平方距离阈值。由于手雷落点与火焰区通常处于同一局部区域，该上限既能避免远端误配，又允许同一回合中多处火焰共享一个合理的搜索半径。

### 统一清零临时标识

最后一次扫描把所有 `GrenadeRow.entity_id` 置为 `None`。原因是它只是中间装配用的实体标识，不应暴露给下游 JSON；真正应暴露的是前面拼接的 `grenade_id`。

```mermaid
flowchart TD
    Prepare["构造 FireItem<br/>求质心与 thrower_idx"] --> PassA["Pass A：<br/>entity_id 相等且 dt <= 96"]
    PassA --> APassed{"成功匹配?"}
    APassed -->|是| MarkUsedA["标记 used<br/>填入 fire_points"]
    APassed -->|否| PassB["Pass B：<br/>同轮、时间 <= 96<br/>thrower_idx 兼容<br/>d2 <= 512²"]
    MarkUsedA --> End
    PassB --> BPassed{"找到最佳 dt,d2?"}
    BPassed -->|是| MarkUsedB["标记 used<br/>填入 fire_points"]
    BPassed -->|否| NoFire["保留 fire_points = None"]
    MarkUsedB --> ClearEntity["清空临时 entity_id"]
    NoFire --> ClearEntity
    ClearEntity --> Output["输出 GrenadeRow"]
```

**Diagram sources**
- [events.rs:921-1140](file://crates/cs2df/src/events.rs#L921-L1140)

**Section sources**
- [events.rs:921-1140](file://crates/cs2df/src/events.rs#L921-L1140)

## `build_weapons` 函数分析

### 输入与输出

```rust
pub fn build_weapons(
    spans: &[WeaponSpanRaw],
    players: &PlayerDirectory,
    round_model: &RoundModel,
) -> Vec<WeaponSpanRow>
```

| 字段 | 类型 | 含义 |
|---|---|---|
| `round_number` | `i64` | 由 `start_tick` 映射得到的轮号。 |
| `entity_id` | `i64` | 武器实体的原始编号。 |
| `weapon` | `String` | 经 `normalize_weapon_name` 标准化后的名称。 |
| `start_tick`、`end_tick` | `i64` | 持有起止 tick。 |
| `previous_owner_index` | `Option<usize>` | 由 `prev_owner_steamid` 在玩家目录中查得的索引。 |
| `start_position`、`end_position` | `Pos3` | 起止位置。 |

### 三重守卫与 c4 过滤

对每个 span：

1. `round_for_tick(s.start_tick)` 得到 `rn`；失败则丢弃。之所以只看 `start_tick`，是因为跨度已被假定为在抽取阶段切分到合理区间。
2. `window_for_round(rn)` 得到 `freeze_end_tick`。
3. `event_end_tick(rn)` 得到本轮事件结束时间。
4. 检查：
   - `s.start_tick < window.freeze_end_tick` 则跳过；
   - `s.end_tick > event_end` 则跳过；
   - `s.start_tick > s.end_tick` 则跳过。
5. 调用 `normalize_weapon_name`，失败即丢弃该跨度。
6. 规范化后若为 `c4`，跳过该跨度。
7. 最后写入 `previous_owner_index`，直接使用 `players.idx(s.prev_owner_steamid)`。若 SteamID 非法，会得到 `None`。

结果按 `(round_number, start_tick, entity_id)` 排序。

```mermaid
flowchart TD
    S(["遍历 WeaponSpanRaw"]) --> RN["round_for_tick(start_tick)"]
    RN --> ROK{"成功?"}
    ROK -->|否| Skip1["丢弃"]
    ROK -->|是| Win["window_for_round"]
    Win --> WOK{"有窗口?"}
    WOK -->|否| Skip1
    WOK --> EE["event_end_tick"]
    EE --> EOK{"有事件结束?"}
    EOK -->|否| Skip1
    EOK --> Guard{"start_tick >= freeze_end_tick<br/>end_tick <= event_end<br/>start_tick <= end_tick"}
    Guard -->|否| Skip1
    Guard --> Normalize["normalize_weapon_name"]
    Normalize --> OK{"成功?"}
    OK -->|否| Skip1
    OK --> C4{"是否 c4?"}
    C4 -->|是| Skip1
    C4 -->|否| Build["填充 previous_owner_index<br/>与位置并输出"]
    Build --> Sort["按 round,start_tick,entity_id 排序"]
    Sort --> Out(["返回武器跨度行"])
```

**Diagram sources**
- [events.rs:1085-1140](file://crates/cs2df/src/events.rs#L1085-L1140)

**Section sources**
- [events.rs:1063-1140](file://crates/cs2df/src/events.rs#L1063-L1140)

### 为什么武器跨度要同时校验起止位置都在同一观测段

源码注释明确指出，武器跨度在抽取阶段已经按回合开始与冻结结束进行切分。因此这里的守卫不是重新切分，而是二次校验，确保：

- 起点不早于冻结结束；
- 终点不早于本轮事件结束；
- 起止顺序合法。

这样能保证 `start_tick` 与 `end_tick`、以及 `start_position` 与 `end_position` 都来自同一真实观测区间。如果不做这种双向检查，一个跨越回合边界的原始跨度就可能被错误地放进前一回合或后一回合，进而污染伤害、击杀和武器拥有时间的统计。

**Section sources**
- [events.rs:1063-1085](file://crates/cs2df/src/events.rs#L1063-L1085)

## 两函数的整体数据流

`build_grenades` 是典型的两遍关联：throw 列表先收集后排序，再由 detonation 反向查找。之后对 Molotov 做 expire 补充，对 Smoke 按实体 id 补充，最后用两-pass 把 fire_points 附着到火焰相关手雷上。`build_weapons` 则是单向映射，只在抽取阶段做了跨度切分。

```mermaid
graph TB
    subgraph "输入层"
        Throws["GrenadeThrowRaw"]
        Detonations["GrenadeDetonationRaw"]
        Expire["GrenadeExpireRaw"]
        Fires["InfernoFireRaw"]
        Spans["WeaponSpanRaw"]
    end

    subgraph "回合模型"
        Model["RoundModel"]
    end

    subgraph "玩家目录"
        PDir["PlayerDirectory"]
    end

    subgraph "组装层"
        GBuilder["build_grenades"]
        WBuilder["build_weapons"]
    end

    subgraph "输出层"
        GOut["GrenadeRow"]
        WOut["WeaponSpanRow"]
    end

    Throws --> GBuilder
    Detonations --> GBuilder
    Expire --> GBuilder
    Fires --> GBuilder
    Spans --> WBuilder
    Model --> GBuilder
    Model --> WBuilder
    PDir --> GBuilder
    PDir --> WBuilder
    GBuilder --> GOut
    WBuilder --> WOut
```

**Diagram sources**
- [events.rs:699-707](file://crates/cs2df/src/events.rs#L699-L707)
- [events.rs:1085-1140](file://crates/cs2df/src/events.rs#L1085-L1140)
- [rounds.rs:20-118](file://crates/cs2df/src/rounds.rs#L20-L118)

## 依赖关系分析

`events.rs` 的 grenade 与 weapon 逻辑对外部模块有三条主要依赖。

| 依赖模块 | 用途 |
|---|---|
| `rounds::RoundModel` | `round_for_tick`、`round_for_event`、`window_for_round`、`event_end_tick`、`side_map`。 |
| `enums::*` | `GrenadeType`、`BombEventKind`、`TeamKey`、`bomb_site_from_place`、`normalize_weapon_name`。 |
| `rounds::PlayerInfoRow`、`rounds::valid_sid64` | 玩家信息列与 `u64` SteamID 合法性校验。 |

另外，`build_grenades` 还依赖 `events.rs` 内定义的 `Pos3` 及其 `from_opts`、`from_opts_nullable`。`Pos3::from_opts` 会把非有限浮点数安全地转为 0，从而避免因 `-inf`、`NaN` 破坏欧氏距离计算。

```mermaid
classDiagram
    class RoundModel {
        +windows
        +by_round
        +event_end_by_round
        +round_for_tick(tick)
        +round_for_event(tick,total)
        +window_for_round(round_number)
        +event_end_tick(round_number)
    }

    class PlayerDirectory {
        +rows
        +index_by_sid
        +team_by_sid
        +idx(sid)
        +team(sid)
        +team_of_index(idx)
    }

    class GrenadeThrowRaw {
        +grenade_entity_id
        +grenade
        +tick
        +destroy_tick
        +steamid
        +x
        +y
        +z
    }

    class GrenadeDetonationRaw {
        +tick
        +total_rounds_played
        +grenade_type
        +user_steamid
        +entity_id
        +x
        +y
        +z
    }

    class GrenadeExpireRaw {
        +tick
        +total_rounds_played
        +entity_id
        +x
        +y
        +z
    }

    class InfernoFireRaw {
        +entity_id
        +start_tick
        +end_tick
        +steamid
        +fire_points
    }

    class GrenadeRow {
        +round_number
        +grenade_id
        +throw_tick
        +effect_tick
        +destroy_tick
        +entity_id
        +grenade
        +thrower_index
        +throw_position
        +effect_position
        +fire_points
    }

    class WeaponSpanRow {
        +round_number
        +entity_id
        +weapon
        +start_tick
        +end_tick
        +previous_owner_index
        +start_position
        +end_position
    }

    class Pos3 {
        +x
        +y
        +z
        +from_opts(x,y,z)
    }

    GrenadeThrowRaw --> RoundModel : "round_for_tick"
    GrenadeDetonationRaw --> RoundModel : "round_for_event"
    GrenadeExpireRaw --> RoundModel : "round_for_event"
    InfernoFireRaw --> RoundModel : "round_for_tick"
    GrenadeRow --> Pos3 : "使用"
    WeaponSpanRow --> Pos3 : "使用"
    GrenadeRow --> PlayerDirectory : "thrower_index"
    WeaponSpanRow --> PlayerDirectory : "previous_owner_index"
```

**Diagram sources**
- [events.rs:60-120](file://crates/cs2df/src/events.rs#L60-L120)
- [events.rs:639-707](file://crates/cs2df/src/events.rs#L639-L707)
- [events.rs:1085-1140](file://crates/cs2df/src/events.rs#L1085-L1140)
- [rounds.rs:1-118](file://crates/cs2df/src/rounds.rs#L1-L118)

**Section sources**
- [events.rs:60-120](file://crates/cs2df/src/events.rs#L60-L120)
- [events.rs:639-707](file://crates/cs2df/src/events.rs#L639-L707)
- [events.rs:1085-1140](file://crates/cs2df/src/events.rs#L1085-L1140)
- [rounds.rs:1-118](file://crates/cs2df/src/rounds.rs#L1-L118)

## 常见问题排查

### 问题一：throw 与 detonation 轮号不一致导致丢行

当 `grenade_detonations` 中的 `tick` 无法经 `round_for_event` 映射到轮号，或映射出的轮号与 throws 中的 `rn` 不相同时，match 结果为空。

诊断建议：

- 检查 `grenade_detonations.tick` 是否为 0；0 会走 `total_rounds_played + 1` 回退路径。
- 检查 demo 时间轴上是否存在空洞，使某 tick 不在任何 `RoundWindow` 的 `[start_tick, event_end]` 内。
- 对比 `GrenadeThrowRaw.tick` 与 `GrenadeDetonationRaw.total_rounds_played`，确认两者是否反映同一回合计数。

### 问题二：实体 id 冲突导致 `grenade_id` 拼接错误

`ThrowItem.eid` 使用 `{id}-{tick}` 拼接。若底层引擎复用了同一个 `entity_id`，但 `tick` 不同，仍能区分；若同一 tick 下出现重复抛掷事件，则会产生两条等价 eid 的行为相近行。

排查建议：

- 检查是否有重复 `GrenadeThrowRaw` 来自不同帧或不同数据通道。
- 观察下游 JSON 中 `grenadeId` 是否出现多行同位置、同时间点的手雷。
- 不要把 `GrenadeRow.entity_id` 视为唯一主键，因为它会被最终清零。

### 问题三：火区质心匹配把对手的火区错配给自己

Pass B 在 `thrower_idx` 非空时会强制要求候选 `FireItem.thrower_idx == g.thrower_index`，这可以显著降低误配概率。但若 `InfernoFireRaw.steamid` 缺失或无效，Pass B 会跳过阵营检查，直接回到空间和距离筛选。

排查建议：

- 若怀疑误配，先确认 `InfernoFireRaw.steamid` 是否被正确填充。
- 调小 `MAX_FIRE_DIST_SQ` 会增加对距离的要求，但过小可能导致火区完全无法匹配。
- 如果同一回合内存在多个火焰源，优先依赖 Pass A 的实体 id 直连。

### 问题四：武器跨度跨越回合边界被误删

代码不做显式截断，而是要求整段跨度同时落在 `[freeze_end_tick, event_end]` 内。若抽取阶段未能在回合边界处正确切分，这条跨度可能被整体丢弃。

排查建议：

- 检查 demoparser 的第二轮抽取逻辑是否在 `round_start`、`freeze_end` 等处切分跨度。
- 验证 `WeaponSpanRaw.start_tick <= end_tick` 是否成立；逆序记录会被静默丢弃。
- 若只有少量跨度丢失，优先检查是否触发了 c4 过滤或 `normalize_weapon_name` 失败。

### 问题五：Smoke 的 `destroy_tick` 始终为 None

原因可能包括：

- `smoke_expires` 中没有相同 `(round_number, entity_id)` 的记录。
- 最近expire 的 tick 早于 `effect_tick`，因此被跳过。
- expire tick 超过 `event_end`，也被跳过。
- 最外层提前对 Smoke 的 throw 分支把 `destroy_tick` 置空，因此必须依赖 smoke_expires 分支恢复。

### 问题六：Molotov 燃烧时间偏短

Molotov 分支只会在首次命中最佳 expire 时写入 `destroy_tick`，并不会在所有 expire 之间取并集。若实际火焰持续时间长于所选 expire tick，则 `destroy_tick` 会提前结束。此时应检查 `inferno_expires` 在该回合内是否记录了足够的过期片段。

**Section sources**
- [events.rs:775-805](file://crates/cs2df/src/events.rs#L775-L805)
- [events.rs:822-915](file://crates/cs2df/src/events.rs#L822-L915)
- [events.rs:921-1140](file://crates/cs2df/src/events.rs#L921-L1140)
- [events.rs:1085-1140](file://crates/cs2df/src/events.rs#L1085-L1140)
- [rounds.rs:60-118](file://crates/cs2df/src/rounds.rs#L60-L118)

## 结论

`build_grenades` 用“throw 正向收集、detonation 反向匹配”的双阶段策略重建手雷生命周期，再用三组差异化逻辑分别处理非 Smoke 的 destroy 窗口、Molotov 的火焰结束与 Smoke 的实体级消失。火区定位则遵循实体 id 直连优先、空间—时间联合回退的策略，并以 `thrower_index` 和 512 game unit 的距离上限保护匹配质量。

`build_weapons` 的职责更集中：在三重回合守卫下剔除非法、越界或 c4 跨度，并通过 `PlayerDirectory.idx` 补齐 `previous_owner_index`。它的稳健性高度依赖抽取阶段对回合起始与冻结结束的跨度切分，因此跨边界数据问题应当追溯到 demoparser 的提取逻辑，而不是在这个函数中做隐式截断。

对贡献者而言，修改这两个函数时应优先保持三点不变：

1. 所有轮号判定统一通过 `RoundModel`，避免自行实现 tick→round 映射。
2. 所有玩家侧匹配统一通过 `valid_sid64` 与 `PlayerDirectory.idx`。
3. 所有输出行不泄露中间 `entity_id`，仅输出 `grenade_id` 与玩家索引。