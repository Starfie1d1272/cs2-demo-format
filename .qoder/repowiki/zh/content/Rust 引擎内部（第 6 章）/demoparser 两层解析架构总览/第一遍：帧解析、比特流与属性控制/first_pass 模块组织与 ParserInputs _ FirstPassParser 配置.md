# first_pass 模块组织与 ParserInputs / FirstPassParser 配置

<cite>
**本文档引用的文件**
- [first_pass/mod.rs](file://crates/demoparser/src/first_pass/mod.rs)
- [first_pass/parser_settings.rs](file://crates/demoparser/src/first_pass/parser_settings.rs)
- [first_pass/parser.rs](file://crates/demoparser/src/first_pass/parser.rs)
- [first_pass/prop_controller.rs](file://crates/demoparser/src/first_pass/prop_controller.rs)
- [first_pass/sendtables.rs](file://crates/demoparser/src/first_pass/sendtables.rs)
- [first_pass/stringtables.rs](file://crates/demoparser/src/first_pass/stringtables.rs)
- [first_pass/read_bits.rs](file://crates/demoparser/src/first_pass/read_bits.rs)
- [second_pass/decoder.rs](file://crates/demoparser/src/second_pass/decoder.rs)
- [second_pass/other_netmessages.rs](file://crates/demoparser/src/second_pass/other_netmessages.rs)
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

## 简介

`first_pass`（第一遍）是 `demoparser` 解析管线中的**扫描阶段**。它的职责是在不重建游戏快照的前提下，遍历 demo 文件的二进制帧流，提取以下信息：

- 文件头元数据（地图名、服务器名等）；
- SendTables（网络发送表），用于构造属性反序列化器；
- 类信息（ClassInfo），把网络名称映射到类 ID；
- 字符串表增量更新（string table delta），尤其是 `instancebaseline` 基线数据与玩家 userinfo；
- 游戏事件列表描述符（game event list descriptors）。

该阶段**只做"读"和"索引构建"**，不还原每 tick 的实体状态。真正按 tick 提取属性的工作由 `second_pass`（第二遍）完成。因此，`FirstPassOutput` 中保存的多数以**引用（`&'a`）**形式持有数据，只有确实需要跨线程边界传递或所有权转移的部分才被克隆（如 `baselines`、`wanted_ticks` 等集合）。

对于初次接触 demoparser 的贡献者来说，理解 `first_pass` 的关键在于三件事：**输入契约（`ParserInputs`）**、**构建语义（`FirstPassParser::new`）**、以及**输出契约（`FirstPassOutput`）**。本文档将逐一展开。

## 项目结构

`first_pass` 目录下的模块通过 `mod.rs` 集中导出八个子模块。它们的依赖方向是**单向**的：底层读取工具 → 表解析 → 控制器 → 主解析器；而 `frameparser` 通过反向依赖回指主解析器以驱动逐帧循环。

```mermaid
graph LR
    RB["read_bits<br/>变长整型与位读取"] --> FBY["fallbackbytes<br/>备用事件列表"]
    FBY --> PC["prop_controller<br/>属性控制器"]
    STS["sendtables<br/>SendTables 解码"] --> PC
    ST["stringtables<br/>字符串表解析"] --> PC
    PC --> P["parser<br/>FirstPassParser 主循环"]
    P --> FRP["frameparser<br/>帧级迭代器"]
```

**图表来源**
- [first_pass/mod.rs:1-8](file://crates/demoparser/src/first_pass/mod.rs#L1-L8)
- [first_pass/parser.rs:1-30](file://crates/demoparser/src/first_pass/parser.rs#L1-L30)
- [first_pass/sendtables.rs:1-35](file://crates/demoparser/src/first_pass/sendtables.rs#L1-L35)
- [first_pass/stringtables.rs:1-20](file://crates/demoparser/src/first_pass/stringtables.rs#L1-L20)
- [first_pass/prop_controller.rs:1-20](file://crates/demoparser/src/first_pass/prop_controller.rs#L1-L20)

### 八个子模块的职责边界

| 子模块 | 主要类型 | 职责 | 对外暴露点 |
| --- | --- | --- | --- |
| `read_bits` | `Bitreader`、`read_varint`、`DemoParserError` | LSB-first 字节切片上的变长整数与位读取；提供解析错误类型 | 被所有上层模块使用 |
| `fallbackbytes` | `GAME_EVENT_LIST_FALLBACK_BYTES` | 当 demo 缺少事件列表时提供的内嵌备选数据 | 供 `parser.rs` 回退使用 |
| `sendtables` | `Serializer`、`Field`、`parse_sendtable` | 把 `CDemoSendTables` 解码为字段序列化器映射 | 被 `prop_controller` 与 `parser.rs` 使用 |
| `stringtables` | `StringTable`、`UserInfo`、`parse_userinfo` | 解析 `svc_CreateStringTable`/`UpdateStringTable`，维护键历史 | 被 `parser.rs` 使用 |
| `prop_controller` | `PropController`、`PropInfo`、`WantedPropStateInfo` | 管理 wanted 属性 ID、虚拟属性（速度、血量等）与命名空间映射 | 被 `sendtables` 与 `parser_settings` 使用 |
| `parser_settings` | `ParserInputs<'a>`、`FirstPassParser<'a>` | 用户输入配置与第一遍解析器的全部字段 | 顶层 API 入口 |
| `parser` | `FirstPassParser`、`FirstPassOutput`、`Frame` | 实际的文件循环、消息分发与输出构造 | 被 `frameparser` 使用 |
| `frameparser` | 帧迭代器 | 调用 `FirstPassParser` 的逐帧方法，驱动完整解析流程 | 仅消费 `FirstPassParser` |

**本节来源**
- [first_pass/mod.rs:1-8](file://crates/demoparser/src/first_pass/mod.rs#L1-L8)

## 核心组件

本阶段的核心类型有三个：`ParserInputs<'a>`（纯输入配置）、`FirstPassParser<'a>`（解析器状态机）、`FirstPassOutput<'a>`（只读产出）。此外 `PropController` 是属性 ID 与命名空间的中间层。

### ParserInputs<'a> 逐项字段语义

`ParserInputs` 是第一遍解析的全部用户配置，字段含义如下：

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `real_name_to_og_name` | `AHashMap<String, String>` | 真实属性名到原始（旧）名称的映射，用于兼容老版本 demo 的属性名漂移 |
| `wanted_players` | `Vec<u64>` | 需要保留的玩家 steamid 列表，在字符串表解析时用于过滤 |
| `wanted_player_props` | `Vec<String>` | 用户需要的玩家属性名列表，用于构造 `PropController` 并决定是否开启 velocity 推导 |
| `wanted_other_props` | `Vec<String>` | 非玩家实体所需的属性名列表 |
| `wanted_prop_states` | `AHashMap<String, Variant>` | 属性名到其初始值的映射，用于追踪哪些属性的值发生过变更（脏标记） |
| `wanted_ticks` | `Vec<i32>` | 需要提取的 tick 集合，后续转为 HashSet 做 O(1) 判断 |
| `wanted_events` | `Vec<String>` | 关心的游戏事件名，空时不启用与速度相关的事件逻辑 |
| `parse_ents` | `bool` | 是否解析实体（entities） |
| `parse_projectiles` | `bool` | 是否需要解析投射物（projectiles） |
| `parse_grenades` | `bool` | 是否需要解析手雷（grenades） |
| `parse_weapons` | `bool` | 是否需要解析武器（weapons） |
| `vector_props_as_lists` | `bool` | 数组/向量属性返回完整列表而非最后写入的元素；对 `parse_grenades`/`parse_weapons` 生效 |
| `only_header` | `bool` | 是否只提取文件头 |
| `only_convars` | `bool` | 是否只解析控制台变量（convars） |
| `huffman_lookup_table` | `&'a Vec<(u8, u8)>` | 霍夫曼查表，借用到解析过程中 |
| `order_by_steamid` | `bool` | 是否按 steamid 排序输出结果 |
| `list_props` | `bool` | 是否列出所有属性及其 ID |
| `fallback_bytes` | `Option<Vec<u8>>` | 可选的自定义事件列表字节数据，缺省则使用 `fallbackbytes` 模块内的内置常量 |

**本节来源**
- [first_pass/parser_settings.rs:31-60](file://crates/demoparser/src/first_pass/parser_settings.rs#L31-L60)

### FirstPassParser 字段分组解释

`FirstPassParser` 是一个"状态机 + 索引表"的组合体。字段可分为四组：

#### I/O 基础字段

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `ptr` | `usize` | 当前在 demo 字节数组中的偏移量 |
| `tick` | `i32` | 当前帧对应的 tick |
| `settings` | `&'a ParserInputs<'a>` | 持有一行原始输入的引用 |
| `fullpacket_offsets` | `Vec<usize>` | 每个 FullPacket 在文件中的起始偏移，用于第二遍随机访问 |
| `huf` | `&'a Vec<(u8, u8)>` | 霍夫曼查找表借用引用 |

#### 序列化与元数据状态

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `serializers` | `AHashMap<String, Serializer>` | 网络名称到序列化的器映射 |
| `cls_by_id` | `Option<Arc<Vec<Class>>>` | 类 ID 到类的映射，解析完成后被 `Arc` 包裹以提升拷贝效率 |
| `sendtable_message` | `Option<CDemoSendTables>` | 暂存的 SendTables 消息，供 `parse_sendtable` 消费后释放 |
| `baselines` | `AHashMap<u32, Vec<u8>, RandomState>` | 实体句柄到基线字节的映射 |
| `convars` | `AHashMap<String, String>` | 控制台变量名到值 |
| `header` | `AHashMap<String, String>` | 文件头元数据 |
| `qf_mapper` | `QfMapper` | 量化浮点数的索引映射 |
| `ge_list` | `AHashMap<i32, DescriptorT>` | 游戏事件 ID 到描述符 |

#### 玩家与字符串表

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `string_tables` | `Vec<StringTable>` | 已解析的字符串表 |
| `stringtable_players` | `BTreeMap<i32, UserInfo>` | userid 到玩家信息的映射 |
| `player_md` | `Vec<PlayerEndMetaData>` | 玩家在 tick 末尾的中继元数据 |

#### 命名空间索引

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `name_to_id` | `AHashMap<String, u32>` | 属性名到唯一 ID |
| `controller_ids` | `SpecialIDs` | 特殊属性 ID 管理器 |
| `prop_infos` | `Vec<PropInfo>` | 属性元信息（ID、类型、友好名等） |
| `wanted_prop_ids` | `Vec<u32>` | 需要采集的已分配属性 ID 列表 |

#### 过滤集合

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `wanted_players` | `AHashSet<u64, RandomState>` | 需要保留的玩家集合（从 `Vec` 转换而来） |
| `wanted_ticks` | `AHashSet<i32, RandomState>` | 需要关注的 tick 集合（从 `Vec` 转换而来） |

#### 控制开关

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `added_temp_props` | `Vec<String>` | 第一遍动态注入的属性名（如 X/Y/Z） |
| `is_multithreadable` | `bool` | 是否可以安全多线程并行（见下一节） |
| `needs_velocity` | `bool` | 是否需要推导速度分量（含速度的事件会提前要求） |
| `order_by_steamid` | `bool` | 沿用自输入 |
| `list_props` | `bool` | 沿用自输入 |
| `only_header` | `bool` | 沿用自输入 |
| `parse_entities` | `bool` | 解析实体（默认 `true`） |
| `parse_projectiles` / `parse_grenades` / `parse_weapons` | `bool` | 沿用自输入 |
| `qf_map_set` / `ge_list_set` / `cls_by_id_set` | `bool` | 对应索引是否已就绪的标记 |
| `fallback_bytes` | `Option<&'a [u8]>` | 借用的 fallback 事件列表字节 |

**本节来源**
- [first_pass/parser_settings.rs:62-130](file://crates/demoparser/src/first_pass/parser_settings.rs#L62-L130)
- [first_pass/parser.rs:32-60](file://crates/demoparser/src/first_pass/parser.rs#L32-L60)

## 架构总览

下面的架构图展示了第一遍解析器与相邻层的协作方式：`first_pass` 消费 demo 字节流，产出轻量级中间表示，再由 `second_pass` 据此按需回放。

```mermaid
graph TB
    subgraph "外部调用方"
        APP["应用代码"]
    end

    subgraph "first_pass"
        INPUT["ParserInputs"]
        PARSER["FirstPassParser"]
        CTRL["PropController"]
        SEND["sendtables"]
        STR["stringtables"]
        BITS["read_bits"]
        FALL["fallbackbytes"]
    end

    subgraph "second_pass"
        QF["QfMapper"]
        DEC["Decoder"]
    end

    APP --> INPUT
    INPUT --> PARSER
    PARSER --> CTRL
    PARSER --> SEND
    SEND --> CTRL
    PARSER --> STR
    PARSER --> BITS
    PARSER --> FALL
    PARSER --> QF
    SEND --> DEC
```

**图表来源**
- [first_pass/parser.rs:1-30](file://crates/demoparser/src/first_pass/parser.rs#L1-L30)
- [first_pass/sendtables.rs:1-35](file://crates/demoparser/src/first_pass/sendtables.rs#L1-L35)
- [first_pass/prop_controller.rs:1-20](file://crates/demoparser/src/first_pass/prop_controller.rs#L1-L20)

## 详细组件分析

### ParserInputs 到 PropController 的参数转化

`FirstPassParser::new` 是唯一承担"输入 → 内部状态"转化的位置。它把 `ParserInputs` 的扁平字段拆解并重排为解析器所需的结构，其中最关键的一步是构造 `PropController`。

`PropController::new` 接收十个参数，其转化逻辑如下：

| 传入参数 | 来源（`ParserInputs`） | 落点（`PropController`） |
| --- | --- | --- |
| `wanted_player_props` | `inputs.wanted_player_props.clone()` | `self.wanted_player_props` |
| `wanted_other_props` | `inputs.wanted_other_props.clone()` | `self.wanted_other_props` |
| `wanted_prop_states` | `inputs.wanted_prop_states.clone()` | `self.wanted_prop_states` |
| `real_name_to_og_name` | `inputs.real_name_to_og_name.clone()` | `self.real_name_to_og_name` |
| `false`（硬编码） | — | `needs_velocty` 参数（占位） |
| `&vec!["None".to_string()]` | 硬编码 | `wanted_events` 占位 |
| `inputs.parse_projectiles` | `parse_projectiles` | `self.parse_projectiles` |
| `inputs.parse_weapons` | `parse_weapons` | `self.parse_weapons` |
| `inputs.vector_props_as_lists` | `vector_props_as_lists` | `self.vector_props_as_lists` |

构造完成后，`PropController` 的其余字段以默认值初始化：`id = NORMAL_PROP_BASEID`、`event_with_velocity = false`、`needs_velocity = false`、`wanted_prop_state_infos` 为空向量、`name_to_id`/`id_to_name` 为空哈希表。这些将在后续的 `set_custom_propinfos`、`process_sendtables` 等阶段被填充。

需要注意：`first_pass` 中调用 `PropController::new` 有两处——`FirstPassParser::new` 与 `parse_sendtable`。后者会把第一遍已经收集到的 `self.wanted_player_props`（可能已包含 X/Y/Z）传给控制器，因此**属性 ID 最终分配发生在 `parse_sendtable` 这一分支**，而非 `new`。

```mermaid
flowchart TD
    Start(["FirstPassParser::new"]) --> CloneProps["克隆 wanted_* 向量"]
    CloneProps --> NewCtrl["PropController::new(...)"]
    NewCtrl --> InitDefaults["id=NORMAL_PROP_BASEID, 各 map 为空, flags=false"]
    InitDefaults --> AssignToParser["赋值回 self.prop_controller"]
    AssignToParser --> CheckMultith["check_multithreadability(player_props)"]
    CheckMultith --> NeedVel["needs_velocity(wanted_player_props)"]
    NeedVel --> Done(["解析器实例就绪"])
```

**图表来源**
- [first_pass/parser_settings.rs:132-200](file://crates/demoparser/src/first_pass/parser_settings.rs#L132-L200)

**本节来源**
- [first_pass/parser_settings.rs:132-200](file://crates/demoparser/src/first_pass/parser_settings.rs#L132-L200)
- [first_pass/prop_controller.rs:120-170](file://crates/demoparser/src/first_pass/prop_controller.rs#L120-L170)

### check_multithreadability：两条否决规则

`check_multithreadability` 决定第一遍能否安全地拆分到多个线程执行。它有两条明确的否决规则：

1. **用户命令属性（usercmd）否决**：如果 `contains_usercmd_prop(player_props)` 为真，返回 `false`。原因是 usercmd 是相对于玩家上一条 usercmd 的**差值（delta）**，一个分片只能从该玩家的 fullpacket 开始重放，而 fullpacket 位于 `tv_delay` 之前，无法对齐。
2. **不可多线程属性名单否决**：如果玩家属性列表中任意一项命中 `NON_MULTITHREADABLE_PROPS` 白名单，返回 `false`。

若都不命中，返回 `true`，允许多线程解析。这个标志随后被 `FirstPassParser` 的 `is_multithreadable` 字段记录，供上层决策。

```mermaid
flowchart TD
    Start(["check_multithreadability(props)"]) --> HasUsercmd{"包含 usercmd 属性?"}
    HasUsercmd -->|"是"| False(["返回 false"])
    HasUsercmd -->|"否"| Loop{"遍历每个属性"}
    Loop --> InList{"命中 NON_MULTITHREADABLE_PROPS?"}
    InList -->|"是"| False
    InList -->|"否"| Next["继续下一个属性"]
    Next --> Loop
    Loop -->|"全部遍历完"| True(["返回 true"])
```

**图表来源**
- [first_pass/parser_settings.rs:168-180](file://crates/demoparser/src/first_pass/parser_settings.rs#L168-L180)

**本节来源**
- [first_pass/parser_settings.rs:168-180](file://crates/demoparser/src/first_pass/parser_settings.rs#L168-L180)

### rm_user_friendly_names / rm_map_user_friendly_names：名称归一化

两个辅助函数负责把**用户友好的简写属性名**还原为 demo 中的真实属性名：

- `rm_user_friendly_names`：逐条处理属性名列表。先剥离前缀 `Weapon.`（前 7 字符）或 `Grenade.`（前 8 字符），再查 `FRIENDLY_NAMES_MAPPING`；命中则用真实名替换，否则原样保留。
- `rm_map_user_friendly_names`：对上述映射进行同样的键归一化处理，返回新的 `AHashMap<String, Variant>`。

这两个函数让调用方可以用更短的人读友好的名字发起请求，内部统一走真实名路由。

**本节来源**
- [first_pass/parser_settings.rs:182-222](file://crates/demoparser/src/first_pass/parser_settings.rs#L182-L222)

### needs_velocity 启发式

`needs_velocity` 是一个简单的字符串匹配启发式：只要任何目标属性名包含子串 `"velo"`（例如 `velocity.x`/`velocity.y`/`velocity.z` 等写法）就返回 `true`。这个布尔值贯穿整个管线：

- `FirstPassParser::new` 用它设置 `self.needs_velocity`；
- `parse_sendtable` 在解析 SendTables 时，若为真且尚未添加，则把 `X`、`Y`、`Z` 三个临时属性推入 `added_temp_props` 并追加到 `wanted_player_props`，以便后续为其分配 ID；
- `PropController` 根据 `wanted_events` 非空且 `needs_velocity` 为真时，置 `event_with_velocity = true`，从而让与速度相关的事件也参与解析。

```mermaid
flowchart TD
    Start(["needs_velocity(props)"]) --> Loop["遍历属性名"]
    Loop --> Contains{"名中含 'velo'?"}
    Contains -->|"是"| True(["返回 true"])
    Contains -->|"否"| More["还有下一个?"]
    More -->|"有"| Loop
    More -->|"无"| False(["返回 false"])
```

**图表来源**
- [first_pass/parser_settings.rs:165-167](file://crates/demoparser/src/first_pass/parser_settings.rs#L165-L167)

### wanted_prop_state_infos 的生成时机

`WantedPropStateInfo` 的结构是 `base: PropInfo` + `wanted_prop_state: Variant`，代表"某个属性 + 其期望的初始态"。它在 `PropController::new` 中被初始化为空向量，真正的填充发生在**属性信息确定之后**的阶段（即 `set_custom_propinfos` 与 sendtables 处理过程中）。也就是说：

- `new` 时只保留空的 `wanted_prop_state_infos`；
- 当属性 ID 与属性类型已知时，才把每条 `wanted_prop_states` 条目配对到对应的 `PropInfo`，形成完整的 `WantedPropStateInfo` 列表。

这种"延迟填充"避免了在 ID 尚未分配时就构造无效条目。

### FirstPassParser::parse_demo 时序与契约

下面用序列图展示标准的第一遍调用链路，以及"只扫描不重建"的定位。

```mermaid
sequenceDiagram
    participant User as "调用方"
    participant PI as "ParserInputs"
    participant FP as "FirstPassParser"
    participant PT as "PropController"
    participant ST as "sendtables"
    participant SB as "stringtables"

    User->>PI: 构造 ParserInputs
    User->>FP: new(PI)
    FP->>PT: PropController::new(...)
    PT-->>FP: 初始化完毕
    User->>FP: parse_demo(demo_bytes, exit_early)
    FP->>FP: read_frame() 解析帧头
    FP->>FP: slice_packet_bytes()
    FP->>FP: decompress_if_needed()
    alt DemSendTables
        FP->>ST: parse_sendtable_bytes()
        ST-->>FP: CDemoSendTables
    else DemFileHeader
        FP->>FP: parse_header()
    else DemClassInfo
        FP->>ST: parse_sendtable()
        ST-->>FP: serializers, qf_mapper, prop_controller
    else DemSignonPacket
        FP->>SB: parse_create/update stringtable
        SB-->>FP: instancebaseline / userinfo
    else DemFullPacket
        FP->>FP: parse_full_packet()
    end
    FP->>FP: create_first_pass_output()
    FP-->>User: FirstPassOutput
```

**图表来源**
- [first_pass/parser.rs:100-160](file://crates/demoparser/src/first_pass/parser.rs#L100-L160)
- [first_pass/sendtables.rs:100-140](file://crates/demoparser/src/first_pass/sendtables.rs#L100-L140)
- [first_pass/stringtables.rs:1-40](file://crates/demoparser/src/first_pass/stringtables.rs#L1-L40)

### 第一遍的输入输出契约

**输入**：`ParserInputs<'a>` + `demo_bytes: &'a [u8]`。其中 `ParserInputs` 的所有 `&'a` 引用都指向外部持有者的生命周期，`first_pass` 不拥有这些数据。

**输出**：`FirstPassOutput<'a>`。它是一份**只读快照**，不包含可变状态。其字段按所有权分为两类：

| 类别 | 字段 | 所有权语义 |
| --- | --- | --- |
| 引用持有（零拷贝） | `settings`、`prop_controller`、`cls_by_id`、`qfmap`、`ge_list` | 均为 `&'a` 或借用了内部的 `Arc`/`&[T]` |
| 按值克隆 | `fullpacket_offsets`、`baselines`、`wanted_players`、`wanted_ticks`、`string_tables`、`stringtable_players`、`added_temp_props`、`header` | 全部 `.clone()` 生成新对象 |
| 标量透传 | `order_by_steamid`、`list_props` | 直接复制 |

这个设计使得第一遍可以极低成本地把"索引视图"交给第二遍，避免重复构建序列化器与映射。

**定位声明**：`FirstPassParser` 只做扫描与索引构建，不还原 tick-level 实体状态。它记录的 `fullpacket_offsets` 正是为了后续第二遍能够跳转到正确的位置重新解析。

### FirstPassOutput 的字段说明

`FirstPassOutput` 是第一遍的最终产物，字段与 `FirstPassParser` 中同名字段一一对应，但全部改为不可变引用或克隆值：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `fullpacket_offsets` | `Vec<usize>` | 每个 FullPacket 起始偏移的克隆 |
| `settings` | `&'a ParserInputs<'a>` | 原始输入配置的引用 |
| `baselines` | `AHashMap<u32, Vec<u8>>` | 实体基线的克隆 |
| `prop_controller` | `&'a PropController` | 属性控制器引用 |
| `cls_by_id` | `&'a Vec<Class>` | 类映射引用（来自 `Arc`） |
| `qfmap` | `&'a QfMapper` | 量化浮点映射引用 |
| `ge_list` | `&'a AHashMap<i32, DescriptorT>` | 事件描述符引用 |
| `wanted_players` | `AHashSet<u64>` | 目标玩家集合克隆 |
| `wanted_ticks` | `AHashSet<i32>` | 目标 tick 集合克隆 |
| `string_tables` | `Vec<StringTable>` | 字符串表克隆 |
| `stringtable_players` | `BTreeMap<i32, UserInfo>` | 玩家信息克隆 |
| `added_temp_props` | `Vec<String>` | 临时注入属性克隆 |
| `order_by_steamid` | `bool` | 透传 |
| `list_props` | `bool` | 透传 |

**本节来源**
- [first_pass/parser.rs:52-80](file://crates/demoparser/src/first_pass/parser.rs#L52-L80)
- [first_pass/parser.rs:200-245](file://crates/demoparser/src/first_pass/parser.rs#L200-L245)

## 依赖关系分析

`first_pass` 对内是单向分层，对外则依赖 `second_pass` 的几个共享类型与映射。

```mermaid
graph LR
    RP["read_bits"] --> PARSER["parser_settings.parser"]
    FB["fallbackbytes"] --> PARSER
    PARSER --> PC["prop_controller"]
    PARSER --> ST["sendtables"]
    PARSER --> STR["stringtables"]
    ST --> PC
    STR --> STR
    PARSER --> SP_DEC["second_pass.decoder.QfMapper"]
    PARSER --> SP_CLS["second_pass.other_netmessages.Class"]
    PARSER --> SP_META["second_pass.parser_settings.SpecialIDs"]
    PARSER --> SP_VARIANT["second_pass.variants.Variant"]
```

**图表来源**
- [first_pass/parser.rs:1-30](file://crates/demoparser/src/first_pass/parser.rs#L1-L30)
- [first_pass/parser_settings.rs:1-30](file://crates/demoparser/src/first_pass/parser_settings.rs#L1-L30)
- [first_pass/prop_controller.rs:1-15](file://crates/demoparser/src/first_pass/prop_controller.rs#L1-L15)
- [first_pass/sendtables.rs:1-35](file://crates/demoparser/src/first_pass/sendtables.rs#L1-L35)

### 与 second_pass 的数据边界

| 方向 | 数据 | 传递方式 |
| --- | --- | --- |
| first_pass → second_pass | `FirstPassOutput`（含引用与克隆值） | 值/引用混合 |
| first_pass → second_pass | `QfMapper`、`Class`、`SpecialIDs`、`Variant` | `first_pass` 内部持有 `QfMapper`，`Class`/`Variant`/`SpecialIDs` 从 `second_pass` 借用定义 |
| second_pass → first_pass | 无直接依赖 | 仅通过 `FIRST_PASS` 产出的 `FirstPassOutput` 反向拉取 |

由于 `cls_by_id` 被包装成 `Arc<Vec<Class>>`，多份 `FirstPassOutput` 可共享同一份类映射而无需复制大对象。

**本节来源**
- [first_pass/parser.rs:52-80](file://crates/demoparser/src/first_pass/parser.rs#L52-L80)
- [first_pass/parser_settings.rs:1-30](file://crates/demoparser/src/first_pass/parser_settings.rs#L1-L30)

## 性能考量

- **零拷贝引用**：`FirstPassOutput` 中大量字段是 `&'a` 引用（`settings`、`prop_controller`、`cls_by_id`、`qfmap`、`ge_list`），避免在解析路径上产生额外分配。
- **Arc 优化类映射**：`cls_by_id` 用 `Arc` 包裹，使得多次克隆 `FirstPassOutput` 时类表不被重复复制。
- **HashSet 去重筛选**：`wanted_players` 与 `wanted_ticks` 在构建时转换为 `AHashSet`，使 `O(1)` 的成员判断替代线性扫描。
- **复用缓冲**：`parse_demo` 内部维护一个 `reuseable_buffer`，仅在压缩帧解引用时才按需 `resize`，减少 GC/分配压力。
- **跳过包选择**：`is_packet_we_skip_on_first_pass` 直接跳过 `DemPacket` 与 `DemAnimationData`，避免无意义的位级解析开销。
- **启发式快速判定**：`needs_velocity` 与 `check_multithreadability` 都是简单的字符串匹配/集合成员检查，避免在热路径上付出过高成本。

[本节为通用性能建议，不涉及具体源码分析]

## 故障排查指南

### 常见问题与对应错误

| 现象 | 可能原因 | 排查要点 |
| --- | --- | --- |
| `ClassMapperNotFoundFirstPass` | 未遇到 `DemClassInfo` 就尝试创建输出 | 确认 `parse_class_info` 已被调用（通常由 `parse_sendtable` 触发） |
| `MalformedMessage` | SendTables / Header / ClassInfo 等消息解码失败 | 检查 `CDemo*::decode` 的返回值，通常是损坏的 demo |
| `OutOfBytesError` | demo 文件过短或帧尾被截断 | 检查 `handle_short_header` 与 `slice_packet_bytes` 的边界判断 |
| `Source1DemoError` | 魔数为 `HL2DEMO\0`，属于源引擎 1 格式的 demo | 需要上游转换器预处理 |
| `UnknownFile` | 魔数既不是 `PBDEMS2\0` 也不是 `HL2DEMO\0` | 确认文件确实是 CS2 demo |
| `DecompressionFailure` | Snap 解压器报出异常 | 检查 `decompress_if_needed` 的输入是否为合法压缩数据 |
| 多线程结果不一致 | 用户选择了不可多线程的属性组合 | 检查 `is_multithreadable` 标志与 `check_multithreadability` 的两条否决规则 |

### 调试建议

- 打印 `prop_controller.name_to_id` 可确认属性名到 ID 的映射是否正确分配。
- 检查 `prop_controller.added_temp_props` 是否包含 X/Y/Z，以验证 velocity 推导是否被激活。
- 对比 `wanted_player_props` 与 `non-multithreadable` 名单，定位多线程否决原因。
- 确认 `huffman_lookup_table` 非空且长度与预期一致，否则位解析会提前失败。

**本节来源**
- [first_pass/parser.rs:80-100](file://crates/demoparser/src/first_pass/parser.rs#L80-L100)
- [first_pass/parser.rs:245-290](file://crates/demoparser/src/first_pass/parser.rs#L245-L290)
- [first_pass/parser_settings.rs:168-180](file://crates/demoparser/src/first_pass/parser_settings.rs#L168-L180)

## 结论

`first_pass` 模块的设计核心是**"扫描即索引、结果即视图"**：

1. `ParserInputs` 提供了清晰的用户输入契约，所有配置项语义明确、类型精确。
2. `FirstPassParser::new` 把扁平输入拆解为解析器所需的状态，并经由 `PropController::new` 建立属性 ID 分配的基础框架。
3. `check_multithreadability` 的两条否决规则保证了多线程安全性；`needs_velocity` 启发式驱动了速度分量的自动注入。
4. `FirstPassOutput` 通过引用+克隆的混合策略，在零拷贝与跨线程传输之间取得平衡，为 `second_pass` 提供了稳定的数据边界。

对于贡献者而言，修改第一遍行为时应优先关注三类位置：**输入字段语义（`ParserInputs`）**、**状态初始化（`FirstPassParser::new`）**、以及**输出构造（`create_first_pass_output`）**，并保持三者之间的字段一致性。

[本节为总结性内容，不涉及具体源码分析]