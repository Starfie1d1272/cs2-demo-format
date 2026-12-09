# Duels 战斗画像与 ShotTracks 流

<cite>
**本文引用的文件**   
- [streams.rs](file://crates/cs2df/src/streams.rs)
- [events.rs](file://crates/cs2df/src/events.rs)
- [package.rs](file://crates/cs2df/src/package.rs)
- [parse.rs](file://crates/cs2df/src/parse.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [port_tests.rs](file://crates/cs2df/tests/port_tests.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目在导出流中的结构](#项目在导出流中的结构)
3. [核心数据结构](#核心数据结构)
4. [整体架构与输出注册流程](#整体架构与输出注册流程)
5. [Duels 战斗画像详细分析](#duels-战斗画像详细分析)
6. [Shots 射击流详细分析](#shots-射击流详细分析)
7. [三处 build_* 函数的调用关系](#三处-build_-函数的调用关系)
8. [依赖关系分析](#依赖关系分析)
9. [性能特征与建议](#性能特征与建议)
10. [常见问题排查](#常见问题排查)
11. [结论](#结论)

## 引言

`crates/cs2df/src/streams.rs` 是 Counter-Strike 2 Demo Format 的列式导出层。它负责把底层解析得到的 tick 级状态、击杀/伤害事件和开火事件，组织成 `replay.json`、`duels.json`、`shots.json` 三种面向研究和后处理的列式产物。

本文件系统文档以下目标：

- 说明 `DuelColumns` 与 `FireRawRow`、`GrenadeTrajectoryRaw` 的数据含义及其与 `events.rs` 中 `KillRow`、`DamageRow`、玩家目录的关系。
- 解释 `DuelsMeta`、`DuelAnchor`、`DuelPlayerTrack`、`DuelWindowOut`、`DuelsOutput` 字段以及 `#[serde(rename_all = "camelCase")]` 产生的输出命名。
- 讲解 `build_duels` 的窗口裁剪、锚点收集、对齐网格与战斗区间推导逻辑，并说明 `--research` 参数如何影响数据收集与最终输出。
- 解释 `ShotsMeta`、`ShotTrack`、`ShotsOutput` 字段和按玩家轨道分组过程。
- 明确 `Option<DuelsOutput>`、`Option<ShotsOutput>`、`Option<ReplayOutput>` 的返回语义如何决定 ZIP 中是否注册对应条目。
- 给出 Duel 与 Shots 输出列式的说明和 delta 编码示例。

该文档既提供高层架构，也包含可直接定位到源码行的实现细节，适合新增研究特性或修正字段编码的贡献者阅读。

## 项目在导出流中的结构

```mermaid
graph TB
    Parse["解析阶段<br/>parse.rs"] --> RawDemo["RawDemo<br/>原始列族"]
    Events["事件聚合<br/>events.rs"] --> Package["打包阶段<br/>package.rs"]
    Streams["流导出<br/>streams.rs"] --> Package
    Package --> Zip["ZIP 包与 manifest.json"]
    RawDemo --> Streams
    Events --> Streams
    Streams --> Replay["replay.json"]
    Streams --> Duels["duels.json"]
    Streams --> Shots["shots.json"]
```

**图表来源**

- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)
- [events.rs:1-200](file://crates/cs2df/src/events.rs#L1-L200)
- [package.rs:1-120](file://crates/cs2df/src/package.rs#L1-L120)
- [streams.rs:501-959](file://crates/cs2df/src/streams.rs#L501-L959)

从执行顺序看，`parse_demo` 或合并后的 `parse_and_merge` 生成 `RawDemo`；`build_package_streaming` 先构建玩家、回合模型、经典事件集合，再依次构建 `shots`、`replay`、`duels`；最后根据每个 `Option` 是否存在来填充 `manifest.json` 中的 `files`。

**小节来源**

- [package.rs:140-200](file://crates/cs2df/src/package.rs#L140-L200)
- [package.rs:200-330](file://crates/cs2df/src/package.rs#L200-L330)
- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)

## 核心数据结构

### DuelColumns

`DuelColumns` 是 duel 通道的列式表。它本身不保存武器字典、位置地名、弹药值等 replay 专属字段，而聚焦于 duels 需要的 tick、steamid、三维坐标、朝向、生命值、闪光持续时间与 flags。

| 字段 | Rust 类型 | 说明 |
|---|---|---|
| `ticks` | `Vec<i64>` | 每行对应的 demo tick。delta 编码前必须保持非递减顺序，以便 `partition_point` 正确裁剪窗口。 |
| `steamids` | `Vec<Option<u64>>` | 行所属玩家的 steamid64，可能为空。 |
| `x`、`y`、`z` | `Vec<Option<f32>>` | 世界坐标，空表示缺失。 |
| `yaw`、`pitch` | `Vec<Option<f32>>` | 视角角度。序列化前会乘以 `ANGLE_SCALE`。 |
| `health` | `Vec<Option<f32>>` | 生命值，序列化为整数并钳制到 `[0, 100]`。 |
| `flash_duration` | `Vec<Option<f32>>` | 闪烁持续时长，序列化为整数并钳制到 `[0, 60]`。 |
| `flags` | `Vec<Option<i64>>` | 位标志，如瞄准、行走、腾空、下蹲、换弹。 |

`DuelColumns` 提供 `len`、`is_empty`、`shift_ticks`、`max_tick`、`extend_from`。其中 `is_empty` 被 `build_duels` 用作早期退出条件；若它为真，duels 直接返回 `None`。

**小节来源**

- [streams.rs:156-200](file://crates/cs2df/src/streams.rs#L156-L200)
- [streams.rs:201-215](file://crates/cs2df/src/streams.rs#L201-L215)

### FireRawRow

`FireRawRow` 描述一次底层开火事件。

| 字段 | Rust 类型 | 说明 |
|---|---|---|
| `tick` | `i64` | 开火时刻。 |
| `total_rounds_played` | `i64` | 回合计数，用于 `RoundModel::round_for_event`。 |
| `user_steamid` | `Option<u64>` | 开枪者 steamid64。 |
| `weapon` | `Option<String>` | 开枪武器名；`build_shots` 在武器名为空时丢弃该行。 |
| `user_x`、`user_y`、`user_z` | `Option<f64>` | 开枪者位置，缺失时回退为 `0`。 |
| `user_yaw`、`user_pitch` | `Option<f64>` | 朝向，缺失时回退为 `0` 后再乘 `ANGLE_SCALE`。 |
| `velocity_x`、`velocity_y`、`velocity_z` | `Option<f64>` | 开枪者速度，缺失时回退为 `0`。 |
| `accuracy_penalty` | `Option<f64>` | 精度惩罚，缺失时列为空，最终不序列化出 `accuracy_penalty`。 |
| `recoil_idx` | `Option<i64>` | 后坐索引，可选字段。 |
| `ammo` | `Option<i64>` | 剩余弹药，可选字段。 |
| `flags` | `Option<i64>` | 可选状态标志，缺失时不序列化 `flags`。 |

`FireRawRow` 由解析层收集，不直接参与 serde 序列化；只有进入 `ShotTrack` 后才成为 `shots.json`。

**小节来源**

- [streams.rs:216-239](file://crates/cs2df/src/streams.rs#L216-L239)

### GrenadeTrajectoryRaw

`GrenadeTrajectoryRaw` 描述一颗手雷轨迹。

| 字段 | Rust 类型 | 说明 |
|---|---|---|
| `grenade` | `GrenadeType` | 手雷枚举值，来自 `enums.rs`。 |
| `steamid` | `Option<u64>` | 投掷者。 |
| `start_tick` | `i64` | 起点 tick，用于按 `RoundModel` 分桶。 |
| `xs`、`ys`、`zs` | `Vec<i64>` | 轨迹坐标，序列化前按通道进行 delta 编码。 |

该结构主要用于 `build_replay`。`build_duels` 不直接使用它，但手雷信息仍会影响其他导出的 grenades、bombs、blinds 产出。

**小节来源**

- [streams.rs:241-249](file://crates/cs2df/src/streams.rs#L241-L249)
- [streams.rs:250-279](file://crates/cs2df/src/streams.rs#L250-L279)
- [streams.rs:350-390](file://crates/cs2df/src/streams.rs#L350-L390)

### 与 events.rs 的关联

`events.rs` 提供两条关键引用路径：

1. 玩家目录类型：`PlayerDirectory`、`PlayerRow`、`build_players`。`streams.rs` 使用 `PlayerDirectory::idx(Option<u64>) -> Option<usize>`，把 steamid 映射为本地玩家索引。该索引写入 `ReplayPlayerTrack.player_index`、`DuelPlayerTrack.player_index` 与 `ShotTrack.player_index`。
2. 数值归约工具：`round_ties_even_i64(f64)`、`round_f64(f64, u32)`。`streams.rs` 将有限浮点数四舍五入为 i64，并把非有限值当作 `0`。

此外，`kill` 与 `damage` 两类锚点分别来自 `events.rs` 生成的 `KillRow` 与 `DamageRow`。它们的公共字段包括 `round_number`、`tick`、攻击者和受害者索引；这些字段被 `build_duels` 转换为 `DuelAnchor`。

**小节来源**

- [events.rs:1-120](file://crates/cs2df/src/events.rs#L1-L120)
- [streams.rs:590-666](file://crates/cs2df/src/streams.rs#L590-L666)

## 整体架构与输出注册流程

```mermaid
flowchart TD
    Start["命令行参数"] --> ExportOptions{"ExportOptions"}
    ExportOptions --> Research{"research 是否为真"}
    Research -->|是| DuelWindows["构建 duel_windows<br/>并启用全 tick 解析"]
    Research -->|否| NoDuels["duel_windows 为空"]
    NoDuels --> BuildAll["事件与流导出"]
    DuelWindows --> BuildAll
    BuildAll --> BuildShots["build_shots"]
    BuildAll --> BuildReplay["build_replay"]
    BuildAll --> BuildDuels["build_duels"]
    BuildShots --> ShotsOpt{"ShotsOutput 是否为 Some"}
    BuildReplay --> ReplayOpt{"ReplayOutput 是否为 Some"}
    BuildDuels --> DuelsOpt{"DuelsOutput 是否为 Some"}
    ShotsOpt -->|Some| RegisterShots["注册 shots.json"]
    ShotsOpt -->|None| KeepNoShots["不注册"]
    ReplayOpt -->|Some| RegisterReplay["注册 replay.json"]
    ReplayOpt -->|None| KeepNoReplay["不注册"]
    DuelsOpt -->|Some| RegisterDuels["注册 duels.json"]
    DuelsOpt -->|None| KeepNoDuels["不注册"]
    RegisterShots --> Manifest["填写 manifest.json.files"]
    RegisterReplay --> Manifest
    RegisterDuels --> Manifest
    KeepNoShots --> Manifest
    KeepNoReplay --> Manifest
    KeepNoDuels --> Manifest
```

**图表来源**

- [package.rs:200-330](file://crates/cs2df/src/package.rs#L200-L330)
- [package.rs:330-390](file://crates/cs2df/src/package.rs#L330-L390)

三个导出的共性规则：

- `build_shots` 接收所有 fires，返回值可为 `None`。
- `build_replay` 在 `cols.is_empty()`、无有效玩家、或全部回合网格为空时返回 `None`。
- `build_duels` 在 `cols.is_empty()`、`duel_windows.is_empty()`、窗口内没有 tick、窗口内没有锚点、或没有任何玩家轨迹时被判定为空。

ZIP 写入同样使用分支：

- `files.insert("shots", ...)` 仅在 `shots.is_some()` 时执行。
- `files.insert("replay", ...)` 仅在 `replay.is_some()` 时执行。
- `files.insert("duels", ...)` 仅在 `duels.is_some()` 时执行。
- 写入阶段对三个流再次判断 `let Some(s)`、`let Some(r)`、`let Some(d)`。

这意味着：**空的 `Option` 不是“空数组”，而是“整个文件不存在”**。这一点与 schema 消费者预期有关，不能只看 `tracks`、`windows` 是否长度为 `0`。

**小节来源**

- [package.rs:300-370](file://crates/cs2df/src/package.rs#L300-L370)
- [package.rs:400-489](file://crates/cs2df/src/package.rs#L400-L489)

## Duels 战斗画像详细分析

### DuelsMeta

`DuelsMeta` 描述 duels 输出的采样约定和元信息。

| 字段 | 序列化键 | Rust 类型 | 含义 |
|---|---|---|---|
| `tickrate` | `tickrate` | `i64` | 服务器 tickrate。 |
| `sample_rate` | `sample_rate` | `i64` | 当前固定为 `tickrate`，即 duels 不做额外降采样。 |
| `coord_scale` | `coord_scale` | `i64` | 坐标缩放因子，当前为 `COORD_SCALE`。 |
| `angle_scale` | `angle_scale` | `i64` | 角度缩放因子，当前为 `ANGLE_SCALE`。 |
| `window_before_ms` | `window_before_ms` | `i64` | 冲突时间点之前的缓冲。 |
| `window_after_ms` | `window_after_ms` | `i64` | 冲突时间点之后的缓冲。 |

所有字段通过 `#[serde(rename_all = "camelCase")]` 输出为小驼峰形式。

**小节来源**

- [streams.rs:566-576](file://crates/cs2df/src/streams.rs#L566-L576)

### DuelAnchor

`DuelAnchor` 表示 duels 的锚点。它可以是一次击杀，也可以是一次伤害。

| 字段 | 序列化键 | Rust 类型 | 说明 |
|---|---|---|---|
| `kind` | `kind` | `&'static str` | `"kill"` 或 `"damage"`。 |
| `tick` | `tick` | `i64` | 锚点发生的 tick。 |
| `attacker_index` | `attacker_index` | `Option<usize>` | 攻击者索引，可能为空。 |
| `victim_index` | `victim_index` | `usize` | 受害者索引。 |

注意 `victim_index` 不是 `Option<usize>`，这与 `KillRow`、`DamageRow` 的消费者约定有关。贡献者在扩展新锚点时应保持一致语义。

**小节来源**

- [streams.rs:578-586](file://crates/cs2df/src/streams.rs#L578-L586)
- [streams.rs:639-658](file://crates/cs2df/src/streams.rs#L639-L658)

### DuelPlayerTrack

`DuelPlayerTrack` 描述一个玩家在某个 duels 窗口中的逐帧轨迹。

| 字段 | 序列化键 | Rust 类型 | 说明 |
|---|---|---|---|
| `player_index` | `player_index` | `usize` | 由 `PlayerDirectory::idx` 得到。 |
| `x`、`y`、`z` | `x`、`y`、`z` | `Vec<i64>` | delta 编码坐标。 |
| `yaw`、`pitch` | `yaw`、`pitch` | `Vec<i64>` | delta 编码角度，原始值为 f32 × `ANGLE_SCALE`。 |
| `hp` | `hp` | `Vec<i64>` | 生命值的整型快照，未做 delta 编码。 |
| `flash` | `flash` | `Vec<i64>` | 闪烁时长整型快照，未做 delta 编码。 |
| `flags` | `flags` | `Option<Vec<i64>>` | 当任一帧存在 flags 时才出现。 |

这里有两个重要设计：

- `hp` 和 `flash` 保留绝对整数快照。
- `x`、`y`、`z`、`yaw`、`pitch` 使用 delta 编码。
- `flags` 只在任一帧有 flags 时才序列化，否则为 `None`。

`DuelPlayerTrack` 不会写出 ammo、balance、weapon、place 等 replay 字段；duels 输出以轻量为主。

**小节来源**

- [streams.rs:588-599](file://crates/cs2df/src/streams.rs#L588-L599)
- [streams.rs:736-749](file://crates/cs2df/src/streams.rs#L736-L749)

### DuelWindowOut

`DuelWindowOut` 表示一个 duels 窗口。

| 字段 | 序列化键 | Rust 类型 | 说明 |
|---|---|---|---|
| `round_number` | `round_number` | `i64` | 通过 `round_model.round_for_tick(start)` 得到。 |
| `start_tick` | `start_tick` | `i64` | 窗口的起始 tick，未经过网格化。 |
| `tick_step` | `tick_step` | `i64` | duels 始终为 `1`。 |
| `frame_count` | `frame_count` | `usize` | `end - start + 1`。 |
| `anchors` | `anchors` | `Vec<DuelAnchor>` | 排序后落在窗口内的锚点。 |
| `players` | `players` | `Vec<DuelPlayerTrack>` | 按玩家轨道分组的结果。 |

duels 不使用 `ReplayRound.tick_step` 那样的步长网格；它的网格就是区间 `[start, end]` 上的连续 tick。因此 `frame_count` 往往比 replay 的 `grid.len()` 更大，但每个 duels 窗口的 tick 间隔恒为 `1`。

**小节来源**

- [streams.rs:601-606](file://crates/cs2df/src/streams.rs#L601-L606)
- [streams.rs:703-710](file://crates/cs2df/src/streams.rs#L703-L710)

### DuelsOutput

`DuelsOutput` 只有一个元数据和窗口数组：

| 字段 | 序列化键 | Rust 类型 |
|---|---|---|
| `meta` | `meta` | `DuelsMeta` |
| `windows` | `windows` | `Vec<DuelWindowOut>` |

**小节来源**

- [streams.rs:608-612](file://crates/cs2df/src/streams.rs#L608-L612)

### build_duels 的流程

```mermaid
flowchart TD
    Entry["build_duels(cols, windows, players, round_model, tickrate, kills, damages, window_before_ms, window_after_ms)"] --> EmptyCheck{"cols 为空<br/>或 duel_windows 为空？"}
    EmptyCheck -->|是| NoneA["返回 None"]
    EmptyCheck -->|否| MapPlayers["按 steamid 映射玩家索引"]
    MapPlayers --> PlayerEmpty{"by_tick 为空？"}
    PlayerEmpty -->|是| NoneB["返回 None"]
    PlayerEmpty -->|否| SortTicks["按 (tick, row_index) 排序"]
    SortTicks --> Anchors["合并 kill 与 damage 锚点并排序"]
    Anchors --> ForEachWin{"遍历每个 duel 窗口"}
    ForEachWin --> WinValid{"start <= end？"}
    WinValid -->|否| NextWin["跳过"]
    WinValid -->|是| RoundMap{"能确定 round_number？"}
    RoundMap -->|否| NextWin
    RoundMap -->|是| TickCrop["用 partition_point 裁剪 cols"]
    TickCrop --> AnchorCrop["用 partition_point 裁剪 anchors"]
    AnchorCrop --> AnchorNonEmpty{"窗口内有锚点？"}
    AnchorNonEmpty -->|否| NextWin
    AnchorNonEmpty -->|是| GroupRows["按玩家索引分组 rows"]
    GroupRows --> Align["对齐到 grid = start..=end"]
    Align --> TrackBuild["构建 DuelPlayerTrack"]
    TrackBuild --> AnyTrack{"有任何玩家轨道？"}
    AnyTrack -->|否| NextWin
    AnyTrack -->|是| PushWin["push DuelWindowOut"]
    PushWin --> AllDone{"全部窗口为空？"}
    AllDone -->|是| NoneC["返回 None"]
    AllDone -->|否| Output["返回 Some(DuelsOutput)"]
```

**图表来源**

- [streams.rs:614-779](file://crates/cs2df/src/streams.rs#L614-L779)

关键行为如下：

1. **输入裁剪**：`cols.is_empty()` 或 `duel_windows.is_empty()` 直接返回 `None`。
2. **玩家过滤**：不在 `PlayerDirectory` 中的 steamid 行会被丢弃。
3. **锚点来源**：同时扫描 `kills_list` 和 `damages_list`，构造 `kind` 为 `"kill"` 或 `"damage"` 的 `DuelAnchor`，然后统一按 `tick` 排序。
4. **窗口裁剪**：
   - `round_model.round_for_tick(start)` 得到窗口所属回合号。
   - `start > end` 直接跳过。
   - `by_tick.partition_point(|r| r.0 < start)` 找到左边界。
   - `by_tick.partition_point(|r| r.0 <= end)` 找到右边界。
   - `right <= left` 表示窗口内无可用 tick。
5. **锚点裁剪**：
   - `anchors_all.partition_point(|a| a.tick < start)` 得到 `a_lo`。
   - `anchors_all.partition_point(|a| a.tick <= end)` 得到 `a_hi`。
   - `a_hi <= a_lo` 表示窗口内没有 kill 或 damage 锚点。
6. **网格定义**：`grid = start..=end`，`frame_count = grid.len()`，`tick_step` 固定为 `1`。
7. **玩家分组**：`win_rows.sort_by_key(|r| (r.0, r.1, r.2))` 先按玩家索引、再按 tick、再按原始 row index 排序，之后按相等玩家索引切块。
8. **帧对齐**：`align_sorted_grid` 把稀疏 tick 行放入固定长度 grid，未匹配的位置为 `None`。
9. **轨迹构建**：仅当任一帧存在有限坐标时，才加入玩家轨道。`hp` 和 `flash` 经过 `clamp(0, 100)` 与 `clamp(0, 60)`；`flags` 仅在存活帧写入，并且只在至少一帧存在原始 flags 时才序列化。
10. **窗口为空保护**：`out_windows.is_empty()` 返回 `None`。
11. **sample_rate 含义**：duels 的 `meta.sample_rate` 等于 `tickrate`，不等同于 `--sample-rate`。

#### anchor tick 与窗口对齐

anchor tick 并不决定窗口起止，真正决定窗口的是 `duel_windows: &[(i64, i64)]`。`kill` 和 `damage` 只决定哪些锚点出现在该窗口内。窗口起止由 `parse.rs` 中的 `merge_windows` 基于死亡与受伤 tick、回合结束时间、冻结结束时间与回合开始时间计算。

`--research` 决定这一阶段是否运行：当 `opts.research` 为假时，`duel_windows` 为空向量，最终 `build_duels` 会在第一个判断就返回 `None`，从而不注册 `duels.json`。

**小节来源**

- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)
- [streams.rs:614-779](file://crates/cs2df/src/streams.rs#L614-L779)
- [package.rs:314-330](file://crates/cs2df/src/package.rs#L314-L330)

### Duels 列式结构与 delta 编码示例

假设某 duels 窗口包含 3 个 tick。

| 语义轴 | DuelPlayerTrack 字段 | 编码策略 | 示例数值 |
|---|---|---|---|
| 帧序号 | 未显式写出 | 由数组索引隐式表达 | 第 0、1、2 帧 |
| 起始 | `start_tick` | 绝对 tick | `2300` |
| 帧间隔 | `tick_step` | 常数 | `1` |
| 位置 | `x`、`y`、`z` | delta | 原始位置 `(100, 200, 300)` → delta `(100, 100, 100)` |
| 朝向 | `yaw`、`pitch` | delta | 角度值已乘 `ANGLE_SCALE`，再进行差值 |
| 状态 | `hp`、`flash` | 绝对值 | 生命值 `90`、闪烁 `5` |
| 位标志 | `flags` | 绝对值 | 存活位组合，例如 `1 + 16 + 64` |

对于 duels，`hp` 与 `flash` 采用相对值而非 delta 编码；位置与朝向采用 delta 编码。如果消费端希望恢复绝对坐标，应对 `x`、`y`、`z` 执行累计还原，并对 `yaw`、`pitch` 按 `ANGLE_SCALE` 反缩放。

## Shots 射击流详细分析

### ShotsMeta

| 字段 | 序列化键 | Rust 类型 | 含义 |
|---|---|---|---|
| `coord_scale` | `coord_scale` | `i64` | 坐标缩放因子。 |
| `angle_scale` | `angle_scale` | `i64` | 角度缩放因子。 |

`ShotsMeta` 不包含 `sample_rate`。这与 duels 不同，属于两个流独立的 schema 约定。

**小节来源**

- [streams.rs:787-792](file://crates/cs2df/src/streams.rs#L787-L792)

### ShotTrack

| 字段 | 序列化键 | Rust 类型 | 说明 |
|---|---|---|---|
| `round_number` | `round_number` | `i64` | 由 `RoundModel::round_for_event` 或 `RoundModel::window_for_round` 得出。 |
| `player_index` | `player_index` | `usize` | `PlayerDirectory::idx(user_steamid)`。 |
| `tick` | `tick` | `Vec<i64>` | 原 tick，delta 编码。 |
| `weapon` | `weapon` | `Vec<i64>` | 武器字典索引，delta 不编码。 |
| `x`、`y`、`z` | `x`、`y`、`z` | `Vec<i64>` | delta 编码位置。 |
| `vx`、`vy`、`vz` | `vx`、`vy`、`vz` | `Vec<i64>` | 原始速度分量，不 delta 编码。 |
| `yaw`、`pitch` | `yaw`、`pitch` | `Vec<i64>` | delta 编码角度。 |
| `accuracy_penalty` | `accuracy_penalty` | `Option<Vec<i64>>` | 缺失时省略该字段。 |
| `recoil_idx` | `recoil_idx` | `Option<Vec<i64>>` | 缺失时省略。 |
| `ammo` | `ammo` | `Option<Vec<i64>>` | 缺失时省略。 |
| `flags` | `flags` | `Option<Vec<i64>>` | 缺失时省略。 |

`ShotTrack.weapon` 是一个字典索引，实际字符串由顶层 `ShotsOutput.weapon_dict` 提供。这是 shots 与 duels 在武器表示上的重要差异：duels 不输出武器字典，shots 输出。

**小节来源**

- [streams.rs:794-817](file://crates/cs2df/src/streams.rs#L794-L817)
- [streams.rs:819-823](file://crates/cs2df/src/streams.rs#L819-L823)

### ShotsOutput

| 字段 | 序列化键 | Rust 类型 |
|---|---|---|
| `meta` | `meta` | `ShotsMeta` |
| `weapon_dict` | `weapon_dict` | `Vec<String>` |
| `tracks` | `tracks` | `Vec<ShotTrack>` |

**小节来源**

- [streams.rs:819-823](file://crates/cs2df/src/streams.rs#L819-L823)

### build_shots 的流程

```mermaid
flowchart TD
    Entry["build_shots(fires, players, round_model)"] --> NewGroups["初始化 BTreeMap<round_number, player_index, rows>"]
    NewGroups --> ScanFires["扫描每条 FireRawRow"]
    ScanFires --> RoundEvent{"round_for_event 成功？"}
    RoundEvent -->|否| DropFire["丢弃该行"]
    RoundEvent -->|是| HasRound{"has_round(n)？"}
    HasRound -->|否| DropFire
    HasRound -->|是| Window{"window_for_round 成功？"}
    Window -->|否| DropFire
    Window -->|是| InInterval{"freeze_end_tick <= tick <= event_end_tick？"}
    InInterval -->|否| DropFire
    InInterval -->|是| SteamIdx{"玩家索引有效？"}
    SteamIdx -->|否| DropFire
    SteamIdx -->|是| WeaponCheck{"weapon 非空？"}
    WeaponCheck -->|否| DropFire
    WeaponCheck -->|是| Group["插入 groups"]
    Group --> AnyGroup{"groups 是否为空？"}
    AnyGroup -->|是| NoneS["返回 None"]
    AnyGroup -->|否| BuildDict["构建 weapon_dict"]
    BuildDict --> ForGroup{"遍历每组"}
    ForGroup --> Sort["按 tick 排序"]
    Sort --> Ticks["提取 delta tick"]
    Sort --> Weapons["按 StringDict.index 获取武器索引"]
    Sort --> Position["x/y/z 四舍五入并取默认 0"]
    Sort --> Angles["yaw/pitch 乘以 ANGLE_SCALE 后四舍五入"]
    Sort --> Vals["累积 vx/vy/vz/acc/rec/ammo/flag"]
    Vals --> Optional{"任一可选列存在？"}
    Optional -->|是| SomeOption["使用 Some(vec)"]
    Optional -->|否| NoneOption["省略该 Option 字段"]
    SomeOption --> AddTrack["构造 ShotTrack"]
    NoneOption --> AddTrack
    AddTrack --> Tracks{"tracks 是否为空？"}
    Tracks -->|是| NoneT["返回 None"]
    Tracks -->|否| Return["返回 Some(ShotsOutput)"]
```

**图表来源**

- [streams.rs:825-959](file://crates/cs2df/src/streams.rs#L825-L959)

关键行为如下：

1. 使用 `(round_number, player_index)` 作为键，形成按回合、按玩家分组。
2. 先用 `round_for_event` 得到回合号，再用 `has_round`、`window_for_round`、`event_end_tick` 做事件时间区间校验。
3. 如果 tick 早于冻结结束或晚于回合事件结束，则丢弃该行。这使 shots 输出严格落在回合活跃段内。
4. 武器名必须非空，否则丢弃。
5. `rows.sort_by_key(|r| r.tick)` 保证 `tick`、`weapon`、位置、角度、速度的 delta 或累计编码正确。
6. `accuracy_penalty` 的单位换算为千分之一单位；其他可选字段在任一帧存在时才会出现在 JSON 中。
7. `tracks` 为空时返回 `None`，最终导致 ZIP 中缺少 `shots.json`。

**小节来源**

- [streams.rs:825-959](file://crates/cs2df/src/streams.rs#L825-L959)

### Shots 列式结构与 delta 编码示例

假设某个玩家在某回合有 3 次开火。

| 语义轴 | ShotTrack 字段 | 编码策略 | 示例数值 |
|---|---|---|---|
| 帧序号 | 未显式写出 | 数组索引 | 第 0、1、2 帧 |
| 时间戳 | `tick` | delta | 原始 tick `(1000, 1004, 1006)` → delta `(1000, 4, 2)` |
| 武器 | `weapon` | 字典索引 | 索引 `0`、`0`、`1` |
| 位置 | `x`、`y`、`z` | delta | 原始 `(100, 200, 300)` → delta `(100, 0, 0)` |
| 朝向 | `yaw`、`pitch` | delta | 角度 × `ANGLE_SCALE` 后再差值 |
| 速度 | `vx`、`vy`、`vz` | 绝对值 | `(500, 600, 0)` |
| 精度 | `accuracy_penalty` | 千倍绝对值，可选 | 缺失时不写该字段 |
| 后坐 | `recoil_idx` | 原始索引，可选 | 缺失时不写该字段 |
| 弹药 | `ammo` | 原始子弹数，可选 | 缺失时不写该字段 |
| 状态 | `flags` | 原始位标志，可选 | 缺失时不写该字段 |

与 duels 相比，shouts 的 `tick`、`x`、`y`、`z`、`yaw`、`pitch` 使用 delta 编码；`vx`、`vy`、`vz` 使用原始数值；`hp` 和 `flash` 不是 shot 轨道字段。

**小节来源**

- [streams.rs:825-959](file://crates/cs2df/src/streams.rs#L825-L959)

## 三处 build_* 函数的调用关系

三个函数均从 `streams.rs` 暴露给上层：

- `build_replay`：回放级全局时间线，需要 `ReplayColumns`、`GrenadeTrajectoryRaw`、`PlayerDirectory`、`RoundModel`、tickrate 和 sample_rate。
- `build_duels`：基于 conflict-based 窗口，需要 `DuelColumns`、`duel_windows`、`PlayerDirectory`、`RoundModel`、tickrate、kill 与 damage 列表和前后缓冲毫秒数。
- `build_shots`：按回合和玩家分组开火事件，需要 `FireRawRow`、`PlayerDirectory`、`RoundModel`。

它们都在 `build_package_streaming` 中被调用：

| 调用点 | 函数签名要点 | 传入的关键数据 | 是否受 `--research` 影响 |
|---|---|---|---|
| shots | `build_shots(&raw.fires, &players, &round_model)` | fires、玩家、回合模型 | 间接受影响：没有 fires 时结果为空，但最终输出独立于 research |
| replay | `build_replay(&raw.replay_cols, ..., tickrate, sample_rate)` | replay 通道、手雷轨迹 | 不受 --research 直接影响 |
| duels | `build_duels(&raw.duel_cols, &raw.duel_windows, ..., window_before_ms, window_after_ms)` | duel 通道、窗口、kill/damage | 直接受 --research 控制；窗口为空则输出为 None |

```mermaid
sequenceDiagram
    participant Main as "入口"
    participant Package as "build_package_streaming"
    participant Shots as "build_shots"
    participant Replay as "build_replay"
    participant Duels as "build_duels"
    participant Manifest as "ZIP manifest"

    Main->>Package: "export_demo_merged_with_target"
    Package->>Package: "构建 players、round_model"
    Package->>Package: "构建 kills、damages、grenades、weapons"
    Package->>Shots: "build_shots"
    Shots-->>Package: "Option<ShotsOutput>"
    Package->>Replay: "build_replay"
    Replay-->>Package: "Option<ReplayOutput>"
    Package->>Duels: "build_duels"
    Duels-->>Package: "Option<DuelsOutput>"
    Package->>Manifest: "根据 Some 结果写入 files"
    Package-->>Main: "(zip字节, zip路径, MatchMeta)"
```

**图表来源**

- [package.rs:200-330](file://crates/cs2df/src/package.rs#L200-L330)
- [package.rs:330-390](file://crates/cs2df/src/package.rs#L330-L390)
- [streams.rs:330-430](file://crates/cs2df/src/streams.rs#L330-L430)
- [streams.rs:614-779](file://crates/cs2df/src/streams.rs#L614-L779)
- [streams.rs:825-959](file://crates/cs2df/src/streams.rs#L825-L959)

### Option<T> 返回值的 ZIP 影响

`Option<T>` 在此代码库中承担“可省略文件”的语义。具体表现为：

| 返回类型 | 空结果时的行为 | ZIP 文件行为 |
|---|---|---|
| `Option<ShotsOutput>` | 无合法 shots | 不注册 `shots` |
| `Option<ReplayOutput>` | 无 replay 数据 | 不注册 `replay` |
| `Option<DuelsOutput>` | 无窗口或全为空 | 不注册 `duels` |
| `Vec<Weapons>` | 空向量的 weapons | 不注册 `weapons`，但判断方式是 `!weapons.is_empty()` |

值得注意的是，`replay` 和 `duels` 的 `Option` 判断发生在同一分支中，而 `shots` 还额外参与 `if shots.is_some()` 与 `if let Some(s) = shots` 两处。因此对 `streams.rs` 的新增 `Option` 返回类型应优先复用该模式，避免忘记同时更新 `files` 映射与 `ZipWriter` 写入。

**小节来源**

- [package.rs:300-370](file://crates/cs2df/src/package.rs#L300-L370)
- [package.rs:400-489](file://crates/cs2df/src/package.rs#L400-L489)

## 依赖关系分析

```mermaid
graph LR
    Streams["streams.rs"] --> Enums["enums.rs"]
    Streams --> Events["events.rs"]
    Streams --> Rounds["rounds.rs"]
    Streams --> Serde["serde Serialize"]
    Streams --> BTreeMap["std collections BTreeMap"]
    Package["package.rs"] --> Streams
    Package --> Events
    Package --> Rounds
    Package --> Merge["merge.rs"]
    Package --> Parse["parse.rs"]
    Parse --> Streams
```

**图表来源**

- [streams.rs:1-12](file://crates/cs2df/src/streams.rs#L1-L12)
- [package.rs:1-30](file://crates/cs2df/src/package.rs#L1-L30)
- [parse.rs:1736-1760](file://crates/cs2df/src/parse.rs#L1736-L1760)

依赖要点：

- `streams.rs` 依赖 `crate::enums::normalize_weapon_name`、`GrenadeType`。
- `streams.rs` 依赖 `crate::events::{round_ties_even_i64, DamageRow, KillRow, PlayerDirectory}`。
- `streams.rs` 依赖 `crate::rounds::RoundModel`。
- `package.rs` 从 `streams` 导入 `build_duels`、`build_replay`、`build_shots`。
- `parse.rs` 在 `--research` 分支中使用 `DuelColumns`，并把 `duel_cols`、`duel_windows` 写入 `RawDemo`。

**小节来源**

- [streams.rs:1-12](file://crates/cs2df/src/streams.rs#L1-L12)
- [package.rs:23](file://crates/cs2df/src/package.rs#L23)
- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)

## 性能特征与建议

### 时间和空间复杂度

| 组件 | 典型操作 | 复杂度 | 备注 |
|---|---|---|---|
| `build_shots` | 对 fires 单次扫描并分组 | O(n log n) 主要来自 `BTreeMap` 插入 | 最终每组内部还需按 tick 排序，总体接近 O(n log n)。 |
| `build_duels` | 两遍裁剪与玩家分组 | O(n log n) | `by_tick` 排序、`anchors_all` 排序、每窗口内 `win_rows` 排序。 |
| `align_sorted_grid` | 线性扫描 grid 与 rows | O(g + r) | g 为 grid 长度，r 为当前玩家行的稀疏样本数。 |
| `ffill_bfill_round` | 前向填充与首次值回填 | O(f) | f 为 frame_count。 |
| `delta_encode` | 差值编码 | O(v) | v 为向量长度。 |

### 内存热点

- `build_duels` 会为每个窗口构造完整的 `start..=end` 网格。当 `window_before_ms` 和 `window_after_ms` 较大，且冲突事件密集时，`frame_count` 可能显著增加。
- `build_shots` 的 `BTreeMap<(i64, usize), Vec<&FireRawRow>>` 保存事件引用；后续对每组排序会产生中间临时数组。
- `StringDict` 维护字符串值和反向哈希表，重复写入会增加分配。

### 建议

- 若发现 `duels.json` 过大，应先检查 `--research` 设置的缓冲毫秒数是否过大，再看 `duel_windows` 数量。
- 若 `shots.json` 过大，应重点检查高射速武器的开火行数是否过多。
- 新增任意需要按 tick 区间裁剪的逻辑，应优先使用 `partition_point`，并同步处理 `left`、`right` 和 `<=` 的边界语义。
- 对所有浮点转整数字段使用 `round_ties_even_i64`，避免 NaN 或无穷大产生异常坐标或生命值。

[本节不直接分析特定文件以外的内容，因此不附 section sources。]

## 常见问题排查

### 枚举值越界

`flags` 是 `Option<i64>`，其语义为位标志。当前代码写入的标志常量包括：

| 常量 | 值 | 说明 |
|---|---|---|
| `FLAG_ALIVE` | `1` | 存活。 |
| `FLAG_HAS_BOMB` | `2` | 持包且存活。 |
| `FLAG_HAS_DEFUSE_KIT` | `4` | 拥有拆包器且存活。 |
| `FLAG_HAS_HELMET` | `8` | 持有头盔。 |
| `FLAG_IS_SCOPED` | `16` | 正在瞄准。 |
| `FLAG_IS_WALKING` | `32` | 行走中。 |
| `FLAG_IS_AIRBORNE` | `64` | 在空中。 |
| `FLAG_IS_DUCKING` | `128` | 下蹲。 |
| `FLAG_IS_IN_RELOAD` | `256` | 换弹中。 |

常见问题：

1. 把 flag 当作有序分类值比较会导致错误，它应被视为位集。
2. `DuelPlayerTrack` 只在存活帧写入 flags。若下游期待每帧都有相同位集，需先补齐缺失帧。
3. `DuelAnchor.attacker_index` 是 `Option<usize>`，而 `victim_index` 不是；添加新锚点时必须保持一致性。
4. 武器、手雷、队伍等枚举应由 `enums.rs` 的统一函数转换，而不是在 `streams.rs` 内硬编码字符串匹配。

**小节来源**

- [streams.rs:5-14](file://crates/cs2df/src/streams.rs#L5-L14)
- [streams.rs:680-720](file://crates/cs2df/src/streams.rs#L680-L720)
- [enums.rs:1-110](file://crates/cs2df/src/enums.rs#L1-L110)

### 窗口为空导致 Option 为 None

常见原因：

1. `cols.is_empty()`。
2. `duel_windows.is_empty()`。
3. 窗口内 `right <= left`。
4. 窗口内 `a_hi <= a_lo`。
5. 所有玩家轨道对齐后都无有效坐标。
6. `out_windows.is_empty()`。
7. `groups.is_empty()`。
8. `tracks.is_empty()`。

调试时可按以下顺序检查：

| 问题症状 | 首先检查 |
|---|---|
| `duels.json` 不存在 | `research` 是否为真；`duel_windows` 长度 |
| `duels.json` 存在但 `windows` 为空 | 窗口的 `start`、`end`、`start_tick`、`frame_count` |
| `duels.json` 中某窗口 `players` 为空 | 该窗口内是否存在有限 x/y/z |
| `shots.json` 不存在 | fires 是否有事件、回合映射、玩家映射、武器非空 |
| `replay.json` 不存在 | `ReplayColumns` 是否为空 |

**小节来源**

- [streams.rs:624-633](file://crates/cs2df/src/streams.rs#L624-L633)
- [streams.rs:665-678](file://crates/cs2df/src/streams.rs#L665-L678)
- [streams.rs:700-715](file://crates/cs2df/src/streams.rs#L700-L715)
- [streams.rs:845-855](file://crates/cs2df/src/streams.rs#L845-L855)
- [streams.rs:945-959](file://crates/cs2df/src/streams.rs#L945-L959)

### 战斗区间裁剪误差

`build_duels` 使用 `< start` 和 `<= end` 两个 `partition_point`：

- 左边界排除小于 `start` 的行。
- 右边界包含等于 `end` 的行。

如果外部传入 `end` 小于真实最大 tick，窗口末尾帧会丢失。如果外部传入 `start` 偏后，开头帧也会丢失。由于 duels 的 `frame_count` 由 `end - start + 1` 计算，任何不一致都会让消费端无法把数组索引还原为真实 tick。

`build_shots` 的区间检查则是：

- `r.tick >= freeze_end_tick`
- `r.tick <= event_end`

两者区间语义不同：duels 接受完整用户指定区间；shots 接受回合活跃区间。

**小节来源**

- [streams.rs:665-678](file://crates/cs2df/src/streams.rs#L665-L678)
- [streams.rs:836-844](file://crates/cs2df/src/streams.rs#L836-L844)

### tick 对齐问题

`align_sorted_grid` 的行为是：

1. 按 grid 递增扫描。
2. 移动行指针直到 `rows[r_pos].1 < gt` 不再成立。
3. 在同一 tick 上继续前进，保留最后一个匹配索引。
4. 如果没有匹配，当前格写 `None`。

这意味着：

- 多行同 tick 不会叠加，只保留排序末位的行。
- 未对齐的 tick 产生空洞。
- 空洞会通过 `ffill_bfill_round` 前向填充，并用首个有效值填充空洞前面的初始空缺。

若下游要求严格逐帧对齐，不应假设每个索引一定命中；必须先判断索引有效性，再读取行数据。测试覆盖 `round_for_tick_assigns_post_round_tail_to_previous_round` 等场景，有助于验证回合边界下的 tick 归属。

**小节来源**

- [streams.rs:322-343](file://crates/cs2df/src/streams.rs#L322-L343)
- [streams.rs:345-370](file://crates/cs2df/src/streams.rs#L345-L370)
- [port_tests.rs:1-120](file://crates/cs2df/tests/port_tests.rs#L1-L120)

### Delta 解码注意事项

- 所有位置、朝向、tick 都可能为 delta 编码。
- `hp`、`flash`、`vx`、`vy`、`vz`、`weapon`、`ammo`、`flags`、`accuracy_penalty`、`recoil_idx` 在某些字段为可选列时不 delta，也不一定存在。
- `flags` 只在存在至少一帧原始 flags 时输出；其余各帧默认为 `0`，但消费者不能假设缺失字段就是零。
- 角度单位为缩放整数，解码时需除以或按 `ANGLE_SCALE` 恢复。
- 坐标缩放系数由 `meta.coord_scale` 或 `COORD_SCALE` 决定。

**小节来源**

- [streams.rs:44-53](file://crates/cs2df/src/streams.rs#L44-L53)
- [streams.rs:736-749](file://crates/cs2df/src/streams.rs#L736-L749)
- [streams.rs:922-944](file://crates/cs2df/src/streams.rs#L922-L944)

## 结论

`streams.rs` 中的 Duel 与 Shots 通道体现了统一的列式导出模式：

- 输入都是 tick 级原始行，输出都是按角色、回合或窗口组织的列式数组。
- 关键约束是 tick 有序性、回合区间校验、玩家映射有效性、以及 delta 编码语义。
- `Option<T>` 是“文件可省略”的主要机制，空结果不仅意味着空数组，更意味着 ZIP 中没有对应文件。
- `--research` 是 duels 数据的开关，但它主要控制 `duel_cols` 与 `duel_windows` 的生成；真正决定是否输出仍是 `build_duels` 的返回值。

对贡献者而言，最稳妥的改动方式是：

1. 保持浮点到整数归约使用 `round_ties_even_i64`。
2. 保持区间裁剪使用一致的 `partition_point` 边界。
3. 保持 `flags`、`accuracy_penalty`、`ammo`、`recoil_idx` 等的 `Option` 存在判断。
4. 保持 ZIP 文件中 `files` 映射与 `ZipWriter` 写入条件一致。
5. 用测试覆盖边界场景，尤其是窗口为空、anchor tick 落在回合尾、玩家索引缺失和 delta 解码。

这样可以在不破坏 schema 和 ZIP 契约的前提下扩展战斗画像与射击流的列式能力。