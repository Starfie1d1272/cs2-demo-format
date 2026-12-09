# 变体与列式存储模型（Variant/VarVec/PropColumn/Deltas）

<cite>
**本文档引用的文件**
- [variants.rs](file://crates/demoparser/src/second_pass/variants.rs)
- [decoder.rs](file://crates/demoparser/src/second_pass/decoder.rs)
- [collect_data.rs](file://crates/demoparser/src/second_pass/collect_data.rs)
- [parser_settings.rs](file://crates/demoparser/src/first_pass/parser_settings.rs)
- [maps.rs](file://crates/demoparser/src/maps.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [常见问题与陷阱](#常见问题与陷阱)
9. [结论](#结论)

## 引言

本文聚焦 second pass 中负责把 CS2 demo 的实体属性二进制流解码为**列式内存表**的核心数据结构与算法。它回答一个根本问题：一份庞大的网络消息，如何被压成"每一列是一个连续 `Vec`"的形式，以便后续按行快速重组为 DataFrame？

本文覆盖四个层面：
- **值层**：`Variant` 枚举——每个字段在解码后呈现的"单格值"。
- **列层**：`VarVec` 与 `PropColumn`——每列一种类型，行间严格对齐；提供 `push`、`extend_from`、`slice_to_new`。
- **索引层**：`StrDict`（字典编码字符串）与量化浮点映射 `QfMapper` / `QuantalizedFloat`。
- **流程层**：bitstream → `Decoder` → `Variant` → `PropColumn` 的完整链路，以及遇到未知基类型或超长数组时的错误策略。

说明：**`Deltas` 作为"delta 编码起止位置"的概念由 first pass 的 sendtables 解析阶段产生（用于描述增量块），本文档以 `variants.rs`、`decoder.rs`、`collect_data.rs`、`maps.rs`、`first_pass/parser_settings.rs` 中的真实实现为准进行说明**。如果某处名称与需求文本略有差异，以代码为准。

## 项目结构

second pass 的属性数据管线涉及以下关键源文件：

```mermaid
graph TB
    subgraph "二进制输入"
        Bitstream["demo bitstream"]
    end

    subgraph "解码层 decoder.rs"
        Decoder["enum Decoder<br/>decode()/skip_value()"]
        QfMapper["QfMapper<br/>延迟构建查表"]
        QuantizedFloat["QuantalizedFloat<br/>量化整数→浮点"]
        Tables["BASETYPE_DECODERS / BASETYPE_DECODERS2"]
    end

    subgraph "值层 variants.rs"
        Variant["enum Variant<br/>单格值"]
        VarVec["enum VarVec<br/>一列数据"]
        PropColumn["struct PropColumn<br/>元数据 + 列头"]
        StrDict["struct StrDict<br/>字典编码字符串"]
    end

    subgraph "收集层 collect_data.rs"
        CollectData["collect_entities()<br/>find_prop()<br/>push / push_str"]
    end

    subgraph "配置 first_pass/parser_settings.rs"
        Settings["FirstPassParser<br/>qf_mapper / qf_map_set"]
    end

    Bitstream --> Decoder
    Decoder --> Variant
    Decoder --> QfMapper
    Tables --> Decoder
    Variant --> VarVec
    VarVec --> PropColumn
    StrDict --> VarVec
    PropColumn --> CollectData
    QfMapper --> Settings
```

**图表来源**
- [decoder.rs:10-165](file://crates/demoparser/src/second_pass/decoder.rs#L10-L165)
- [variants.rs:13-45](file://crates/demoparser/src/second_pass/variants.rs#L13-L45)
- [variants.rs:88-145](file://crates/demoparser/src/second_pass/variants.rs#L88-L145)
- [variants.rs:146-215](file://crates/demoparser/src/second_pass/variants.rs#L146-L215)
- [collect_data.rs:60-150](file://crates/demoparser/src/second_pass/collect_data.rs#L60-L150)
- [maps.rs:84-170](file://crates/demoparser/src/maps.rs#L84-L170)
- [parser_settings.rs:64-75](file://crates/demoparser/src/first_pass/parser_settings.rs#L64-L75)

**节来源**
- [variants.rs:1-45](file://crates/demoparser/src/second_pass/variants.rs#L1-L45)
- [decoder.rs:10-165](file://crates/demoparser/src/second_pass/decoder.rs#L10-L165)
- [collect_data.rs:60-150](file://crates/demoparser/src/second_pass/collect_data.rs#L60-L150)
- [maps.rs:84-170](file://crates/demoparser/src/maps.rs#L84-L170)
- [parser_settings.rs:64-75](file://crates/demoparser/src/first_pass/parser_settings.rs#L64-L75)

## 核心组件

本节逐一定义三个核心类型及其关联数据结构。

### 1. `Variant` —— 单格值

`Variant` 是"某个属性在某行的取值"，即 SOA（按列组织）中的单格单元。所有变体均实现 `serde::Serialize`，因此可直接转为 JSON/Parquet 输出。

| 枚举变体 | 底层 Rust 类型 | 二进制大小与范围说明 | 语义 |
| --- | --- | --- | --- |
| `Bool` | `bool` | 1 bit | 布尔标志，如 `is_alive` |
| `U32` | `u32` | 32 bit，无符号 0..2³²−1 | 计数、ID、索引 |
| `I32` | `i32` | 32 bit，有符号 −2³¹..2³¹−1 | 坐标偏移、速度分量 |
| `F32` | `f32` | 32 bit，IEEE 754 | 坐标、浮点属性 |
| `U64` | `u64` | 64 bit，无符号 0..2⁶⁴−1 | 句柄、时间戳 |
| `String` | `String` | 可变长度（以 0 结尾） | 名字、武器名 |
| `VecXY` | `[f32; 2]` | 64 bit | 二维向量 |
| `VecXYZ` | `[f32; 3]` | 96 bit | 三维向量 |
| `StringVec` | `Vec<String>` | 每个元素定长 string | 固定长度字符串数组 |
| `U32Vec` | `Vec<u32>` | 每元素 32 bit | 32 位整型数组 |
| `U64Vec` | `Vec<u64>` | 每元素 64 bit | 64 位整型数组 |
| `Stickers` | `Vec<Sticker>` | 复合 | 贴面信息 |
| `InputHistory` | `Vec<InputHistory>` | 复合 | 输入历史 |
| `UserCmdSubtickMoves` | `Vec<UserCmdSubtickMove>` | 复合 | 子步移动 |
| `List` | `Vec<Variant>` | 多态数组 | 任意类型数组，如 `CInferno.m_firePositions` |
| `Bytes` | `Vec<u8>` | 每字节 8 bit | 原始 uint8 数组，如 `CSmokeGrenadeProjectile.m_VoxelFrameData` |

其中 `color32`、`int8/16/32`、`uint8/16/32` 等在解码表里分别映射到 `UnsignedDecoder` 或 `SignedDecoder`，最终归一到 `U32`/`I32` 等基础 `Variant` 变体上，因此它们不拥有独立变体，而是以对应整型变体存在。

**节来源**
- [variants.rs:13-45](file://crates/demoparser/src/second_pass/variants.rs#L13-L45)

### 2. `VarVec<T>` —— 一列纯数据

`VarVec` 是所有具体列类型的联合封装。每个分支持有一个 `Vec<Option<T>>`（可选数组），即**每个槽可以是 `None`**，表示该行该属性缺失。

| `VarVec` 分支 | 内部存储 | 每行含义 |
| --- | --- | --- |
| `Bool` / `I32` / `F32` / `U32` / `U64` | `Vec<Option<T>>` | 标量可选值 |
| `String` | `Vec<Option<String>>` | 普通字符串列 |
| `StringVec` | `Vec<Vec<String>>` | 行 → 字符串数组 |
| `U32Vec` / `U64Vec` | `Vec<Vec<T>>` | 行 → 整型数组 |
| `XYVec` / `XYZVec` | `Vec<Option<[f32; 2/3]>>` | 向量可选值 |
| `Stickers` | `Vec<Vec<Sticker>>` | 行 → 贴面数组 |
| `InputHistory` | `Vec<Vec<InputHistory>>` | 行 → 历史数组 |
| `UserCmdSubtickMoves` | `Vec<Vec<UserCmdSubtickMove>>` | 行 → 子步移动数组 |
| `List` | `Vec<Vec<Variant>>` | 行 → 多态数组 |
| `Bytes` | `Vec<Vec<u8>>` | 行 → 原始字节数组 |
| `StrDict` | 见下节 | 字典编码字符串列 |

关键点：**同一列的所有行共享同一 `Vec` 容器**，因此 `len()` 直接返回 `b.len()`，保证行号 = 索引，这是 `extend_from` 能够无复制追加的前提。

**节来源**
- [variants.rs:88-145](file://crates/demoparser/src/second_pass/variants.rs#L88-L145)
- [variants.rs:520-650](file://crates/demoparser/src/second_pass/variants.rs#L520-L650)

### 3. `PropColumn` —— 带元数据的列

`PropColumn` 承载列的"标题"与"数据"两件事：

- `data: Option<VarVec>` —— 实际列内容（若整列为空则为 `None`）。
- `num_nones: usize` —— 尚未确定具体类型时累积的 `None` 数量（延迟类型初始化）。

主要方法：
- `new()` —— 构造空列。
- `new_str_dict()` —— 构造字典编码的空字符串列。
- `push(item)` —— 追加一行；当 `data` 未确定类型时根据首个非 `None` 项创建 `VarVec`，并把之前的 `num_nones` 补齐为 `None`。
- `push_str(s: Option<&str>)` —— 字符串专用入口；优先写入字典列，避免重复分配。
- `get_type(&Option<VarVec>) -> Option<u32>` —— 把具体 `VarVec` 分支映射为 0..16 的整数 ID。
- `resolve_vec_type(v_type)` —— 用类型 ID 实例化 `VarVec`，并补齐之前累积的 `num_nones`。
- `len()` —— 返回行数。
- `extend_from(other)` —— 将另一列追加到尾部（合并 chunk 的核心）。
- `slice_to_new(indicies)` —— 按行索引集合选出若干行组成新列。

`PropColumn` 实现了自定义 `PartialEq`：`VarVec::StrDict` 与 `VarVec::String` 被视为相等（只要编码码值序列一致），这允许两种存储形式互换比较。

**节来源**
- [variants.rs:146-186](file://crates/demoparser/src/second_pass/variants.rs#L146-L186)
- [variants.rs:187-520](file://crates/demoparser/src/second_pass/variants.rs#L187-L520)
- [variants.rs:520-650](file://crates/demoparser/src/second_pass/variants.rs#L520-L650)

### 4. `StrDict` —— 字典编码字符串列

`StrDict` 把"频繁重复出现的短串"（如玩家名、类型名）压缩为 **code + 去重值表**：

- `codes: Vec<u32>` —— 每行对应的码值；`NONE == u32::MAX` 表示缺省。
- `values: Vec<String>` —— 去重后的真实字符串表。
- `index: AHashMap<String, u32>` —— 字符串到码值的反向查找表。

行为：
- `code_of(s)` —— 已见则返回已有码值，否则追加到 `values` 并记录 index。
- `push_str(s)` / `push_none()` —— 仅向 `codes` 追加。
- `get(row)` —— 通过 `codes[row]` 从 `values` 取回字符串。
- `append(&other)` —— 合并另一个表，并重映射其码值为本表的码值。
- `slice_to_new(rows)` —— 对 `codes` 做行选择，`values` 与 `index` 原样克隆共享。

**节来源**
- [variants.rs:146-186](file://crates/demoparser/src/second_pass/variants.rs#L146-L186)

### 5. `QfMapper` 与 `QuantalizedFloat` —— 量化浮点数映射

**为什么需要量化？** 某些属性使用远小于 32 bit 的整型区间表达浮点（例如只用到 15 bit），协议会把浮点范围 `[low, high]` 映射到整数格点上，从而节省带宽。

`QuantalizedFloat` 保存一次量化方案的参数：

| 字段 | 含义 |
| --- | --- |
| `low` / `high` | 取值区间两端 |
| `high_low_mul` | 区间宽度到整数范围的缩放系数 |
| `dec_mul` | 反量化乘数 `1/(steps-1)` |
| `offset` | 向下/向上舍入的偏移 |
| `bit_count` | 每值有效位数 |
| `flags` | `QFF_ROUNDDOWN`、`QFF_ROUNDUP`、`QFF_ENCODE_ZERO`、`QFF_ENCODE_INTEGERS` 等标志 |
| `no_scale` | `bit_count >= 32` 时退化为普通 float 路径 |

构造函数 `new(bitcount, flags, low_value, high_value)`：
1. 若 `bitcount == 0 || >= 32` → 标记 `no_scale = true`，`bit_count = 32`。
2. 计算 `validate_flags()` 修正冲突标志（如零区间的舍入标志）。
3. `assign_multipliers(steps)` 计算 `high_low_mul` 与 `dec_mul`；当浮点溢出时尝试用 `[0.9999, 0.99, ...]` 衰减因子降频。
4. 对 `QFF_ENCODE_INTEGERS` 特殊处理，可能增大 `bit_count` 以保证能覆盖整个整数范围。
5. 末尾再次校验并清除可消除的标志。

`QfMapper` 就是 `idx → QuantalizedFloat` 的 `AHashMap<u32, QuantalizedFloat>`，并在 `FirstPassParser.qf_mapper` 中持久化，配合 `qf_map_set` 标志表示是否已填充。

`fixed_bits()` 与 `skip()` 的意义：跳过量化值时无需重建 `f32`，只做位读取，这对全量 scan（不计具体数值）非常关键。

**节来源**
- [decoder.rs:37-40](file://crates/demoparser/src/second_pass/decoder.rs#L37-L40)
- [decoder.rs:390-680](file://crates/demoparser/src/second_pass/decoder.rs#L390-L680)
- [parser_settings.rs:64-75](file://crates/demoparser/src/first_pass/parser_settings.rs#L64-L75)

### 6. `Deltas` —— delta 编码位置

delta 编码把"相对上一帧的差值"单独编成增量块。相关位置信息由 first pass 的 sendtables 解析阶段收集，并在 `first_pass/parser_settings.rs` 的 `qf_mapper` 与 `qf_map_set` 等状态中体现。二者的协作约定是：**增量块的数据按"全局单调递增的行编号"追加到现有列尾**，这正是 `extend_from` 可以安全地 `extend_from_slice`、而无需复制行数据的理由（详见第 5 节与第 8 节）。

**节来源**
- [parser_settings.rs:64-75](file://crates/demoparser/src/first_pass/parser_settings.rs#L64-L75)
- [parser_settings.rs:118-125](file://crates/demoparser/src/first_pass/parser_settings.rs#L118-L125)

## 架构总览

下面的时序图展示从二进制流到列式存储的端到端链路。

```mermaid
sequenceDiagram
    participant Reader as "Bitreader (first_pass/read_bits)"
    participant Dec as "Decoder.decode()"
    participant Map as "QfMapper.quantized map"
    participant V as "Variant"
    participant Col as "PropColumn"

    loop 每条属性
        Reader->>Dec: decode(decoder, qf_map)
        alt 量化浮点
            Dec->>Map: get(qf_idx)
            Map-->>Dec: Some(QuantalizedFloat)
            Dec->>Dec: qf.decode() → f32
        else 其他类型
            Dec->>Reader: read_varint/read_nbits/read_string
            Reader-->>Dec: raw value
        end
        Dec-->>V: 构造 Variant
        V-->>Col: push(val)
        Col->>Col: 若 data=None 则 resolve_vec_type
        Col->>Col: var_vec.push_variant(val)
    end
```

**图表来源**
- [decoder.rs:30-165](file://crates/demoparser/src/second_pass/decoder.rs#L30-L165)
- [decoder.rs:390-680](file://crates/demoparser/src/second_pass/decoder.rs#L390-L680)
- [variants.rs:520-650](file://crates/demoparser/src/second_pass/variants.rs#L520-L650)
- [collect_data.rs:100-150](file://crates/demoparser/src/second_pass/collect_data.rs#L100-L150)

## 关键组件详解

### `Variant` 的枚举变体与二进制语义

`Variant` 本身是解码阶段的中间产物，最终会被归并进 `PropColumn`。对于协议基类型，注意两点映射规则：

1. **整型族统一归约**：`int8/16/32` → `SignedDecoder` → `Variant::I32`；`uint8/16/32` → `UnsignedDecoder` → `Variant::U32`；`color32` → `UnsignedDecoder` → `Variant::U32`。因此协议里的 `"int16"`、`"uint32"` 等不会在 `Variant` 上保留比特宽度信息，仅在 decode 路径上影响解析函数。
2. **向量族**：`vector2d` 走 `VectorNoscaleDecoder` → `Variant::VecXYZ`（内部 3 分量，未使用的分量为 0）；`float32` 走 `NoscaleDecoder` → `Variant::F32`；`charstring` 走 `StringDecoder` → `Variant::String`。

`Quaternion`、`CTransform`、`GameTime_t` 等均映射到 `NoscaleDecoder`（原始 32 bit 小端浮点）；`CEntityIndex`、`HSequence`、`MoveType_t` 等映射到 `Unsigned64Decoder`。

**节来源**
- [maps.rs:84-170](file://crates/demoparser/src/maps.rs#L84-L170)
- [decoder.rs:30-75](file://crates/demoparser/src/second_pass/decoder.rs#L30-L75)
- [variants.rs:13-45](file://crates/demoparser/src/second_pass/variants.rs#L13-L45)

### `VarVec` 的列维护语义

`VarVec::new(item)` 从首行 `Variant` 推导列类型，构造空的 `Vec<T>`。`push_variant(item)` 再把新值投递到匹配的分支；若类型不匹配则静默忽略（调用方必须保证类型一致），这也是"列内类型单一"这一契约的守卫。

`push_none()` 为每种分支注入合适的空值：标量分支写 `None`，数组/向量分支写 `vec![]`。

`extend_from` 的要点：先判断 `self.data` 是否为 `None`。若是 `None`，则调 `resolve_vec_type(get_type(&other.data))` 确定自身类型，再递归进入分支逻辑。分支逻辑中：
- 类型相同（同为 `Xxx(Vec<Option<_>>)`）→ `v.extend_from_slice(&v_other)`；
- `other.data == None` → 补 `other.num_nones` 个 `None`（或 `vec![]`）；
- 其余情况为空操作。

`StrDict` 与 `String` 混拼时，`extend_from` 会把 `String` 的每一行 `Some(x)` 转成 `d.push_str(x)`、`None` 转成 `d.push_none()`。

**节来源**
- [variants.rs:115-145](file://crates/demoparser/src/second_pass/variants.rs#L115-L145)
- [variants.rs:187-520](file://crates/demoparser/src/second_pass/variants.rs#L187-L520)

### `PropColumn::slice_to_new` 的切片语义

`slice_to_new(indicies: &[usize])` 接受一组**行号**，产出新的 `PropColumn`：

- 对每个分支，遍历 `indicies`，通过 `b[*x]` 取出目标行的值并放入新 `Vec`。
- 对 `StrDict` 委托 `StrDict::slice_to_new`，重新排列 `codes`，`values` 与 `index` 共享（不复制字符串）。
- 若 `self.data == None`（整列空白），返回 `PropColumn { data: None, num_nones: indicies.len() }`，保持"空白列"语义。

**为什么要求目标 `PropColumn` 已预分配且行计数正确？**  
因为实现直接执行 `b[*x]`，索引越界会 panic；并且**不检查 `indicies` 是否小于 `len()`**。这意味着调用方必须在切片前确保：
1. `indicies` 全部 `< self.len()`；
2. `indicies` 的个数等于期望输出行数；
3. 输出的目标列已预留空间（或在本次调用后立即消费，而不是继续 extend_from）。

**节来源**
- [variants.rs:188-215](file://crates/demoparser/src/second_pass/variants.rs#L188-L215)
- [variants.rs:134-145](file://crates/demoparser/src/second_pass/variants.rs#L134-L145)

### 合并不同 chunk：为什么只需 `extend_from` 无需复制行

合并（merge）发生在"全数据包 + 增量包"的场景：全数据包写出完整列，增量包只写变化的行。由于行号是**全局连续单调递增**的，增量块的数据天然落在已有列的尾部，因此：

- `extend_from_slice` 直接把增量数据接到 `Vec` 末尾，无需拷贝既有数据；
- 不需要做任何行列索引重排（行号已对齐）；
- 只对 `num_nones` 路径做空值补齐。

这与 `slice_to_new` 的"按任意索引集合挑选行"形成对比——后者是 O(k) 随机访问+O(k) 分配，用于跨 chunk 的重排筛选。

```mermaid
flowchart TD
    Start(["extend_from(other)"]) --> CheckSelf{"self.data is None?"}
    CheckSelf -->|是| Resolve["resolve_vec_type(get_type(other.data))"]
    CheckSelf -->|否| MatchBranch["按 VarVec 分支匹配"]
    Resolve --> MatchBranch
    MatchBranch --> SameType{"分支类型相同?"}
    SameType -->|是| ExtendSlice["extend_from_slice(others)"]
    SameType -->|否| MatchOther{"other.data == None?"}
    MatchOther -->|是| FillNones["补 num_nones 个 None/empty"]
    MatchOther -->|否| Skip["_ 空操作_"]
    ExtendSlice --> End(["done"])
    FillNones --> End
    Skip --> End
```

**图表来源**
- [variants.rs:187-520](file://crates/demoparser/src/second_pass/variants.rs#L187-L520)

**节来源**
- [variants.rs:187-520](file://crates/demoparser/src/second_pass/variants.rs#L187-L520)

### 解码树：`BASETYPE_DECODERS` / `BASETYPE_DECODERS2`

两张静态 `phf::Map` 把"协议字符串基类型名"映射到运行时 `Decoder` 枚举。

**`BASETYPE_DECODERS`**（sendtables 主表，含大量 engine 类型）：

| 字符串键 | 映射到的 `Decoder` | 产出 `Variant` |
| --- | --- | --- |
| `bool` | `BooleanDecoder` | `Variant::Bool` |
| `char` / `CUtlString` / `CGlobalSymbol` | `StringDecoder` | `Variant::String` |
| `int8`/`int16`/`int32`/`int64` | `SignedDecoder` | `Variant::I32` |
| `uint8`/`uint16`/`uint32` | `UnsignedDecoder` | `Variant::U32` |
| `color32` / `Color` | `UnsignedDecoder` | `Variant::U32` |
| `CUtlBinaryBlock` | `BinaryBlockDecoder` | `Variant::String` |
| `Quaternion` / `CTransform` / `GameTime_t` | `NoscaleDecoder` | `Variant::F32` |
| `HSequence` / `CEntityIndex` / `MoveType_t` / 大量 `_t` 枚举 | `Unsigned64Decoder` | `Variant::U64` |
| `CBodyComponent` / `CPhysicsComponent` / `CRenderComponent` | `ComponentDecoder` | `Variant::Bool` |

**`BASETYPE_DECODERS2`**（较精简的补充表）：

| 字符串键 | 映射到的 `Decoder` | 产出 `Variant` |
| --- | --- | --- |
| `bool` | `BooleanDecoder` | `Variant::Bool` |
| `int8~int64` / `uint8~uint32` | `SignedDecoder` / `UnsignedDecoder` | `Variant::I32` / `Variant::U32` |
| `char` / `CUtlString` / `CUtlStringToken` / `CUtlSymbolLarge` | `StringDecoder` | `Variant::String` |
| `CHandle` / `CEntityHandle` / `CGameSceneNodeHandle` / `CStrongHandle` / `Color` / `color32` | `UnsignedDecoder` | `Variant::U32` |
| `HSequence` | `Unsigned64Decoder` | `Variant::U64` |
| `GameTime_t` | `NoscaleDecoder` | `Variant::F32` |
| `gamerulesmode_fix` | `GameModeRulesDecoder` | `Variant::Bool` |

**查询失败的回退策略**：

- `read_prop` 在两个表都找不到对应键时返回错误（`PropCollectionError`），而不是静默截断；
- 在 `Decoder::decode` 中，`QuantalizedFloatDecoder(idx)` 若 `qf_map.map.get(&idx)` 为 `None`，也返回 `DemoParserError::MalformedMessage`；
- `skip_value` 同样在量化表缺失时返回 `MalformedMessage`。

这使得"未知基类型"或"量化参数未注册"这类问题以**明确错误**暴露，便于定位协议版本漂移或新增类型。

**节来源**
- [maps.rs:84-170](file://crates/demoparser/src/maps.rs#L84-L170)
- [decoder.rs:30-165](file://crates/demoparser/src/second_pass/decoder.rs#L30-L165)
- [collect_data.rs:100-200](file://crates/demoparser/src/second_pass/collect_data.rs#L100-L200)

### 量化浮点数换算与精度影响

量化换算公式：

- **编码**：`quantize(val)` 先将 `val` 钳制到 `[low, high]`，再 `(val - low) * high_low_mul` 得到整数格点，最后反量化回浮点。
- **解码**：`decode()` 按 `flags` 顺序读前导标志位（DOWN/UP/ZERO 三选一），剩余 `bit_count` 位再线性插值：`low + (high - low) * bits * dec_mul`。

精度损失：
- 有限位宽导致**区间内任意实数被离散化为 `2^bit_count - 1` 个可用级别**；
- `no_scale` 路径（`bit_count >= 32`）不做量化，等价原始 float；
- `QFF_ENCODE_INTEGERS` 会把 `bit_count` 自动拉大到刚好容纳整数范围，此时小数部分可能被吞掉；
- `validate_flags` 对 `low == 0 && ROUNDUP`、`high == 0 && ROUDNDOWN` 等组合做标志清理，避免自相矛盾。

因此量化浮点**不可用于需要高精度**的场景（例如需要精确相等比较的值）；用于物理坐标、进度比例等近似值则代价很小。

**节来源**
- [decoder.rs:390-680](file://crates/demoparser/src/second_pass/decoder.rs#L390-L680)
- [decoder.rs:30-165](file://crates/demoparser/src/second_pass/decoder.rs#L30-L165)

### 结合 `collect_data.rs` 的属性收集流程

`collect_entities()` 是整个数据收集的入口：

1. 先做 tick 过滤（`wanted_ticks`）与事件开关（`wanted_events`、`parse_weapons`、`parse_projectiles`）决定短路路径。
2. 遍历每个玩家，逐个 `prop_info` 查找属性：
   - `PropType::Name` / `Steamid` / `Tick` 走专用工厂函数；
   - `PropType::Player` 从实体属性表取；
   - `PropType::Team` 走队名属性；
   - `PropType::Custom` 走自定义逻辑（血量、生命、武器信息等）。
3. 拿到 `Variant` 后写入 `PropColumn`：
   - `output.prop_id.entry(id).or_insert_with(PropColumn::new).push(val)`（默认 `order_by_steamid == false`）；
   - 若值是 `String` 且走 `df_per_player` 路径，则优先 `push_str(s)` 复用字典列；
   - `order_by_steamid == true` 时按 `player_steamid` 桶写入 `df_per_player`。
4. 收集结束后按需更新速度历史（`update_velocity_history`），注释明确指出：**在 `find_prop` 算速度时 steamid 列还差一行，所以速度永远是"前两行之差"**，这一不变量被刻意保留。

`find_prop_str()` 是字符串的快速通路：若属性是 `name` / `player` / `controller`，直接从 `PlayerMetaData` 或实体 props 里借出 `&str`，避免分配，再交给 `push_str` 决定是否进入字典列。

`find_prop()` 的错误传播：任何一步 `Err(e)` 都会让 `collect_entities` 直接 `return`（即**该 tick 该 player 的属性行被整体丢弃**），而非静默填默认值。这保证了"遇到未知基类型时上报而不是静默截断"。

```mermaid
flowchart TD
    Start(["collect_entities"]) --> Filter{"tick 过滤 / 事件开关"}
    Filter -->|跳过| End(["退出"])
    Filter -->|继续| LoopEnt["遍历每个 entity_id"]
    LoopEnt --> LoopProp["遍历每个 prop_info"]
    LoopProp --> Find{"find_prop()"}
    Find -->|Ok| Push{"写入 PropColumn"}
    Find -->|Err| Drop["丢弃该行，提前 return"]
    Push --> NextProp["下一个 prop"]
    NextProp --> LoopProp
    LoopProp --> AfterLoop["收集完毕"]
    AfterLoop --> UpdateVel{"needs_velocity?"}
    UpdateVel -->|是| Vel["update_velocity_history()"]
    UpdateVel -->|否| End
    Vel --> End
```

**图表来源**
- [collect_data.rs:60-150](file://crates/demoparser/src/second_pass/collect_data.rs#L60-L150)
- [collect_data.rs:200-350](file://crates/demoparser/src/second_pass/collect_data.rs#L200-L350)

**节来源**
- [collect_data.rs:60-200](file://crates/demoparser/src/second_pass/collect_data.rs#L60-L200)

### 典型数据样例：一行混合属性的内存视图

假设某实体的一行包含：`team`（`uint32`）、`health`（`float32`）、`position`（`vector2d`）、`name`（`charstring`）。

**bitstream 侧**（示意）：
- `team` → `unsigned int` 变长编码；
- `health` → `noscale` 32 bit；
- `position.x` / `position.y` → `vector noscale`（各 32 bit）；
- `name` → 以 0 结尾的字符序列。

**解码后 `Variant` 序列**：
`Variant::U32(team)`, `Variant::F32(health)`, `Variant::VecXYZ([x,y,0.0])`, `Variant::String(name)`。

**写入 `PropColumn` 后的形态**（假设第一行就有值，`data` 立即确定类型）：

| 列 ID | `data` 分支 | 行 0 值 | 行 1 值 | 备注 |
| --- | --- | --- | --- | --- |
| team | `VarVec::U32(vec![Some(2), None, ...])` | `Some(2)` | `None` | `none` 表示该行该属性缺失 |
| health | `VarVec::F32(vec![Some(100.0), None, ...])` | `Some(100.0)` | `None` | — |
| position | `VarVec::XYZVec(vec![Some([x,y,0]), None, ...])` | `Some([x,y,0])` | `None` | vector2d 归入 XYZ 分支 |
| name | `VarVec::StrDict { codes:[0, NONE,...], values:["Player","..."], index:... }` | code=0 | NONE | 首次写入非空字符串时由 `push_str(None)` 触发字典列建立 |

**关于字典列的延迟初始化**：`PropColumn::push_str` 在 `data == None && s.is_some()` 时会：
1. 新建 `StrDict`；
2. 把之前累积的 `num_nones` 全部写成 `push_none()`；
3. 清零 `num_nones`；
4. 写入当前字符串；
5. 把 `data` 设为 `StrDict`。

这解释了为什么**第一行就写 `None` 的列也能正常工作**——`num_nones` 记录了"空白前置"的数量，类型确定后再一次性补齐。

**节来源**
- [variants.rs:520-650](file://crates/demoparser/src/second_pass/variants.rs#L520-L650)
- [variants.rs:187-215](file://crates/demoparser/src/second_pass/variants.rs#L187-L215)

## 依赖关系分析

```mermaid
graph LR
    Variants["variants.rs<br/>Variant / VarVec / PropColumn / StrDict"]
    Decoder["decoder.rs<br/>Decoder / QfMapper / QuantalizedFloat"]
    Maps["maps.rs<br/>BASETYPE_DECODERS / BASETYPE_DECODERS2"]
    Collect["collect_data.rs<br/>collect_entities / find_prop"]
    ParserSettings["first_pass/parser_settings.rs<br/>qf_mapper / qf_map_set"]

    Decoder --> Variants
    Decoder --> Maps
    Collect --> Variants
    Collect --> Maps
    Variants --> ParserSettings
    ParserSettings --> Decoder
```

- `decoder.rs` 依赖 `first_pass/read_bits` 的 `Bitreader` 与 `DemoParserError`，依赖 `variants::Variant`。
- `maps.rs` 的两张表被 `first_pass/sendtables.rs` 消费（解析 sendtables 时查表构建字段解码器），同时 `second_pass/collect_data.rs` 间接依赖（通过属性 ID 到字段名的映射）。
- `variants.rs` 仅依赖 `first_pass/prop_controller::PropInfo` 和 `second_pass/collect_data::ProjectileRecord`，几乎不反向依赖 second_pass 的其他模块，保持了值层的独立性。
- `first_pass/parser_settings.rs` 持有 `qf_mapper: QfMapper` 与 `qf_map_set: bool`，贯穿 first pass → second pass 的生命周期。

**节来源**
- [variants.rs:1-2](file://crates/demoparser/src/second_pass/variants.rs#L1-L2)
- [decoder.rs:1-3](file://crates/demoparser/src/second_pass/decoder.rs#L1-L3)
- [collect_data.rs:1-20](file://crates/demoparser/src/second_pass/collect_data.rs#L1-L20)
- [parser_settings.rs:64-75](file://crates/demoparser/src/first_pass/parser_settings.rs#L64-L75)

## 性能考量

1. **列式存储带来缓存友好访问**：同列数据连续存放，序列化（`soa_to_aos` / `Serialize for OutputSerdeHelperStruct`）按列扫描，避免跨引用跳转。
2. **字符串零拷贝**：`StrDict` 的 `values` 只存一份，`codes` 存码；`slice_to_new` 只克隆 `codes`，`values` 与 `index` 原样复用。
3. **`extend_from` 零拷贝追加**：`extend_from_slice` 直接搬移 `Vec` 尾段，无额外分配。
4. **`skip_value` 免分配跳过**：对量化浮点与字符串只移动位指针，不调用 `decode`，适合全量探测场景。
5. **`fixed_bits` 常量折叠**：对 `NoscaleDecoder`、`Fixed8*`、`BooleanDecoder` 等返回固定位宽，可用于批量读写优化。
6. **`push` 的延迟类型选择**：`num_nones` 机制避免为"前面全缺失"的列提前分配容量，直到首个非空值出现。

[本节为通用性能建议，不直接分析具体源码行]

## 常见问题与陷阱

| 问题 | 根因 | 表现 | 处置 |
| --- | --- | --- | --- |
| 列长度不匹配导致 panic | `slice_to_new` 直接 `b[*x]` | 索引越界 panic | 切片前校验 `indicies.all(|i| i < self.len())`，并保证输出行列数预期一致 |
| delta 索引越界 | 增量块行号未按全局单调顺序追加 | panic 或错位 | 使用 `extend_from` 追加，不要手写索引拼接 |
| 量化浮点精度损失 | `bit_count` 有限，值被离散化 | 比较相等失败 | 避免对量化属性做精确比较；需要高精度时使用 `no_scale` 类型 |
| 量化表缺失导致报 `MalformedMessage` | `qf_map.map.get(&idx)` 为 `None` | `Decoder::decode` / `skip_value` 报错 | 确认 `qf_mapper` 已由 first pass 填充（`qf_map_set`） |
| 未知基类型静默丢失 | 未在 `BASETYPE_DECODERS`/`BASETYPE_DECODERS2` 添加映射 | 解码返回 `Err`，整行丢弃 | 同时在两张表中添加双向映射；若该类型已在表中但产出不符合预期，检查 `Decoder` 分支是否漏写 |
| 向量属性被截断为最后一项 | `vector_props_as_lists` 未开启 | 只拿到末元素 | 在 settings 中开启，或使用 `Variant::List` / `Bytes` 分支读取整段 |

### 新增基类型的 checklist

1. 在 `maps.rs` 的 `BASETYPE_DECODERS` 与 `BASETYPE_DECODERS2` 中都加入条目（即使两条映射到同一 `Decoder`，也需保持一致）；
2. 若新类型属于量化浮点，确认 `qf_mapper` 的 key 能命中（`qf_map_set` 为真且 key 存在于 map）；
3. 若在 `Decoder::decode` 中新增分支，记得同步更新 `fixed_bits` 与 `skip_value`；
4. 若新类型要落到 `PropColumn`，确认 `VarVec` 分支与 `PropColumn::get_type` / `resolve_vec_type` / `push_variant` / `push_none` / `len` / `extend_from` 全部对称维护；
5. 如需参与 `soa_to_aos` 与 `Serialize for OutputSerdeHelperStruct`，也要补上对应分支，否则序列化结果会丢失该列。

[本节为通用排查指引，不直接分析具体源码行]

## 结论

second pass 的属性编码体系围绕三个设计目标展开：

- **解耦值与列**：`Variant` 只承载"格子值"，`VarVec`/`PropColumn` 承载"列与元数据"，两者通过 `push_variant` / `push` 单向连接，类型决策推迟到首个非空值出现时完成。
- **列式内存**：每列一个 `Vec`，行号即索引，使 `extend_from` 能在增量场景下零拷贝追加，让 `slice_to_new` 以最小开销做行重组。
- **失败即报告**：未知基类型与量化表缺失直接返回 `DemoParserError::MalformedMessage`，保证不会静默截断数据，便于定位协议版本漂移。

理解这套模型后，阅读演示文件时就能把"二进制片段 → 协议基类型 → `Variant` → `PropColumn` 一行"这条链路完全打通，并为扩展新属性、新量化方案提供清晰的切入位置。

[本节为总结性内容，不直接分析具体源码行]