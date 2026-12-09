# demoparser 两层解析架构总览

<cite>
**本文档引用的文件**   
- [lib.rs](file://crates/demoparser/src/lib.rs)
- [parse_demo.rs](file://crates/demoparser/src/parse_demo.rs)
- [first_pass/parser.rs](file://crates/demoparser/src/first_pass/parser.rs)
- [first_pass/parser_settings.rs](file://crates/demoparser/src/first_pass/parser_settings.rs)
- [second_pass/parser.rs](file://crates/demoparser/src/second_pass/parser.rs)
- [second_pass/mod.rs](file://crates/demoparser/src/second_pass/mod.rs)
- [entity_handle.rs](file://crates/demoparser/src/entity_handle.rs)
- [maps.rs](file://crates/demoparser/src/maps.rs)
- [Cargo.toml](file://crates/demoparser/Cargo.toml)
</cite>

## 目录

1. 介绍
2. 项目结构
3. 对外接口与 DemoOutput 契约
4. 两阶段数据流与时序
5. 线程化决策
6. 多进程结果合并
7. 关键组件分析
8. 依赖关系
9. 性能注意事项
10. 常见问题排查
11. 结论
12. 附录：两阶段输入输出契约表

## 介绍

`demoparser` crate 负责把 Half-Life 2 演示格式转换为结构化对局数据。它对使用者暴露 `Parser::new(...)`、`Parser::parse_demo(...)` 以及 `DemoOutput`，但核心实现分为“首遍解析”和“第二遍解析”两个阶段：

- **首遍**只读取演示帧头、协议元信息、实体序列化表和全量数据包偏移。它不重建逐 tick 的完整属性快照。
- **第二遍**从保存的全量数据包偏移恢复实体属性、游戏事件、语音数据和玩家统计。当输入可并行处理时，会按每个全量数据包段并发执行第二遍，然后合并结果。

这种分层设计使增量配置、错误回退、首遍缓存和多段并发成为可能，但也要求贡献者清楚知道：哪些字段在哪个阶段被填充，以及修改实体字段追踪时需要同时考虑两段。

## 项目结构

crate 的对外公开面集中在四个模块中：

| 路径 | 职责 |
|---|---|
| `src/lib.rs` | 暴露 `first_pass`、`maps`、`parse_demo`、`second_pass` 子模块；隐藏 `entity_handle` 为内部实现。 |
| `src/parse_demo.rs` | 用户入口 `Parser`、`ParsingMode`、`frame_bytes` 裁剪逻辑，以及 `DemoOutput` 组合与后处理。 |
| `src/first_pass/*.rs` | 帧头扫描、发送表解析、类信息收集、全量数据包偏移记录。 |
| `src/second_pass/*.rs` | 基于 `FirstPassOutput` 恢复属性、事件、实体映射、语音和用户指令差分。 |
| `src/entity_handle.rs` | 网络句柄到实体索引与实体 ID 的转换。 |
| `src/maps.rs` | 类型解码器、枚举映射、玩家友好名到真实字段名映射。 |

```mermaid
graph TB
    Lib["lib.rs<br/>公开模块"] --> ParseDemo["parse_demo.rs<br/>Parser、DemoOutput、合并"]
    ParseDemo --> FirstPassParser["first_pass/parser.rs<br/>帧循环、发送表、偏移收集"]
    ParseDemo --> SecondPassParser["second_pass/parser.rs<br/>第二遍恢复"]
    ParseDemo --> EntityHandle["entity_handle.rs<br/>句柄转索引"]
    FirstPassParser --> Maps["maps.rs<br/>解码器和映射表"]
    SecondPassParser --> Maps
    ParseDemo --> FirstPassSettings["first_pass/parser_settings.rs<br/>线程安全判定、设置"]
```

**图示来源**
- [lib.rs:1-5](file://crates/demoparser/src/lib.rs#L1-L5)
- [parse_demo.rs:1-70](file://crates/demoparser/src/parse_demo.rs#L1-L70)
- [first_pass/parser.rs:1-90](file://crates/demoparser/src/first_pass/parser.rs#L1-L90)
- [second_pass/parser.rs:1-60](file://crates/demoparser/src/second_pass/parser.rs#L1-L60)
- [first_pass/parser_settings.rs:1-40](file://crates/demoparser/src/first_pass/parser_settings.rs#L1-L40)
- [maps.rs:1-40](file://crates/demoparser/src/maps.rs#L1-L40)

**章节来源**
- [lib.rs:1-5](file://crates/demoparser/src/lib.rs#L1-L5)
- [Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)

## 对外接口与 DemoOutput 契约

### Parser 与 ParsingMode

`Parser` 接收 `ParserInputs` 和 `ParsingMode`，并提供 `parse_demo` 作为唯一外部解析入口。`ParsingMode` 的三个取值决定第二遍的执行方式：

| 模式 | 行为 |
|---|---|
| `ForceSingleThreaded` | 绕过线程判断，始终使用 `second_pass_single_threaded`。 |
| `ForceMultiThreaded` | 绕过线程判断，始终使用 `second_pass_multi_threaded`。 |
| `Normal` | 由 `check_multithreadability` 与实际 `parsing_mode` 共同决定分支。 |

需要注意 `parse_demo` 中的模式判断顺序：即使调用方传入 `Normal`，后续条件仍会直接短路进入多线程分支。若期望强制串行，必须显式选择 `ForceSingleThreaded`。

`frame_bytes` 会在真正解析前读取文件字节 12 至 16，按小端解释为 Trailer 偏移：

- 若该偏移大于头部结尾、且小于文件长度，则返回 `[..trailer_at]`。
- 否则原样返回整个切片，避免误读后续 `SpawnGroups`、`FileInfo` 帧。
- 这一裁剪由演示文件尾部说明，不是可选优化。

### DemoOutput 字段含义

| 字段 | 用途 | 是否首遍填充 |
|---|---|---|
| `df` | 全局属性列向量，按真实属性 ID 聚合。 | 第二阶段构建，最终通过 `combine_outputs` 输出。 |
| `game_events` | 已恢复的游戏事件序列。 | 第二阶段生成，第三阶段做购买/售卖补列与去重。 |
| `skins` | 经济物品皮肤记录。 | 第二阶段生成。 |
| `item_drops` | 掉落物记录。 | 第二阶段生成。 |
| `chat_messages` | 聊天消息记录。 | 第二阶段生成。 |
| `convars` | 服务器 `ConVar` 字符串映射。 | 首遍解析时开始收集，最后写入 `DemoOutput`。 |
| `header` | 演示文件头键值映射。 | 由首遍解析并包装进 `Some(...)`。 |
| `player_md` | 终点匹配数据结构，来自匹配结束消息。 | 第二阶段生成。 |
| `roster` | 由 `CCSPlayerController` 推导的实时玩家名单，SteamID 去重后的最终状态。 | 第二阶段生成；社区录像中没有比分板消息时仍是可靠兜底。 |
| `game_events_counter` | 第二段中出现的唯一事件名称集合。 | 第二阶段生成。 |
| `uniq_prop_names` | 去重排序后的属性名集合。 | 第二阶段收集，合并后再统一排序去重。 |
| `projectiles` | 投射物记录。 | 第二阶段生成。 |
| `voice_data` | `(i32, CsvcMsgVoiceData)` 语音消息序列。 | 第二阶段生成。 |
| `prop_controller` | 首遍生成的属性控制器、特殊 ID 和 `PropInfo` 列表。 | 首遍创建；单片段分支中删除临时属性。 |
| `df_per_player` | SteamID 到局部 `PropColumn` 映射的多片段结果。 | 首遍持有、第二遍更新，合并后写回。 |

`rmp_unwanted_ticks` 会从 `df` 中提取 tick 列，仅保留 `wanted_ticks` 中存在的索引，并把新列放回 `outputs.df`。这个裁剪是 `parse_grenades`、`parse_weapons`、逐 tick 查询场景的性能开关。

**章节来源**
- [parse_demo.rs:25-40](file://crates/demoparser/src/parse_demo.rs#L25-L40)
- [parse_demo.rs:42-80](file://crates/demoparser/src/parse_demo.rs#L42-L80)
- [parse_demo.rs:70-95](file://crates/demoparser/src/parse_demo.rs#L70-L95)
- [first_pass/parser_settings.rs:25-50](file://crates/demoparser/src/first_pass/parser_settings.rs#L25-L50)
- [second_pass/parser.rs:60-90](file://crates/demoparser/src/second_pass/parser.rs#L60-L90)

## 两阶段数据流与时序

整体时序是“首遍扫描 → 决策 → 第二遍恢复 → 合并后处理”。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant P as "Parser.parse_demo"
    participant F as "first_pass.parser.FirstPassParser"
    participant S as "second_pass.parser.SecondPassParser"
    participant M as "二阶段合并"

    Caller->>P: "new(input, mode)"
    Caller->>P: "parse_demo(demo_bytes)"
    P->>P: "frame_bytes() 裁剪尾部"
    P->>F: "parse_demo(bytes, false)"
    F-->>P: "FirstPassOutput"
    alt "满足并行条件"
        P->>S: "按 fullpacket_offsets 并发启动"
        loop "每个偏移"
            S->>S: "start() 解析 DemFullPacket 等"
        end
        P->>M: "combine_outputs()"
    else "串行"
        P->>S: "start() 从起始偏移解析"
        S-->>P: "SecondPassOutput"
        P->>M: "combine_outputs()"
    end
    M-->>Caller: "DemoOutput"
```

**图示来源**
- [parse_demo.rs:78-130](file://crates/demoparser/src/parse_demo.rs#L78-L130)
- [first_pass/parser.rs:90-150](file://crates/demoparser/src/first_pass/parser.rs#L90-L150)
- [second_pass/parser.rs:100-190](file://crates/demoparser/src/second_pass/parser.rs#L100-L190)

### 首遍输入与输出

首遍的输入是原始演示字节和 `ParserInputs`；输出是 `FirstPassOutput`，包含：

| 项 | 说明 |
|---|---|
| `fullpacket_offsets` | 所有全量数据包帧的相对偏移，是多段并行的分割点。 |
| `settings` | 透传的 `ParserInputs` 引用。 |
| `baselines` | 实体基线字节。 |
| `cls_by_id` | 类 ID 到 `Class` 的引用或引用集合。 |
| `qfmap` | 量化浮点映射。 |
| `ge_list` | 游戏事件描述符。 |
| `string_tables` / `stringtable_players` | 字符串表和玩家 userinfo。 |
| `prop_controller` | 属性 ID、友好名、玩家属性和特殊 ID。 |
| `wanted_ticks` | 需要裁剪的目标 tick 集合。 |
| `added_temp_props` | 首遍插入、合并时需要删除的临时属性名。 |
| `wanted_players`、`wanted_other_props`、`wanted_prop_states` | 目标选择器。 |
| `header`、`order_by_steamid`、`list_props` | 文件头和消费者排序需求。 |

首遍不会复制全部属性列数据；它只做必要的协议解码、发送表解析、类信息和偏移采样。

### 第二遍输入与输出

第二遍以 `FirstPassOutput` 和某个偏移点为输入。单线程分支固定从 `16` 开始扫描，而 `multi_threaded` 分支的每个任务使用各自偏移。两者最终都产生 `SecondPassOutput`，再由 `combine_outputs` 合并成 `DemoOutput`。

第二遍的关键流程包括：

1. 跳过 `DemAnimationData`、`DemSendTables`、`DemStringTables`。
2. 解压缩必要帧。
3. 处理 `DemSignonPacket`、`DemPacket`、`DemUserCmd`、`DemFullPacket`、`DemStop`。
4. 在 `parse_all_packets == false` 且首个全量数据包之后提前中断，用于只取起点状态。
5. 生成实体映射、属性列、事件、语音和用户命令差分数据。

**章节来源**
- [first_pass/parser.rs:25-115](file://crates/demoparser/src/first_pass/parser.rs#L25-L115)
- [first_pass/parser.rs:150-200](file://crates/demoparser/src/first_pass/parser.rs#L150-L200)
- [second_pass/parser.rs:85-170](file://crates/demoparser/src/second_pass/parser.rs#L85-L170)

## 线程化决策

线程性判断位于 `first_pass/parser_settings.rs` 的 `check_multithreadability`，并在首遍构造时写入 `is_multithreadable`。判断规则如下：

```mermaid
flowchart TD
    Start(["进入 check_multithreadability"]) --> Usercmd{"玩家属性中包含用户指令相关字段？"}
    Usercmd -->|"是"| No["返回 false"]
    Usercmd -->|"否"| NameLoop{"遍历 wanted_player_props"}
    NameLoop -->|"找到不可并行属性"| No
    NameLoop -->|"全部可并行"| Yes["返回 true"]
```

**图示来源**
- [first_pass/parser_settings.rs:190-205](file://crates/demoparser/src/first_pass/parser_settings.rs#L190-L205)

具体条件：

1. 如果任何玩家属性名属于用户指令差分所需字段，返回不可并行。原因在于用户指令相对于上一个玩家指令进行差分，不能从一个不完整的全量数据包处重新建立差分上下文。
2. 如果玩家属性名出现在 `NON_MULTITHREADABLE_PROPS` 中，也返回不可并行。
3. 其他情况下允许并行。

`Parser::parse_demo` 的实际分支条件还包含额外检查：只有在 `Normal` 模式且可并行时，或者明确指定 `ForceMultiThreaded` 时才进入多进程路径。因此新增不可并行的玩家属性时，必须同时确认以下事项：

- 该属性是否需要用户指令状态。
- 是否应加入 `NON_MULTITHREADABLE_PROPS`。
- 是否会影响 `needed_velocity`、`vector_props_as_lists`、`contains_usercmd_prop` 等周边选择逻辑。

**章节来源**
- [first_pass/parser_settings.rs:130-155](file://crates/demoparser/src/first_pass/parser_settings.rs#L130-L155)
- [first_pass/parser_settings.rs:190-205](file://crates/demoparser/src/first_pass/parser_settings.rs#L190-L205)
- [parse_demo.rs:78-96](file://crates/demoparser/src/parse_demo.rs#L78-L96)

## 多进程结果合并

`second_pass_multi_threaded` 的流程如下：

1. 遍历 `first_pass_output.fullpacket_offsets`。
2. 对每个偏移构造 `SecondPassParser`，调用 `start` 并生成 `SecondPassOutput`。
3. 使用 Rayon 的 `par_iter().map(...).collect()` 并发处理。
4. 若任一分片报错，立即返回错误。
5. 调用 `combine_outputs`。
6. 按需移除不被需要的 tick。
7. 去掉重复的 `player_first_connect` 事件。
8. 给 `item_purchase` 增加 `was_sold` 列。
9. 删除 `item_sold` 事件。

```mermaid
flowchart TD
    A["first_pass_output.fullpacket_offsets"] --> B["rayon IntoParallelRefIterator"]
    B --> C["每个偏移创建 SecondPassParser"]
    C --> D["parser.start(outer_bytes)"]
    D --> E["parser.create_output()"]
    E --> F["collect() 等待全部分片"]
    F --> G{"有错误？"}
    G -->|"是"| H["直接返回 DemoParserError"]
    G -->|"否"| I["combine_outputs()"]
    I --> J["remove_unwanted_ticks()"]
    J --> K["remove_duplicate_player_connects()"]
    K --> L["add_item_purchase_sell_column()"]
    L --> M["remove_item_sold_events()"]
```

**图示来源**
- [parse_demo.rs:98-140](file://crates/demoparser/src/parse_demo.rs#L98-L140)
- [parse_demo.rs:270-340](file://crates/demoparser/src/parse_demo.rs#L270-L340)

### combine_outputs 的合并策略

`combine_outputs` 有两个主要分支：

#### 单分片分支

当只有一个第二遍输出时：

- 克隆首遍的 `prop_controller`，并移除 `added_temp_props` 对应的玩家属性与 `PropInfo`。
- 从 `df_per_player` 剔除 `STEAMID_ID` 和 `NAME_ID`。
- 将 `uniq_prop_names` 转为 `Vec`，排序并去重。
- 用 SteamID 去重 `roster`，保留有效玩家。
- 直接把单个 `SecondPassOutput` 包装为 `DemoOutput`。

#### 多分片分支

当有多个分片时：

- 按每个输出的 `ptr` 排序。
- 累积 `dfs`、`df_per_player`、事件计数器、属性名、聊天、掉落物、玩家元数据、实时名单、事件、皮肤、ConVar、投射物和语音数据。
- 对每列按属性 ID 分组。
- 对每列的分段执行 `extend_from` 拼接，避免复制底层数据。
- 使用 `IntoParIter` 对每列的拼接过程进行并行扩展。
- 删除临时属性，并按相同规则清理 `df_per_player`。
- 多分段 `roster` 按 SteamID 放入 `BTreeMap`，后者自然保留最后一条玩家状态。

`combine_dfs` 的核心设计是：按属性 ID 分组时只移动 `PropColumn` 结构体本身，不复制属性行数据；随后在每个属性桶内按块顺序用 `extend_from` 拼接。注释指出这是多进程路径中主耗时区间的替代方案，并保证与串行追加结果一致。

**章节来源**
- [parse_demo.rs:270-340](file://crates/demoparser/src/parse_demo.rs#L270-L340)
- [parse_demo.rs:340-420](file://crates/demoparser/src/parse_demo.rs#L340-L420)

## 关键组件分析

### entity_handle.rs：网络句柄映射

演示网络句柄由 14 位索引位和 10 位序列化位构成，原生 `CEntityHandle` 使用 15 位索引位，二者不能互相复用同一解码方式。`entity_handle_index` 的职责是把原始 32 位句柄转换为实体索引或无效实体 ID。

关键常量包括索引掩码、无效网络句柄和无效实体 ID。当输入等于无效网络句柄或 `u32::MAX` 时，函数返回 `-1`，而不是将其伪装成一个合法索引。

```mermaid
classDiagram
    class EntityHandle {
        +ENTITY_INDEX_MASK
        +INVALID_NETWORK_HANDLE
        +INVALID_ENTITY_ID
        +entity_handle_index(handle) i32
    }

    class Tests {
        +decodes_handles_reported_in_issue_362()
        +keeps_index_boundaries_separate_from_invalid_handles()
        +resolves_player_weapon_and_event_props_from_network_handles()
    }

    EntityHandle <.. Tests : "断言行为"
```

**图示来源**
- [entity_handle.rs:1-40](file://crates/demoparser/src/entity_handle.rs#L1-L40)
- [entity_handle.rs:40-152](file://crates/demoparser/src/entity_handle.rs#L40-L152)

测试覆盖了边界情况：

- 特定上报句柄应映射到预期玩家索引。
- 索引边界与无效句柄互不冲突。
- 从用户手枪武器属性和事件属性中能恢复武器、投掷物所有者、玩家姓名、玩家健康等额外属性。
- 无效句柄不应覆盖索引为 16383 的有效玩家。
- `PlayerConnect` 事件应能正确建立玩家到控制器的映射。

新增实体字段追踪时，若涉及网络句柄，必须同时验证：

1. 属性是否为 `CHandle`、`CEntityHandle`、`CGameSceneNodeHandle` 或其他引用句柄。
2. 该属性是否在第二遍中映射为玩家、武器、投掷物、控制器或事件属性。
3. 无效句柄是否会污染有效玩家索引。

### maps.rs：地图信息、解码器和枚举映射

`maps.rs` 不仅提供地图语义，还为解析层提供基础类型解码器和枚举映射。核心内容可划分为五组：

| 类别 | 典型成员 | 作用 |
|---|---|---|
| 工厂类型集合 | `FACTORIES_MAP` | 标识需要对象式处理的字段类型。 |
| 回合胜利原因 | `ROUND_WIN_REASON`、`ROUND_WIN_REASON_TO_WINNER` | 把二进制回合原因编码翻译成可读文本及胜者阵营。 |
| 命中部位 | `HIT_GROUP` | 把击打部位编号映射为 `generic`、`head`、`chest` 等语义。 |
| 队伍颜色 | `PLAYER_COLOR` | 把整数队伍色号翻译为 `blue`、`green` 等字符串。 |
| 基础类型解码器 | `BASETYPE_DECODERS`、`BASETYPE_DECODERS2` | 把字符串类型名绑定到布尔、符号、无符号、字符串、二进制块或不缩放解码器。 |
| 按钮映射 | `BUTTONMAP` | 用户按键名到 64 位按键位标志。 |
| 玩家属性友好名 | `CUSTOM_PLAYER_PROP_IDS` | 把 `X`、`Y`、`Z`、`pitch`、`yaw`、`velocity` 等用户输入转为内部属性 ID。 |
| 演示命令解码 | `demo_cmd_type_from_int` | 把整型演示命令转为 `EDemoCommands`。 |

新增实体字段时，如果字段类型不在现有解码表中，需要在相应的基础类型解码器中添加条目；如果字段是枚举，也应考虑加入对应的映射表，避免下游消费方再次手工解析二进制数字。

**章节来源**
- [maps.rs:1-40](file://crates/demoparser/src/maps.rs#L1-L40)
- [maps.rs:40-130](file://crates/demoparser/src/maps.rs#L40-L130)
- [maps.rs:130-201](file://crates/demoparser/src/maps.rs#L130-L201)

## 依赖关系

crate 的外部依赖与内部模块耦合如下：

| 依赖 | 用途 |
|---|---|
| `rayon` | 多段并发处理和列拼接。 |
| `ahash` | 高性能 `AHashMap`、`AHashSet`。 |
| `itertools` | 迭代组合工具。 |
| `snap` | Snappy 解压。 |
| `prost` | Protobuf 消息解码。 |
| `phf` | 编译期哈希映射，减少运行时初始成本。 |
| `memmap2` | 内存映射文件支持。 |
| `csgoproto` | CS2 协议定义和枚举。 |

```mermaid
graph LR
    Demoparser["demoparser crate"] --> Rayon["rayon"]
    Demoparser --> Ahash["ahash"]
    Demoparser --> Iters["itertools"]
    Demoparser --> Snap["snap"]
    Demoparser --> Prost["prost"]
    Demoparser --> Phf["phf"]
    Demoparser --> Memmap["memmap2"]
    Demoparser --> Csgo["csgoproto"]
    First["first_pass"] --> Csgo
    Second["second_pass"] --> Csgo
    First --> Maps["maps.rs"]
    Second --> Maps
    Parse["parse_demo.rs"] --> First
    Parse --> Second
```

**图示来源**
- [Cargo.toml:10-25](file://crates/demoparser/Cargo.toml#L10-L25)
- [first_pass/parser.rs:1-30](file://crates/demoparser/src/first_pass/parser.rs#L1-L30)
- [second_pass/parser.rs:1-30](file://crates/demoparser/src/second_pass/parser.rs#L1-L30)
- [parse_demo.rs:1-25](file://crates/demoparser/src/parse_demo.rs#L1-L25)

## 性能注意事项

1. **`frame_bytes` 必须在任何解析前执行**。它只读取 12–16 字节，但可以避免对被截断录音的错误帧解析。
2. **只开启所需的 player prop**。`check_multithreadability` 和用户指令差分都会限制并行能力。
3. **`wanted_ticks` 应在第二遍之后尽早应用**。`rm_unwanted_ticks` 会在新 `AHashMap` 中重新插入 `slice_to_new` 的结果，适合大属性列。
4. **多进程合并的主要串行成本在列分组**。代码已通过“按列移动 `PropColumn` 结构体 + `extend_from`”避免拷贝属性行数据，并对列级扩展使用并行迭代。
5. **临时属性只在合并阶段清理**，不应依赖它们在中间阶段一直存在。
6. **`CS2_PROF` 环境变量**可同时打开首遍和第二遍的阶段计时。
7. **`force` 模式不等于正确性更强**。`Normal` 已经自动进入可并行的最优分支，`ForceSingleThreaded` 只应在定位线程竞争问题时使用。

## 常见问题排查

| 现象 | 可能原因 | 建议排查位置 |
|---|---|---|
| 多线程路径出现差分异常 | 请求了用户指令相关属性，但未意识到其差分语义 | `check_multithreadability`、`contains_usercmd_prop` |
| 某属性始终为空 | 对应类型未注册解码器，或属性名映射不一致 | `BASETYPE_DECODERS`、`CUSTOM_PLAYER_PROP_IDS` |
| 被截断演示读到未知命令 | 未使用 `frame_bytes` 裁剪尾部 | `frame_bytes`、`HEADER_ENDS_AT_BYTE` |
| 多段合并后属性顺序不符合预期 | 各段列顺序不同，而代码依赖列内分段顺序 | `combine_dfs`、`combine_outputs` |
| `player_first_connect` 事件过多 | 同一玩家多次连接 | `remove_duplicate_player_connects` |
| 购买事件中缺少是否被卖出标记 | `item_purchase` 未经历后续售卖匹配 | `add_item_purchase_sell_column` |
| 有效玩家被无效句柄覆盖 | 网络句柄边界处理有误 | `entity_handle_index` |
| 玩家名或 team 不对 | 多段 roster 没有保留最后一条记录 | `combine_outputs` 的 `roster_by_sid` 逻辑 |
| 第一遍缺失必要数据 | 首遍提前退出后缺少发送表或类信息 | `fallback_if_first_pass_missing_data`、`create_first_pass_output` |

**章节来源**
- [parse_demo.rs:98-140](file://crates/demoparser/src/parse_demo.rs#L98-L140)
- [parse_demo.rs:340-420](file://crates/demoparser/src/parse_demo.rs#L340-L420)
- [first_pass/parser_settings.rs:190-205](file://crates/demoparser/src/first_pass/parser_settings.rs#L190-L205)
- [entity_handle.rs:1-40](file://crates/demoparser/src/entity_handle.rs#L1-L40)

## 结论

`demoparser` 的两层架构把昂贵、易错的协议恢复推迟到第二阶段，并用首遍结果决定如何拆分第二遍的工作单元。维护者的主要责任边界是：

1. **新增玩家属性或实体字段时**，确认是否影响用户指令差分、线程安全、基础类型解码、属性 ID 映射和有效句柄处理。
2. **调整解析入口时**，确认 `ParsingMode` 的实际分支顺序与注释意图是否一致。
3. **合并逻辑改动时**，确保属性列、`df_per_player`、`roster` 和事件计数器的合并结果与串行版本保持一致。
4. **截断演示兼容时**，始终以 `frame_bytes` 作为演示字节入口，不要直接传递外层文件切片。

## 附录：两阶段输入输出契约表

### 第一遍

| 阶段 | 输入 | 输出 |
|---|---|---|
| 首遍扫描 | 原始演示字节、`ParserInputs`、可选 fallback 事件表 | `FirstPassOutput`：全量数据包偏移、协议元信息、字符串表、类信息、属性控制器、头信息与目标选择集 |

### 第二遍

| 阶段 | 输入 | 输出 |
|---|---|---|
| 第二遍单线程 | `FirstPassOutput`、固定起始偏移、外层字节切片 | `SecondPassOutput` |
| 第二遍多线程 | `FirstPassOutput`、多个偏移、外层字节切片 | 多个 `SecondPassOutput` |
| 合并 | 一个或多个 `SecondPassOutput`、`FirstPassOutput`、目标 tick | `DemoOutput` |

### 输出契约要点

- 所有属性列按真实属性 ID 索引。
- `uniq_prop_names` 必须去重且稳定排序。
- `df_per_player` 不包含 `STEAMID_ID` 和 `NAME_ID`。
- 多分段 `roster` 按 SteamID 去重并保持最后一条。
- `item_purchase` 在合并后必须拥有 `was_sold` 字段。
- 最终 `game_events` 不再包含 `item_sold`。
- 无效网络句柄不会污染实体索引。