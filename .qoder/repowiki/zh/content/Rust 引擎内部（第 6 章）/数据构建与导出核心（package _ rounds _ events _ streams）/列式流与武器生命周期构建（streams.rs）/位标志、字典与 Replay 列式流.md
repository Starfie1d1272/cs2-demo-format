# 位标志、字典与 Replay 列式流

<cite>
**本文引用的文件**
- [streams.rs](file://crates/cs2df/src/streams.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [events.rs](file://crates/cs2df/src/events.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [package.rs](file://crates/cs2df/src/package.rs)
- [merge.rs](file://crates/cs2df/src/merge.rs)
- [test-parser.ts](file://scripts/test-parser.ts)
</cite>

## 目录

1. [概述](#概述)
2. [项目结构与定位](#项目结构与定位)
3. [基础常量与量化约定](#基础常量与量化约定)
4. [位标志及其位掩码语义](#位标志及其位掩码语义)
5. [字符串字典与去重映射](#字符串字典与去重映射)
6. [增量编码约定](#增量编码约定)
7. [ReplayColumns 列结构](#replaycolumns-列结构)
8. [行级写入与合并接口](#行级写入与合并接口)
9. [构建输出与空结果判定](#构建输出与空结果判定)
10. [数据结构总览](#数据结构总览)
11. [序列化字段与驼峰命名](#序列化字段与驼峰命名)
12. [调用链路说明](#调用链路说明)
13. [常见问题与排查建议](#常见问题与排查建议)
14. [性能特征与扩展建议](#性能特征与扩展建议)

## 概述

`crates/cs2df/src/streams.rs` 是 CS2 Demo Format 导出流程中的底层数据流模块。它把解析阶段采集的逐 tick 行，转换为面向前端消费和 delta 解码的高吞吐列式结构：先按玩家、回合、采样网格对齐，再对位置、朝向、经济值等连续值做前向填充、后向填充与一阶差分；最后序列化为 `replay.json`、射击轨迹、决斗窗口等产物。

这个模块对外暴露三类能力：

- 基础类型与列容器：`ReplayColumns`、`DuelColumns`、`StringDict`。
- 数据转换函数：`delta_encode`、`build_replay`、`build_duels`、`build_shots`。
- 输出元数据与帧结构：`ReplayMeta`、`ReplayProjectile`、`ReplayPlayerTrack`、`ReplayRound`、`ReplayOutput`。

对于贡献者而言，最需要掌握的是以下事实：

| 关注点 | 实现要点 |
|---|---|
| 位标志 | 以 `i64` 位掩码写入 `flags_extra` 与 `flags`，生命状态优先，其余标志按条件置位。 |
| 量化 | 坐标使用 `COORD_SCALE = 1`，角度使用 `ANGLE_SCALE = 10`，最终由下游整数化。 |
| 字典 | `weapon_dict` 与 `place_dict` 通过 `index(value)` 生成从空值为 `-1` 开始的索引。 |
| 增量 | 首元素不是绝对差值，而是相对于累积偏移量计算的一阶差分。 |
| 采样 | 以 `step = max(tickrate / sample_rate, 1)` 构造规则网格。 |
| 空结果 | 无有效玩家轨道、无有效回合窗口时返回 `None`。 |

**本节来源**
- [streams.rs:1-60](file://crates/cs2df/src/streams.rs#L1-L60)
- [streams.rs:330-360](file://crates/cs2df/src/streams.rs#L330-L360)

## 项目结构与定位

`streams.rs` 并不承担 demo 文件的网络读取或 protobuf 解析，它更接近“第二阶段”的数据整理层：

```mermaid
graph TB
    Parse["Demo 解析<br/>demoparser"] --> Raw["Raw 事件与列"]
    Raw --> Package["包装配层<br/>package.rs"]
    Package --> Streams["列式流处理<br/>streams.rs"]
    Streams --> Rounds["回合建模<br/>rounds.rs"]
    Streams --> Enums["枚举与武器分类<br/>enums.rs"]
    Streams --> Events["舍入与玩家目录<br/>events.rs"]
    Streams --> Output["replay.json 与附加文件"]
    Merge["多文件合并<br/>merge.rs"] --> Raw
    Merge --> Streams
```

**图表来源**
- [streams.rs:1-40](file://crates/cs2df/src/streams.rs#L1-L40)
- [package.rs:1-40](file://crates/cs2df/src/package.rs#L1-L40)
- [merge.rs:19-60](file://crates/cs2df/src/merge.rs#L19-L60)
- [rounds.rs:1-60](file://crates/cs2df/src/rounds.rs#L1-L60)

该模块依赖四个相邻模块：

- `enums.rs`：提供 `GrenadeType`、武器名规范化、投掷物类别判断。
- `events.rs`：提供 `PlayerDirectory`、`round_ties_even_i64`、伤害与击杀行类型。
- `rounds.rs`：提供 `RoundModel`、`RoundWindow`、回合起止与冻结期边界。
- `package.rs`：作为外部调用入口，组装最终的 ZIP 包并调用 `build_replay`、`build_shots`、`build_duels`。

**本节来源**
- [streams.rs:1-20](file://crates/cs2df/src/streams.rs#L1-L20)
- [package.rs:20-30](file://crates/cs2df/src/package.rs#L20-L30)

## 基础常量与量化约定

### 缩放因子

代码中只直接定义两个缩放常量：

| 常量 | 类型 | 值 | 含义 |
|---|---:|---:|---|
| `ANGLE_SCALE` | `i64` | `10` | 角度整型化的缩放倍数。原始浮点角度乘以该常数后再取整。 |
| `COORD_SCALE` | `i64` | `1` | 坐标整型化的缩放倍数。默认不引入小数位。 |

这两个常量出现在多个输出结构中：

- `ReplayMeta.coord_scale`
- `ReplayMeta.angle_scale`
- `DuelsMeta.coord_scale`
- `DuelsMeta.angle_scale`
- `ShotsMeta.coord_scale`
- `ShotsMeta.angle_scale`

因此它们不只是内部参数，更是输出契约的一部分。前端解码器需要依据同一组尺度把整数还原为浮点。

### 角度与坐标的整型化方式

整型化由 `events::round_ties_even_i64` 完成，它会对非有限浮点数退化为 `0`，并对有限值使用银行家舍入到最近的 `i64`。

在 Replay 构建过程中：

- 位置使用 `1.0` 缩放。
- 朝向使用 `ANGLE_SCALE` 缩放。
- 护甲与生命值被限制到 `[0, 100]`。
- 闪身持续时长被限制到 `[0, 60]`，并按 `10.0` 缩放。
- 金钱与装备值使用 `1.0` 缩放。

这意味着 `x`、`y`、`z`、`hp`、`armor`、`money`、`equip_value`、`flash` 均为已整型化的整数序列，而不是原始浮点。

**本节来源**
- [streams.rs:8-13](file://crates/cs2df/src/streams.rs#L8-L13)
- [streams.rs:294-327](file://crates/cs2df/src/streams.rs#L294-L327)
- [streams.rs:534-566](file://crates/cs2df/src/streams.rs#L534-L566)
- [events.rs:12-22](file://crates/cs2df/src/events.rs#L12-L22)

## 位标志及其位掩码语义

### FLAG_* 常量

当前文件定义了九个位标志常量：

| 常量 | 数值 | 语义 |
|---:|---:|---|
| `FLAG_ALIVE` | `1` | 玩家存活。 |
| `FLAG_HAS_BOMB` | `2` | 玩家持有 C4。 |
| `FLAG_HAS_DEFUSE_KIT` | `4` | 玩家持有拆弹钳。 |
| `FLAG_HAS_HELMET` | `8` | 玩家佩戴头盔。 |
| `FLAG_IS_SCOPED` | `16` | 玩家正在瞄准。 |
| `FLAG_IS_WALKING` | `32` | 玩家处于行走状态。 |
| `FLAG_IS_AIRBORNE` | `64` | 玩家在空中。 |
| `FLAG_IS_DUCKING` | `128` | 玩家处于蹲姿。 |
| `FLAG_IS_IN_RELOAD` | `256` | 玩家正在换弹。 |

这些值都是 2 的幂，因此可以用按位或组合成单个 `i64`。测试脚本明确断言这九个常量等于 `[1, 2, 4, 8, 16, 32, 64, 128, 256]`，新增标志时必须避免重复幂值。

### flags_extra 与 flags 的写入区别

模块中存在两处不同的位标志写入逻辑：

#### Replay 玩家轨道

`build_replay` 中的玩家循环依次累加：

1. 基础存活标志由 `health > 0` 决定，值为 `1 × FLAG_ALIVE` 或 `0`。
2. `has_bomb` 仅在存活时添加 `FLAG_HAS_BOMB`。
3. `has_defuser` 仅在存活时添加 `FLAG_HAS_DEFUSE_KIT`。
4. 如果玩家存活，则加入 `flags_extra[ri]`；否则加入 `0`。

也就是说，`flags_extra` 并不是独立字段，而是在 `alive == 1` 的情况下被整体注入到每帧的 `flags` 低 9 位中。这是理解 `flags_extra` 的实际用途的关键：它的存在目的是把解析阶段已经聚合好的额外状态，转译为帧级的完整位标志。

注意该实现没有单独保留 `FLAG_HAS_HELMET`、`FLAG_IS_SCOPED`、`FLAG_IS_WALKING`、`FLAG_IS_AIRBORNE`、`FLAG_IS_DUCKING`、`FLAG_IS_IN_RELOAD` 的逐比特写入口。`flags_extra` 的内容应由上游聚合而来，若上游未填充，则该时刻为 `0`。

#### Duel 窗口

`build_duels` 中的玩家循环则采用另一套写法：

- 只有在行内坐标有效时才计入呈现。
- 护甲与闪身分别限制范围。
- 若列内有可解密的 `flags`，则将其置入输出，但死亡时强制归零。

这种差异意味着 `DuelPlayerTrack.flags` 与 `ReplayPlayerTrack.flags` 的来源不同：前者来自 `cols.flags` 的可选项，后者由 `health`、`has_bomb`、`has_defuser` 以及 `cols.flags_extra` 共同合成。

```mermaid
flowchart TD
    Start(["帧数据进入 build_replay"]) --> Health{"health > 0?"}
    Health -->|否| BaseZero["flags 初始为 0"]
    Health -->|是| BaseAlive["flags 初始包含 FLAG_ALIVE"]
    BaseAlive --> Bomb{"has_bomb 且存活?"}
    BaseZero --> Bomb
    Bomb -->|是| AddBomb["加上 FLAG_HAS_BOMB"]
    Bomb -->|否| Defuser
    AddBomb --> Defuser{"has_defuser 且存活?"}
    Defuser -->|是| AddDefuser["加上 FLAG_HAS_DEFUSE_KIT"]
    Defuser -->|否| Extra
    AddDefuser --> Extra{"玩家存活?"}
    Extra -->|是| InjectExtra["注入 flags_extra 行值"]
    Extra -->|否| KeepZero["保持额外标志为 0"]
    InjectExtra --> Ammo
    KeepZero --> Ammo
    Ammo["按存活状态写入 ammo"] --> End(["得到帧级 i64 flags"])
```

**图表来源**
- [streams.rs:534-578](file://crates/cs2df/src/streams.rs#L534-L578)

**本节来源**
- [streams.rs:9-17](file://crates/cs2df/src/streams.rs#L9-L17)
- [streams.rs:534-578](file://crates/cs2df/src/streams.rs#L534-L578)
- [streams.rs:713-738](file://crates/cs2df/src/streams.rs#L713-L738)
- [test-parser.ts:35-51](file://scripts/test-parser.ts#L35-L51)

## 字符串字典与去重映射

### StringDict 内部结构

`StringDict` 由两部分组成：

- `values: Vec<String>`：去重后的原始字符串列表，下标即字典码。
- `idx: HashMap<String, i32>`：字符串到索引的反向索引。

### index 方法的语义

`index(value: &Option<&str>) -> i32` 有如下行为：

| 输入 | 返回值 | 原因 |
|---|---:|---|
| `None` | `-1` | 表示不存在武器或位置信息。 |
| 空字符串 `Some("")` | `-1` | 空内容视为缺失。 |
| 首次出现的新字符串 | 新下标 | 追加到 `values` 并记录反向索引。 |
| 已知字符串 | 已有下标 | 复用字典项，不复制。 |

这种设计让 `weapon_codes` 和 `place_codes` 只需保存紧凑的 `i32`，而不必存储大量短字符串。

### 反向映射的使用

在构建输出时，模块通过以下顺序建立最终字典：

1. 所有 replay 行经 `push_inventory` 收集 `gurnades` 与 `c4` 判断。
2. 玩家子弹、开火事件经过 `normalize_weapon_name` 或枚举判断产生武器/位置字符串。
3. `ReplayColumns.weapon_dict.index(...)` 与 `place_dict.index(...)` 生成压缩码。
4. `build_replay` 返回的 `ReplayOutput.weapon_dict` 与 `place_dict` 就是 `ReplayColumns` 上的 `values` 副本。
5. 播放器侧通过 `player.weapon`、`player.place` 中指向 `weapon_dict`、`place_dict` 的索引还原真实名称。

需要注意的是，`extend_from` 中的重映射是在原字典上继续增长 `values`，而索引映射表按 `other.weapon_dict.values` 的顺序构造。如果后续对 `weapon_dict.values` 增删中间项而未重建 `idx`，会导致 `values` 与 `idx` 不一致。当前实现只在 `index` 追加末尾时修改两者，因此只要遵循只追加规则就保持一致性。

```mermaid
classDiagram
    class StringDict {
        +values: Vec~String~
        -idx: HashMap~String,i32~
        +index(value: Option~&str~) i32
    }

    class ReplayColumns {
        +weapon_dict: StringDict
        +weapon_codes: Vec~i32~
        +place_dict: StringDict
        +place_codes: Vec~i32~
        +push_inventory(items: &[String])
        +extend_from(other: ReplayColumns)
    }

    class PlayerDirectory {
        +rows: Vec~PlayerRow~
        +index_by_sid: HashMap~u64,usize~
        +idx(sid: Option~u64~) Option~usize~
    }

    ReplayColumns "1" *-- "1" StringDict : "拥有武器字典"
    ReplayColumns "1" *-- "1" StringDict : "拥有位置字典"
    ReplayColumns --> PlayerDirectory : "steamid 转为 player_index"
```

**图表来源**
- [streams.rs:20-44](file://crates/cs2df/src/streams.rs#L20-L44)
- [streams.rs:58-145](file://crates/cs2df/src/streams.rs#L58-L145)
- [events.rs:62-110](file://crates/cs2df/src/events.rs#L62-L110)

**本节来源**
- [streams.rs:20-44](file://crates/cs2df/src/streams.rs#L20-L44)
- [streams.rs:114-145](file://crates/cs2df/src/streams.rs#L114-L145)
- [streams.rs:615-634](file://crates/cs2df/src/streams.rs#L615-L634)
- [streams.rs:860-870](file://crates/cs2df/src/streams.rs#L860-L870)

## 增量编码约定

### delta_encode 的实现语义

`delta_encode(values: &[i64]) -> Vec<i64>` 的实现并不记录首元素的绝对值；它从第 0 个元素开始，一律计算 `v - prev`，并把 `prev` 更新为原始 `v`：

| 位置 | 计算公式 | 示例 |
|---:|---|---|
| `stored[0]` | `v[0] - 0` | 等价于 `v[0]`，但不是显式记录的“绝对头”。 |
| `stored[i]` | `v[i] - v[i-1]` | 后一项减前一项。 |

因此解码端不能假设“只有后续值被差分”；解码必须从 `0` 恢复初始偏移，然后按顺序累加。

在 `build_replay` 中，下列列使用 delta 编码：

- `x`
- `y`
- `z`
- `yaw`
- `pitch`
- `money`
- `equip_value`
- `ReplayProjectile.x/y/z`
- `ShotTrack.tick`
- `ShotTrack.weapon`
- `ShotTrack.x/y/z`
- `ShotTrack.yaw/pitch`

而下列列直接使用原始整型数组：

- `hp`
- `armor`
- `flash`
- `weapon`
- `place`
- `flags`
- `ammo`（可选）
- `ReplayPlayerTrack.grenades`

### ffill_bfill_round 的前后填充

在进行差分之前，位置、朝向、资金、装备值等会先经过 `ffill_bfill_round`。其规则为：

1. 遇到有限浮点值，写入缩放后的整型，并记住最近有效值。
2. 遇到无效值时回退到上一个有效值。
3. 序列开头的无效值用第一个有效值回填。
4. 尾部的无效值由最后一次赋值决定，不向前补下一个值。

由于 `out` 初始为 `0`，若整个片段都没有有限值，就会保持全 `0`；此时 delta 编码器产生首项为 `0`、后续为 `0` 的结果。

```mermaid
flowchart TD
    Input["原始 Option<f32> 序列"] --> Init["写出长度 n 的 i64 结果，初始为 0"]
    Init --> Loop{"遍历每个位置"}
    Loop --> Finite{"值是否存在且有限?"}
    Finite -->|是| Write["记录最新值并写入缩放整型"]
    Finite -->|否| UseLast{"是否已有最近有效值?"}
    UseLast -->|是| CopyLast["沿用上次有效值"]
    UseLast -->|否| KeepZero["保持 0"]
    Write --> Next["移动到下一个位置"]
    CopyLast --> Next
    KeepZero --> Next
    Next --> HeadCheck{"尾部还有未赋值位置?"}
    HeadCheck -->|是| FillHead["用首个有效值回填开头"]
    HeadCheck -->|否| Output["输出整型序列"]
    FillHead --> Output
```

**图表来源**
- [streams.rs:294-327](file://crates/cs2df/src/streams.rs#L294-L327)
- [streams.rs:38-47](file://crates/cs2df/src/streams.rs#L38-L47)

### replay.json 单帧行的字段级示意

下面给出 `ReplayPlayerTrack` 在单帧数组层面的典型字段形态。该示例仅描述字段类型与相对关系，不粘贴实际二进制数据。

| 序列化字段 | 数据类型 | 是否始终存在 | 编码 |
|---|---|---:|---|
| `player_index` | `number` | 是 | 原始索引 |
| `x` | `integer[]` | 是 | 前后填充后再差分 |
| `y` | `integer[]` | 是 | 前后填充后再差分 |
| `z` | `integer[]` | 是 | 前后填充后再差分 |
| `yaw` | `integer[]` | 是 | 乘 `ANGLE_SCALE` 后填充、再差分 |
| `pitch` | `integer[]` | 是 | 乘 `ANGLE_SCALE` 后填充、再差分 |
| `hp` | `integer[]` | 是 | 取值夹到 `[0, 100]` |
| `armor` | `integer[]` | 是 | 取值夹到 `[0, 100]` |
| `money` | `integer[]` | 是 | 前后填充后再差分 |
| `equip_value` | `integer[]` | 是 | 前后填充后再差分 |
| `weapon` | `integer[]` | 是 | 指向 `weapon_dict` 的 `-1` 起索引 |
| `place` | `integer[]` | 是 | 指向 `place_dict` 的 `-1` 起索引 |
| `flash` | `integer[]` | 是 | 乘 `10` 后夹到 `[0, 60]` |
| `flags` | `integer[]` | 是 | `i64` 位标志 |
| `grenades` | `array[]` | 是 | 每帧投掷物枚举列表 |
| `ammo` | `integer[]?` | 否 | 当任意帧包含弹药时存在 |

`flags` 中的一帧可用如下方式理解：

```text
flags[i] = alive_bit
         | has_bomb_bit
         | has_defuse_kit_bit
         | (alive ? flags_extra[i] : 0)
```

**本节来源**
- [streams.rs:38-47](file://crates/cs2df/src/streams.rs#L38-L47)
- [streams.rs:294-327](file://crates/cs2df/src/streams.rs#L294-L327)
- [streams.rs:564-604](file://crates/cs2df/src/streams.rs#L564-L604)
- [streams.rs:234-270](file://crates/cs2df/src/streams.rs#L234-L270)

## ReplayColumns 列结构

`ReplayColumns` 是整条 replay 流的主体列容器。所有纵向切片共享相同的长度。

| 字段 | 类型 | 序列语义 |
|---|---|---|
| `ticks` | `Vec<i64>` | 全局 tick 序号，用于排序、采样与重映射。 |
| `steamids` | `Vec<Option<u64>>` | SteamID64，空值会被过滤出有效轨道。 |
| `x` | `Vec<Option<f32>>` | 空间 X 坐标。 |
| `y` | `Vec<Option<f32>>` | 空间 Y 坐标。 |
| `z` | `Vec<Option<f32>>` | 空间 Z 坐标。 |
| `yaw` | `Vec<Option<f32>>` | 水平朝向。 |
| `pitch` | `Vec<Option<f32>>` | 垂直朝向。 |
| `health` | `Vec<Option<f32>>` | 生命值，最终夹到 `[0, 100]`。 |
| `armor` | `Vec<Option<f32>>` | 护甲值，最终夹到 `[0, 100]`。 |
| `flash_duration` | `Vec<Option<f32>>` | 闪身持续时间，最终乘 `10` 并夹到 `[0, 60]`。 |
| `balance` | `Vec<Option<f32>>` | 队伍或个人余额，差分前前后填充。 |
| `current_equip_value` | `Vec<Option<f32>>` | 当前装备价值，差分前前后填充。 |
| `has_defuser` | `Vec<bool>` | 是否携带拆弹钳，不是可选项。 |
| `weapon_dict` | `StringDict` | 武器字符串去重字典。 |
| `weapon_codes` | `Vec<i32>` | 指向 `weapon_dict` 的 `-1` 起索引。 |
| `place_dict` | `StringDict` | 位置字符串去重字典。 |
| `place_codes` | `Vec<i32>` | 指向 `place_dict` 的 `-1` 起索引。 |
| `grenades` | `Vec<Vec<GrenadeType>>` | 每帧持有哪些类型的投掷物。 |
| `has_bomb` | `Vec<bool>` | 是否携带 C4。 |
| `flags_extra` | `Vec<i64>` | 除 `ALIVE`、`HAS_BOMB`、`HAS_DEFUSE_KIT` 外的额外位状态。 |
| `ammo` | `Vec<Option<i64>>` | 可选项弹药计数。 |

需要注意一个容易忽视的细节：虽然 `health`、`armor`、`balance`、`current_equip_value`、`flash_duration`、`x/y/z/yaw/pitch/ammo` 都是 `Option` 列，但 `flags_extra` 是普通 `i64` 列。这是因为 `flags_extra` 在每一行都被安全地读取或使用默认 `0`，不需要 `Option`。

**本节来源**
- [streams.rs:58-96](file://crates/cs2df/src/streams.rs#L58-L96)
- [streams.rs:534-578](file://crates/cs2df/src/streams.rs#L534-L578)

## 行级写入与合并接口

### push_inventory

`push_inventory(items: &[String])` 负责把背包条目集合转译为两列：

- 能解析为 `GrenadeType` 的条目加入当前行的 `grenades`。
- 若当前行尚未标记 C4，且归一化后为 `"c4"`，则标记 `has_bomb = true`。
- 其他条目被忽略，既不会进入 `grenades`，也不会影响 `has_bomb`。

因此，同一个 inventory 条目只能触发一种分类：优先匹配投掷物，其次才检查是否为 C4。

### shift_ticks

`shift_ticks(off)` 把 `ticks` 的每一项加上 `off`。它不改变其他列的长度或顺序，因此适合在合并多个 replay 分段时平移 tick。

### len、is_empty、max_tick

| 方法 | 行为 |
|---|---|
| `len()` | 返回 `ticks.len()`。 |
| `is_empty()` | 判断 `ticks` 是否为空。 |
| `max_tick()` | 返回最大 tick，若无元素则返回 `0`。 |

### extend_from

`extend_from(other: ReplayColumns)` 不是简单追加：它先把 `other` 的字典码重新映射到 `self` 的字典中，再追加全部列。

重映射逻辑如下：

1. 按 `other.weapon_dict.values` 顺序为每个字符串生成新索引。
2. 按 `other.place_dict.values` 顺序生成新索引。
3. 追加 `ticks`、`steamids`、空间与朝向、生命值、护甲、闪身、余额、装备值、拆弹钳标记。
4. 重新映射 `weapon_codes`：非负索引查表，负值保持 `-1`。
5. 重新映射 `place_codes`：同上。
6. 追加 `grenades`、`has_bomb`、`flags_extra`、`ammo`。

由于 `weapon_codes` 和 `place_codes` 在映射前先拷贝进 `Vec<i32>`，再逐个替换，这一过程是原地重映射，不会破坏原 `other` 对象。

```mermaid
flowchart LR
    Other["other: ReplayColumns"] --> BuildW["按 other.weapon_dict.values 重建 weapon 索引映射"]
    Other --> BuildP["按 other.place_dict.values 重建 place 索引映射"]
    BuildW --> AppendCodes["重新映射 weapon_codes"]
    BuildP --> AppendCodes2["重新映射 place_codes"]
    AppendCodes --> Extend["追加各列"]
    AppendCodes2 --> Extend
    Extend --> Self["merged ReplayColumns"]
```

**图表来源**
- [streams.rs:98-145](file://crates/cs2df/src/streams.rs#L98-L145)
- [streams.rs:58-96](file://crates/cs2df/src/streams.rs#L58-L96)

**本节来源**
- [streams.rs:98-145](file://crates/cs2df/src/streams.rs#L98-L145)

## 构建输出与空结果判定

### build_replay 的输入

| 参数 | 类型 | 作用 |
|---|---|---|
| `cols` | `&ReplayColumns` | 主要玩家列式数据源。 |
| `grenade_trajectories` | `&[GrenadeTrajectoryRaw]` | 投掷物轨迹，按回合分组并做 delta 编码。 |
| `players` | `&PlayerDirectory` | SteamID 到玩家索引的目录。 |
| `round_model` | `&RoundModel` | 回合窗口、冻结期与事件结束 tick。 |
| `tickrate` | `i64` | demo 的 tick rate。 |
| `sample_rate` | `i64` | 目标采样密度。 |

### 采样步长与网格生成

构建过程首先判断 `cols.is_empty()`，为空立即返回 `None`。

随后计算：

- `step = max(tickrate / sample_rate, 1)`

接着为每个回合窗口生成规则网格：

1. 从冻结期结束 tick 开始。
2. 每隔 `step` 生成一个采样点。
3. 直到事件结束 tick 为止。
4. 若网格为空，跳过该回合。

这一步解释了采样率导致的 tick 稀疏：`sample_rate` 越小、`tickrate` 越大，`step` 越大，单轮帧数越少。

### 空结果判定

可能出现以下任一情况导致整体返回 `None`：

| 判定条件 | 返回位置 | 原因 |
|---|---|---|
| `cols.is_empty()` | 函数起始 | 没有列数据。 |
| `by_tick` 为空 | 构建玩家网格前 | 所有行的 steamid 无法映射到目录。 |
| 回合网格为空 | 回合循环中 | 没有符合窗口与采样规则的行。 |
| 某回合 `aligned` 全部为 `None` | 玩家轨道循环中 | 该回合没有任何有效玩家行。 |
| 某回合 `player_tracks` 为空 | 回合输出前 | 该回合没有可序列化的玩家轨道。 |
| `rounds_out` 为空 | 函数结束前 | 没有任何有效回合。 |

因此，“无玩家轨道时不注册文件”的逻辑主要体现在：

1. `build_replay` 返回 `None`。
2. 外层包构建根据可选项决定是否放入 `replay.json`。
3. `build_duels`、`build_shots` 同样在结果为空时返回 `None`。

`merge.rs` 使用 `ReplayColumns.max_tick()`、`shift_ticks()` 与 `extend_from()`，确保多段 demo 合并时 tick 不重叠且不丢失字典。

```mermaid
sequenceDiagram
    participant Package as "package.rs"
    participant Replays as "streams::build_replay"
    participant Round as "rounds::RoundModel"
    participant Players as "events::PlayerDirectory"

    Package->>Replays: 传入 ReplayColumns、回合模型与玩家目录
    Replays->>Replays: 校验 is_empty()
    Replays->>Players: 为每行查找 player_index
    alt 没有有效玩家
        Replays-->>Package: None
    else 有有效玩家
        Replays->>Round: 获取冻结期与事件结束 tick
        Replots->>Replots: 生成 step 规则采样网格
        Replays->>Round: 查询每段投掷物所在回合
        Replays->>Replays: ffill/bfill、clamped 与 delta_encode
        Replays-->>Package: Some(ReplayOutput) 或 None
    end
```

**图表来源**
- [streams.rs:330-360](file://crates/cs2df/src/streams.rs#L330-L360)
- [streams.rs:362-410](file://crates/cs2df/src/streams.rs#L362-L410)
- [streams.rs:412-480](file://crates/cs2df/src/streams.rs#L412-L480)
- [package.rs:23-30](file://crates/cs2df/src/package.rs#L23-L30)

**本节来源**
- [streams.rs:330-410](file://crates/cs2df/src/streams.rs#L330-L410)
- [streams.rs:412-520](file://crates/cs2df/src/streams.rs#L412-L520)
- [streams.rs:522-566](file://crates/cs2df/src/streams.rs#L522-L566)
- [merge.rs:19-60](file://crates/cs2df/src/merge.rs#L19-L60)
- [merge.rs:115-145](file://crates/cs2df/src/merge.rs#L115-L145)
- [merge.rs:210-220](file://crates/cs2df/src/merge.rs#L210-L220)

## 数据结构总览

### Replay 系列输出

| 结构 | 职责 |
|---|---|
| `ReplayMeta` | 导出时的元数据：采样率、tick rate、坐标与角度缩放。 |
| `ReplayProjectile` | 单条投掷物轨迹，`x/y/z` 均做 delta 编码。 |
| `ReplayPlayerTrack` | 单玩家每帧序列。 |
| `ReplayRound` | 单个回合内的所有玩家与投射物。 |
| `ReplayOutput` | 顶层产物：元数据、武器字典、位置字典、回合数组。 |

### 辅助结构

| 结构 | 职责 |
|---|---|
| `FireRawRow` | 单次开火事件的原始行。 |
| `GrenadeTrajectoryRaw` | 投掷物轨迹原始点列。 |
| `DuelColumns` | 决斗窗口专用列容器。 |
| `DuelsOutput` | 决斗窗口的集合。 |
| `ShotsOutput` | 射击轨迹集合。 |

### Duel 与 Shot 的差异

| 对比维度 | Replay | Duels | Shots |
|---|---|---|---|
| 时间轴 | 规则采样网格 | 指定起止 tick 区间 | 事件 tick 列表 |
| 位置编码 | ffill/bfill 后差分 | ffill/bfill 后差分 | 未统一差分 |
| 朝向编码 | ffill/bfill 后差分 | ffill/bfill 后差分 | 未统一差分 |
| flags 来源 | `health`、`has_bomb`、`has_defuser`、`flags_extra` | 来自 `cols.flags` | 来自事件标志 |
| 字典 | `weapon_dict`、`place_dict` | 无 | 只有 `weapon_dict` |

**本节来源**
- [streams.rs:234-270](file://crates/cs2df/src/streams.rs#L234-L270)
- [streams.rs:272-293](file://crates/cs2df/src/streams.rs#L272-L293)
- [streams.rs:157-205](file://crates/cs2df/src/streams.rs#L157-L205)
- [streams.rs:568-609](file://crates/cs2df/src/streams.rs#L568-L609)
- [streams.rs:766-823](file://crates/cs2df/src/streams.rs#L766-L823)
- [streams.rs:825-845](file://crates/cs2df/src/streams.rs#L825-L845)

## 序列化字段与驼峰命名

所有导出结构都带有 `#[serde(rename_all = "camelCase")]`，因此 Rust 的 snake_case 字段会被转换成前端使用的 camelCase 字段。例如：

| Rust 字段 | JSON 字段 |
|---|---|
| `sample_rate` | `sampleRate` |
| `tickrate` | `tickrate` |
| `coord_scale` | `coordScale` |
| `angle_scale` | `angleScale` |
| `player_index` | `playerIndex` |
| `frame_count` | `frameCount` |
| `start_tick` | `startTick` |
| `round_number` | `roundNumber` |
| `thrower_index` | `throwerIndex` |

部分字段使用条件序列化：

| 条件 | 字段 |
|---|---|
| `None` 时跳过 | `ReplayPlayerTrack.ammo` |
| `None` 时跳过 | `DuelPlayerTrack.flags` |
| `None` 时跳过 | `ShotTrack.accuracy_penalty` |
| `None` 时跳过 | `ShotTrack.recoil_idx` |
| `None` 时跳过 | `ShotTrack.ammo` |
| `None` 时跳过 | `ShotTrack.flags` |

`ReplayOutput.meta` 中的 `sampleRate` 来源于 `(tickrate / step).max(1)`，可能与构造时传入的 `sample_rate` 不同。这是因为实际采样可能受限于回合窗口尺寸和最小步长。

**本节来源**
- [streams.rs:213-232](file://crates/cs2df/src/streams.rs#L213-L232)
- [streams.rs:234-270](file://crates/cs2df/src/streams.rs#L234-L270)
- [streams.rs:522-566](file://crates/cs2df/src/streams.rs#L522-L566)
- [streams.rs:568-609](file://crates/cs2df/src/streams.rs#L568-L609)
- [streams.rs:825-845](file://crates/cs2df/src/streams.rs#L825-L845)

## 调用链路说明

### 导出主流程

```mermaid
flowchart TD
    Entry["export_demo_merged_with_target"] --> Parse["parse_demo 或 merge"]
    Parse --> RoundBuild["build_rounds"]
    RoundBuild --> ReplayBuild["build_replay"]
    RoundBuild --> DuelsBuild["build_duels"]
    RoundBuild --> ShotsBuild["build_shots"]
    ReplayBuild --> Zip["写入 zip"]
    DuelsBuild --> Zip
    ShotsBuild --> Zip
```

**图表来源**
- [package.rs:136-220](file://crates/cs2df/src/package.rs#L136-L220)
- [package.rs:280-310](file://crates/cs2df/src/package.rs#L280-L310)

### 各构建函数的入口位置

| 函数 | 定义位置 | 主要调用方 |
|---|---|---|
| `build_replay` | [streams.rs:330](file://crates/cs2df/src/streams.rs#L330) | `package.rs` |
| `build_duels` | [streams.rs:614](file://crates/cs2df/src/streams.rs#L614) | `package.rs` |
| `build_shots` | [streams.rs:825](file://crates/cs2df/src/streams.rs#L825) | `package.rs` |
| `delta_encode` | [streams.rs:38](file://crates/cs2df/src/streams.rs#L38) | `build_replay`、`build_shots` |
| `StringDict::index` | [streams.rs:25](file://crates/cs2df/src/streams.rs#L25) | `build_replay`、`build_shots`、`push_inventory` 相关上游 |

### 多文件合并流程

`merge.rs` 展示了 replay 列的合并模式：

1. 取出各段的 `ReplayColumns.max_tick()`。
2. 把非首段的所有 tick 加上 `off`。
3. 按顺序把 `other.replay_cols` 追加到 `merged.replay_cols`。
4. 追加过程中自动重映射 `weapon_dict` 与 `place_dict`。

```mermaid
flowchart LR
    A["segment A"] --> Merge
    B["segment B"] --> TickShift["shift_ticks(off)"]
    TickShift --> Map["extend_from 重映射字典"]
    C["segment C"] --> TickShift
    Map --> Final["merged ReplayColumns"]
```

**图表来源**
- [merge.rs:19-60](file://crates/cs2df/src/merge.rs#L19-L60)
- [merge.rs:115-145](file://crates/cs2df/src/merge.rs#L115-L145)
- [merge.rs:210-220](file://crates/cs2df/src/merge.rs#L210-L220)

**本节来源**
- [package.rs:23-30](file://crates/cs2df/src/package.rs#L23-L30)
- [package.rs:280-310](file://crates/cs2df/src/package.rs#L280-L310)
- [streams.rs:38-47](file://crates/cs2df/src/streams.rs#L38-L47)
- [streams.rs:330-360](file://crates/cs2df/src/streams.rs#L330-L360)

## 常见问题与排查建议

### 问题一：采样率导致的 tick 稀疏

**现象**

回放帧数量远小于 demo 行数；相同回合在不同 `sample_rate` 下 `frameCount` 变化明显。

**原因**

`step = max(tickrate / sample_rate, 1)` 会把高 tickrate 的 demo 降采样到较少帧。当 `sample_rate` 远小于 `tickrate` 时，规则网格点变少，空档增大。

**排查建议**

1. 检查传入 `build_replay` 的 `tickrate` 和 `sample_rate`。
2. 确认 `ReplayMeta.sampleRate` 是否接近预期的 `(tickrate / step).max(1)`。
3. 缩小 `sample_rate` 以看到更稠密帧，或改用 duel/shot 的完整 tick 区间查看原始事件。
4. 若期望固定时间间隔回放，应基于 `tick_step` 与 `tickrate` 自行插值，而不是假设逐 tick。

**本节来源**
- [streams.rs:342-360](file://crates/cs2df/src/streams.rs#L342-L360)
- [streams.rs:412-440](file://crates/cs2df/src/streams.rs#L412-L440)

### 问题二：delta 解码错位

**现象**

播放开始后位置突然跳变；第一帧坐标正确，之后逐渐漂移；`ammo`、`flags` 或 `hp` 与预期不符。

**原因**

1. `delta_encode` 从第 0 项开始计算 `stored[0] = v[0] - 0`，而不是显式记录“原始首值”。解码时必须从偏移量 `0` 逐步累加。
2. 若前端误把 `stored[0]` 当作绝对位置且不再累计下一项，会造成逐项误差放大。
3. 若丢弃了某些帧，则后续帧的差分会失去参照。
4. `ReplayMeta.sampleRate` 与 `ReplayRound.tickStep` 决定解码帧到 tick 的对应关系，错配也会表现为视觉漂移。

**排查建议**

1. 保证帧数组长度与 `ReplayPlayerTrack` 中的各个向量长度一致。
2. 使用 `frameCount` 与 `tickStep` 计算帧对应的 tick。
3. 对 `x/y/z/yaw/pitch/money/equip_value` 类列使用顺序累加解码。
4. 对 `hp/armor/flash/flags/grenades` 等直接列不做差分。
5. 若发现整条序列偏移，优先检查 `ReplayMeta.sampleRate` 与 `tickStep`，而不是检查首帧绝对值。

**本节来源**
- [streams.rs:38-47](file://crates/cs2df/src/streams.rs#L38-L47)
- [streams.rs:534-566](file://crates/cs2df/src/streams.rs#L534-L566)
- [streams.rs:294-327](file://crates/cs2df/src/streams.rs#L294-L327)

### 问题三：位标志冲突或丢失

**现象**

`flags` 中只有 `ALIVE`，缺少 `HAS_BOMB`、`HAS_DEFUSE_KIT` 或其他额外状态。

**原因**

1. `HAS_BOMB` 与 `HAS_DEFUSE_KIT` 只有在 `alive == 1` 时才置位。
2. `flags_extra` 在非存活时被置为 `0`。
3. `FLAG_HAS_HELMET`、`FLAG_IS_SCOPED`、`FLAG_IS_WALKING`、`FLAG_IS_AIRBORNE`、`FLAG_IS_DUCKING`、`FLAG_IS_IN_RELOAD` 在 `build_replay` 的玩家标志合成中未直接写入，除非上游已把对应位合入 `flags_extra`。
4. `DuelPlayerTrack.flags` 在死亡时强制为 `0`。

**排查建议**

1. 检查上游是否把 `flags_extra` 中的对应比特写入。
2. 检查对应行是否存活。
3. 若只是回放分析，可先解码 `hp`，再结合 `flags` 低位判断。
4. 若新增自定义状态，应优先扩展 `flags_extra` 的聚合逻辑，并保持 `FLAG_*` 常量为不同 2 的幂。

**本节来源**
- [streams.rs:534-578](file://crates/cs2df/src/streams.rs#L534-L578)
- [streams.rs:713-738](file://crates/cs2df/src/streams.rs#L713-L738)
- [test-parser.ts:35-51](file://scripts/test-parser.ts#L35-L51)

### 问题四：武器或位置索引指向错误字典

**现象**

`weapon_dict` 长度变化后，旧文件的 `weapon_codes` 仍然能解码，但跨文件合并后的新文件出现名称错乱。

**原因**

`extend_from` 会基于 `other.weapon_dict.values` 的顺序生成映射表。如果未来有人对 `values` 进行中间插入或删除，而没有重建 `idx`，字典将不一致。

**排查建议**

1. 只在末尾追加新字符串。
2. 不要手动改写 `values` 的中部元素。
3. 合并多个 segment 后，验证 `weapon_dict.length`、`place_dict.length` 与对应 `codes` 最大值的关系。

**本节来源**
- [streams.rs:25-44](file://crates/cs2df/src/streams.rs#L25-L44)
- [streams.rs:114-145](file://crates/cs2df/src/streams.rs#L114-L145)

### 问题五：输出整体为空

**现象**

`replay.json` 未被生成，或顶层 `replay` 为 `null`。

**原因**

`build_replay` 在以下情况返回 `None`：

- 输入列为空。
- 没有玩家能被 `PlayerDirectory.idx` 识别。
- 回合网格为空。
- 所有玩家轨道都被丢弃。
- 最终没有任何回合。

**排查建议**

1. 检查 `steamids` 中的 SteamID64 是否在 `PlayerDirectory` 中。
2. 检查 `valid_sid64` 的范围过滤是否排除了过短或过长的 ID。
3. 检查回合模型是否提供有效的 `freeze_end_tick` 与 `event_end_tick`。
4. 检查 `sample_rate >= 1`，并在日志中确认 `ReplayRound.tick_step` 与 `frame_count`。

**本节来源**
- [streams.rs:330-360](file://crates/cs2df/src/streams.rs#L330-L360)
- [streams.rs:480-520](file://crates/cs2df/src/streams.rs#L480-L520)
- [streams.rs:522-566](file://crates/cs2df/src/streams.rs#L522-L566)
- [events.rs:156-162](file://crates/cs2df/src/events.rs#L156-L162)

## 性能特征与扩展建议

### 时间复杂度

| 操作 | 复杂度 | 说明 |
|---|---|---|
| `StringDict.index` | 平均 O(1) | 使用哈希表查找与末尾追加。 |
| `ReplayColumns.shift_ticks` | O(n) | 逐元素加法。 |
| `ReplayColumns.extend_from` | O(m + n + d) | m 为原列数，n 为 `other` 列数，d 为字典大小。 |
| `delta_encode` | O(n) | 一次线性扫描。 |
| `align_sorted_grid` | O(n + g) | n 为候选行，g 为目标网格长度。 |
| `build_replay` | O(N log N) | 主要消耗在排序与玩家分组。 |

### 空间特征

- 列式布局让 delta 编码、批量填充与序列化可以按列缓存局部访问。
- `string_dict` 只保留唯一字符串，适合高频出现的武器和地图位置名称。
- `option` 列减少空数据的分配压力，但仍占用指针或 tag slot；数值列如 `has_bomb`、`has_defuser` 使用 `bool` 而非 `Option`，进一步降低分支成本。
- `flags_extra` 使用紧凑 `i64` 位掩码，避免为少量布尔状态维护多列。

### 改进方向

1. 若需要支持更多玩家动作，可在 `flags_extra` 之外增加明确的标志列，避免把未知比特耦合进单一 `i64`。
2. 可在 `build_replay` 中提前剔除整段无效的 `steamids`，减少后续排序开销。
3. 可对 `grenades` 做空序列过滤，避免为没有投掷物的帧保留空向量。
4. 若下游消费大量 replay 数据，可为 `WeaponDict` 与 `PlaceDict` 提供只读快照，降低序列化前的浅拷贝压力。

**本节来源**
- [streams.rs:25-47](file://crates/cs2df/src/streams.rs#L25-L47)
- [streams.rs:98-145](file://crates/cs2df/src/streams.rs#L98-L145)
- [streams.rs:272-327](file://crates/cs2df/src/streams.rs#L272-L327)
- [streams.rs:330-410](file://crates/cs2df/src/streams.rs#L330-L410)