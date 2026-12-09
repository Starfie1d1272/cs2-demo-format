# 列式流与武器生命周期构建（streams.rs）

<cite>
**本文档引用的文件**
- [streams.rs](file://crates/cs2df/src/streams.rs)
- [package.rs](file://crates/cs2df/src/package.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [events.rs](file://crates/cs2df/src/events.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构与模块职责](#项目结构与模块职责)
3. [核心常量：位标志与量化因子](#核心常量位标志与量化因子)
4. [字符串字典去重 StringDict](#字符串字典去重-stringdict)
5. [差分编码 delta_encode](#差分编码-delta_encode)
6. [ReplayColumns 列式存储结构](#replaycolumns-列式存储结构)
7. [DuelColumns 列式存储结构](#duelcolumns-列式存储结构)
8. [原始事件与投影数据结构](#原始事件与投影数据结构)
9. [输出结构体与 camelCase 序列化](#输出结构体与-camelcase-序列化)
10. [build_replay：回放帧构建](#build_replay回放帧构建)
11. [build_duels：决斗窗口构建](#build_duels决斗窗口构建)
12. [build_shots：射击事件聚合](#build_shots射击事件聚合)
13. [与 build_package_streaming 的调用关系](#与-build_package_streaming-的调用关系)
14. [常见问题排查](#常见问题排查)
15. [结论](#结论)

## 引言

`crates/cs2df/src/streams.rs` 是 cs2-demo-format 项目的核心数据导出模块，负责将解析器产生的高吞吐时序数据压缩、对齐并序列化到最终的 JSON 产物中。它同时承担三个职责：

1. **定义列式内存缓冲区**：`ReplayColumns`、`DuelColumns` 以按列对齐的 `Vec` 存储每 tick 的玩家状态，便于后续批量缩放与差分编码。
2. **实现 delta 差分校验**：通过 `delta_encode` 对坐标、角度、血量等有序数列做前缀差分，降低序列化体积。
3. **构造三类流式输出**：`build_replay`（每局回放）、`build_duels`（战斗窗口）、`build_shots`（开火事件），其返回值均为 `Option<T>`，由上层决定是否写入打包产物。

本文面向贡献者，逐层拆解该模块的字段语义、序列化约定与边界条件。

## 项目结构与模块职责

本模块被上层 `package.rs` 通过 `use crate::streams::{build_duels, build_replay, build_shots};` 引入，构成"解析 → 聚合 → 打包"流水线中的关键一环。

```mermaid
graph TB
    subgraph "上游解析阶段"
        RawDemo["RawDemo<br/>ticks / steamids / x / y / z / ..."]
    end
    subgraph "streams.rs 核心逻辑"
        ReplayCols["ReplayColumns"]
        DuelCols["DuelColumns"]
        Delta["delta_encode"]
        Dict["StringDict"]
        BR["build_replay"]
        BD["build_duels"]
        BS["build_shots"]
    end
    subgraph "下游打包阶段"
        Package["build_package_streaming"]
        Files["files BTreeMap<br/>match / players / rounds / ..."]
    end
    subgraph "最终产出"
        ReplayJSON["replay.json"]
        DuelsJSON["duels.json"]
        ShotsJSON["shots.json"]
    end
    RawDemo --> ReplayCols
    RawDemo --> DuelCols
    ReplayCols --> BR
    DuelCols --> BD
    RawDemo --> BS
    Delta --> BR
    Delta --> BD
    Delta --> BS
    Dict --> BR
    Dict --> BS
    BR --> Package
    BD --> Package
    BS --> Package
    Package --> Files
    Files --> ReplayJSON
    Files --> DuelsJSON
    Files --> ShotsJSON
```

**图表来源**
- [streams.rs:1-959](file://crates/cs2df/src/streams.rs#L1-L959)
- [package.rs:201-489](file://crates/cs2df/src/package.rs#L201-L489)

**本节源**
- [streams.rs:1-15](file://crates/cs2df/src/streams.rs#L1-L15)
- [package.rs:10-30](file://crates/cs2df/src/package.rs#L10-L30)

## 核心常量：位标志与量化因子

模块顶部集中定义了所有用于列式编解码的标量常量。这些常量是 replay、duels、shots 三流共享的基础约定，修改时需同步校验 schema 与前端解码器。

| 常量 | 类型 | 值 | 语义 |
| --- | --- | --- | --- |
| `ANGLE_SCALE` | `i64` | 10 | 角度列采样/量化步长， yaw/pitch 在回放与决斗分支中以该值缩放后取整 |
| `COORD_SCALE` | `i64` | 1 | 坐标列采样/量化步长，x/y/z 以 1 倍缩放 |
| `FLAG_ALIVE` | `i64` | 1 | 玩家存活标记位 |
| `FLAG_HAS_BOMB` | `i64` | 2 | 携带炸弹标记位 |
| `FLAG_HAS_DEFUSE_KIT` | `i64` | 4 | 持有拆包器标记位 |
| `FLAG_HAS_HELMET` | `i64` | 8 | 佩戴头盔标记位 |
| `FLAG_IS_SCOPED` | `i64` | 16 | 正在瞄准缩放标记位 |
| `FLAG_IS_WALKING` | i64 | 32 | 行走状态标记位 |
| `FLAG_IS_AIRBORNE` | i64 | 64 | 空中状态标记位 |
| `FLAG_IS_DUCKING` | i64 | 128 | 蹲下状态标记位 |
| `FLAG_IS_IN_RELOAD` | i64 | 256 | 换弹中状态标记位 |

**组合掩码语义**：各标志位之间使用按位或相加（代码中以 `+` 叠加）拼成单一 `flags_extra` 列。`build_replay` 中特别处理了存活依赖——`FLAG_HAS_BOMB`、`FLAG_HAS_DEFUSE_KIT` 仅在 `alive == 1` 时置位，死亡玩家的 flags 被清零；而其余位标志则取自上游 `cols.flags_extra` 对应行。这意味着当多个标志同位被置位时，其数值等于所有位权之和（例如同时存活且持弹则为 `1 | 2 = 3`）。

**本节源**
- [streams.rs:9-19](file://crates/cs2df/src/streams.rs#L9-L19)
- [streams.rs:505-545](file://crates/cs2df/src/streams.rs#L505-L545)

## 字符串字典去重 StringDict

`StringDict` 是一个轻量级"值→索引"双向缓存，用于避免在每一行重复存储相同的字符串（如枪械名、站位名），仅保留一份 `values` 数组并以 `idx` HashMap 做反向查表。

关键字段与方法：

- `values: Vec<String>` —— 去重后的唯一值列表，按首次出现顺序追加。
- `idx: HashMap<String, i32>` —— 值到索引的映射，索引即 `values` 下标。
- `index(value: Option<&str>) -> i32` —— 核心查询接口。语义为：`value` 为 `None` 或空串时返回 `-1`（表示无意义/未绑定）；否则若已存在则复用已有索引，否则分配新索引（当前 `values.len()` 作为 i32）并回写两个容器。

该设计保证同一轮内 weapon/place 两列共享一致的全局字典，从而 `ReplayOutput.weapon_dict`、`place_dict` 可被前端直接反序列化为 `"weapon": 3` 这样的紧凑编码。

**本节源**
- [streams.rs:21-42](file://crates/cs2df/src/streams.rs#L21-L42)
- [streams.rs:335-360](file://crates/cs2df/src/streams.rs#L335-L360)

## 差分编码 delta_encode

`delta_encode(values: &[i64]) -> Vec<i64>` 实现经典的**首元素绝对值 + 后续差分**方案：

- 维护 `prev` 初始为 0；
- 对每个输入值 `v`，输出 `v - prev`，并将 `prev` 更新为 `v`。

由此生成的首项即为原序列起点，后续各项为与前一项的增量，整体形成严格的前缀和还原路径。其时间复杂度为 O(n)，空间复杂度为 O(n)。

在模块中的使用点有三处：
1. `ReplayProjectile.x/y/z` 投射物轨迹列；
2. `ReplayPlayerTrack` 的 x/y/z/hp/money/equip_value/yaw/pitch/ammo 等数值列；
3. `ShotTrack.tick/x/y/z/yaw/pitch` 射击快照列。

注意：`ammo` 列在 `build_replay` 中**不参与差分编码**（直接写入 i64），而 `build_shots` 中 `ammo` 同样以原始值写入；只有被判定为"存在有效值"时才被序列化为 `Some(Vec)`，否则整个字段被跳过（得益于 `#[serde(skip_serializing_if = "Option::is_none")]`）。

**本节源**
- [streams.rs:44-53](file://crates/cs2df/src/streams.rs#L44-L53)
- [streams.rs:300-305](file://crates/cs2df/src/streams.rs#L300-L305)
- [streams.rs:560-580](file://crates/cs2df/src/streams.rs#L560-L580)
- [streams.rs:890-920](file://crates/cs2df/src/streams.rs#L890-L920)

## ReplayColumns 列式存储结构

`ReplayColumns` 是回放流的核心内存缓冲区，采用"一列一个 Vec"的宽表布局。共约 20 个字段，可分为以下组别：

### 时序与玩家标识

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `ticks` | `Vec<i64>` | 每行对应的 tick 号，所有列等长 |
| `steamids` | `Vec<Option<u64>>` | 每行玩家的 SteamID，不存在则为 `None` |

### 空间位置与朝向

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `x/y/z` | `Vec<Option<f32>>` | 三维坐标，可能为空（如玩家未在线） |
| `yaw/pitch` | `Vec<Option<f32>>` | 欧拉角，以 `ANGLE_SCALE=10` 缩放后取整 |

### 生存与状态

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `health` | `Vec<Option<f32>>` | 生命值，后续被 clamp 到 [0,100] |
| `armor` | `Vec<Option<f32>>` | 护甲值，clamp 到 [0,100] |
| `flash_duration` | `Vec<Option<f32>>` | 致盲时长秒数，乘以 10 后 clamp 到 [0,60] |
| `balance` | `Vec<Option<f32>>` | 资金余额 |
| `current_equip_value` | `Vec<Option<f32>>` | 当前装备总价值 |
| `has_defuser` | `Vec<bool>` | 是否持有拆包器 |
| `flags_extra` | `Vec<i64>` | 组合位标志，见上一节 |
| `has_bomb` | `Vec<bool>` | 是否携带炸弹 |
| `ammo` | `Vec<Option<i64>>` | 弹药量，部分行缺失时使用 None 占位 |

### 武器与站位字典编码

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `weapon_dict` | `StringDict` | 枪械名→索引的字典 |
| `weapon_codes` | `Vec<i32>` | 每行武器的字典索引，未命中时为 -1 |
| `place_dict` | `StringDict` | 站位名→索引的字典 |
| `place_codes` | `Vec<i32>` | 每行站位的字典索引，未命中时为 -1 |

### 投掷物

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `grenades` | `Vec<Vec<GrenadeType>>` | 每行玩家携带的投掷物种类列表 |

### 公共方法与字段合并

- `len()` / `is_empty()`：基于 `ticks` 长度判断。
- `push_inventory(items: &[String])`：解析背包条目——把匹配 `GrenadeType::from_inventory_item` 的条目收集进 `grenades`，同时检测 `normalize_weapon_name(Some(item))` 是否为 `"c4"` 来设置 `has_bomb`；两者都只 push 一次，保证 `ticks` 与各列等长。
- `shift_ticks(off)`：对所有 tick 平移偏移量 off，用于多 demo 拼接时对齐时间轴。
- `max_tick()`：返回最大 tick，若无数据则退化为 0。
- `extend_from(other)`：**字段级合并重映射**。先通过 `weapon_dict.index` / `place_dict.index` 把 `other` 的字典值重映射到当前字典的索引空间，然后逐列 extend。对 `weapon_codes` / `place_codes` 中的负值（-1）会保持为 -1 而不动作，确保"未绑定"语义跨 demo 拼接时不污染。

```mermaid
classDiagram
    class ReplayColumns {
        +Vec~i64~ ticks
        +Vec~Option~u64~~ steamids
        +Vec~Option~f32~~ x
        +Vec~Option~f32~~ y
        +Vec~Option~f32~~ z
        +Vec~Option~f32~~ yaw
        +Vec~Option~f32~~ pitch
        +Vec~Option~f32~~ health
        +Vec~Option~f32~~ armor
        +Vec~Option~f32~~ flash_duration
        +Vec~Option~f32~~ balance
        +Vec~Option~f32~~ current_equip_value
        +Vec~bool~ has_defuser
        +StringDict weapon_dict
        +Vec~i32~ weapon_codes
        +StringDict place_dict
        +Vec~i32~ place_codes
        +Vec~Vec~GrenadeType~~ grenades
        +Vec~bool~ has_bomb
        +Vec~i64~ flags_extra
        +Vec~Option~i64~~ ammo
        +len() usize
        +is_empty() bool
        +push_inventory(items)
        +shift_ticks(off)
        +max_tick() i64
        +extend_from(other)
    }
    class StringDict {
        +Vec~String~ values
        +HashMap~String,i32~ idx
        +index(value) i32
    }
    ReplayColumns --> StringDict : "持有 weapon_dict 与 place_dict"
```

**图表来源**
- [streams.rs:21-53](file://crates/cs2df/src/streams.rs#L21-L53)
- [streams.rs:55-190](file://crates/cs2df/src/streams.rs#L55-L190)

**本节源**
- [streams.rs:55-190](file://crates/cs2df/src/streams.rs#L55-L190)
- [enums.rs:41-96](file://crates/cs2df/src/enums.rs#L41-L96)

## DuelColumns 列式存储结构

`DuelColumns` 是决斗流专用的精简列式缓冲，相比 `ReplayColumns` 去掉了经济学相关字段（balance、equip_value、garnades、bomb、flags_extra、defuser、weapon/place 字典），但保留了更关键的 `flags` 原始位标志列。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `ticks` | `Vec<i64>` | 每行 tick |
| `steamids` | `Vec<Option<u64>>` | 每行玩家 SteamID |
| `x/y/z` | `Vec<Option<f32>>` | 三维坐标 |
| `yaw/pitch` | `Vec<Option<f32>>` | 欧拉角 |
| `health` | `Vec<Option<f32>>` | 生命值 |
| `flash_duration` | `Vec<Option<f32>>` | 致盲时长 |
| `flags` | `Vec<Option<i64>>` | 原始位标志（可选） |

方法层面提供 `len`、`is_empty`、`shift_ticks`、`max_tick`，以及 `extend_from(other)`：后者把 `other` 的全部字段按同名逐列 `extend`，不做任何重映射（因为 duel 窗口不涉及字典合并）。这一点对多 demo 拼接场景很重要——`flags` 列直接串联即可。

**本节源**
- [streams.rs:192-250](file://crates/cs2df/src/streams.rs#L192-L250)

## 原始事件与投影数据结构

这部分结构是"原始采集"阶段的中间形态，用于从底层事件流构造 `ShotsOutput` 与回放/决斗轨道。

- `FireRawRow`：单次开火事件的原始快照，包含发射者 tick、全局总回合数、SteamID、枪械名、用户坐标与视角、速度向量、精度惩罚、反冲索引、弹药、标志等，全部以 `Option` 包裹以适应稀疏采集。
- `GrenadeTrajectoryRaw`：投掷物轨迹记录，包含 `grenade` 类型、发射者 SteamID、起始 tick，以及三段整数坐标历史 `xs/ys/zs`——这三列会在进入 `ReplayOutput` 前被 `delta_encode` 压缩。

```mermaid
erDiagram
    FIRE_RAW_ROW {
        i64 tick
        i64 total_rounds_played
        u64 user_steamid
        string weapon
        float64 user_x
        float64 user_y
        float64 user_z
        float64 user_yaw
        float64 user_pitch
        float64 velocity_x
        float64 velocity_y
        float64 velocity_z
        float64 accuracy_penalty
        i64 recoil_idx
        i64 ammo
        i64 flags
    }
    GRENADE_TRAJECTORY_RAW {
        GrenadeType grenade
        u64 steamid
        i64 start_tick
        i64 xs[]
        i64 ys[]
        i64 zs[]
    }
```

**图表来源**
- [streams.rs:252-290](file://crates/cs2df/src/streams.rs#L252-L290)

**本节源**
- [streams.rs:252-290](file://crates/cs2df/src/streams.rs#L252-L290)

## 输出结构体与 camelCase 序列化

所有对外暴露的输出结构体均使用 `#[derive(Serialize)]` 与 `#[serde(rename_all = "camelCase")]`，因此 Rust 中的 snake_case 字段会被转换为驼峰命名写入 JSON。这是 schema 文件与前端 TypeScript 契约的来源。

| 结构体 | 关键 camelCase 字段 | 说明 |
| --- | --- | --- |
| `ReplayMeta` | `sampleRate`, `tickrate`, `coordScale`, `angleScale` | 全局元信息，`coordScale=1`、`angleScale=10` 固定 |
| `ReplayProjectile` | `grenade`, `throwerIndex`, `startTick`, `x`, `y`, `z` | 单枚投掷物的差分轨迹 |
| `ReplayPlayerTrack` | `playerIndex`, `x`, `y`, `z`, `yaw`, `pitch`, `hp`, `armor`, `money`, `equipValue`, `weapon`, `place`, `flash`, `flags`, `grenades`, `ammo` | 单玩家单局轨道；其中 `ammo` 带 `skip_serializing_if` |
| `ReplayRound` | `roundNumber`, `startTick`, `tickStep`, `frameCount`, `players`, `projectiles` | 单局封装 |
| `ReplayOutput` | `meta`, `weaponDict`, `placeDict`, `rounds` | 回放流顶层 |
| `DuelsMeta` | `tickrate`, `sampleRate`, `coordScale`, `angleScale`, `windowBeforeMs`, `windowAfterMs` | 决斗元信息 |
| `DuelAnchor` | `kind`, `tick`, `attackerIndex`, `victimIndex` | 锚点：kill 或 damage 事件 |
| `DuelPlayerTrack` | `playerIndex`, `x`, `y`, `z`, `yaw`, `pitch`, `hp`, `flash`, `flags` | 单玩家决斗窗口轨道；`flags` 带 skip |
| `DuelWindowOut` | `roundNumber`, `startTick`, `tickStep`, `frameCount`, `anchors`, `players` | 单个战斗窗口 |
| `DuelsOutput` | `meta`, `windows` | 决斗流顶层 |
| `ShotsMeta` | `coordScale`, `angleScale` | 射击流元信息 |
| `ShotTrack` | `roundNumber`, `playerIndex`, `tick`, `weapon`, `x`, `y`, `z`, `vx`, `vy`, `vz`, `yaw`, `pitch`, `accuracyPenalty`, `recoilIdx`, `ammo`, `flags` | 单玩家射击轨道；四个可选字段带 skip |
| `ShotsOutput` | `meta`, `weaponDict`, `tracks` | 射击流顶层 |

**本节源**
- [streams.rs:292-460](file://crates/cs2df/src/streams.rs#L292-L460)
- [streams.rs:582-700](file://crates/cs2df/src/streams.rs#L582-L700)
- [streams.rs:740-800](file://crates/cs2df/src/streams.rs#L740-L800)

## build_replay：回放帧构建

`build_replay(cols, grenade_trajectories, players, round_model, tickrate, sample_rate) -> Option<ReplayOutput>` 是整个模块最复杂的函数，其流程如下：

### 构建条件与空结果判定

1. 若 `cols.is_empty()` 直接返回 `None`；
2. 计算采样步长 `step = (tickrate / sample_rate).max(1)`；
3. 构建 `(tick, player_index, row_index)` 三元组列表 `by_tick`，跳过无法在 `players.idx` 中找到索引的行；
4. 若 `by_tick` 为空返回 `None`；
5. 对每条抛射物轨迹，用 `round_model.round_for_tick(start_tick)` 找到所属回合并推入 `proj_by_round`；
6. 遍历 `round_model.windows`（已按回合号排序），对每个窗口：
   - 取 `event_end_tick`，若 `freeze_end_tick > event_end_tick` 则跳过（冻结结束晚于事件结束的不合理情况）；
   - 从 `freeze_end_tick` 起以 `step` 步进生成均匀 `grid`；
   - 用 `partition_point` 划定落在 grid 区间内的 `left..right` 行范围；
   - 对每个玩家分组后用 `align_sorted_grid` 把稀疏行对齐到 grid 网格，若某玩家整行都是 `None` 则跳过；
   - 逐格填充 raw 字段并执行 clamping（健康/护甲 [0,100]、闪白 [0,60]）。

### 位标志合成

在每格处依据 `hp[fi] > 0` 计算 `alive`，随后拼装 `flags_extra`：
- 基础位 = `alive * FLAG_ALIVE`
- 持有炸弹且存活时加 `FLAG_HAS_BOMB`
- 持有拆包器且存活时加 `FLAG_HAS_DEFUSE_KIT`
- 存活时继承上游 `cols.flags_extra[ri]`，死亡时补 0

### 投掷物广播策略

`grenades` 列采用"最后一次看到的有效值向前填补 + 首次出现的值回填之前空格"的策略：先扫描 `aligned` 找到第一个非空的格子 `first_g`，再逐格维护 `last_g`，若当前位置有数据就更新 `last_g`；若当前帧 `present` 为真，则使用 `chosen = last_g.or_else(first_g)` 决定填入内容。这样既能在连续缺失时用最近值兜底，又能保证首个样本之前的空缺不泄露错误数据。

### 归一化与编码

位置与金额使用辅助函数 `ffill_bfill_round(vals, scale)`——它以 `scale` 乘上浮点值后取偶舍入，并用**最后可见值向后填充、首个可见值向前回填**，从而消除因 tick 稀疏导致的空洞；随后统一对 x/y/z/money/equip_value 应用 `delta_encode`，对 yaw/pitch 以 `ANGLE_SCALE` 缩放后再差分。

### 输出装配

`ReplayPlayerTrack` 中的 `ammo` 仅当任意一行存在非 None 时才写为 `Some(ammo)`；`ReplayRound` 的 `startTick = grid[0]`、`tickStep = step`、`frameCount = grid.len()`；`ReplayOutput.meta.sampleRate = (tickrate / step).max(1)`。

若最终 `rounds_out` 为空，返回 `None`。

```mermaid
flowchart TD
    Start([build_replay 入口]) --> CheckEmpty{"cols 是否为空?"}
    CheckEmpty -->|是| RetNone(["返回 None"])
    CheckEmpty -->|否| CalcStep["step = max(tickrate/sample_rate, 1)"]
    CalcStep --> BuildByTick["构造 by_tick 并过滤未知 steamid"]
    BuildByTick --> ByTickEmpty{"by_tick 是否为空?"}
    ByTickEmpty -->|是| RetNone
    ByTickEmpty -->|否| SortByTick["按 (tick, row_index) 排序"]
    SortByTick --> ProjBuild["对抛射物轨迹建 proj_by_round"]
    ProjBuild --> LoopWindows["遍历窗口 windows"]
    LoopWindows --> GetEnd{"event_end_tick 是否存在?"}
    GetEnd -->|否| SkipWin["跳过该窗口"]
    GetEnd -->|是| FreezeCheck{"freeze_end_tick <= event_end_tick?"}
    FreezeCheck -->|否| SkipWin
    FreezeCheck -->|否| BuildGrid["生成均匀 grid 步进为 step"]
    BuildGrid --> GridEmpty{"grid 是否为空?"}
    GridEmpty -->|是| SkipWin
    GridEmpty -->|否| RangeSel["partition_point 选 left..right"]
    RangeSel --> RangeValid{"right > left?"}
    RangeValid -->|否| SkipWin
    RangeValid --> AlignPlayers["按玩家分组并 align_sorted_grid"]
    AlignPlayers --> AllNone{"整组全 None?"}
    AllNone -->|是| NextP["下一个玩家"]
    AllNone -->|否| FillFrame["填充 hp/armor/flash/weapons/places/flags/ammo"]
    FillFrame --> Encode["ffill_bfill_round + delta_encode"]
    Encode --> CollectTrack["汇总 ReplayPlayerTrack"]
    CollectTrack --> NextP
    NextP --> MoreP{"还有玩家?"}
    MoreP -->|是| AlignPlayers
    MoreP -->|否| HasTrack{"是否有玩家轨道?"}
    HasTrack -->|否| NextW["下一个窗口"]
    HasTrack -->|是| PushRound["加入 rounds_out"]
    PushRound --> NextW
    NextW --> RoundsEmpty{"rounds_out 是否为空?"}
    RoundsEmpty -->|是| RetNone
    RoundsEmpty -->|否| ReturnOut(["返回 ReplayOutput"])
```

**图表来源**
- [streams.rs:310-580](file://crates/cs2df/src/streams.rs#L310-L580)

**本节源**
- [streams.rs:310-580](file://crates/cs2df/src/streams.rs#L310-L580)

## build_duels：决斗窗口构建

`build_duels(cols, duel_windows, players, round_model, tickrate, kills_list, damages_list, window_before_ms, window_after_ms) -> Option<DuelsOutput>` 负责把击杀/伤害事件作为"锚点"，裁剪出围绕锚点的战斗窗口。

### 构建条件与锚点

- 若 `cols.is_empty()` 或 `duel_windows.is_empty()` 返回 `None`；
- 把 `kills_list` 与 `damages_list` 分别包装为 `kind` 为 `"kill"` 与 `"damage"` 的 `DuelAnchor`，并入一个序列后按 tick 排序，得到 `anchors_all`；
- 对每个窗口 `(start, end)`：
  - 用 `round_model.round_for_tick(start)` 取所属回合；
  - `start > end` 或 `right <= left`、`a_hi <= a_lo` 均直接跳过（无数据或无锚点）；
  - 用 `anchor_partition_point` 从排序好的 `anchors_all` 取出 `[a_lo..a_hi)` 片段作为该窗口的 `anchors`。

### 网格与对齐

窗口内的 tick 网格直接取 `start..=end`（`tick_step = 1`），与回放不同，这里**不做采样降频**。对每个玩家再次用 `align_sorted_grid` 对齐，并且只有在坐标列中存在有限值时才认为该行"有效"（`any_present`）。

### flags 保留方式

决斗分支保留了原始的 `flags` 列（非组合重构），并在 `hp > 0` 时透传上游 flag，否则清零。只有当某玩家窗口内至少有一行携带 flags 才写入 `Some(flags)`。

### 输出装配

`DuelsMeta` 中的 `sampleRate` 固定等于 `tickrate`（因为网格就是完整 tick），`windowBeforeMs` / `windowAfterMs` 由调用方传入并原样透传。若 `out_windows` 为空返回 `None`。

```mermaid
sequenceDiagram
    participant Caller as "package.rs"
    participant Build as "build_duels"
    participant RM as "round_model"
    participant PD as "players"
    Caller->>Build: build_duels(cols, windows, players, rm, tickrate, kills, damages, ...)
    Build->>PD: 遍历 cols.steamids 取得 pidx
    Build->>Build: 组装 anchors_all 并 sort
    loop 每个窗口 (start,end)
        Build->>RM: round_for_tick(start)
        RM-->>Build: round_number
        Build->>Build: partition_point 选定 by_tick[left..right]
        Build->>Build: partition_point 选定 anchors[a_lo..a_hi]
        Build->>RM: round_for_event 取网格
        loop 按玩家分组
            Build->>Build: align_sorted_grid 对齐到 grid
            Build->>Build: 填充 x/y/z/yaw/pitch/hp/flash/flags
            Build->>Build: ffill_bfill_round + delta_encode
        end
        Build->>Build: 有轨道则加入 out_windows
    end
    alt out_windows 非空
        Build-->>Caller: Some(DuelsOutput)
    else 空
        Build-->>Caller: None
    end
```

**图表来源**
- [streams.rs:702-800](file://crates/cs2df/src/streams.rs#L702-L800)
- [package.rs:330-360](file://crates/cs2df/src/package.rs#L330-L360)

**本节源**
- [streams.rs:702-800](file://crates/cs2df/src/streams.rs#L702-L800)

## build_shots：射击事件聚合

`build_shots(fires, players, round_model) -> Option<ShotsOutput>` 负责把离散的开火事件聚合成每玩家每回合的 `ShotTrack`。

### 分组与过滤

- 使用 `BTreeMap<(i64 round_number, usize player_index), Vec<&FireRawRow>>` 按"回合 + 玩家"两级分组。
- 过滤条件包括：无法解析回合 → 跳过；回合不存在 → 跳过；无窗口 → 跳过；事件 tick 不在 `[freeze_end_tick, event_end_tick]` 范围内 → 跳过；找不到玩家索引 → 跳过；武器名为空 → 跳过。
- 每组内按 `tick` 排序，得到有序的射击时间线。

### 字典与数值列

- `weapon_dict` 是本流的局部字典，用 `StringDict::default()` 重新创建，独立于回放流。
- 各列填充规则：
  - `tick` → 差分编码；
  - `weapon` → 字典索引 i64；
  - `x/y/z` → 四舍六入偶舍，默认 0；
  - `yaw/pitch` → 先乘 `ANGLE_SCALE` 再取整，默认 0；
  - `vx/vy/vz` → 原始速度分量（已 clamped 有限性），**不做差分**；
  - `accuracy_penalty` → 乘以 1000 转 milliprecise，仅当任一行为非 None 时写出；
  - `recoil_idx` / `ammo` / `flags` → 各自带 `any_*` 开关，任一行存在非默认值才写出。

### 输出装配

`ShotsMeta` 只含 `coordScale` 与 `angleScale`；`ShotsOutput.weaponDict` 为本次组的去重枪名数组；`ShotsOutput.tracks` 为按 `BTreeMap` 顺序排好的 `ShotTrack` 列表。若 `groups.is_empty()` 返回 `None`。

```mermaid
flowchart TD
    Start([build_shots 入口]) --> NewMap["新建 BTreeMap (round, player) 分组"]
    NewMap --> ForEachFire["遍历 fires"]
    ForEachFire --> RoundParse["round_for_event 取回合号"]
    RoundParse --> RoundExists{"回合存在且有窗口?"}
    RoundExists -->|否| NextFire["下一条开火"]
    RoundExists -->|是| TickRange{"tick 在 freeze..event 内?"}
    TickRange -->|否| NextFire
    TickRange -->|是| PlayerIdx{"players.idx 成功?"}
    PlayerIdx -->|否| NextFire
    PlayerIdx -->|是| WeaponCheck{"武器名非空?"}
    WeaponCheck -->|否| NextFire
    WeaponCheck -->|是| GroupPush["加入 (rn, idx) 组"]
    GroupPush --> NextFire
    NextFire --> AnyGroup{"groups 为空?"}
    AnyGroup -->|是| RetNone(["返回 None"])
    AnyGroup -->|否| LoopGroups["遍历每个组"]
    LoopGroups --> SortRows["按 tick 排序"]
    SortRows --> BuildCols["构造 tick/weapon/x/y/z/yaw/pitch/v*/acc/reco/flags 列"]
    BuildCols --> PushTrack["push ShotTrack"]
    PushTrack --> MoreGroups{"还有组?"}
    MoreGroups -->|是| SortRows
    MoreGroups -->|否| RetSome(["返回 ShotsOutput"])
```

**图表来源**
- [streams.rs:802-959](file://crates/cs2df/src/streams.rs#L802-L959)

**本节源**
- [streams.rs:802-959](file://crates/cs2df/src/streams.rs#L802-L959)

## 与 build_package_streaming 的调用关系

`build_package_streaming`（位于 `package.rs`）是三个构建函数的统一调度点，也是 `Option<T>` 返回值影响最终产物的决策中心。

### 调用时序

1. `shots = build_shots(&raw.fires, &players, &round_model)`；
2. `replay = build_replay(&raw.replay_cols, &raw.grenade_trajectories, &players, &round_model, tickrate, sample_rate)`；
3. `duels = build_duels(&raw.duel_cols, &raw.duel_windows, &players, &round_model, tickrate, &kills, &damages, window_before_ms, window_after_ms)`。

每次调用后都会用 `Instant::now()` 打点并累加到 `timings["package.shots"]`、`"package.replay"`、`"package.duels"` 指标中，便于性能剖析。

### Option 返回值对 files 映射的影响

`build_*` 的返回值均为 `Option<T>`，上层据此**条件注册**到 `Manifest.files` 映射：

- `"shots"` 键：仅当 `shots.is_some()` 时插入；
- `"replay"` 键：仅当 `replay.is_some()` 时插入；
- `"duels"` 键：仅当 `duels.is_some()` 时插入。

对应地，在 ZipWriter 写入阶段同样用 `if let Some(...) { zw.start_file(...)?; serde_json::to_writer(...) }` 包裹，确保不存在的产物不会被写入 zip。这是一个重要的健壮性设计：某些 demo 可能缺少射击事件或决斗窗口，但 manifest 仍应合法。

此外，`weapons` 列使用 `if !weapons.is_empty()` 进行空切片判断，而 shots/replay/duels 统一使用 `Option` 判空。

```mermaid
flowchart TD
    BuildShots["build_shots → Option<ShotsOutput>"] --> OptS{"非空?"}
    BuildReplay["build_replay → Option<ReplayOutput>"] --> OptR{"非空?"}
    BuildDuels["build_duels → Option<DuelsOutput>"] --> OptD{"非空?"}
    OptS -->|是| InsertS["files.insert('shots', 'shots.json')"]
    OptS -->|否| SkipS["不注册"]
    OptR -->|是| InsertR["files.insert('replay', 'replay.json')"]
    OptR -->|否| SkipR["不注册"]
    OptD -->|是| InsertD["files.insert('duels', 'duels.json')"]
    OptD -->|否| SkipD["不注册"]
    InsertS --> WriteZip["ZipWriter 条件写入"]
    InsertR --> WriteZip
    InsertD --> WriteZip
```

**图表来源**
- [package.rs:330-420](file://crates/cs2df/src/package.rs#L330-L420)

**本节源**
- [package.rs:330-420](file://crates/cs2df/src/package.rs#L330-L420)

## 常见问题排查

### 采样率导致的 tick 稀疏

**现象**：replay.json 中出现大量 null 或前向重复的值，帧间跳跃过大。  
**成因**：`step = (tickrate / sample_rate).max(1)` 决定了网格分辨率。若 `sample_rate` 设置过小（相对于 tickrate），grid 跨度变大，`align_sorted_grid` 只能把靠近 grid 点的原始行映射到对应帧；未被覆盖的帧自然为空。  
**对策**：检查调用方 `ExportOptions.sample_rate`（默认 8）与 tickrate 的比例，确保 `tickrate >= sample_rate`；同时在下游解码端使用 `ffill_bfill_round` 语义的重放逻辑补齐空缺。

### delta 解码错位

**现象**：回放文件中 x/y/z/hp 等列的数值随帧增长异常增大或减小，画面撕裂。  
**成因**：`delta_encode` 假设输入已是**单调递增的有序序列**（至少非递减前缀和）。若在编码前有重排、去重、或未按 `tick` 排序，差分恢复就会产生错误值。  
**对策**：确认所有进入 `delta_encode` 的列都已按 `tick` 排序（`build_shots` 显式 `sort_by_key(|r| r.tick)`，`build_replay` 通过 `sort_by_key(|r| (r.0, r.2))` 保证）；同时注意 `ammo` 在回放分支**不参与差分**，而在射击分支也保持原始值，二者不可混用。

### 枚举值越界

**现象**：`from_inventory_item` 或 `from_weapon` 返回 `None`，导致 `has_bomb` 误判或 `grenades` 缺项。  
**成因**：武器/投掷物名称大小写敏感或来自未知变体。`from_inventory_item` 仅匹配 `"Smoke Grenade"`、`"Flashbang"`、`"High Explosive Grenade"`、`"Incendiary Grenade"`、`"Molotov"`、`"Decoy Grenade"` 六个精确键；`from_weapon` 则区分大小写匹配小写形式。  
**对策**：新增投掷物或新武器名时需同时更新 `enums.rs` 中的两个映射；`normalize_weapon_name` 的规范化路径也需要保持一致，否则 `push_inventory` 中的 C4 判断会与字典键不一致。

### 位标志冲突

**现象**：`flags_extra` 列在解码侧出现意料之外的位组合，例如死亡玩家仍显示 `FLAG_HAS_BOMB`。  
**成因**：`build_replay` 中对 `FLAG_HAS_BOMB` 与 `FLAG_HAS_DEFUSE_KIT` 做了 `&& alive == 1` 保护，但 `flags_extra` 的其他位直接使用 `cols.flags_extra.get(ri).copied().unwrap_or(0)`。若上游把死亡状态的标志位也写入了 flags_extra，就会出现存活态残留。  
**对策**：确保上游在行合并时，对死亡行的 flags_extra 清零；或在构建层做额外守卫。由于各标志位按位权相加，`FLAG_ALIVE=1` 与其他位不会产生重叠歧义，但读取侧仍需按位与而非按值比较。

### 多 demo 拼接后字典错位

**现象**：`extend_from` 合并后 weapon/place codes 指向错误项。  
**成因**：重映射依赖 `weapon_dict.values` 与 `place_dict.values` 的顺序一致性。若两侧存在尚未入库的新条目，`index` 的哈希查找不会失败，但若在并发或异步上下文中有竞写会导致 HashMap 未定义行为。  
**对策**：`extend_from` 是在同步闭包内串行调用的，属于安全写法；贡献者应避免在扩展期间修改字典视图。

**本节源**
- [streams.rs:21-42](file://crates/cs2df/src/streams.rs#L21-L42)
- [streams.rs:130-185](file://crates/cs2df/src/streams.rs#L130-L185)
- [streams.rs:480-560](file://crates/cs2df/src/streams.rs#L480-L560)
- [enums.rs:85-96](file://crates/cs2df/src/enums.rs#L85-L96)

## 结论

`streams.rs` 通过"**列式宽表 + 字符串字典 + 差分编码**"三段式管道，把高频 tick 级的游戏状态压缩为下游可读的 JSON 流。其设计要点可归纳为：

- **常量化**：所有量化因子与标志位移到模块顶部的 `const`，保证三流一致；
- **稀疏友好**：位置、朝向、属性均以 `Option` 承载，结合 `ffill_bfill_round` 与 `align_sorted_grid` 在采样网格上重建完整帧；
- **字典去重**：`StringDict` 保证字典与编码双端幂等；
- **差分降容**：`delta_encode` 对有序数值列实施前缀差分，显著降低回放与射击文件的体积；
- **可选输出**：`Option<T>` 返回值让上层按需注册 `shots`/`replay`/`duels` 条目，使 manifest 始终合法；
- **字段级合并**：`ReplayColumns::extend_from` 支持按字典映射重组，为多 demo 拼接铺路。

对贡献者而言，修改该模块时需要优先核对三件事：常量是否在三处统一、`delta_encode` 的输入序列是否已排序、以及 `Option` 语义是否与 schema 的空字段约定一致。