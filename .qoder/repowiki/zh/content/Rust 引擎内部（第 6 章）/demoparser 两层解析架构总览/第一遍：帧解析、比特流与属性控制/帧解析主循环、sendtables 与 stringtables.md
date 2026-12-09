# 帧解析主循环、sendtables 与 stringtables

<cite>
**本文档引用的文件**   
- [parser.rs](file://crates/demoparser/src/first_pass/parser.rs)
- [frameparser.rs](file://crates/demoparser/src/first_pass/frameparser.rs)
- [read_bits.rs](file://crates/demoparser/src/first_pass/read_bits.rs)
- [sendtables.rs](file://crates/demoparser/src/first_pass/sendtables.rs)
- [stringtables.rs](file://crates/demoparser/src/first_pass/stringtables.rs)
- [fallbackbytes.rs](file://crates/demoparser/src/first_pass/fallbackbytes.rs)
- [parse_demo.rs](file://crates/demoparser/src/parse_demo.rs)
</cite>

## 目录

1. [文档目标与范围](#文档目标与范围)
2. [关键导出类型契约](#关键导出类型契约)
3. [头部快速路径 parse_header_only](#头部快速路径-parse_header_only)
4. [parse_demo 主循环](#parse_demo-主循环)
5. [read_frame 与位域读写语义](#read_frame-与位域读写语义)
6. [Bitreader 64-bit 缓存实现细节](#bitreader-64-bit-缓存实现细节)
7. [frameparser 分派顺序与 fullpacket_offsets 收集逻辑](#frameparser-分派顺序与-fullpacket_offsets-收集逻辑)
8. [sendtables 注册机制](#sendtables-注册机制)
9. [stringtables 玩家信息收集](#stringtables-玩家信息收集)
10. [fallbackbytes 旧格式回退处理](#fallbackbytes-旧格式回退处理)
11. [parse_sendtable → create_fields → prop_controller.set_custom_propinfos 串联时序](#parse_sendtable--create_fields---prop_controllerset_custom_propinfos-串联时序)
12. [create_first_pass_output 输出组装与 first_pass ↔ second_pass 接口契约](#create_first_pass_output-输出组装与-first_pass--second_pass-接口契约)
13. [故障排查](#故障排查)
14. [性能说明](#性能说明)
15. [结论](#结论)

### 文档目标与范围

本文件聚焦 `first_pass` 层对 DEM 文件的逐帧扫描，以及它与 `second_pass` 之间的数据交接。需要覆盖的范围包括：

- 四个导出类型的字段契约：`Frame`、`ParserThreadInput`、`ClassInfoThreadResult`、`FirstPassOutput<'a>`。
- `FirstPassParser::parse_header_only` 的快速路径。
- `FirstPassParser::parse_demo` 的主循环与 `EDemoCommands` 分派。
- `read_frame`、`read_varint`、`skip_varint`、`read_nbits`、`read_u_bit_var`、`read_varint32` 的位域语义。
- `Bitreader` 的 64-bit 缓存、`refill`、`refill_tail`。
- `frameparser` 的 `EDemoCommands` 分派与 `fullpacket_offsets` 升序要求。
- `sendtables.rs` 中 `Serializer` / `Field` / `ValueField` / `ConstructorField` / `find_field` / `get_decoder_from_field` / `get_propinfo` / `create_field` 等类型与函数的职责。
- `stringtables.rs` 的玩家信息收集与 `parse_userinfo`。
- `fallbackbytes.rs` 的事件列表回退字节及其调用路径。
- `create_first_pass_output` 如何把内部状态输出给 `second_pass`，重点说明 `fullpacket_offsets` 排序要求与引用持有边界。

本节为总体定位说明，不直接分析具体代码行，因此不附加小节来源。

**章节来源**
- [parser.rs:1-30](file://crates/demoparser/src/first_pass/parser.rs#L1-L30)
- [parse_demo.rs:1-30](file://crates/demoparser/src/parse_demo.rs#L1-L30)

### 关键导出类型契约

#### Frame

`Frame` 表示一个 DEM 帧元数据，由 `read_frame` 或 `frameparser::read_frame` 读取。核心契约为：

| 字段 | 类型 | 含义与约束 |
|---|---|---|
| `tick` | `i32` | 从第 2 个 varint 读取并保存；用于调试和排序诊断。 |
| `size` | `usize` | DEM 帧长度；必须作为下一个待处理字节区间长度使用。 |
| `frame_starts_at` | `usize` | 本帧在原始 demo bytes 中的起始偏移。 |
| `is_compressed` | `bool` | 由原命令字的高位决定；压缩帧需走 snappy 解压分支。 |
| `demo_cmd` | `EDemoCommands` | 去除 `cmd & 64` 高位后的演示命令类型。 |

对于 `frameparser` 内部的私有 `Frame`，还会额外维护 `frame_ends_at`，便于多线程切块时按字节边界统计段边界。

#### ParserThreadInput

该结构描述线程级输入，其中 `offset` 是分段起点，`baselines`、`cls_by_id`、`qfmap`、`ge_list`、`string_tables`、`stringtable_players` 多为只读引用或已有值，`prop_controller` 是共享控制器，`parse_all_packets` 控制是否解析全部包。注意其 `stringtable_players` 字段为 `BTreeMap<u64, UserInfo>`，而输出端最终转换为 `BTreeMap<i32, UserInfo>`；这一转换发生在后续输出组装过程中。

#### ClassInfoThreadResult

线程返回结构包含：

- `cls_by_id`：类标识到 `Class` 的映射。
- `qf_mapper`：量化浮点索引表。
- `prop_controller`：构造完成的属性控制器。

该结果用于多通道任务完成时汇总属性控制器与类映射。

#### FirstPassOutput<'a>

这是 `first_pass` 交给 `second_pass` 的核心契约。关键字段契约如下：

| 字段 | 类型 | 契约与生命周期 |
|---|---|---|
| `fullpacket_offsets` | `Vec<usize>` | 每个 `DemFullPacket` 帧的 `frame_starts_at`；要求严格升序，不得出现回跳或重复区间。 |
| `settings` | `&'a ParserInputs<'a>` | 指向调用方输入的不可变视图。 |
| `baselines` | `AHashMap<u32, Vec<u8>>` | 由字符串表和 `DemFullPacket` 快照构建的基准实体副本。 |
| `prop_controller` | `&'a PropController` | 只读控制器引用，不应被 `second_pass` 修改。 |
| `cls_by_id` | `&'a Vec<Class>` | 通过 `Arc<Vec<Class>>` 持有；若为空则创建阶段会抛出缺失错误。 |
| `qfmap` | `&'a QfMapper` | 量化浮点映射。 |
| `ge_list` | `&'a AHashMap<i32, DescriptorT>` | 游戏事件描述符；为空时会先回退填充。 |
| `wanted_ticks` | `AHashSet<i32>` | 用户请求的 tick 集合。 |
| `string_tables` | `Vec<StringTable>` | 字符串表状态。 |
| `stringtable_players` | `BTreeMap<i32, UserInfo>` | userid 到玩家信息的映射。 |
| `added_temp_props` | `Vec<String>` | 因速度需求临时注入的 X/Y/Z 属性名，需在合并阶段清理。 |
| `wanted_players` | `AHashSet<u64>` | 用户请求的玩家 steamid。 |
| `header` | `AHashMap<String, String>` | DEM 文件头键值。 |
| `order_by_steamid` | `bool` | 下游输出排序偏好。 |
| `list_props` | `bool` | 数组/向量属性是否返回列表形式。 |

本节为契约说明，不直接引用具体函数体，因此不附加小节来源。

### 头部快速路径 parse_header_only

`parse_header_only` 用于“仅读文件头”模式：

1. 调用 `handle_short_header`，检查前 16 字节长度及魔数。
2. 读取第一个帧元数据。
3. 通过 `slice_packet_bytes` 截取该帧的 payload。
4. 若命令不是 `DemFileHeader`，立即返回 `MalformedMessage`。
5. 调用 `parse_header`，将文件头字段写入 `self.header`。
6. 返回 `header` 的可克隆副本。

这一步跳过完整帧遍历，适合只需要地图名称、版本、服务器信息等少量头部内容的场景。

```mermaid
flowchart TD
    Start["进入 parse_header_only"] --> HandleHeader["handle_short_header 校验魔数与短头部"]
    HandleHeader --> ReadFirstFrame["read_frame 读取首个命令、tick、size"]
    ReadFirstFrame --> SlicePayload["slice_packet_bytes 截取帧内容"]
    SlicePayload --> IsFileHeader{"是否为 DemFileHeader？"}
    IsFileHeader -->|否| ReturnMalformed["返回 MalformedMessage"]
    IsFileHeader -->|是| ParseHeader["parse_header 写入 header 表"]
    CloneHeader["拷贝 header 为返回值"]
    ParseHeader --> ReturnHeader["返回第一层解析器持有的 head 表副本"]
    ReturnHeader --> End(["结束"])
```

**图示来源**
- [parser.rs:60-77](file://crates/demoparser/src/first_pass/parser.rs#L60-L77)
- [parser.rs:300-345](file://crates/demoparser/src/first_pass/parser.rs#L300-L345)

**章节来源**
- [parser.rs:30-80](file://crates/demoparser/src/first_pass/parser.rs#L30-L80)
- [parser.rs:300-360](file://crates/demoparser/src/first_pass/parser.rs#L300-L360)

### parse_demo 主循环

`parse_demo` 的职责是把整个 DEM 文件推进一遍，记录关键位置，并逐步建立发送表、类映射、字符串表和基础帧切片清单。

#### 主要阶段

| 步骤 | 行为 |
|---|---|
| 头部预检 | `handle_short_header(demo_bytes.len(), &demo_bytes[..16])` 验证魔数与最短头部。 |
| 重用缓冲 | 分配长度为 `100_000` 的 `reuseable_buffer`，用于 snappy 解压复用。 |
| 退出条件 | 指针加 3 超出文件或收到 `OutOfBytesError` 时跳出主循环。 |
| 提前退出 | `exit_early` 且已拥有 `cls_by_id`、`ge_list` 非空时终止。 |
| 帧读取 | `read_frame` 取得 `Frame`。 |
| 首遍跳过 | `is_packet_we_skip_on_first_pass(DemPacket || DemAnimationData)` 时只推进 `ptr += frame.size`。 |
| 负载截取 | `slice_packet_bytes` 失败时丢弃该帧，继续下一帧。 |
| 按需解压 | `decompress_if_needed` 在压缩时执行 `decompress_len` + `SnapDecoder::decompress`。 |
| 命令分发 | 按 `EDemoCommands` 分别解析 `DemSendTables`、`DemFileHeader`、`DemClassInfo`、`DemSignonPacket`、`DemFullPacket`、`DemStop`。 |
| 收尾 | `fallback_if_first_pass_missing_data`，随后 `create_first_pass_output`。 |

#### 解码失败边界

- `slice_packet_bytes` 越界返回 `MalformedMessage`。
- `decompress_if_needed` 解压器报错转换为 `DecompressionFailure(String)`。
- `resize_if_needed` 对 `decompress_len` 也包裹成 `DecompressionFailure`。
- `DemStop` 是直接退出信号，不会继续向后解析。
- 主循环遇到 `Err(OutOfBytesError)` 也视为“读到文件尾部”。

```mermaid
flowchart TD
    Begin["parse_demo 开始"] --> ShortHead["handle_short_header"]
    ShortHead --> LoopStart["循环起点"]
    LoopStart --> EnoughBytes{"剩余可读字节 ≥ 3？"}
    EnoughBytes -->|否| Fallback["fallback_if_first_pass_missing_data"]
    Fallback --> CreateOut["create_first_pass_output"]
    CreateOut --> End(["返回 FirstPassOutput"])
    EnoughBytes -->|是| EarlyCheck{"exit_early 且已就绪？"}
    EarlyCheck -->|是| Fallback
    EarlyCheck -->|否| ReadFrame["read_frame"]
    ReadFrame --> ReadOk{"读取成功？"}
    ReadOk -->|OutOfBytesError| Fallback
    ReadOk -->|其它错误| ReturnError["返回 DemoParserError"]
    ReadOk -->|成功| ShouldSkip{"DemPacket 或 DemAnimationData？"}
    ShouldSkip -->|是| Skip["ptr += size 跳过该帧"]
    Skip --> LoopStart
    ShouldSkip -->|否| Slice["slice_packet_bytes"]
    Slice --> SliceOk{"截取成功？"}
    SliceOk -->|否| AdvanceAndContinue["ptr += size 后继续"]
    AdvanceAndContinue --> LoopStart
    SliceOk -->|是| MaybeCompress["decompress_if_needed"]
    MaybeCompress --> DecompressOk{"解压成功或保持原数据？"}
    DecompressOk -->|否| ReturnDecomp["返回 DecompressionFailure"]
    DecompressOk -->|是| Dispatch["按 EDemoCommands 分派"]
    Dispatch --> Stop{"DemStop？"}
    Stop -->|是| Fallback
    Stop -->|否| LoopStart
```

**图示来源**
- [parser.rs:78-140](file://crates/demoparser/src/first_pass/parser.rs#L78-L140)
- [parser.rs:140-210](file://crates/demoparser/src/first_pass/parser.rs#L140-L210)

**章节来源**
- [parser.rs:78-140](file://crates/demoparser/src/first_pass/parser.rs#L78-L140)
- [parser.rs:140-210](file://crates/demoparser/src/first_pass/parser.rs#L140-L210)

### read_frame 与位域读写语义

#### read_frame

`FirstPassParser::read_frame` 用三个可变 `ptr` 读取 varint：

1. 第一个 varint 是原命令字。
2. 第二个 varint 是 tick。
3. 第三个 varint 是 `size`。

命令语义拆分为：

- `msg_type = cmd & !64`
- `is_compressed = (cmd & 64) == 64`
- `demo_cmd = demo_cmd_type_from_int(msg_type as i32)?`

最终生成的 `Frame` 携带原始 tick、size、`frame_starts_at`、压缩标志和解析后的演示命令。

#### bitreader 关键读取函数

| 函数 | 语义 |
|---|---|
| `Bitreader::read_nbits(n)` | 读取低 `n` 位，并在不足时先 `refill`。 |
| `Bitreader::read_u_bit_var()` | 6-bit 变长编码，再根据高 2 位取 4、8 或 28 位扩展；否则直接使用 6 位本身。 |
| `Bitreader::read_varint32()` | 先读取 varint，再做 ZigZag 反转得到有符号整数。 |
| `Bitreader::read_varint()` | 流内按 7+1 字节读取无符号 varint，最多 5 次。 |
| `Bitreader::read_boolean()` | 读取 1 位。 |
| `Bitreader::read_n_bytes(n)` | 按比特位移出 n 个字节，未对齐时使用相邻字节拼接。 |

`skip_varint` 用一次性 peek + 停止位掩码计算 varint 占位长度，避免逐个 bit 消耗，使 O(1) 跳过成为可能。

**章节来源**
- [parser.rs:168-188](file://crates/demoparser/src/first_pass/parser.rs#L168-L188)
- [read_bits.rs:25-50](file://crates/demoparser/src/first_pass/read_bits.rs#L25-L50)
- [read_bits.rs:90-150](file://crates/demoparser/src/first_pass/read_bits.rs#L90-L150)
- [read_bits.rs:150-185](file://crates/demoparser/src/first_pass/read_bits.rs#L150-L185)

### Bitreader 64-bit 缓存实现细节

`Bitreader` 维护四个关键状态：

| 字段 | 含义 |
|---|---|
| `data` | 底层字节切片。 |
| `pos` | 最低有效位所在的绝对比特位置。 |
| `bits` | 以低位对齐的 u64 缓存。 |
| `bits_left` | `bits` 中仍然有效的位数。 |
| `total_bits_left` | 总剩余位数，供外部判断 EOF。 |

`refill` 是热路径：

1. 把 `pos` 转换成字节下标与 3-bit 移位。
2. 如果 `byte + 8 ≤ data.len()`，使用 `read_unaligned` 一次取出 8 字节并做左移对齐。
3. 否则交给 `refill_tail`，用固定 `[u8; 8]` 缓冲区安全补齐零尾，并把 `bits_left` 限制为真实剩余位数。

`refill_tail` 标注为 `[cold]`，表明它只在接近数据尾部的边缘路径被调用；这使其不会污染热分支预测。

`peek` 只读取缓存低位，不移动位置；`consume` 同步更新 `bits_left`、`bits` 右移与 `pos`；`read_nbits` 负责在不足时重新填充；`skip` 优先就地消费，只有跨越缓存时才更新 `pos` 再触发 refill。

**章节来源**
- [read_bits.rs:8-25](file://crates/demoparser/src/first_pass/read_bits.rs#L8-L25)
- [read_bits.rs:50-95](file://crates/demoparser/src/first_pass/read_bits.rs#L50-L95)
- [read_bits.rs:95-150](file://crates/demoparser/src/first_pass/read_bits.rs#L95-L150)
- [read_bits.rs:185-240](file://crates/demoparser/src/first_pass/read_bits.rs#L185-L240)

### frameparser 分派顺序与 fullpacket_offsets 收集逻辑

`frameparser::FrameParser` 是多通道分段解析的核心，但其 `start` 方法同样展示了“逐帧推进 + DemFullPacket 记录”的一致模式：

1. 按 `read_frame_mut_ptr` 读取帧。
2. `ptr += frame.size`。
3. 若 `demo_cmd == DemFullPacket`：
   - 若非首个完整包，则以「上一个完整包起始」到当前帧起始作为一个处理区间。
   - 若这是从 16 字节开始扫描遇到的第一个完整包，仍以 `16` 作为起始区间。
   - 把 `frame.frame_starts_at` 追加进 `fullpacket_offsets`。
4. 到达分区终点后退出。

`check_all_bytes_are_covered` 负责断言分段区间的连续性：

- 按 `start` 排序并去重。
- 窗口滑动检查相邻区段的 `end == next.start`。
- 若末尾没有到达文件长度，补发一段 `[idx, demo_len]`。
- 仅当最小 start 为 16、最大 end 等于文件长度时认为连续覆盖合法。

需要注意，此处 `fullpacket_offsets` 是“每次找到完整包时 push”，而区间段是从最后一个 offset 推到当前 offset。因此最终输出序列的数值应随扫描递增，不能回跳。若 DEM 文件中两个 DemFullPacket 之间出现其他帧类型，只要它们不破坏 `ptr` 推进，`fullpacket_offsets` 仍会按实际 DemFullPacket 的顺序追加。

```mermaid
flowchart TD
    Chunk["进入某个字节片段"] --> ReadFrameChunk["read_frame_mut_ptr"]
    ReadFrameChunk --> AdvancePtr["ptr += frame.size"]
    AdvancePtr --> FullPacketCheck{"是 DemFullPacket？"}
    FullPacketCheck -->|否| NextFrame["继续下一条帧"]
    NextFrame --> ReadFrameChunk
    FullPacketCheck -->|是| HasPrevOffset{"存在之前的 DemFullPacket？"}
    HasPrevOffset -->|是| PushInterval["推送 [之前偏移, 当前帧起始) 区间"]
    HasPrevOffset -->|否| FirstOneOnly{"start == 16 且是首个？"}
    FirstOneOnly -->|是| PushInitial["推送 [16, 当前帧起始)"]
    FirstOneOnly -->|否| KeepEmpty["暂不推送"]
    PushInterval --> Record["push frame.frame_starts_at"]
    PushInitial --> Record
    KeepEmpty --> Record
    Record --> PastEnd{"ptr > end？"}
    PastEnd -->|是| Done["返回已收集区间"]
    PastEnd -->|否| ReadFrameChunk
```

**图示来源**
- [frameparser.rs:155-235](file://crates/demoparser/src/first_pass/frameparser.rs#L155-L235)
- [frameparser.rs:235-300](file://crates/demoparser/src/first_pass/frameparser.rs#L235-L300)

**章节来源**
- [frameparser.rs:155-235](file://crates/demoparser/src/first_pass/frameparser.rs#L155-L235)
- [frameparser.rs:235-300](file://crates/demoparser/src/first_pass/frameparser.rs#L235-L300)

### sendtables 注册机制

#### Serializer、Field 系列类型

- `Serializer`：包含类名 `name` 和字段列表 `fields`。
- `Field` 枚举支持：
  - `Array(ArrayField)`
  - `Vector(VectorField)`
  - `Serializer(SerializerField)`
  - `Pointer(PointerField)`
  - `Value(ValueField)`
  - `None`
- `ConstructorField`：来自 proto 扁平化字段的消息转态，包含编码器、类型、值范围、类别以及解析完成后填入的 `decoder`、`category`、`serializer`。
- `ValueField` 携带 `should_parse`、`prop_id`、`vec_depth`、`collect_vec`、`vec_bytes`。
- `FieldInfo`：第二遍解析使用的精简描述，含 decoder、是否解析、`prop_id`、元素索引、向量大小标记和字节向量标记。

#### needs_velocity 注入 X/Y/Z

`parse_sendtable` 在正式解析前检测 `needs_velocity(&self.wanted_player_props)`：

- 若任一请求的用户属性名包含 `velo`，则向 `needed_velocity` 分支注入 `X`、`Y`、`Z`。
- 只对尚未出现在 `wanted_player_props` 的属性追加到 `added_temp_props` 和 `wanted_player_props`。
- 新注入的属性会在 `second_pass` 合并阶段被移除，避免持久影响输出列。

#### create_fields 按类名关键词筛选序列化器

`create_fields` 的两轮过程为：

1. 为 `serializer_msg.fields` 逐项生成 `ConstructorField`。
2. 为每个 serializer 调用 `generate_serializer` 生成 `Serializer`。
3. 若 `Serializer.name` 命中关键词集合，就执行 `prop_controller.find_prop_name_paths`。

关键词集合包括常见实体类型与武器相关词，例如 `Player`、`Controller`、`Team`、`Weapon`、`Projectile`、`Grenade`、`Flash`、`Molo`、`C4`、`Rules` 等。命中后才会把路径与属性 ID 注册进属性控制器。

#### generate_serializer 回填 fields_index

`generate_serializer` 的关键任务是按 `serializer_msg.fields_index` 重建序列化器的字段顺序：

1. 从 symbols 拿到 serializer 名称字符串。
2. 构造长度等于 `fields_index.len()` 的 `Field` 占位数组。
3. 遍历 `fields_index`，把 proto 中的字段索引映射成该位置的字段对象。
4. 若该字段对应嵌套序列化器名称，则递归展开为 `Field::Serializer` 或 `Field::Pointer`。
5. 返回以正确顺序排列的 `Serializer`。

`create_field` 会把消息中的序列化器名、编码器、变量名、变量类型、send_node、bitcount、值范围等落到 `ConstructorField`，并由 `field_from_msg` 统一构造。

`find_field`、`find_field_with_parent`、`get_decoder_from_field`、`get_propinfo` 共同负责把路径查找到的字段转化为第二遍可用的 `FieldInfo`。特别是 `get_propinfo` 会对特殊属性如武器皮肤、手套涂装、闪光弹弹药、购买向量等重写 `prop_id`。

```mermaid
classDiagram
    class Serializer {
        +String name
        +~Field[] fields
    }
    class ConstructorField {
        +String var_name
        +String var_type
        +String send_node
        +String serializer_name
        +String encoder
        +i32 encode_flags
        +i32 bitcount
        +f32 low_value
        +f32 high_value
        +FieldCategory category
        +Decoder decoder
    }
    class Field {
        +Array ArrayField
        +Vector VectorField
        +Serializer SerializerField
        +Pointer PointerField
        +Value ValueField
        +None None
        +get_inner(idx) ~Field
        +get_decoder() Decoder
    }
    class ValueField {
        +Decoder decoder
        +String name
        +bool should_parse
        +u32 prop_id
        +String full_name
        +Option~u8~ vec_depth
        +bool collect_vec
        +bool vec_bytes
    }
    class SerializerField {
        +Serializer serializer
    }
    class PointerField {
        +Decoder decoder
        +Serializer serializer
    }
    class ArrayField {
        +~Field field_enum
        +usize length
        +String element_base
    }
    class VectorField {
        +~Field field_enum
        +Decoder decoder
        +String element_base
    }
    ConstructorField --> Field : "生成"
    Serializer --> Field : "持有"
    Field --> SerializerField : "容器"
    Field --> PointerField : "指针"
    Field --> ValueField : "值"
    Field --> ArrayField : "数组"
    Field --> VectorField : "向量"
```

**图示来源**
- [sendtables.rs:20-80](file://crates/demoparser/src/first_pass/sendtables.rs#L20-L80)
- [sendtables.rs:200-260](file://crates/demoparser/src/first_pass/sendtables.rs#L200-L260)
- [sendtables.rs:320-420](file://crates/demoparser/src/first_pass/sendtables.rs#L320-L420)
- [sendtables.rs:560-630](file://crates/demoparser/src/first_pass/sendtables.rs#L560-L630)

**章节来源**
- [sendtables.rs:20-100](file://crates/demoparser/src/first_pass/sendtables.rs#L20-L100)
- [sendtables.rs:200-260](file://crates/demoparser/src/first_pass/sendtables.rs#L200-L260)
- [sendtables.rs:320-420](file://crates/demoparser/src/first_pass/sendtables.rs#L320-L420)
- [sendtables.rs:560-630](file://crates/demoparser/src/first_pass/sendtables.rs#L560-L630)

### stringtables 玩家信息收集

字符串表解析路径为：

1. `apply_entry` 按表名分流：`instancebaseline` 写入 `baselines`；`userinfo` 写入 `stringtable_players`。
2. `decode_entries` 解析 index、可选 key、value，并用 history 实现 LZ 风格的 key 前缀引用。
3. `read_value` 区分固定长度 value、可压缩 value、varint bit count 或 17-bit length。
4. `create_string_table` 注册或替换同名表，并为受跟踪表 decode entries。
5. `update_string_table` 按 table id 增量更新。
6. `apply_full_packet_string_tables` 在完整包快照上重建受跟踪表的 keys 与 entry 数据。
7. `parse_userinfo` 把 `CMsgPlayerInfo` 解码为 `UserInfo`，steamid 取自 `xuid`，userid 经过 `& 0xff` 掩码。

在 `FirstPassParser::parse_packet` 中，`DemSignonPacket` 内的子消息会路由到 `svc_CreateStringTable`、`svc_UpdateStringTable`、`svc_ClearAllStringTables`，从而把这些变化累积到 `string_tables` 与 `stringtable_players`。

在 `DemFullPacket` 分支，`parse_full_packet` 还会用 `CDemoStringTables` 快照直接填充 `baselines` 与 `stringtable_players`。

```mermaid
sequenceDiagram
    participant FirstPass as "FirstPassParser"
    participant Signon as "DemSignonPacket 数据"
    participant Table as "StringTable 集合"
    participant Baseline as "baselines"
    participant Player as "stringtable_players"

    FirstPass->>FirstPass: "parse_packet(bytes)"
    FirstPass->>Signon: "迭代子消息 msg_type 与 size"
    Signon-->>FirstPass: "CreateStringTable 字节序列"
    FirstPass->>Table: "create_string_table"
    Table->>Baseline: "instancebaseline 条目写入"
    Table->>Player: "userinfo 条目调用 parse_userinfo"
    Signon-->>FirstPass: "UpdateStringTable 字节序列"
    FirstPass->>Table: "update_string_table"
    Signon-->>FirstPass: "ClearAllStringTables"
    FirstPass->>Table: "清空 string_tables"
```

**图示来源**
- [stringtables.rs:20-60](file://crates/demoparser/src/first_pass/stringtables.rs#L20-L60)
- [stringtables.rs:60-160](file://crates/demoparser/src/first_pass/stringtables.rs#L60-L160)
- [stringtables.rs:200-236](file://crates/demoparser/src/first_pass/stringtables.rs#L200-L236)
- [parser.rs:210-250](file://crates/demoparser/src/first_pass/parser.rs#L210-L250)

**章节来源**
- [stringtables.rs:20-60](file://crates/demoparser/src/first_pass/stringtables.rs#L20-L60)
- [stringtables.rs:60-200](file://crates/demoparser/src/first_pass/stringtables.rs#L60-L200)
- [stringtables.rs:200-236](file://crates/demoparser/src/first_pass/stringtables.rs#L200-L236)
- [parser.rs:210-270](file://crates/demoparser/src/first_pass/parser.rs#L210-L270)

### fallbackbytes 旧格式回退处理

`GAME_EVENT_LIST_FALLBACK_BYTES` 是一个静态二进制常量，代表较旧 DEM 中缺少 `csgo_msg_game_event_list` 消息时的回退事件列表。`FirstPassParser::parse_fallback_event_list` 的行为为：

1. 若有 `self.fallback_bytes`，则使用该值。
2. 否则直接使用内置常量。
3. 用 `CsvcMsgGameEventList::decode` 解析。
4. 成功后把每个 descriptor 的 `eventid()` 插入 `self.ge_list`。

调用点位于 `fallback_if_first_pass_missing_data`：当主循环结束后仍未产生任何 event descriptor，则强制使用回退字节，确保 `ge_list` 不为空。这样做可以让第二遍解析在老 DEM 中也能识别游戏事件，而不是遇到 `NoEvents`。

**章节来源**
- [parser.rs:190-210](file://crates/demoparser/src/first_pass/parser.rs#L190-L210)
- [parser.rs:220-240](file://crates/demoparser/src/first_pass/parser.rs#L220-L240)
- [fallbackbytes.rs:1-30](file://crates/demoparser/src/first_pass/fallbackbytes.rs#L1-L30)

### parse_sendtable → create_fields → prop_controller.set_custom_propinfos 串联时序

序列化器建立的完整顺序是：

1. `FirstPassParser::parse_sendtable_bytes` 先把 `CDemoSendTables` 存入 `sendtable_message`。
2. `parse_class_info` 再次调用 `parse_sendtable`。
3. `parse_sendtable`：
   - 从 `tables.data()` 建 `Bitreader`。
   - 读取 varint 和 payload 字节。
   - 用 `CsvcMsgFlattenedSerializer::decode` 解析扁平序列化消息。
   - 若 `needs_velocity`，注入 `X`、`Y`、`Z` 到 `wanted_player_props` 与 `added_temp_props`。
   - 新建 `PropController`，传入玩家属性、其他属性、期望属性状态、名字映射、速度标记、事件列表、是否解析投掷物、武器以及向量属性返回列表配置。
   - 调用 `create_fields`。
4. `create_fields`：
   - 把每条 proto field 翻译为 `ConstructorField`。
   - 为每个 serializer 调用 `generate_serializer` 回填字段顺序。
   - 对命中关键词的 serializer 调用 `prop_controller.find_prop_name_paths`。
   - 最后统一调用 `prop_controller.set_custom_propinfos`。
5. `parse_sendtable` 返回 `(serializers, qf_mapper, prop_controller)`。
6. `parse_class_info` 把 `CDemoClassInfo` 中的类与 `network_name` 绑定到 `cls_by_id` 槽位。

```mermaid
sequenceDiagram
    participant Parser as "FirstPassParser"
    participant SendTables as "sendtables"
    participant Proto as "CsvcMsgFlattenedSerializer"
    participant Controller as "PropController"
    participant ClassInfo as "CDemoClassInfo"

    Parser->>SendTables: "parse_sendtable_bytes(bytes)"
    Parser->>SendTables: "parse_sendtable()"
    SendTables->>Proto: "decode(payload)"
    SendTables->>SendTables: "检测 needs_velocity"
    SendTables->>Controller: "new(...)"
    SendTables->>SendTables: "create_fields(serializer_msg, qf_mapper, controller)"
    SendTables->>SendTables: "generate_serializer for each serializer"
    SendTables->>Controller: "find_prop_name_paths(hot serializers)"
    SendTables->>Controller: "set_custom_propinfos()"
    SendTables-->>Parser: "serializers, qf_mapper, prop_controller"
    Parser->>ClassInfo: "decode class list"
    Parser->>Parser: "绑定 network_name 到 cls_by_id"
```

**图示来源**
- [parser.rs:270-300](file://crates/demoparser/src/first_pass/parser.rs#L270-L300)
- [sendtables.rs:100-170](file://crates/demoparser/src/first_pass/sendtables.rs#L100-L170)
- [sendtables.rs:170-260](file://crates/demoparser/src/first_pass/sendtables.rs#L170-L260)

**章节来源**
- [parser.rs:270-300](file://crates/demoparser/src/first_pass/parser.rs#L270-L300)
- [sendtables.rs:100-170](file://crates/demoparser/src/first_pass/sendtables.rs#L100-L170)
- [sendtables.rs:170-260](file://crates/demoparser/src/first_pass/sendtables.rs#L170-L260)

### create_first_pass_output 输出组装与 first_pass ↔ second_pass 接口契约

`create_first_pass_output` 只负责打包；真正的分类与合并发生在 `parse_demo.rs` 的 `combine_outputs`、`second_pass_multi_threaded` 与 `second_pass_single_threaded`。

#### 内部到外部的数据迁移

| first_pass 内部状态 | first_pass output 字段 | second_pass 用法 |
|---|---|---|
| `self.fullpacket_offsets` | `fullpacket_offsets: Vec<usize>` | 多通道并行时按偏移启动多个 `SecondPassParser`。 |
| `self.cls_by_id` | `cls_by_id: &'a Vec<Class>` | 按类 ID 查找网络序列定义。 |
| `self.qf_mapper` | `qfmap: &'a QfMapper` | 量化浮点还原。 |
| `self.prop_controller` | `prop_controller: &'a PropController` | 提供属性 ID、路径映射与自定义 prop info。 |
| `self.baselines` | `baselines` | 实体初始状态。 |
| `self.ge_list` | `ge_list: &'a AHashMap<i32, DescriptorT>` | 游戏事件字段解析。 |
| `self.string_tables` | `string_tables` | 字符串表快照。 |
| `self.stringtable_players` | `stringtable_players: BTreeMap<i32, UserInfo>` | userid 到玩家信息映射。 |
| `self.wanted_players` | `wanted_players` | 用户关注玩家。 |
| `self.wanted_ticks` | `wanted_ticks` | 第二遍可过滤无用 tick。 |
| `self.header` | `header` | 上层聚合到最终 `DemoOutput::header`。 |
| `self.added_temp_props` | `added_temp_props` | 合并后清除 X/Y/Z。 |
| `self.order_by_steamid`、`self.list_props` | 透传 | 输出排序与列表行为。 |

#### fullpacket_offsets 的排序要求

`second_pass_multi_threaded` 对 `fullpacket_offsets.par_iter().map(|offset| ...)` 做并行调度。这个集合必须满足：

- **升序**：第 N 个偏移对应的数据包应在时间线不早于第 N-1 个。
- **无覆盖重叠**：每个 offset 只代表一个完整包的起始点，不应让不同 segment 重复解释同一包。
- **至少保留首片**：若全链都没有遇到 `DemFullPacket`，`fallback_if_first_pass_missing_data` 会把 `HEADER_ENDS_AT_BYTE` 加入偏移，保证 `second_pass` 仍有入口。
- **单线程路径**：单线程 `second_pass_single_threaded` 使用固定 `16` 作为起点，不依赖该偏移列表，但也会消费同一个 `FirstPassOutput`。

#### 引用持有边界

- `FirstPassOutput` 中的 `settings`、`prop_controller`、`cls_by_id`、`qfmap`、`ge_list` 均为借用引用，要求这些数据的生命周期不低于 `SecondPassParser`。
- `cls_by_id` 在输出时为 `Arc` 包装的 `Vec<Class>`；`create_first_pass_output` 取内部 slice 并赋值到 `&'a Vec<Class>` 输出字段。
- `stringtable_players` 的键类型在 `FirstPassOutput` 中定义为 `BTreeMap<i32, UserInfo>`，而 `ParserThreadInput` 中为 `BTreeMap<u64, UserInfo>`，合并时应以输出端为准。
- `second_pass` 不得修改 `prop_controller`，因为它被声明为借用引用；真正的修改发生在 `first_pass` 的 `parse_sendtable`、`create_fields`、`prop_controller.find_prop_name_paths` 与 `set_custom_propinfos`。

```mermaid
sequenceDiagram
    participant Upper as "parse_demo.parse_demo"
    participant First as "FirstPassParser"
    participant Output as "FirstPassOutput"
    participant SecondSingle as "second_pass_single_threaded"
    participant SecondMulti as "second_pass_multi_threaded"
    participant Combine as "combine_outputs"

    Upper->>First: "parse_demo(demo_bytes, false)"
    First-->>Upper: "FirstPassOutput"
    Upper->>Upper: "选择 Normal/ForceMultiThreaded/ForceSingleThreaded"
    alt 多线程
        Upper->>SecondMulti: "传入 first_pass_output"
        SecondMulti->>Output: "按 fullpacket_offsets 并行启动 second pass"
        SecondMulti-->>Upper: "Vec<SecondPassOutput>"
    else 单线程
        Upper->>SecondSingle: "传入 first_pass_output"
        SecondSingle-->>Upper: "single SecondPassOutput"
    end
    Upper->>Combine: "combined outputs + first_pass_output"
    Combine-->>Upper: "DemoOutput"
```

**图示来源**
- [parse_demo.rs:80-160](file://crates/demoparser/src/parse_demo.rs#L80-L160)
- [parser.rs:200-220](file://crates/demoparser/src/first_pass/parser.rs#L200-L220)

#### first_pass ↔ second_pass 接口契约摘要

| 交互方向 | 数据类型 | 约束 |
|---|---|---|
| first → second | `first_pass_output.fullpacket_offsets` | 必须升序；若为空则回退到 16。 |
| first → second | `first_pass_output.cls_by_id` | 为空时第一遍返回 `ClassMapperNotFoundFirstPass`。 |
| first → second | `first_pass_output.prop_controller` | 只做 read，不做 mutation。 |
| first → second | `first_pass_output.qfmap` | 量化浮点索引表不可变更。 |
| first → second | `first_pass_output.ge_list` | 必须非空，否则先回退 `parse_fallback_event_list`。 |
| first → second | `first_pass_output.added_temp_props` | 合并阶段须移除 X/Y/Z 相关临时属性。 |
| second → combine | `SecondPassOutput.df_per_player` | 按 steamid 分组后再聚合成每玩家属性矩阵。 |
| second → combine | `SecondPassOutput.game_events` | 去重、增列、删除不需要的购买卖出事件。 |
| upper → upper | `DemoOutput` | 最终产物，含 header、player、game events、projectile、voice、unique props 等。 |

**章节来源**
- [parse_demo.rs:80-180](file://crates/demoparser/src/parse_demo.rs#L80-L180)
- [parser.rs:200-220](file://crates/demoparser/src/first_pass/parser.rs#L200-L220)

### 故障排查

| 现象 | 可能原因 | 定位建议 |
|---|---|---|
| `DecompressionFailure` | DEM 帧标记为压缩，但载荷不是合法 snappy 数据；或 `decompress_len` 返回错误。 | 检查 `read_frame.is_compressed` 与 `frame.size` 是否正确。 |
| `MalformedMessage` | `DemFileHeader` 不在首帧、proto 解码失败、`slice_packet_bytes` 越界、字符串表 value 解码失败。 | 查看发生分支：`parse_header_only`、`parse_sendtable_bytes`、`parse_create_stringtable`、`decode_entries`。 |
| `OutOfBytesError` | 文件过短或提前切断。 | 检查 `handle_short_header` 与主循环 `ptr + 3` 保护。 |
| `ClassMapperNotFoundFirstPass` | `cls_by_id` 未被设置。 | 确认 `DemClassInfo` 曾被解析。 |
| `NoSendTableMessage` | 收到 `DemSendTables` 但 `sendtable_message` 为空。 | 确认 `parse_sendtable_bytes` 成功运行。 |
| `UnknownDemoCmd(i32)` | 截断 DEM 中 trailer 的字节被误当作 frame 头。 | 顶层应先用 `frame_bytes` 裁剪掉 SpawnGroups 与 FileInfo trailer。 |
| 多线程覆盖率异常 | `frameparser.start` 分段区间不连续或未从 16 开始。 | 观察 `check_all_bytes_are_covered` 的结果。 |
| 速度属性缺失 | 没有请求包含 `velo` 的属性名。 | 检查 `wanted_player_props` 与 `needs_velocity`。 |
| 玩家信息为空 | `userinfo` 表没有条目，或 steamid 为 0。 | 查看 `parse_userinfo` 与 `apply_entry` 过滤。 |

**章节来源**
- [parser.rs:78-140](file://crates/demoparser/src/first_pass/parser.rs#L78-L140)
- [parser.rs:140-210](file://crates/demoparser/src/first_pass/parser.rs#L140-L210)
- [read_bits.rs:240-304](file://crates/demoparser/src/first_pass/read_bits.rs#L240-L304)
- [stringtables.rs:120-160](file://crates/demoparser/src/first_pass/stringtables.rs#L120-L160)
- [parse_demo.rs:20-40](file://crates/demoparser/src/parse_demo.rs#L20-L40)

### 性能说明

- `read_varint` 与 `Bitreader::skip_varint` 共用 7+1 变长原则，前者用于普通读取，后者用一次性掩码计算长度以减少位操作开销。
- `Bitreader::refill` 被标注为热内联，`refill_tail` 被标注为冷路径，避免尾部边界处理干扰热分支。
- `refill` 使用前向 `read_unaligned` 一次装入 8 字节，减少多次内存访问。
- `resize_if_needed` 复用 100 KB 解析缓冲，降低频繁分配带来的 GC/CPU 成本。
- `combine_dfs` 在 `second_pass` 合并阶段对每列单独并行 extend，避免整张属性矩阵复制。
- `parse_header_only` 跳过逐帧扫描，适合只需要头部属性的场景。

本节为一般性性能说明，不分析具体函数体，因此不附加小节来源。

### 结论

`first_pass` 的核心责任是用最低必要代价遍历 DEM，完成四件事：

1. 校验并跳过头部之后所有 DemPacket、DemAnimationData，避免过早投入完整解析。
2. 用 `read_frame` 与 `Bitreader` 的变长与位域读写语义定位 `DemSendTables`、`DemFileHeader`、`DemClassInfo`、`DemSignonPacket`、`DemFullPacket`、`DemStop`。
3. 通过 `parse_sendtable` → `create_fields` → `prop_controller.set_custom_propinfos` 建立属性控制器、量化浮点映射与类序列器。
4. 收集 `baselines`、`string_tables`、`stringtable_players`、`fullpacket_offsets`、`ge_list`，并通过 `create_first_pass_output` 暴露给 `second_pass`。

对外部使用者而言，最重要的约定是 `fullpacket_offsets` 必须升序，`prop_controller`、`cls_by_id`、`qfmap`、`ge_list` 是只读借用，`added_temp_props` 必须由合并阶段清理，`ge_list` 必须非空。满足这些约束后，`second_pass` 即可按完整包片段并行或串行解码属性矩阵、游戏事件、语音数据和投射物。