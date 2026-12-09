# second_pass 模块组织与 SecondPassParser 工作流

<cite>
**本文档引用的文件**   
- [second_pass/mod.rs](file://crates/demoparser/src/second_pass/mod.rs)
- [parser.rs](file://crates/demoparser/src/second_pass/parser.rs)
- [decoder.rs](file://crates/demoparser/src/second_pass/decoder.rs)
- [entities.rs](file://crates/demoparser/src/second_pass/entities.rs)
- [game_events.rs](file://crates/demoparser/src/second_pass/game_events.rs)
- [other_netmessages.rs](file://crates/demoparser/src/second_pass/other_netmessages.rs)
- [parser_settings.rs](file://crates/demoparser/src/second_pass/parser_settings.rs)
- [path_ops.rs](file://crates/demoparser/src/second_pass/path_ops.rs)
- [usercmd_delta.rs](file://crates/demoparser/src/second_pass/usercmd_delta.rs)
- [variants.rs](file://crates/demoparser/src/second_pass/variants.rs)
- [collect_data.rs](file://crates/demoparser/src/second_pass/collect_data.rs)
- [first_pass/parser_settings.rs](file://crates/demoparser/src/first_pass/parser_settings.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构与模块边界](#项目结构与模块边界)
3. [SecondPassOutput：解析结果的只读契约](#secondpassoutput解析结果的只读契约)
4. [start 执行流程与数据依赖顺序](#start-执行流程与数据依赖顺序)
5. [create_output：中间状态到输出的映射](#create_output中间状态到输出的映射)
6. [各子模块职责与跨模块引用关系](#各子模块职责与跨模块引用关系)
7. [多线程约束：为什么结果只能按键拼接](#多线程约束为什么结果只能按键拼接)
8. [输入输出契约总览](#输入输出契约总览)
9. [常见问题排查清单](#常见问题排查清单)
10. [最小可复现实例说明](#最小可复现实例说明)
11. [结论](#结论)

## 简介

`second_pass` 是 `demoparser` crate 的演示第二阶段解析层。它接收第一阶段产出的实体表、字符串表、Game Event 描述列表与属性控制器等信息，把二进制 Demo 帧流重新走一遍，最终产出按时间步排列的属性列式数据、游戏事件、语音数据、武器皮肤记录等结果。

对于刚接触底层演示解析的贡献者而言，最需要掌握的核心认知有三点：

- 第二阶段的主体入口是 `second_pass::parser_settings::SecondPassParser`，它的 `new` 负责“构建状态”，`start` 负责“消费 demo_bytes”，`create_output` 负责“导出产物”。
- `start(demo_bytes)` 并不直接消费用户传入的 chunk；它使用 `self.ptr` 作为当前位置，从传给它的字节切片中继续读取 demo 帧。chunk 级别的偏移由外层 `FirstPassParser` 计算并维护。
- 所有按 tick 累积的字段（entity 索引、handle 映射、prop column）都必须全局单调递增，因此 rayon 并行时不能自由合并任何字段，只能对 key 做 `extend_from_slice` 式的拼接。

## 项目结构与模块边界

`second_pass` 顶层通过 `mod.rs` 显式导出九个公开子模块，并把 `usercmd_delta` 保留为内部模块：

| 模块 | 可见性 | 主要职责 |
|---|---:|---|
| `collect_data` | `pub mod` | 定义 `PropType` 枚举、收集器入口 `SecondPassParser::collect_entities`，以及 `ProjectileRecord`、`ProjectileClassKind`、`CoordinateAxis` 等用于武器和投掷物采集的数据结构。 |
| `decoder` | `pub mod` | 定义 `Decoder` 枚举与 `QfMapper`，并为 `Bitreader` 提供 `decode`、`skip_value`、`fixed_bits` 等方法，按 CS2 基类型分派解码。 |
| `entities` | `pub mod` | 定义 `Entity`、`PlayerMetaData`、`EntityType`、常量 `CONST_PROP_ID_MIN` 以及按需解码用的 `NeededSet` 与 `compute_needed`。 |
| `game_events` | `pub mod` | 定义 `GameEvent`、`EventField`、`GameEventInfo`、`RoundEnd`、`RoundWinReason`，并提供事件发射主流程 `parse_event`、事件描述匹配及额外字段注入。 |
| `other_netmessages` | `pub mod` | 定义 `Class`，并实现 `SVC_GameEvent`、`SVC_SendTable` 之外的网络消息处理：物品掉落、玩家结束信息、排行榜更新、ConVar、语音等。 |
| `parser` | `pub mod` | 定义 `SecondPassOutput`，并在 `SecondPassParser` 上实现 `start`、`read_frame`、`slice_packet_bytes`、`decompress_if_needed`、`parse_packet`、`parse_packet_from_bitreader`、`parse_user_cmd`、`apply_user_cmd` 等帧级流程。 |
| `parser_settings` | `pub mod` | 集中定义 `SecondPassParser`、`VelocitySample`、`Teams`、`ChatMessageRecord`、`EconItem`、`PlayerEndMetaData` 及 `create_output`。 |
| `path_ops` | `pub mod` | 实现 CS2 Field Path 操作码分发 `do_op` 与 `FieldPath`，用于重建变体字段的层级路径。 |
| `usercmd_delta` | 仅本crate可见 | 解析 `CMsgServerUserCmd.delta_data`，提供 `apply_delta`，用于对用户命令增量进行回放。 |
| `variants.rs` | `pub mod` | 定义 `Variant`、`VarVec`、`PropColumn`、`StrDict`、`Sticker`、`InputHistory`、`UserCmdSubtickMove` 等列式与值编码结构。 |

需要注意的是，虽然 `mod.rs` 同时声明了 `pub mod decoder;` 与 `use super::decoder::*;` 这类常见写法，但实际文档中应以 `mod.rs` 的十条导出语句为准；对外部 crate 暴露的是 `second_pass::decoder::Decoder`、`second_pass::variants::Variant` 等路径，模块内则可通过 `super::x::y` 或 `crate::second_pass::x::y` 引用。

```mermaid
graph TB
    second_pass_mod["second_pass/mod.rs"]
    collect_data["collect_data<br/>PropType 收集入口 ProjectileRecord"]
    decoder["decoder<br/>Decoder 基类型分派 QfMapper"]
    entities["entities<br/>Entity EntityType NeededSet"]
    game_events["game_events<br/>GameEvent 事件发射"]
    other_netmessages["other_netmessages<br/>Class 物品掉落 玩家结束"]
    parser_mod["parser<br/>SecondPassOutput start 流程"]
    parser_settings["parser_settings<br/>SecondPassParser create_output"]
    path_ops["path_ops<br/>FieldPath do_op"]
    usercmd_delta["usercmd_delta<br/>apply_delta"]
    variants["variants<br/>Variant VarVec PropColumn StrDict"]

    second_pass_mod --> collect_data
    second_pass_mod --> decoder
    second_pass_mod --> entities
    second_pass_mod --> game_events
    second_pass_mod --> other_netmessages
    second_pass_mod --> parser_mod
    second_pass_mod --> parser_settings
    second_pass_mod --> path_ops
    second_pass_mod --> variants
    parser_mod --> decoder
    parser_mod --> entities
    parser_mod --> variants
    parser_mod --> game_events
    parser_mod --> other_netmessages
    parser_mod --> path_ops
    parser_mod --> usercmd_delta
    parser_mod --> collect_data
    parser_settings --> parser_mod
    parser_settings --> entities
    parser_settings --> decoder
    parser_settings --> other_netmessages
    parser_settings --> variants
    collect_data --> entities
    collect_data --> variants
    game_events --> entities
    game_events --> variants
    game_events --> entities
    other_netmessages --> parser_settings
    decoder --> variants
```

**图表来源** 
- [mod.rs:1-10](file://crates/demoparser/src/second_pass/mod.rs#L1-L10)
- [parser.rs:1-25](file://crates/demoparser/src/second_pass/parser.rs#L1-L25)
- [parser_settings.rs:1-18](file://crates/demoparser/src/second_pass/parser_settings.rs#L1-L18)
- [collect_data.rs:1-20](file://crates/demoparser/src/second_pass/collect_data.rs#L1-L20)
- [game_events.rs:1-20](file://crates/demoparser/src/second_pass/game_events.rs#L1-L20)
- [other_netmessages.rs:1-12](file://crates/demoparser/src/second_pass/other_netmessages.rs#L1-L12)

**小节来源** 
- [second_pass/mod.rs:1-10](file://crates/demoparser/src/second_pass/mod.rs#L1-L10)

## SecondPassOutput：解析结果的只读契约

`SecondPassOutput` 是第二阶段唯一对外暴露的结果结构，字段可以划分为四类：

| 字段 | 类型 | 写入位置 | 含义与消费方式 |
|---|---|---|---|
| `df` | `AHashMap<u32, PropColumn>` | `collect_entities` 推入 `self.output` 后整体移动 | 全量 prop column 映射：key 为属性 id，value 为该属性的时间序列列。 |
| `df_per_player` | `AHashMap<u64, AHashMap<u32, PropColumn>>` | 当开启 `order_by_steamid` 时写入 | 按 steamid 桶拆分的 per-player column，便于上层按玩家维度切分。 |
| `uniq_prop_names` | `AHashSet<String>` | `collect_entities` / 列生成阶段收集属性名 | 本次解析涉及的去重属性名集合，供上层 `cs2df` 生成 JSON Schema 枚举项。 |
| `game_events` | `Vec<GameEvent>` | `parse_event` 推入 | 已过滤并补完后的游戏事件向量。 |
| `chat_messages` | `Vec<ChatMessageRecord>` | `UM_SayText` / `UM_SayText2` 处理流程 | 聊天与服务端广播消息。 |
| `skins` | `Vec<EconItem>` | 玩家结束信息处理 | 每局结束时的玩家皮肤与掉落物品。 |
| `item_drops` | `Vec<EconItem>` | `CS_UM_SendPlayerItemDrops` | 游戏中发生的物品掉落事件。 |
| `convars` | `AHashMap<String, String>` | `net_SetConVar` | 服务器运行期配置变量键值对。 |
| `header` | `Option<AHashMap<String, String>>` | 外部填入（目前构造时为 `None`） | 文件头键值对；当前实现未自动填充。 |
| `player_md` | `Vec<PlayerEndMetaData>` | 玩家结束信息处理 | 来自 `CCSUsrMsgEndOfMatchAllPlayersData` 的玩家收尾元数据。 |
| `roster` | `Vec<PlayerEndMetaData>` | `create_output` 由 `self.players` 推导 | 实体中的实时玩家名单，可作为 `player_md` 为空时的回退源。 |
| `game_events_counter` | `AHashSet<String>` | `parse_event` 登记事件名 | 本次演示中出现过的有效事件名称集合。 |
| `prop_info` | `PropController` | 传入的第二阶段参数 | 属性控制器只读视图，包含 requested props、特殊 id 等。 |
| `projectiles` | `Vec<ProjectileRecord>` | 投掷物采集流程 | 枪械子弹、手雷、燃烧弹等投影轨迹记录。 |
| `ptr` | `usize` | `start` 结束时保持 | 已消费到的 demo 字节偏移，便于外部继续解析剩余数据。 |
| `voice_data` | `Vec<(i32, CsvcMsgVoiceData)>` | `svc_VoiceData` 处理流程 | 带源 player_slot 的原始语音数据包。 |
| `entities` | `Vec<Option<Entity>>` | `parse_packet_ents` 增长 | 每个实体句柄槽的最终实体快照。 |
| `last_tick` | `i32` | `parse_packet_from_bitreader` 与 tick 处理 | 最近一次处理的 tick。 |

这里最容易被误解的是 `header`：它是公共字段，但当前 `SecondPassParser::create_output` 直接赋值为 `None`，不会从服务端信息中回填。因此调用方若需要 header，应通过第一阶段的 `FirstPassOutput.header` 取得，而不应期望第二阶段再解析一次。

**小节来源** 
- [parser.rs:1-25](file://crates/demoparser/src/second_pass/parser.rs#L1-L25)
- [parser_settings.rs:450-530](file://crates/demoparser/src/second_pass/parser_settings.rs#L450-L530)

## start 执行流程与数据依赖顺序

`SecondPassParser::start(demo_bytes)` 的实现模式是“以 `self.ptr` 为窗口起点，逐帧推进”，而不是先做一次 offset slice 然后一次性解析。这意味着：

- 若调用方想对单个 demo 做 chunk 级别并行，应在调用 `start` 前把对应的 demo 字节片段切好，并确保该片段是一个完整的帧边界起点；`demo_bytes` 本身是 `&'a [u8]` 视图，通常就是外层 map 的整个 demo 文件或一个连续 mmap。
- 循环首先检查 `self.ptr + 3 <= demo_bytes.len()`，不足则退出；随后用 `read_frame` 读取命令、tick 与 size。
- `DemSendTables` 与 `DemStringTables` 帧会被跳过，只前进指针。这是为了配合 `only_header` 等逻辑：第二阶段不需要完整解析这些帧的内容，它们由第一阶段完成表结构提取。
- 遇到 `DemAnimationData` 也会跳过。
- 其余帧会进入 `slice_packet_bytes`，失败则丢弃整帧。
- 解压缩通过 `decompress_if_needed` 完成，失败返回 `DemoParserError::DecompressionFailure`。
- 真正的事件分发集中在 `parse_packet_from_bitreader`，其中关键分支包括：
  - `svc_PacketEntities`：解析实体更新；非 fullpacket 场景下立即调用 `collect_entities`。
  - `svc_CreateStringTable` / `svc_UpdateStringTable` / `svc_ClearAllStringTables`：维护 string table。
  - `svc_ServerInfo`：读取服务端信息。
  - `CS_UM_SendPlayerItemDrops`：物品掉落。
  - `CS_UM_EndOfMatchAllPlayersData`：玩家收尾数据。
  - `UM_SayText2` / `UM_SayText`：聊天消息。
  - `net_SetConVar`：ConVar。
  - `net_Tick`：tick。
  - `svc_VoiceData`：语音。
  - `GE_Source1LegacyGameEvent`：游戏事件，放入 `wrong_order_events`，稍后统一排序。
  - `svc_UserCmds`：用户命令增量。
  - `GE_FireBulletsId` / `GE_PlayerBulletHitId`：射击相关自定义事件。

关于 `only_header` 的精确行为，需要注意它属于 **第一阶段** 的配置，定义在 `ParserInputs.only_header`，并由 `FirstPassParser.new` 复制进 `FirstPassParser.only_header`。它在第一阶段的作用是：扫描 demo 并只抽取 sendtable 与 stringtable 等基础表，以便后续只做 schema 分析而不产生大量实体行。第二阶段 `SecondPassParser` 并未再次读取 `only_header`，但它间接继承了这个设计意图：第二阶段在收到 `DemSendTables` / `DemStringTables` 帧时会跳过其负载内容，而依赖第一阶段已经缓存下来的表结构与 `Serializer`。

因此，“`only_header` 只在首次调用时走 header-only 分支”这一约定，更准确的理解是：

- 调用方通常在第一次拿到 demo bytes 时使用 `only_header = true` 运行第一阶段，得到 sendtable、string table、game event 描述、huffman 查找表等。
- 第二次再构造第二阶段解析器，并把第一阶段产出的表、`QfMapper`、`Deserializer`/`Serializer` 视图、`ge_list`、`cls_by_id`、`huffman_lookup_table` 传进去，此时无需再次扫描完整头帧。

```mermaid
flowchart TD
    Start(["start(demo_bytes)"]) --> CheckFrame["读三 varint 帧头"]
    CheckFrame --> Enough{"指针加 3 不超过缓冲区?"}
    Enough -->|否| Done(["结束"])
    Enough -->|是| TypeCheck{"帧类型"}
    TypeCheck -->|发送表/字符串表/动画数据| Skip["跳过 frame.size"]
    TypeCheck -->|停止| Done
    TypeCheck -->|SignonPacket 或 Packet| Slice["切出 payload"]
    Skip --> ReadNext["继续循环"]
    Slice --> Compress{"是否压缩?"}
    Compress -->|是| Decompress["Snap 解压"]
    Compress -->|否| Dispatch["进入 parse_packet_from_bitreader"]
    Decompress --> Dispatch
    Dispatch --> Entity{"svc_PacketEntities?"}
    Entity -->|是| EntParse["解析实体更新"]
    Entity -->|否| Other["其它服务消息分发"]
    EntParse --> Collect{"是否非 fullpacket?"}
    Collect -->|是| CollectTick["collect_entities"]
    Collect -->|否| Next["继续循环"]
    CollectTick --> Next
    Other --> Next
    Next --> ReadNext
    ReadNext --> CheckFrame
```

**图表来源** 
- [parser.rs:90-160](file://crates/demoparser/src/second_pass/parser.rs#L90-L160)
- [parser.rs:250-340](file://crates/demoparser/src/second_pass/parser.rs#L250-L340)

### 数据依赖顺序的重要细节

第二阶段内部并不是严格按照文档目标中列出的“先 parse_sendtables，再 parse_stringtables……”顺序逐个函数驱动，而是把这些能力分散在几个解析点：

1. **实体表必须先存在。** `parse_packet_ents` 在 `svc_PacketEntities` 上修改 `self.entities` 和 `self.baselines`。此后 `collect_entities` 才能通过 `self.entities.get(ent_idx)` 取出实体快照。
2. **property controller 与 Serializer 必须在 start 之前构造。** `SecondPassParser` 字段中包含 `prop_controller`、`qf_mapper`、`cls_by_id`、`ge_list`、`huffman_lookup_table`、`serializers`，这些都是 `&'a` 引用，由第一阶段准备好。
3. **string table 必须随流刷新。** `svc_CreateStringTable`、`svc_UpdateStringTable`、`svc_ClearAllStringTables` 分别由 `parser_settings` 与 `other_netmessages` 中的方法消费，并在遇到字符串型变体时影响取值。
4. **Game Event 描述列表必须已就绪。** `parse_event` 会查询 `self.ge_list`；不存在对应 `eventid` 的描述时，事件会被静默丢弃。
5. **玩家与队伍元数据必须已建立。** `collect_entities` 遍历 `self.players`，而玩家身份来自字符串表和控制器实体的特殊 id。
6. **用户命令增量只能在 baseline 之后应用。** `parse_user_cmd` 会把完整命令写入 `usercmd_baselines`，随后的增量才基于它应用；fullpacket 中的命令不重复注入 baseline。

所以，对贡献者来说最容易理解的模型是：**第一阶段负责“认识数据”，第二阶段负责“跟着时间线重放数据”**。第一阶段产出的一切都是第二阶段只读的“词典”；第二阶段自身维护的只写累加器才是 `SecondPassOutput` 的真实来源。

**小节来源** 
- [parser.rs:90-170](file://crates/demoparser/src/second_pass/parser.rs#L90-L170)
- [parser.rs:230-370](file://crates/demoparser/src/second_pass/parser.rs#L230-L370)
- [parser_settings.rs:120-220](file://crates/demoparser/src/second_pass/parser_settings.rs#L120-L220)
- [first_pass/parser_settings.rs:20-45](file://crates/demoparser/src/first_pass/parser_settings.rs#L20-L45)

## create_output：中间状态到输出的映射

`create_output` 是生命周期末尾的汇总步骤。它把 `Self` 转移为一个 `SecondPassOutput`，其中多数字段是简单直传：

| 输出字段 | 来源字段 | 说明 |
|---|---|---|
| `voice_data` | `self.voice_data` | 原样导出。 |
| `chat_messages` | `self.chat_messages` | 原样导出。 |
| `convars` | `self.convars` | 原样导出。 |
| `df` | `self.output` | 全量属性列。 |
| `game_events` | `self.game_events` | 原样导出。 |
| `skins` | `self.skins` | 原样导出。 |
| `item_drops` | `self.item_drops` | 原样导出。 |
| `header` | 固定为 `None` | 当前不调用方自行填充。 |
| `player_md` | `self.player_end_data` | 来自玩家结束消息。 |
| `roster` | `self.players.values()` | 每个 `PlayerMetaData` 转为 `PlayerEndMetaData`，`team_num` 转成 `i32`。 |
| `projectiles` | `self.projectile_records` | 投掷物记录。 |
| `uniq_prop_names` | 由属性收集过程累积 | 见下文。 |
| `game_events_counter` | `self.game_events_counter` | 去重事件名。 |
| `df_per_player` | `self.df_per_player` | 按 steamid 分桶 column。 |
| `entities` | `self.entities` | 实体快照数组。 |
| `last_tick` | `self.last_tick` | 最后一个处理 tick。 |
| `prop_info` | `self.prop_controller` | 传入的只读控制器视图。 |

### uniq_prop_names 的作用

`uniq_prop_names` 是去重后的属性名字符串集合。第二阶段在请求 wanted props 时会通过 `PropController.prop_infos` 获得一批属性；每次遇到新的属性名都会加入该哈希集合。这个集合之所以去重，是因为上层 cs2df 用它生成 JSON Schema 的枚举值或字段白名单，例如某个字段可能在不同 tick 或不同 demo 里被多次请求，但 schema 只需要出现一次。

因此，`uniq_prop_names` 不是“实体字段全空间”，也不是“某一条实体上的全部 field id”，而是“本次第二阶段解析过程中实际用到的属性名”的闭包集合。如果上层发现某些 expected 字段缺失于该集合，应先检查第一阶段是否正确注册了对应属性。

**小节来源** 
- [parser_settings.rs:450-540](file://crates/demoparser/src/second_pass/parser_settings.rs#L450-L540)
- [collect_data.rs:1-25](file://crates/demoparser/src/second_pass/collect_data.rs#L1-L25)
- [first_pass/parser_settings.rs:20-45](file://crates/demoparser/src/first_pass/parser_settings.rs#L20-L45)

## 各子模块职责与跨模块引用关系

### collect_data：属性收集入口与 PropType

`collect_data` 是“第二阶段的产出写入点”。它定义了 `PropType` 枚举，用途是把属性语义分类：

| `PropType` 值 | 语义 |
|---|---|
| `Team` | 队伍相关属性，需读取 team entity。 |
| `Rules` | 规则实体属性。 |
| `Custom` | 自定义计算属性，如 velocity、按钮掩码、生命值、朝向等。 |
| `Controller` | 控制器实体字段。 |
| `Player` | 直接使用实体 id 取属性。 |
| `Weapon` | 武器实体字段。 |
| `Button` | 按钮掩码派生字段。 |
| `Name` | 玩家名。 |
| `Steamid` | SteamID。 |
| `Tick` | tick。 |
| `GameTime` | 游戏时间。 |

核心函数是 `collect_entities`，其行为可按优先级简化为：

1. 若开启了 tick filter 且当前 tick 不在 wanted set，则只更新速度历史并返回。
2. 若只需武器，则走 `collect_weapons`。
3. 若只需投掷物，则走 `collect_projectiles`。
4. 否则遍历 `self.players`，对所有 wanted prop state info 做状态校验，再对每个 wanted property 写出 column。
5. 当 `order_by_steamid` 为真时，column 写入 `df_per_player`，并按 steamid 桶组织。
6. 对普通字符串属性，先尝试走 `find_prop_str` 快速路径；命中后再走普通 `find_prop`。
7. 结束后根据需要再次更新速度历史。

`ProjectileRecord` 的结构包含可选的 `steamid`、`name`、三维坐标、`tick`、`grenade_type`、`entity_id`。它与 `ProjectileClassKind` 共同决定投射物类是否必须采集、是否有坐标。

**小节来源** 
- [collect_data.rs:15-40](file://crates/demoparser/src/second_pass/collect_data.rs#L15-L40)
- [collect_data.rs:100-220](file://crates/demoparser/src/second_pass/collect_data.rs#L100-L220)

### decoder：Decoder 枚举与基类型分派

`decoder` 模块的 `Decoder` 枚举代表单个字段的底层解码策略。典型成员包括：

- 浮点数族：`QuantalizedFloatDecoder`、`NoscaleDecoder`、`FloatCoordDecoder`、`Fixed64Decoder`、`Fixed8Decoder`、`Fixed8SignedDecoder`、`Fixed8Unsigned64Decoder`。
- 向量族：`VectorNormalDecoder`、`VectorNoscaleDecoder`、`VectorFloatCoordDecoder`、`QanglePitchYawDecoder`、`Qangle3Decoder`、`QangleVarDecoder`、`QanglePresDecoder`。
- 整数族：`UnsignedDecoder`、`SignedDecoder`、`Unsigned64Decoder`、`BaseDecoder`。
- 布尔与复合：`BooleanDecoder`、`ComponentDecoder`、`BinaryBlockDecoder`、`AmmoDecoder`、`GameModeRulesDecoder`。
- `CentityHandleDecoder`：实体句柄的 base id 编码。

对外暴露的关键能力有两处：

- `Bitreader::decode(decoder, qf_map)`：按枚举变体写入 `Variant`，如 `U32`、`I32`、`F32`、`Bool`、`U64`、`String`、`VecXYZ` 等。
- `Bitreader::skip_value(...)`：在不分配字符串和二进制块的前提下跳过该值，这对只读 schema、只统计属性名的场景非常关键。
- `Decoder::fixed_bits(...)`：回答该变体是否需要变长编码；若是定宽，可用于位读取优化。

`QfMapper` 则保存量化浮点表的索引与映射：quantized index → 量化表对象，量化表对象再持有 `fixed_bits`、`skip`、`decode`。缺少索引会回退为 `MalformedMessage`。

**小节来源** 
- [decoder.rs:1-60](file://crates/demoparser/src/second_pass/decoder.rs#L1-L60)
- [decoder.rs:60-160](file://crates/demoparser/src/second_pass/decoder.rs#L60-L160)

### entities：Entity、EntityType 与 NeededSet

`entities` 模块承担两类职责：

1. **实体数据结构**。`Entity` 保存一个实体的属性映射、句柄、基类、entity id 等；`PlayerMetaData` 是玩家侧的元数据，包含 name、steamid、team number、controller entity id 等；`EntityType` 区分普通玩家、AI、观察者、炸弹等类别，用于事件与属性过滤。
2. **按需解码控制**。`CONST_PROP_ID_MIN = 500_000` 表示固定常量 prop id 区，低于它的是常规场 id，更低则是未分配区域。`NeededSet` 用三个存储形状组合表示“哪些 prop id 必须解码”：
   - `bits`：对小于 `CONST_PROP_ID_MIN` 的 id 使用密集 bitset。
   - `large`：大于等于 `CONST_PROP_ID_MIN` 且不属于范围的重明确 id。
   - `ranges`：形如 `[start, end)` 的常量区间，如武器 skin、手套 paint、弹药等。

`compute_needed(pc, settings)` 会从 `PropController` 推导必解码集合：包括玩家标识、队伍、回合计数、武器所有者、血量、朝向、生命状态、 stamina、agent skin、武器、手套、背包、投掷物、枪类等。未知自定义属性会让 `everything = true`，表示无法精确推断依赖。

`NeededSet::contains(id)` 的顺序是：小于 `NORMAL_PROP_ID_MIN` 一律不满足；否则先在 bitset 查找，再用二分查找 large，最后查 ranges。这种结构设计的目标是让高频率的小 id 判定走常数时间，避免哈希开销。

**小节来源** 
- [entities.rs:1-60](file://crates/demoparser/src/second_pass/entities.rs#L1-L60)
- [entities.rs:60-200](file://crates/demoparser/src/second_pass/entities.rs#L60-L200)

### game_events：GameEvent、EventField、EventInfo 与事件发射

`game_events` 模块导出了事件层的主要数据结构：

| 类型 | 用途 |
|---|---|
| `GameEvent` | 事件名、tick 与字段列表。 |
| `EventField` | 字段名与 `Variant` 值。 |
| `GameEventInfo` | 事件描述与键信息聚合。 |
| `RoundEnd` | 回合结束前后值对比。 |
| `RoundWinReason` | 回合胜利原因。 |

模块还维护两类静态过滤名：

- `ENTITIES_FIRST_EVENTS`：`inferno_startburn`、`decoy_started`、`inferno_expire`，这些事件在实体更新之前出现，因此直接返回，不走后续 extra 字段逻辑。
- `REMOVEDEVENTS`：如 `server_cvar`、`player_connect`，已被移除或不再需要。

主流程 `parse_event(bytes)` 的行为是：

1. 若无 wanted events 且没有 `"all"`，直接返回 `None`。
2. 用 `decode_game_event` 反序列化；若 prost 反序列化失败，则回退到只允许 `val_string` 类型变化的原始结构重试，超出 `MAX_GAME_EVENT_FALLBACK_BYTES` 则报错。
3. 在 `ge_list` 中查找描述；找不到则丢弃。
4. 把事件名加入 `game_events_counter`。
5. 若不在 wanted list 且不是 `"all"`，丢弃。
6. 若是被移除事件，丢弃。
7. 遍历 keys，按描述表顺序解码为 `EventField`。
8. 若是 first-events，直接返回新事件。
9. 否则插入 extra 字段、剔除 `userid`、`attacker`、`victim` 等内部字段、清理并压入 `self.game_events`。

**小节来源** 
- [game_events.rs:1-60](file://crates/demoparser/src/second_pass/game_events.rs#L1-L60)
- [game_events.rs:130-220](file://crates/demoparser/src/second_pass/game_events.rs#L130-L220)

### other_netmessages：Class 与 SVC_GameEvent 之外的消息

该模块的 `Class` 由 class id、class name 与 `Serializer` 组成，用于按 class id 选择实体序列化器。

模块还为 `SecondPassParser` 实现若干非标准 svc 消息处理：

| 方法 | 消息 | 效果 |
|---|---|---|
| `parse_item_drops` | `CS_UM_SendPlayerItemDrops` | 按 `WEAPINDICIES` 与 `PAINTKITS` 映射物品和皮肤名，推入 `item_drops`。 |
| `parse_player_end_msg` | `CS_UM_EndOfMatchAllPlayersData` | 解析每位玩家的 items，推入 `player_end_data` 与 `skins`。 |
| `parse_player_stats_update` | `CS_UM_PlayerStatsUpdate` | 保留接口但未实现具体内容。 |
| `parse_file_info` | 文件信息 | 保留接口但未实现具体内容。 |

`OtherNetmessages` 与 `parser_settings` 之间是单向依赖：前者使用 `EconItem`、`PlayerEndMetaData`，不反向引入输出结构。

**小节来源** 
- [other_netmessages.rs:1-125](file://crates/demoparser/src/second_pass/other_netmessages.rs#L1-L125)

### parser：SecondPassOutput 与 start 主循环

`parser.rs` 是帧级编排中枢。除前面讨论的 `SecondPassOutput` 外，它还实现：

- `start`：demo 帧循环。
- `parse_full_packet_and_break_if_needed`：根据 `start_end_offset` 决定是否提前退出，或在非 `parse_all_packets` 模式下只解析第一个 fullpacket。
- `read_frame`：读 demo header varint。
- `slice_packet_bytes`：越界保护，越界视为 `MalformedMessage`。
- `decompress_if_needed`：选择 Snap 解压或直接借用输入切片。
- `resize_if_needed`：复用 buffer 防止频繁 realloc。
- `parse_packet` / `parse_packet_from_bitreader`：真正的 net message 分发。
- `parse_user_cmd`：按 slot 建立或更新 baseline，并应用增量。
- `apply_user_cmd`：把 usercmd 里的 view angles 与 subtick move 写入对应 pawn 的 `props`，包括 `USERCMD_INPUT_HISTORY_BASEID`。

注意 `DemFullPacket` 的处理有两种退出情形：一是 `start_end_offset.end` 已到；二是 `parse_all_packets == false` 且已经不是第一个 fullpacket。后者保证了在非全量解析场景中不会无限扫描后续 fullpacket。

**小节来源** 
- [parser.rs:90-170](file://crates/demoparser/src/second_pass/parser.rs#L90-L170)
- [parser.rs:170-240](file://crates/demoparser/src/second_pass/parser.rs#L170-L240)
- [parser.rs:250-370](file://crates/demoparser/src/second_pass/parser.rs#L250-L370)

### parser_settings：SecondPassParser 配置与输出构造

`parser_settings.rs` 是所有运行时状态的容器，也是理解第二阶段的“地图”。除了 `SecondPassParser` 外，还定义了：

| 类型 | 作用 |
|---|---|
| `VelocitySample` | 保存上一行与上一行的位置，用于计算每秒位移。它会在生命阶段变化或非相邻 tick 时清空历史，从而避免误用重生前后的样本。 |
| `Teams` | 队伍实体 id 槽。 |
| `ChatMessageRecord` | 聊天消息参数字段。 |
| `EconItem` | 经济物品的通用记录结构，含 def_index、paint_index、wear、seed、inventory、entindex、custom_name 等。 |
| `PlayerEndMetaData` | 玩家收尾名、steamid、队伍号。 |

`SecondPassParser` 中还有一组“只读视图 + 可调开关”：

- 只读视图：`qf_mapper`、`prop_controller`、`cls_by_id`、`huffman_lookup_table`、`ge_list`、`stringtable_players`。
- 状态缓存：`serializers`、`cls_bits`、`baselines`、`strings`、`players`、`weapons`、`projectiles`、`needed_ids`、`path_bounds`、`projectile_class_cache`。
- 可调开关：`parse_all_packets`、`parse_entities`、`parse_projectiles`、`parse_grenades`、`parse_weapons`、`parse_inventory`、`parse_usercmd`、`list_props`、`is_debug_mode`、`order_by_steamid`。
- 输出窗口：`output`、`df_per_player`、`game_events`、`chat_messages`、`skin_items`、`item_drops`、`convars`、`player_end_data`、`projectile_records`、`voice_data`。

其中 `needed_mode` 是性能关键点：调试或列出属性时关闭，正常解析时开启，使得解码路径只做最少必要字段的位读取。

**小节来源** 
- [parser_settings.rs:1-120](file://crates/demoparser/src/second_pass/parser_settings.rs#L1-L120)
- [parser_settings.rs:120-220](file://crates/demoparser/src/second_pass/parser_settings.rs#L120-L220)
- [parser_settings.rs:220-460](file://crates/demoparser/src/second_pass/parser_settings.rs#L220-L460)

### path_ops：属性路径操作

`path_ops.rs` 实现了 `FieldPath` 与操作码分发器 `do_op`。`FieldPath` 用长度为 7 的 `i32` 数组和 `last` 游标表示当前变体路径层级，最大路径深度有限，有利于用比较而非 memcmp 做相等判断。

操作码 `do_op` 支持约 39 种路径变换，分为几类：

- 修改当前层级：`plus_one` … `plus_n`。
- push 新层级：push one/two/three left delta zero/non_zero，以及 pack3/pack4/pack5/pack6/pack8 bit 变体。
- pop：`pop_one_plus_one`、`pop_all_but_one_plus_*`、`pop_n_plus_*`、`pop_n_and_non_topographical`。
- 非拓扑复杂路径：`non_topo_complex`、`non_topo_penultimate_plus_one`、`non_topo_complex_pack4_bits`。

任一未知 opcode 返回 `UnknownPathOP`；越界写入返回 `IllegalPathOp`。这两个错误都传播为 `DemoParserError`，因此上层不会因为单条畸形路径导致进程崩溃，而是能报告为协议错误。

**小节来源** 
- [path_ops.rs:1-40](file://crates/demoparser/src/second_pass/path_ops.rs#L1-L40)
- [path_ops.rs:40-120](file://crates/demoparser/src/second_pass/path_ops.rs#L40-L120)

### usercmd_delta：用户命令差分

`usercmd_delta.rs` 的注释清楚说明了它要解决的问题：CS2 的 `codegen_delta_encoder` 发来的 `delta_data` 使用“singular 字段保留 protobuf wire encoding，wire type 7 重置为 declared default，repeated input-history 与 subtick-move 使用 replacement-list 编码”的组合格式。

因此该模块没有用标准 prost 直接 decode，而是：

1. 用轻量 proto 结构表达 `DeltaBaseUserCmdPb`、`DeltaCsgoUserCmdPb` 的 schema。
2. 手工 `read_varint` 定位 field tag + wire type。
3. `MessageSchema` 为 `CsgoUserCmd`、`BaseUserCmd`、`Buttons`、`QAngle`、`InputHistory`、`SubtickMove` 指定 field → wire type 表。
4. `reset_fields` 指定每个 schema 下的 declared default 值。
5. `apply_delta(baseline, delta_data)` 失败时回退为原 baseline，保证 chunk 边界不会因局部错误污染下一个 baseline。

值得注意的是，`apply_delta` 的错误语义是“整体失败”，这正是它能安全用于 chunk 拼接的前提：失败时 caller 不使用损坏结果。

**小节来源** 
- [usercmd_delta.rs:1-40](file://crates/demoparser/src/second_pass/usercmd_delta.rs#L1-L40)
- [usercmd_delta.rs:40-140](file://crates/demoparser/src/second_pass/usercmd_delta.rs#L40-L140)

### variants.rs：变体与列式存储

`variants.rs` 是第二阶段最重要的数据存储层。它分为两层抽象：

**值层 `Variant`**

| 变体 | 典型字段来源 |
|---|---|
| `Bool` | `BooleanDecoder`、`ComponentDecoder`。 |
| `U32` / `I32` / `U64` | 无符号、有符号、entity handle 等。 |
| `F32` | 浮点坐标、模拟时间、量化浮点。 |
| `String` | 名称、自定义文字、二进制块。 |
| `VecXY` / `VecXYZ` | 两维/三维向量、角度。 |
| `StringVec` / `U32Vec` / `U64Vec` | 字符串数组、id 数组。 |
| `Stickers` | 贴纸序列。 |
| `InputHistory` / `UserCmdSubtickMoves` | 用户命令增量回放。 |
| `List` | 一整块数组/vector 字段，例如烟雾弹火焰位置。 |
| `Bytes` | uint8 数组字段，例如弹道体素帧数据。 |

**列层 `PropColumn` + `VarVec`**

`PropColumn` 持有一个 `Option<VarVec>` 与 `num_nones` 计数。`VarVec` 是强类型的变长列，其成员包括 `Bool`、`I32`、`F32`、`U32`、`U64`、`String`、`StringVec`、`U64Vec`、`U32Vec`、`XYVec`、`XYZVec`、`Stickers`、`InputHistory`、`UserCmdSubtickMoves`、`List`、`Bytes`，以及一个特殊优化列 `StrDict`。

`StrDict` 是“字典编码 + 代码表”结构：

- `values` 存 distinct 字符串。
- `codes` 存行号对应的 value index。
- `code_of(s)` 命中则复用 index，未命中才 push new value。
- `push_none()` 写入 sentinel `NONE = u32::MAX`。
- `append(other)` 会把 other 的 values 重映射进 self，使多个 chunk 的字典列可以拼接。
- `slice_to_new(rows)` 支持按 row 取子集。

由于字符串列在大量 tick 里高度重复，这一结构避免了每行一个 `String` 分配。`PropColumn` 的 `PartialEq` 还会把纯 string 列和等价的 StrDict 列视为相等，使 diff 和验证更安全。

此外，`Variant::new(VarVec)` 会为每种 `Variant` 创建一个空的 `VarVec`；`PropColumn::slice_to_new` 支持按 row index 子采样。

**小节来源** 
- [variants.rs:1-60](file://crates/demoparser/src/second_pass/variants.rs#L1-L60)
- [variants.rs:120-200](file://crates/demoparser/src/second_pass/variants.rs#L120-L200)

## 多线程约束：为什么结果只能按键拼接

rayon 对单个 demo 做并发时，理想情况是每个 chunk 独立解析，再把结果合并。但 `SecondPassParser` 中有很多状态对“chunk 起始位置”敏感，尤其是：

1. **实体列表长度必须是全局单调递增的。** 实体是通过 `vec.push` 增长的。chunk A 的第 12 个实体句柄，和 chunk B 的第 1 个实体句柄，二者在同一个 `entities: Vec<Option<Entity>>` 中的语义是同一个实体槽。如果 chunk B 的解析从自己的零开始，就会覆盖实体槽 0。
2. **entity handle → index 映射必须一致。** `entities` 中存放的是按 entity_handle 编号的位置，而 handle 是 demo 会话级概念，不是 chunk 级概念。
3. **prop column 的行偏移必须连续。** `df` 和 `df_per_player` 里的列按 tick 顺序追加；row i 对应第 i 个收集到的 tick。不同 chunk 各自 append 会打乱全局行序。
4. **baseline 和用户命令增量具有连续性。** 用户命令增量是相对于前一个同玩家命令的差，不能在任意 chunk 开头假设 baseline 为空。
5. **Huffman、Serializer、ge_list、cls_by_id 是共享只读视图。** 这部分可以安全地在多核间共享；真正受影响的只是上述可变累加状态。

因此，正确的做法是：

- 把 `cls_by_id`、`huffman_lookup_table`、`ge_list`、`qf_mapper` 等只读状态做成 `Arc` 或共享引用，交给每个 worker。
- 每个 worker 维护独立的 `output`、`df_per_player`、`game_events`、`chat_messages`、`voices`、`projectiles`、`strings`、`baselines` 等可变状态。
- 合并阶段对每个 key 调用 `extend_from_slice` 或 `extend(iter)`，不要做交叉对齐或元素级合并。
- 对 `uniq_prop_names`、`game_events_counter`、`provenance` 这类集合用 `AHashSet::extend` 合并。

如果违反这条规则，可能出现两种错误症状：

- **offset 错误导致错位**：handle 0 被误认为是另一类实体，事件中的 attacker/victim 指向错误 entity id。
- **列错位**：同一属性在不同 chunk 的行数不一致，导致上层 pandas/dataframe 对齐失败或随机 NaN。

**小节来源** 
- [parser_settings.rs:120-220](file://cremod.rs:120-L220)
- [parser.rs:250-370](file://crates/demoparser/src/second_pass/parser.rs#L250-L370)
- [usercmd_delta.rs:1-40](file://crates/demoparser/src/second_pass/usercmd_delta.rs#L1-L40)
- [variants.rs:120-200](file://crates/demoparser/src/second_pass/variants.rs#L120-L200)

## 输入输出契约总览

可以把第二阶段理解为如下函数签名（概念示意）：

```text
输入:
  first_pass_output : FirstPassOutput
  offset          : usize
  outer_bytes     : &[u8]

第一步：new(first_pass_output, only_header, fallback)
  - only_header 已由第一阶段解释；第二阶段通过 &QfMapper/&Serializer 获取 sendtable 元信息。
  - offset 用于确定从哪里继续解析下一帧。

第二步：start(outer_bytes)
  - 从 self.ptr 读取帧。
  - DemSendTables / DemStringTables 帧只前进指针。
  - DemFullPacket → parse_full_packet → parse_packet_ents → collect_entities。
  - 其它网消息写入各自集合。

第三步：create_output() -> SecondPassOutput
  - df、df_per_player、uniq_prop_names、game_events、chat_messages、skins、item_drops、convars、player_md、roster、projectiles、voice_data、game_events_counter 均来自中间状态。
  - ptr 保持到最后一个已消费 byte。
```

下面是读写方向图。

```mermaid
graph LR
    FirstPass["FirstPassOutput<br/>sendtables stringtables ge_list serializers"] --> NewStage["SecondPassParser new"]
    Offset["offset"] --> NewStage
    OuterBytes["outer_bytes"] --> StartLoop["start outer_bytes"]
    NewStage --> StartLoop
    StartLoop --> Entities["entities<br/>写入 Vec Option Entity"]
    StartLoop --> Output["output<br/>df df_per_player"]
    StartLoop --> GameEvents["game_events"]
    StartLoop --> ChatMessages["chat_messages"]
    StartLoop --> ItemDrops["item_drops"]
    StartLoop --> Skins["skins"]
    StartLoop --> Convars["convars"]
    StartLoop --> PlayerMD["player_end_data"]
    StartLoop --> VoiceData["voice_data"]
    StartLoop --> Counter["game_events_counter"]
    StartLoop --> UniqueProps["uniq_prop_names"]
    Output --> CreateOutput["create_output"]
    Entities --> CreateOutput
    GameEvents --> CreateOutput
    ChatMessages --> CreateOutput
    ItemDrops --> CreateOutput
    Skins --> CreateOutput
    Convars --> CreateOutput
    PlayerMD --> CreateOutput
    VoiceData --> CreateOutput
    Counter --> CreateOutput
    UniqueProps --> CreateOutput
    CreateOutput --> SecondPassOutput["SecondPassOutput"]
```

**图表来源** 
- [parser.rs:90-170](file://crates/demoparser/src/second_pass/parser.rs#L90-L170)
- [parser_settings.rs:450-540](file://crates/demoparser/src/second_pass/parser_settings.rs#L450-L540)
- [collect_data.rs:100-220](file://crates/demoparser/src/second_pass/collect_data.rs#L100-L220)

**写入方与填充方对照表**

| 输出字段 | 写入者 | 调用方可预填 |
|---|---|---|
| `df` | `collect_entities` 写入 `self.output` | 否 |
| `df_per_player` | `collect_entities` 在 `order_by_steamid` 分支写入 | 否 |
| `uniq_prop_names` | 属性收集阶段收集 | 否 |
| `game_events` | `parse_event` | 否 |
| `chat_messages` | `UM_SayText2` / `UM_SayText` | 否 |
| `skins` | 玩家结束消息 | 否 |
| `item_drops` | `parse_item_drops` | 否 |
| `convars` | `net_SetConVar` | 否 |
| `header` | `create_output` 固定 `None` | 是，但当前不会自动填充 |
| `player_md` | 玩家结束消息 | 否 |
| `roster` | `create_output` 由 `players` 推导 | 否 |
| `projectiles` | 投掷物收集 | 否 |
| `voice_data` | `svc_VoiceData` | 否 |
| `game_events_counter` | `parse_event` | 否 |
| `entities` | `parse_packet_ents` | 否 |
| `last_tick` | tick 处理 | 否 |
| `ptr` | `start` | 否，由解析消耗 |

**小节来源** 
- [parser.rs:90-170](file://crates/demoparser/src/second_pass/parser.rs#L90-L170)
- [parser_settings.rs:450-540](file://crates/demoparser/src/second_pass/parser_settings.rs#L450-L540)

## 常见问题排查清单

### 问题一：offset 错误导致解析错位

**症状**：第一个解析的实体不是预期实体，或者 `entities` 很短，事件中的 attacker/victim 总是指不到正确 id。

**原因**

- `offset` 没有落在 demo 帧 header 的 command varint 上，而是落在某条 net message 的中间。
- `offset` 超出了 `demo_bytes` 长度，`start` 立刻进入不足 3 字节的退出分支。
- `slice_packet_bytes` 报 `MalformedMessage`，整帧被丢弃。
- 外层线程划分把 frame header 切成两半。

**排查建议**

1. 确认传入 `demo_bytes` 的长度不小于 `offset + 最小帧头`。
2. 确认 `offset` 来自第一阶段记录的 fullpacket 偏移或明确的帧边界。
3. 在 `start` 返回前检查 `out.ptr` 是否大于初始 `offset`。
4. 如果出现 `OutOfBytesError`，说明 chunk 尾部不完整，需要扩大窗口或对齐到 fullpacket。

**小节来源** 
- [parser.rs:90-160](file://crates/demoparser/src/second_pass/parser.rs#L90-L160)
- [parser.rs:200-230](file://crates/demoparser/src/second_pass/parser.rs#L200-L230)

### 问题二：sendtable 缺失导致属性为空

**症状**：`df` 里部分 key 有 column 但全是 none，或部分 tick 的实体属性全空。

**原因**

- `SecondPassParser` 的 `prop_controller`、`qf_mapper`、`serializers`、`cls_by_id` 没有在 `new` 时填好。
- `ge_list` 为空时，`parse_event` 找不到 `eventid` 描述，直接返回 `None`，事件看起来丢失。
- 实体更新到达时，`entities` 槽尚未创建，`find_prop` 取不到对应 `Variant`。
- 自定义属性没有被 `PropController` 注册。

**排查建议**

1. 检查第一阶段是否正常解析了 sendtable 与 stringtable。
2. 检查 `prop_infos` 是否为空；若为空，说明 wanted props 无法映射。
3. 检查 `ge_list` 是否由第一阶段的 `game_event_list` 填充。
4. 检查 `NeededSet::contains` 是否因为 id 太小而被拒绝；小于一千的正常 prop id 会直接返回 false。

**小节来源** 
- [game_events.rs:130-220](file://crates/demoparser/src/second_pass/game_events.rs#L130-L220)
- [entities.rs:60-120](file://crates/demoparser/src/second_pass/entities.rs#L60-L120)
- [first_pass/parser_settings.rs:20-45](file://crates/demoparser/src/first_pass/parser_settings.rs#L20-L45)

### 问题三：only_header 误用在非首 chunk 上

**症状**：非首 chunk 拿不到实体属性，或只拿到了 schema。

**原因**

- `only_header` 是第一阶段设置，第一阶段用它跳过大部分解析以节省内存；第二阶段不直接读它，但它会通过只传入 minimal serializer/state 间接限制输出。
- 如果调用方在每个 chunk 都用 `only_header = true` 启动第一阶段，就不会记录 fullpacket 偏移，也不会建立足够上下文。
- 即使第一阶段完成了 sendtable 解析，第二阶段仍然需要真实的 `cls_by_id`、`serializers`、`qf_mapper`、`ge_list`，而这些必须由非 header-only 的第一次扫描建立。

**排查建议**

1. 只在全量 demo 扫描时用 `only_header = true` 做 schema 抽取。
2. 第二次扫描必须传入完整的 `cls_by_id`、`qf_mapper`、`ge_list`。
3. 若目标是只读属性名集合，仍应保持 `needed_mode` 为打开，让 `needed_ids` 按 wanted props 缩小解码范围，而不是依赖 `only_header` 来“省内存”。

**小节来源** 
- [first_pass/parser_settings.rs:20-45](file://crates/demoparser/src/first_pass/parser_settings.rs#L20-L45)
- [parser_settings.rs:120-220](file://crates/demoparser/src/second_pass/parser_settings.rs#L120-L220)

### 问题四：uniq_prop_names 与 JSON Schema 枚举不一致

**症状**：schema 枚举缺少某个属性名，或多出无用名称。

**原因**

- `uniq_prop_names` 只包含“本次第二阶段解析实际用到”的属性名。
- 如果某个属性只在第一阶段或第三阶段消费，而不经过第二阶段 `collect_entities` 的 wanted prop 路径，就不会出现在集合中。
- 自定义属性的依赖若被标记为 unknown，`NeededSet` 的 fallback 逻辑可能影响是否能稳定解码。

**排查建议**

1. 确认属性已在 wanted props、wanted prop states、events 或 weapons/grenades/projectiles 路径中被请求。
2. 如果是 `ALL` 列举模式，检查 `wanted_events` 或属性名注册方式。
3. 用调试模式或 list props 输出反查 `prop_infos` 的 `prop_name`。

**小节来源** 
- [collect_data.rs:1-40](file://crates/demoparser/src/second_pass/collect_data.rs#L1-L40)
- [first_pass/parser_settings.rs:20-45](file://crates/demoparser/src/first_pass/parser_settings.rs#L20-L45)

### 问题五：线程合并后列长度异常

**症状**：合并后的 df 或 df_per_player 各行对不同属性有不同行数。

**原因**

- 对 `df` 或 `df_per_player` 做了交叉替换、按行对齐、或按 key 覆盖。
- 用户命令增量在没有 baseline 的 chunk 中被当作完整命令应用。
- `projectiles`、`game_events`、`item_drops` 等向量的合并顺序影响了下游 time-based join。

**排查建议**

1. 只使用 `extend` 系列操作。
2. 对 `df_per_player` 先按 `player_steamid` 分桶，再对每个 bucket 内的 id→column 做 extend。
3. 对 usercmd 增量，只有在已知 baseline 的 slot 才调用 `apply_delta`。
4. 保留每个 chunk 的 `last_tick`，以便合并后仍能恢复时序。

**小节来源** 
- [parser.rs:250-370](file://crates/demoparser/src/second_pass/parser.rs#L250-L370)
- [usercmd_delta.rs:1-40](file://crates/demoparser/src/second_pass/usercmd_delta.rs#L1-L40)

### 问题六：game_events_counter 有事件名但 game_events 为空

**症状**：调试时发现计数集合中有事件名，但 `game_events` 中没有该事件的实例。

**原因**

- `parse_event` 先把事件名加入 `game_events_counter`，之后再判断是否在 wanted list。
- 若事件名不在 wanted list 且不是 `"all"`，该方法返回 `Ok(None)`，不会把实例压入 `game_events`。
- 若事件名在 `REMOVEDEVENTS` 中，也会被丢弃。

**排查建议**

1. 确保 wanted events 包含具体事件名或使用 `"all"`。
2. 不要依赖 `game_events_counter` 反推事件数量。
3. 检查事件描述的 key 数量是否与真实 keys 一致，不一致会触发 `MalformedMessage`。

**小节来源** 
- [game_events.rs:130-220](file://crates/demoparser/src/second_pass/game_events.rs#L130-L220)

## 最小可复现实例说明

由于本节只展示调用流程，不展开仓库内具体实现，示例按 API 契约编写。

典型用法可分为三段：

**第一段：准备第一阶段输出**

```rust
let inputs = ParserInputs {
    wanted_player_props: vec!["health".to_string(), "player_name".to_string()],
    wanted_other_props: vec![],
    wanted_prop_states: HashMap::default(),
    wanted_ticks: vec![],
    wanted_events: vec!["all".to_string()],
    parse_ents: true,
    parse_projectiles: false,
    parse_grenades: false,
    parse_weapons: false,
    vector_props_as_lists: false,
    only_header: true,
    only_convars: false,
    huffman_lookup_table: &lookup_table,
    order_by_steamid: false,
    list_props: false,
    fallback_bytes: None,
};
let first_parser = FirstPassParser::new(&inputs);
let mut first_output = first_parser.parse_demo_bytes(&demo_bytes).await?;
```

这里 `only_header = true` 使第一阶段以较小内存代价抽取 sendtable、stringtable、ge_list、serializer 等。

**第二段：构造第二阶段并 start**

```rust
let mut second_parser = SecondPassParser::new(
    &first_output,
    // only_header 已在 first pass 生效；此处只消费第二阶段所需的状态
    first_output.sendtables_only,
    first_output.fallback_bytes,
);
// 传入整个外层 demo 字节视图
let out = second_parser.start(&demo_bytes)?;
```

`offset` 的实际作用点在 `StartPassParser::ptr`：若调用方希望从特定字节继续，需要在 `new` 之前设置该字段。外层 demoparser 在拆分 demo 时也会把对应的 offset 写进 first pass 的 fullpacket offsets 中。

**第三段：取出 SecondPassOutput**

```rust
let output = second_parser.create_output();
// 输出中 df 是按 prop id 索引的列式数据，uniq_prop_names 可用来构造 JSON Schema 枚举。
```

如果需要对整个 demo 做 rayon 并行，推荐形态是：

1. 先用第一个 worker 完成 `only_header = true` 的全局表抽取。
2. 把 `cls_by_id`、`qf_mapper`、`ge_list`、`huffman_lookup_table` 用 `Arc` 共享。
3. 按 fullpacket offset 切割 demo。
4. 每个 worker 返回自己的 `output`、`game_events`、`chat_messages`、`item_drops`、`voice_data`、`projectiles` 与 `df_per_player` 分桶。
5. 合并时按 key extend，不做元素级合并。

**小节来源** 
- [first_pass/parser_settings.rs:20-45](file://crates/demoparser/src/first_pass/parser_settings.rs#L20-L45)
- [first_pass/parser_settings.rs:140-220](file://crates/demoparser/src/first_pass/parser_settings.rs#L140-L220)
- [parser.rs:90-170](file://crates/demoparser/src/second_pass/parser.rs#L90-L170)
- [parser_settings.rs:450-540](file://crates/demoparser/src/second_pass/parser_settings.rs#L450-L540)

## 结论

`second_pass` 的设计目标是在第一阶段完成“认识数据”之后，用一份尽可能小的、面向时间线的解析器重放 demo。它的十个子模块责任清晰：

- `collect_data` 管收集入口与 `PropType`。
- `decoder` 管二进制基类型分派。
- `entities` 管实体结构、type 与按需解码位图。
- `game_events` 管事件描述匹配、过滤与额外字段。
- `other_netmessages` 管非标准服务的物品和收尾消息。
- `parser` 管 demo 帧循环和 netmessage 分发。
- `parser_settings` 管运行时状态与输出构造。
- `path_ops` 管 Field Path 操作。
- `usercmd_delta` 管用户命令增量回放。
- `variants` 管值与列式存储。

第二阶段的难点不在于语法解析，而在于 **状态的所有权与顺序**。`SecondPassParser::new` 接收的是第一阶段产出的只读状态，`start` 消费的是 `demo_bytes` 中以 `ptr` 为基准的剩余帧流，`create_output` 把可变状态打包为不可变的 `SecondPassOutput`。`uniq_prop_names` 等集合只包含真正参与解析的属性名，这正是上层 JSON Schema 生成器所需要的最小稳定枚举域。

多线程使用时务必记住：`entities`、`entities` 句柄映射、prop column 行偏移、usercmd baseline 都具有全局一致性要求；因此 rayon worker 只能产出“按 key 分隔的片”，最终合并时必须 `extend_from_slice`，不能自由替换字段。一旦违反这个规则，最常见的表现就是 offset 错位、属性列为空、事件指向错误实体、以及合并后 DataFrame 行不对齐。