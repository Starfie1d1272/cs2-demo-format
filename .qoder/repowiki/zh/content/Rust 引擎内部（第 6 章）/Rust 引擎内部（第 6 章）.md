# Rust 引擎内部（第 6 章）

<cite>
**本文引用的文件**   
- [Cargo.toml](file://Cargo.toml)
- [crates/cs2df/Cargo.toml](file://crates/cs2df/Cargo.toml)
- [crates/demoparser/Cargo.toml](file://crates/demoparser/Cargo.toml)
- [crates/csgoproto/Cargo.toml](file://crates/csgoproto/Cargo.toml)
- [crates/cs2df/src/lib.rs](file://crates/cs2df/src/lib.rs)
- [crates/cs2df/src/main.rs](file://crates/cs2df/src/main.rs)
- [crates/cs2df/src/batch.rs](file://crates/cs2df/src/batch.rs)
- [crates/cs2df/src/enums.rs](file://crates/cs2df/src/enums.rs)
- [crates/cs2df/src/events.rs](file://crates/cs2df/src/events.rs)
- [crates/cs2df/src/merge.rs](file://crates/cs2df/src/merge.rs)
- [crates/cs2df/src/package.rs](file://crates/cs2df/src/package.rs)
- [crates/cs2df/src/parse.rs](file://crates/cs2df/src/parse.rs)
- [crates/cs2df/src/rounds.rs](file://crates/cs2df/src/rounds.rs)
- [crates/cs2df/src/streams.rs](file://crates/cs2df/src/streams.rs)
- [crates/cs2df/src/validate.rs](file://crates/cs2df/src/validate.rs)
- [crates/demoparser/src/lib.rs](file://crates/demoparser/src/lib.rs)
- [crates/demoparser/src/parse_demo.rs](file://crates/demoparser/src/parse_demo.rs)
- [crates/demoparser/src/first_pass/mod.rs](file://crates/demoparser/src/first_pass/mod.rs)
- [crates/demoparser/src/first_pass/parser.rs](file://crates/demoparser/src/first_pass/parser.rs)
- [crates/demoparser/src/first_pass/prop_controller.rs](file://crates/demoparser/src/first_pass/prop_controller.rs)
- [crates/demoparser/src/second_pass/mod.rs](file://crates/demoparser/src/second_pass/mod.rs)
- [crates/demoparser/src/second_pass/parser.rs](file://crates/demoparser/src/second_pass/parser.rs)
- [crates/demoparser/src/second_pass/game_events.rs](file://crates/demoparser/src/second_pass/game_events.rs)
- [crates/demoparser/src/second_pass/usercmd_delta.rs](file://crates/demoparser/src/second_pass/usercmd_delta.rs)
- [crates/demoparser/src/entity_handle.rs](file://crates/demoparser/src/entity_handle.rs)
- [crates/demoparser/src/bin/parse_bench.rs](file://crates/demoparser/src/bin/parse_bench.rs)
- [crates/csgoproto/src/lib.rs](file://crates/csgoproto/src/lib.rs)
- [crates/csgoproto/src/message_type.rs](file://crates/csgoproto/src/message_type.rs)
- [crates/csgoproto/src/maps.rs](file://crates/csgoproto/src/maps.rs)
</cite>

## 目录

1. [项目定位与阅读方式](#项目定位与阅读方式)
2. [工作区、crate 依赖图与构建配置](#工作区crate-依赖图与构建配置)
3. [cs2df 模块职责矩阵与公开接口](#cs2df-模块职责矩阵与公开接口)
4. [demoparser 两层架构与数据流](#demoparser-两层架构与数据流)
5. [csgoproto Proto 消息解析层](#csgoproto-proto-消息解析层)
6. [包写入与 Manifest 序列化流程](#包写入与-manifest-序列化流程)
7. [主要数据类型与 crate 间传递方式](#主要数据类型与-crate-间传递方式)
8. [基准测试入口 bin/parse_bench.rs](#基准测试入口-binparse_benchrs)
9. [依赖分析](#依赖分析)
10. [性能注意事项](#性能注意事项)
11. [故障排查指南](#故障排查指南)
12. [结论](#结论)

---

## 项目定位与阅读方式

本仓库以三层 Rust crate 为中心，把 CS2 demo 二进制解析、游戏事件还原、ZIP 包导出和格式校验拆成可独立理解的层次：

| 层级 | crate 名 | 目录 | 职责 |
|---|---:|---|---|
| 网络层 | `csgoproto` | `crates/csgoproto` | 存放生成的 protobuf 类型、CS2 网络消息编号枚举以及涂装等静态映射表。 |
| 引擎层 | `parser` | `crates/demoparser` | 实现 DEM 帧、比特流、sendtables/stringtables、属性控制器、实体收集、游戏事件和用户命令差分；对外暴露 `Parser::parse_demo` 与 `DemoOutput`。 |
| 导出层 | `cs2df` | `crates/cs2df` | 消费 `Demoparser` 的原始数据，组装 rounds、kills、damages、replay、duels 等结构化记录，并写入 v3 ZIP 包。 |

对贡献者而言，修改建议优先集中在 `cs2df/src`（字段契约、输出结构）、`demoparser/src/first_pass`（属性列采集）和 `demoparser/src/second_pass`（事件解码），而 `csgoproto` 属于生成产物，应通过代码生成脚本更新，不要在 `maps.rs` / `message_type.rs` 中手工编辑。

```mermaid
graph TB
    DemoFile["DEMO 二进制"] --> Cs2df["导出工具 cs2df"]
    Cs2df --> ParserLib["demoparser 解析器"]
    ParserLib --> CsgoProto["csgoproto 协议定义"]
    CsgoProto --> Protobuf["prost / snap 解码"]
    ParserLib --> DemoEvents["游戏事件与属性列"]
    DemoEvents --> DemoparserOut["DemoOutput"]
    DemoparserOut --> RawDemo["RawDemo 原始结果"]
    RawDemo --> Package["package.rs 包构造"]
    Package --> JsonFiles["JSON 文件列表"]
    JsonFiles --> ZipWriter["zip::ZipWriter"]
```

本图展示整体调用方向，不直接映射单一源文件的类结构，因此不附加图表来源。

---

## 工作区、crate 依赖图与构建配置

### 工作区成员

根 Cargo workspace 使用 `resolver = "2"`，包含三个成员：`crates/csgoproto`、`crates/demoparser`、`crates/cs2df`。这意味着 cargo 命令默认会在三者之间建立依赖关系，例如在根目录运行 `cargo test` 会依次编译全部 crate。

### release profile 优化项

根 `Cargo.toml` 为 release 构建了全局优化配置：

| 键 | 值 | 作用 |
|---|---|---|
| `[profile.release].debug` | `false` | release 构建不包含调试符号。 |
| `[profile.release].lto` | `"thin"` | 启用 thin LTO，适合多 crate 场景下的跨单元优化。 |
| `[profile.dev.package.parser].overflow-checks` | `false` | 让开发构建下 `parser` crate 关闭整数溢出检查，缓解 demoparser 热点路径上的逐 tick 边界检测开销。 |

需要特别注意：`[profile.dev.package.parser]` 只影响 `parser` crate 自身，其依赖不会被同样处理。新增高频 crate 时若出现内存或安全相关 panic，应先确认是否被该策略覆盖。

### crate 依赖摘要

| crate | 关键外部依赖 | 说明 |
|---|---:|---|
| `csgoproto` | `prost 0.13.3`、`phf 0.11`、`strum 0.26`、`winnow 0.7.2` | 仅暴露 lib，不引入运行时重型依赖。 |
| `parser` | `prost`、`snap`、`ahash`、`regex`、`phf_macros`、`derive_more`、`itertools`、`lazy_static`、`bit_reverse`、`memmap2`、`serde`、`libc`、`rayon`、`proc-macro2`、`rand`、`bytes`、`csgoproto` | demoparser 同时承担低层位读取、压缩解压、并行第二遍和消息解码。 |
| `cs2df` | `parser`、`clap`、`serde_json`、`memmap2`、`rayon`、`sha2`、`hex`、`chrono`、`zip`、`flate2`、`jsonschema`、`anyhow`、`ahash`、`tempfile` | 面向用户命令行与 v3 ZIP 包契约。 |

`cs2df` 中的 `[[bin]]` 段将二进制命名为 `cs2df`，源码位于 `src/main.rs`；而 `demoparser` 的 crate 名为 `parser`，因此 `cs2df` 通过 `{ path = "../demoparser" }` 引用它。

**章节来源**

- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/demoparser/Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)
- [crates/csgoproto/Cargo.toml:1-15](file://crates/csgoproto/Cargo.toml#L1-L15)

---

## cs2df 模块职责矩阵与公开接口

`lib.rs` 显式暴露九个 `pub mod`。它们构成从“命令行入口”到“ZIP 输出”的完整链路：

| pub mod | 文件 | 主要职责 | 对其他模块的依赖 |
|---|---|---|---|
| `batch` | `batch.rs` | 扫描目录、按 `-p` 后缀归并逻辑比赛、多线程执行导出、生成 `report.json`。 | `events::round_f64`、`package::{export_demo_merged_with_target, ExportOptions, MatchMeta}`、`parse::ProgressFn`。 |
| `enums` | `enums.rs` | `TeamKey`、`Side`、`GrenadeType`、`EconomyType`、`BombEventKind`、武器归一化与经济分类。 | `serde::Serialize`，无内部 crate 依赖。 |
| `events` | `events.rs` | `Pos3`、`PlayerRow`、`PlayerDirectory`、`MatchRow`、`DeathRawRow`、`KillRow`、`DamageRow`、`BlindRawRow`、`BlindRow`、`BombRawEvent`、`BombRow`。 | `enums`、`rounds::{valid_sid64, PlayerInfoRow, RoundModel, RoundRow}`。 |
| `merge` | `merge.rs` | 对多个 `-pN.dem` 分片进行 tick 偏移、区间裁剪与 `RawDemo` 合并，并提供 `parse_and_merge`。 | `events::round_f64`、`parse::{parse_demo, ParseOptions, ProgressFn, RawDemo}`。 |
| `package` | `package.rs` | `Manifest`、`ToolVersion`、`DemoRef`、`ExportOptions`、`MatchMeta`、ZIP 写入与导出门面函数。 | `enums`、`events::*`、`merge::parse_and_merge`、`parse`、`rounds::build_rounds`、`streams`。 |
| `parse` | `parse.rs` | 核心 `RawDemo` 数据结构、`parse_demo`、`run_parser_ex`、列读取器和采样/窗口计算。 | `parser` 的 first_pass / second_pass 类型、`enums`、`events`、`rounds`、`streams`。 |
| `rounds` | `rounds.rs` | `RoundMarkerRow`、`SideSampleRow`、`PlayerInfoRow`、`RoundWindow`、`RoundModel`、`RoundRow` 及回合窗口重建。 | `enums`。 |
| `streams` | `streams.rs` | `ReplayColumns`、`DuelColumns`、`FireRawRow`、`GrenadeTrajectoryRaw`、回放与击杀窗口流构建。 | `enums`、`events`、`rounds`。 |
| `validate` | `validate.rs` | 验证 ZIP 是否包含 manifest、required/optional keys、内嵌 schema 与 JSON schema 校验。 | `zip`、`serde_json`、`jsonschema`。 |

`parse.rs` 是连接引擎与导出层的枢纽。它负责：

1. 复用 `create_huffman_lookup_table` 的结果，避免重复构建查找表。
2. 根据 `wanted_player_props` / `wanted_other_props` / `wanted_events` / `wanted_ticks` 构建 `ParserInputs`。
3. 通过 `parser::parse_demo::Parser::parse_demo` 拿到 `DemoOutput`。
4. 用 `ColReader` 从 `DemoOutput.df` 与 `PropController` 映射中按友好名或真实属性名取列。
5. 通过 `Variant` 转换辅助函数得到 `i64`、`u64`、`f64`、`bool`、`String`，最终拼装进 `RawDemo`。

**章节来源**

- [crates/cs2df/src/lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [crates/cs2df/src/parse.rs:1-120](file://crates/cs2df/src/parse.rs#L1-L120)
- [crates/cs2df/src/parse.rs:201-400](file://crates/cs2df/src/parse.rs#L201-L400)

---

## demoparser 两层架构与数据流

### 顶层出口

`demoparser/src/lib.rs` 仅重新导出四个可见层：`entity_handle`（私有）、`first_pass`、`maps`、`parse_demo`、`second_pass`。上层不应直接访问内部实现细节，而应以 `Parser` 和 `DemoOutput` 为稳定边界。

### first_pass：DEM 帧、比特流、属性控制器与字符串表

`first_pass/mod.rs` 暴露八个子模块，包括比特读取、帧解析、sendtables 解析、stringtables、属性控制器和设置对象。

核心职责如下：

| 模块 | 职责 |
|---|---|
| `read_bits` | Varint 位读取、Bitreader、比特级错误类型。 |
| `frameparser` | DEM 帧头与帧循环的底层实现位置。 |
| `parser` | 第一遍主循环：读 DEM 帧、区分 `DemSendTables`、`DemFileHeader`、`DemClassInfo`、`DemSignonPacket`、`DemFullPacket` 和 `DemStop`。 |
| `parser_settings` | `ParserInputs`、`FirstPassParser`、Huffman 表、线程安全判断、首尾输出构造。 |
| `prop_controller` | 为需要的玩家/其他属性分配固定 id，维护 `PropInfo`、名称映射和特殊 id。 |
| `sendtables` | sendtables 字段、值字段与序列化器。 |
| `stringtables` | `UserInfo`、字符串表解析与应用。 |

`first_pass/parser.rs` 中的 `FirstPassParser::parse_demo` 从字节流开头读取文件头，然后持续：

1. 用 `read_frame` 读出 `EDemoCommands`、tick 和 size。
2. 解出压缩位与 demo 命令。
3. 解压缩后进入对应分支。
4. 解析字符串表、发送表、类和全量数据包。
5. 返回 `FirstPassOutput`，其中包含 fullpacket 偏移、baseline、属性控制器、类表、游戏事件描述符、字符串表和请求的 tick 集合。

`prop_controller.rs` 定义了数百个属性 id 常量，例如 TICK_ID、STEAMID_ID、ENTITY_ID_ID、各向速度、USERID、WEAPON_NAME、视角 YAW/PITCH、子弹历史、子 Tick 移动、库存、烟雾弹与 C4、装备浮点与贴图等。`PropController` 将这些属性组织为 `prop_infos`，并把真实属性名映射回原始名字，供第二遍解析使用。

**章节来源**

- [crates/demoparser/src/lib.rs:1-5](file://crates/demoparser/src/lib.rs#L1-L5)
- [crates/demoparser/src/first_pass/mod.rs:1-8](file://crates/demoparser/src/first_pass/mod.rs#L1-L8)
- [crates/demoparser/src/first_pass/parser.rs:1-160](file://crates/demoparser/src/first_pass/parser.rs#L1-L160)
- [crates/demoparser/src/first_pass/prop_controller.rs:1-180](file://crates/demoparser/src/first_pass/prop_controller.rs#L1-L180)

### second_pass：实体收集、游戏事件、其他网络消息与用户命令差分

`second_pass/mod.rs` 暴露采集器、解码器、实体、游戏事件、其他网络消息、第二遍解析器、解析设置、路径操作、用户命令差分与变体类型。

| 模块 | 职责 |
|---|---|
| `collect_data` | 属性列向量、`VarVec`、`Variant` 与 projectile 记录等。 |
| `decoder` | QF 编码与属性列解码。 |
| `entities` | `Entity`、`EntityType`、玩家元数据与额外属性聚合。 |
| `game_events` | 游戏事件解析、命中/枪声事件、购买出售追踪。 |
| `other_netmessages` | 非实体包消息分类。 |
| `parser` | `SecondPassParser::start` 的帧循环与第一包截断控制。 |
| `parser_settings` | `SecondPassParser` 结构与专用 id、经济项记录。 |
| `path_ops` | 属性访问路径匹配。 |
| `usercmd_delta` | `CMsgServerUserCmd.delta_data` 差分解码。 |
| `variants` | `InputHistory`、`UserCmdSubtickMove` 等扩展变体。 |

`demoparser/src/parse_demo.rs` 中的 `Parser::parse_demo` 完成两层衔接：

```mermaid
flowchart TD
    Start(["Parser::parse_demo"]) --> FrameSlice["截取有效帧字节<br/>frame_bytes"]
    FrameSlice --> FirstPass["first_pass::FirstPassParser::parse_demo"]
    FirstPass --> FirstOutput{"首次输出"}
    FirstOutput --> MultiCheck{"normal 且允许多线程<br/>或强制多线程"}
    MultiCheck -->|"是"| ParSecond["Rayon 并行启动<br/>SecondPassParser"]
    MultiCheck -->|"否"| SingleSecond["单线程 SecondPassParser::start"]
    ParSecond --> Combine["combine_outputs"]
    SingleSecond --> Combine
    Combine --> Post["去重 player_first_connect<br/>item_purchase/sell 列修正"]
    Post --> Output(["返回 DemoOutput"])
```

**图表来源**

- [crates/demoparser/src/parse_demo.rs:1-200](file://crates/demoparser/src/parse_demo.rs#L1-L200)

`second_pass/parser.rs` 的 `start` 再次遍历 DEM 帧：跳过 `DemAnimationData`、`DemSendTables`、`DemStringTables`，读取 `DemSignonPacket`、`DemPacket`、`DemUserCmd`、`DemFullPacket`、`DemStop`，并通过 `parse_full_packet_and_break_if_needed` 处理 `start_end_offset` 指定的范围。第二遍还维护一个可选的性能统计开关，可通过环境变量采集实体遍历、路径解析和属性解码的时间。

`second_pass/usercmd_delta.rs` 实现了 CS2 `codegen_delta_encoder` 发出的 `delta_data` 布局。它会按 `CsgoUserCmdPb`、`BaseUserCmdPb`、按钮状态、视角、输入历史和子 Tick 移动的 wire type 与字段号推导消息模式，失败时回滚当前玩家基线，保证单个损坏命令不会破坏后续用户命令。

**章节来源**

- [crates/demoparser/src/second_pass/mod.rs:1-10](file://crates/demoparser/src/second_pass/mod.rs#L1-L10)
- [crates/demoparser/src/parse_demo.rs:1-200](file://crates/demoparser/src/parse_demo.rs#L1-L200)
- [crates/demoparser/src/second_pass/parser.rs:1-200](file://crates/demoparser/src/second_pass/parser.rs#L1-L200)
- [crates/demoparser/src/second_pass/usercmd_delta.rs:1-100](file://crates/demoparser/src/second_pass/usercmd_delta.rs#L1-L100)

### 第一遍与第二遍之间的协作者

```mermaid
sequenceDiagram
    participant Client as "cs2df::parse"
    participant DemoParser as "parse_demo::Parser"
    participant First as "first_pass::FirstPassParser"
    participant Second as "second_pass::SecondPassParser"
    participant Stream as "DEMO 字节流"

    Client->>DemoParser: Parser::new(inputs, mode)
    DemoParser->>Stream: frame_bytes()
    DemoParser->>First: parse_demo(bytes, exit_early)
    First->>Stream: read_frame / sendtables / stringtables / classinfo
    First-->>DemoParser: FirstPassOutput
    opt 多线程可用
        DemoParser->>Second: par_iter 每个 fullpacket_offset
        Second->>Stream: start()
    end
    DemoParser->>Second: single threaded or combined output
    Second->>Stream: DemPacket / DemFullPacket / DemUserCmd
    Second-->>DemoParser: SecondPassOutput
    DemoParser-->>Client: DemoOutput
```

**图表来源**

- [crates/demoparser/src/parse_demo.rs:80-200](file://crates/demoparser/src/parse_demo.rs#L80-L200)
- [crates/demoparser/src/first_pass/parser.rs:110-160](file://crates/demoparser/src/first_pass/parser.rs#L110-L160)
- [crates/demoparser/src/second_pass/parser.rs:120-200](file://crates/demoparser/src/second_pass/parser.rs#L120-L200)

`DemoOutput` 是两阶段的最终契约，包含每 tick 的属性列字典、游戏事件数组、皮肤/掉落、聊天消息、convars、header、玩家结尾元数据、live roster、唯一属性名集合、投掷物记录、语音数据和属性控制器。`cs2df::parse.rs` 通过 `ColReader` 与其 `df`、`prop_controller` 配合读取属性。

---

## csgoproto Proto 消息解析层

`csgoproto` 由 `lib.rs` 打开 `maps` 和 `message_type` 两个模块，并将 `protobuf` 模块中的所有生成类型重新导出。该 crate 的核心价值在于三点：

| 文件 | 内容 |
|---|---|
| `protobuf.rs` | 由 protoc/prost 从 proto 定义生成的 CS2 消息类型，例如 `CsvcMsgGameEvent`、`CMsgTeFireBullets`、`CMsgPlayerBulletHit`、`CsgoUserCmdPb`、`CnetMsgTick`、`CsvMsgServerInfo`、`CDemoFullPacket`、`CDemoSendTables`、`CDemoPacket`、`CDemoClassInfo`、`CDemoFileHeader` 等。 |
| `message_type.rs` | CS2 服务端 `NetMessageType` 枚举，包含 `svc_*`、`UM_*`、`CS_UM_*`、`GE_*` 消息编号。 |
| `maps.rs` | 由脚本生成的静态映射表，例如 `PAINTKITS`，以及被 engine 侧使用的 `FRIENDLY_NAMES_MAPPING`、`BUTTONMAP`、`TYPEHM`、`HIT_GROUP`、`ROUND_WIN_REASON` 等。 |

第二遍解析层大量消费这些类型：

- `second_pass/game_events.rs` 使用 `CsvcMsgGameEvent` 解析游戏事件，并用辅助结构降级解码字符串字段。
- `second_pass/parser.rs` 解析 `CnetMsgTick`、`CsgoUserCmdPb`、`CsvcMsgServerInfo`、`CsvcMsgUserCommands`、`CsvcMsgVoiceData`。
- `first_pass/parser.rs` 解码 `CDemoSendTables`、`CDemoFullPacket`、`CDemoPacket`、`CDemoClassInfo`、`CDemoFileHeader` 和 `CsvcMsgGameEventList`。
- 用户命令差分模块使用 `CsgoUserCmdPb`、`CInButtonStatePb`、`CMsgQAngle`、`CBaseUserCmdExecutionNotes`。

值得注意的是，`message_type.rs` 顶部注释声明其为自动生成的禁止手工编辑文件。添加新枚举条目时应通过上游生成器完成，否则容易与实际网络协议漂移。

**章节来源**

- [crates/csgoproto/src/lib.rs:1-5](file://crates/csgoproto/src/lib.rs#L1-L5)
- [crates/csgoproto/src/message_type.rs:1-120](file://crates/csgoproto/src/message_type.rs#L1-L120)
- [crates/csgoproto/src/maps.rs:1-180](file://crates/csgoproto/src/maps.rs#L1-L180)
- [crates/demoparser/src/first_pass/parser.rs:20-60](file://crates/demoparser/src/first_pass/parser.rs#L20-L60)
- [crates/demoparser/src/second_pass/game_events.rs:1-140](file://crates/demoparser/src/second_pass/game_events.rs#L1-L140)

---

## 包写入与 Manifest 序列化流程

### 关键数据结构

`package.rs` 导出的主要导出数据模型如下：

| 类型 | 用途 | 关键字段 |
|---|---|---|
| `Manifest` | ZIP 包清单 | `schema_version`、`exporter`、`parser`、`demo`、`map_name`、`tickrate`、`exported_at`、`files`。 |
| `ToolVersion` | 工具版本对象 | `name`、`version`。 |
| `DemoRef` | 输入 demo 引用 | `hash`、`source_file_name`。 |
| `ExportOptions` | 导出开关 | research、sample_rate、窗口时间、DEFLATE 压缩等级。 |
| `MatchMeta` | 导出中间元信息 | map name、队伍名与比分、各阶段耗时、压缩等级。 |

常量部分记录了规范版本、导出器名称、Cargo crate 版本号、解析器名称与解析器版本。

### 导出主流程

```mermaid
flowchart TD
    Entry(["export_demo_merged_to_file"]) --> Validate["校验 sample_rate >= 1"]
    Validate --> Hash["计算单文件或分片 SHA-256"]
    Hash --> Parse["single: parse_demo<br/>multi: merge.parse_and_merge"]
    Parse --> BuildPackage["build_package_streaming"]
    BuildPackage --> Players["build_players"]
    Players --> Rounds["build_rounds"]
    Rounds --> Events["build_kills/grenades/weapons/blinds/damages/clutches/economies/player_stats/bombs/match"]
    Events --> Shots["build_shots"]
    Shots --> Replay["build_replay"]
    Replay --> Duels["build_duels"]
    Duels --> Manifest["构造 files 映射与 Manifest"]
    Manifest --> ZipWrite["ZipWriter 写入 manifest + 所有 JSON"]
    ZipWrite --> Persist["NamedTempFile persist 到目标 ZIP"]
    Persist --> Meta["返回 zip 字节与 MatchMeta"]
```

**图表来源**

- [crates/cs2df/src/package.rs:120-220](file://crates/cs2df/src/package.rs#L120-L220)
- [crates/cs2df/src/package.rs:221-489](file://crates/cs2df/src/package.rs#L221-L489)

导出路径有两种：

1. `export_demo_merged_to_file`：先把临时 ZIP `persist` 到用户传入的目标路径，再把字节数和 `MatchMeta` 返回给 CLI。
2. `export_demo_merged_with_target`：把持久化过程抽象为闭包，方便 `batch.rs` 自行生成描述性文件名或写回同目录。

ZIP 写入使用 `bufwriter` 加 `zip::write::ZipWriter`。当 `compress_level` 为 0 时使用 `CompressionMethod::Stored`，否则使用 `Deflated`，并且可以通过 `SimpleFileOptions::compression_level` 设置 deflate 等级。必需文件包括 `manifest.json`、`match.json`、`players.json`、`rounds.json`、`player-stats.json`、`player-economies.json`、`kills.json`、`damages.json`、`blinds.json`、`bombs.json`、`grenades.json`、`clutches.json`；`shots.json`、`replay.json`、`duels.json` 仅在构建结果非空时加入，`weapons.json` 则在武器列表非空时加入。

`Manifest.files` 的键是 v3 规范中的逻辑名称，如 `kill`、`damage`、`replay`、`duel`、`shot`、`weapon`，值是 ZIP 中的具体文件名，例如 `kills.json`、`shots.json`、`replay.json`、`weapons.json`。这一映射是消费者读取包时的权威索引。

**章节来源**

- [crates/cs2df/src/package.rs:1-120](file://crates/cs2df/src/package.rs#L1-L120)
- [crates/cs2df/src/package.rs:221-489](file://crates/cs2df/src/package.rs#L221-L489)
- [crates/cs2df/src/main.rs:1-120](file://crates/cs2df/src/main.rs#L1-L120)

---

## 主要数据类型与 crate 间传递方式

### cs2df 内部数据结构

`RawDemo` 是所有下游模块的共同输入。它保存头信息、tickrate、采样率、回合标记、死亡/受伤/火焰/闪光/炸弹事件、手雷投掷与爆炸轨迹、武器生命周期、replay 列、击杀窗口、回合侧面样本、经济原始行、冻结时刻和计时数据。

`streams.rs` 中的 `ReplayColumns` 使用 `Vec<Option<T>>` 对齐每个采样帧，并以字符串字典对武器和位置进行 ID 编码，同时提供 `shift_ticks` 与 `extend_from` 支持分片合并。

`streams.rs` 还导出 `FLAG_ALIVE`、`FLAG_HAS_BOMB`、`FLAG_HAS_DEFUSE_KIT`、`FLAG_HAS_HELMET`、`FLAG_IS_SCOPED`、`FLAG_IS_WALKING`、`FLAG_IS_AIRBORNE`、`FLAG_IS_DUCKING`、`FLAG_IS_IN_RELOAD` 等标志常量，以及 `ANGLE_SCALE` 和 `COORD_SCALE` 这类编码缩放参数。

`rounds.rs` 的 `RoundModel` 是关键查询结构：它把开始、冻结结束、结束三类标记整合成窗口序列，并支持：

- `window_for_round(round_number)`
- `has_round(round_number)`
- `event_end_tick(round_number)`
- `round_for_tick(tick)`
- `round_for_event(tick, total_rounds_played)`

`round_for_event` 会把负 tick 事件回退到下一回合，用于处理回合开始前的事件。

`events.rs` 暴露 `build_match`、`build_players`、`build_kills`、`build_damages`、`build_blinds`、`build_bombs` 等构建函数。`build_match` 从回合获胜次数统计双方比分，并从 header 获取地图、tickrate 和服务器名称。`annotate_trades` 基于 `6 * tickrate` 的窗口查找 trade kill / trade death。

`build_damages` 维护 `(round_number, victim_index)` → 剩余生命值的映射，防止溢出健康伤害；`normalize_hitgroup` 把所有攻击部位映射为 `head`、`chest`、`stomach`、`left_arm`、`right_arm`、`left_leg`、`right_leg`、`gear`、`neck`、`generic`。

`enums.rs` 的 `classify_inventory` 从玩家背包识别主武器、副武器和手雷类型，`normalize_weapon_name` 把 `m4a4`、`ak-47`、`awp` 等常见显示名归一化为 canonical 武器标识。

### cs2df 与 demoparser 之间的数据桥

`cs2df::parse` 的 `run_parser_ex` 把属性名单转换为真实属性名，并在需要时追加 `tick` 和 `steamid`；随后构造 `ParserInputs`，最后调用 `Parser::parse_demo(mmap)`。`DemoOutput` 不是直接向消费者暴露，而是先被转译为 `RawDemo`。这种转换层使导出方不必直接依赖 `second_pass::variants::Variant` 的所有形态。

### 分片间的类型传递

`merge.rs` 的 `shift_part` 必须对每个字段调用 `shift_tick`，这是最容易遗漏的位置。若未来向 `RawDemo` 新增带 tick 的集合，应同步增加这里的 tick 偏移逻辑。`merge_raw` 对每个分片的 `timings` 做累加，对 `replay_ticks` 与 `freeze_ticks` 使用 BTreeSet 合并去重，再对所有 `round_starts`、`deaths`、`hurts`、`fires`、`blinds`、`bomb_events`、`grenade_detonations`、`inferno_expires`、`smoke_expires`、`grenade_throws`、`grenade_trajectories`、`inferno_fires`、`weapon_spans`、`round_side_samples`、`economy_raw` 追加尾部字段，并用 `extend_from` 合并 `ReplayColumns` 和 `DuelColumns`。

### 包消费者可见的最终结构

| 输出文件 | 构建入口 |
|---|---|
| `manifest.json` | `Manifest` |
| `match.json` | `events::build_match` |
| `players.json` | `events::build_players` 的 `rows` |
| `rounds.json` | `rounds::build_rounds` |
| `player-stats.json` | `events::build_player_stats` |
| `player-economies.json` | `events::build_economies` |
| `kills.json` | `events::build_kills` |
| `damages.json` | `events::build_damages` |
| `blinds.json` | `events::build_blinds` |
| `bombs.json` | `events::build_bombs` |
| `grenades.json` | `events::build_grenades` |
| `clutches.json` | `events::build_clutches` |
| `shots.json` | `streams::build_shots` |
| `replay.json` | `streams::build_replay` |
| `duels.json` | `streams::build_duels` |
| `weapons.json` | `events::build_weapons` |

**章节来源**

- [crates/cs2df/src/parse.rs:1-120](file://crates/cs2df/src/parse.rs#L1-L120)
- [crates/cs2df/src/parse.rs:400-500](file://crates/cs2df/src/parse.rs#L400-L500)
- [crates/cs2df/src/merge.rs:1-120](file://crates/cs2df/src/merge.rs#L1-L120)
- [crates/cs2df/src/merge.rs:201-254](file://crates/cs2df/src/merge.rs#L201-L254)
- [crates/cs2df/src/rounds.rs:1-160](file://crates/cs2df/src/rounds.rs#L1-L160)
- [crates/cs2df/src/events.rs:201-450](file://crates/cs2df/src/events.rs#L201-L450)
- [crates/cs2df/src/streams.rs:1-120](file://crates/cs2df/src/streams.rs#L1-L120)
- [crates/cs2df/src/streams.rs:201-350](file://crates/cs2df/src/streams.rs#L201-L350)

---

## 基准测试入口 bin/parse_bench.rs

该入口是一个针对 `parser` crate 的纯解析速度夹具，不经过 `cs2df` 的回合和 ZIP 包装步骤。

### 命令行约定

| 参数 | 含义 | 默认值 |
|---|---|---|
| 第 1 个 | demo 文件路径 | 必填 |
| 第 2 个 | 迭代次数 | `5` |
| 第 3 个 | 模式 | `both`、`st` 或 `mt` |

### 测试负载设计

`wanted_props()` 模拟典型统计数据抓取的工作负载，包括 tick、坐标、三维速度、眼角度、存活状态、队伍编号、激活武器名、前进/左右后退键、开火、行走、空中、闪光持续时间、护甲和经济余额。选择这些属性的目的是覆盖实体与属性解码热路径，而不是只测量极小片段。

### 度量方法

`run_once` 创建 `Parser`，调用 `parse_demo`，用 `Instant` 记录 wall-clock，并通过 `std::hint::black_box(&out.df)` 阻止编译器省略实际结果。如果设置了环境变量 `CS2_CKSUM=1`，它会比较输出 `df` 和 `df_per_player` 的稳定哈希，用作前后改动一致性检查。

`bench` 先做一次热身，排除页面缓存和分支预测器的初始收益，然后把后续 N 次结果排序后输出 min、median、max。`main` 通过 `memmap2::MmapOptions::map` 零拷贝映射 demo，并分别按 `ForceSingleThreaded`、`ForceMultiThreaded` 或两者组合运行。

```mermaid
flowchart LR
    Args["argv: demo.iters.mode"] --> Load["open + memmap2"]
    Load --> Huffman["create_huffman_lookup_table"]
    Huffman --> Warmup["第一次 run_once 热身"]
    Warmup --> Loop["N 次 run_once"]
    Loop --> Sort["排序"]
    Sort --> Report["min median max"]
```

**图表来源**

- [crates/demoparser/src/bin/parse_bench.rs:1-107](file://crates/demoparser/src/bin/parse_bench.rs#L1-L107)

使用方式可归纳为：

- 快速测量单线程：`cargo run -p parser --bin parse_bench <demo.dem> 10 st`
- 快速测量多线程：`cargo run -p parser --bin parse_bench <demo.dem> 10 mt`
- 对比双模式：`cargo run -p parser --bin parse_bench <demo.dem> 10 both`
- 加稳定性校验：在 `CS2_CKSUM=1` 环境中运行同一份 demo。

**章节来源**

- [crates/demoparser/src/bin/parse_bench.rs:1-107](file://crates/demoparser/src/bin/parse_bench.rs#L1-L107)

---

## 依赖分析

### crate 级依赖

```mermaid
graph LR
    CS2DF["cs2df"] --> Parser["parser"]
    Parser --> Csgoproto["csgoproto"]
    Parser --> Prost["prost"]
    Parser --> Snap["snap"]
    Parser --> Rayon["rayon"]
    Parser --> Ahash["ahash"]
    Csgoproto --> Phf["phf"]
    Csgoproto --> Strum["strum"]
    CS2DF --> Clap["clap"]
    CS2DF --> SerdeJson["serde_json"]
    CS2DF --> Zip["zip"]
    CS2DF --> Sha2["sha2"]
    CS2DF --> JsonSchema["jsonschema"]
```

**图表来源**

- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/demoparser/Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)
- [crates/csgoproto/Cargo.toml:1-15](file://crates/csgoproto/Cargo.toml#L1-L15)

### cs2df 内部依赖

```mermaid
graph TD
    Main["main.rs"] --> Batch["batch.rs"]
    Main --> Package["package.rs"]
    Main --> Validate["validate.rs"]
    Package --> Merge["merge.rs"]
    Package --> Parse["parse.rs"]
    Package --> Rounds["rounds.rs"]
    Package --> Streams["streams.rs"]
    Package --> Events["events.rs"]
    Package --> Enums["enums.rs"]
    Merge --> Parse
    Events --> Enums
    Events --> Rounds
    Streams --> Events
    Streams --> Rounds
    Streams --> Enums
    Parse --> Parser["demoparser crate"]
```

**图表来源**

- [crates/cs2df/src/main.rs:1-20](file://crates/cs2df/src/main.rs#L1-L20)
- [crates/cs2df/src/package.rs:1-40](file://crates/cs2df/src/package.rs#L1-L40)
- [crates/cs2df/src/events.rs:1-20](file://crates/cs2df/src/events.rs#L1-L20)
- [crates/cs2df/src/streams.rs:1-10](file://crates/cs2df/src/streams.rs#L1-L10)
- [crates/cs2df/src/merge.rs:1-10](file://crates/cs2df/src/merge.rs#L1-L10)
- [crates/cs2df/src/parse.rs:1-40](file://crates/cs2df/src/parse.rs#L1-L40)

没有明显的循环依赖：`cs2df` 内部依赖方向从 CLI → package → parse/events/rounds/streams → enums，`merge` 反向依赖 `parse`，但均不构成环。

**章节来源**

- [crates/cs2df/src/lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [crates/cs2df/src/package.rs:1-40](file://crates/cs2df/src/package.rs#L1-L40)

---

## 性能注意事项

1. **整数溢出检查已关闭**。`Cargo.toml` 对 `parser` crate 的 dev profile 设置 `overflow-checks = false`，这是合理的热点优化，但新增边界检查时应保持谨慎，避免掩盖语义错误。
2. **release 使用 thin LTO**。若某 crate 未被正确注册为 `package.parser` 风格优化目标，可能享受不到同样的 dev 配置。
3. **解析决策在 `parse_demo`**。`Normal` 模式下若 `check_multithreadability` 通过且未强制单线程，第二遍会对 fullpacket 偏移做 `par_iter`。如需复现特定行为，可设置 `ParsingMode::ForceSingleThreaded` 或 `ForceMultiThreaded`。
4. **`CS2_PROF` 打开第二遍性能细分**。第二遍 `start` 内部通过 `prof_on()` 决定是否输出实体收集、路径解析与属性解码时间。
5. **Huffman 查找表通过 `OnceLock` 缓存**，避免每次解析文件都重建。
6. **`ReplayColumns.extend_from`** 会重建武器和位置字典的重映射，多次拼接时应避免不必要的中间复制。
7. **批量导出使用线程池**，默认 worker 数为任务数与队列大小限制后的合理值；`fail_fast` 会通过原子布尔通知其他 worker 尽早退出。
8. **ZIP 写入统一使用 `NamedTempFile`**，可以避免部分写入污染目标文件。

[本节为通用指导，不直接分析具体代码行，因此不附加章节来源。]

---

## 故障排查指南

### 常见问题与定位线索

| 现象 | 可能原因 | 优先检查 |
|---|---|---|
| demo 找不到 | CLI 提前校验不存在的路径 | `main.rs` 的 `demo.exists()` 分支。 |
| `--sample-rate` 报错 | 小于 1 | `ExportOptions` 约束和 `export_demo_merged_with_target` 的 ensure。 |
| 分片合并后时间错位 | `shift_part` 缺少新字段的 tick 偏移 | `merge.rs` 的 `shift_part`。 |
| 分片回合重复 | `merge_raw` 未保留正确的 round number 区间 | `round_of` 与 `prev_max` 过滤。 |
| 死亡/伤害没有回合号 | 事件 tick 落在回合冻结结束前 | `active_event_round_number` 的冻结结束与事件结束检查。 |
| 枪伤伤害大于 100 | 健康扣减未按剩余生命值钳制 | `build_damages` 的 `remaining_health` 映射。 |
| `manifest.json` 缺失 | ZIP 内容不完整 | `validate.rs::validate_zip` 的 required key 检查。 |
| ZIP 中文件路径不匹配 | `files` 映射与写入不一致 | `build_package_streaming` 中 files 插入顺序与条件写入。 |

### 校验逻辑

`validate.rs` 内置 11 个 required keys 和 4 个 optional keys，并为每个 schema key 提供嵌入 JSON Schema。它支持两种 spec 源：

- `--spec` 指定外部目录，读取 `<name>.schema.json` 并编译 JSON Schema。
- 未指定时使用 `embedded_schema_str` 内嵌的 schema。

校验还会检查：

- ZIP 是否包含 `manifest.json`。
- `schemaVersion` 是否为 `cs2-demo-format/3.0` 或 `cs2-demo-format/3.1`。
- `files` 中的 required 键是否存在。
- `files` 中是否有未知键。
- 每个声明的文件是否真的存在于 ZIP。
- required 缺失报 error，optional 缺失报 warning。

`decode_delta` 用于把增量编码恢复为绝对值，便于校验端重新展开列。

**章节来源**

- [crates/cs2df/src/main.rs:80-170](file://crates/cs2df/src/main.rs#L80-L170)
- [crates/cs2df/src/merge.rs:1-120](file://crates/cs2df/src/merge.rs#L1-L120)
- [crates/cs2df/src/events.rs:201-280](file://crates/cs2df/src/events.rs#L201-L280)
- [crates/cs2df/src/events.rs:450-550](file://crates/cs2df/src/events.rs#L450-L550)
- [crates/cs2df/src/validate.rs:1-180](file://crates/cs2df/src/validate.rs#L1-L180)

---

## 结论

这个 Rust 引擎可以看作一条清晰的流水线：

1. `csgoproto` 提供网络消息类型、消息编号和静态映射。
2. `demoparser` 第一遍解析 DEM 帧、sendtables 和 stringtables，建立属性控制器；第二遍解析实体、游戏事件、其他网络消息和用户命令差分。
3. `cs2df` 消费 `Demoparser` 的输出，构建 `RawDemo`，再生产 rounds、kills、damages、replay、duels 等结构化数据。
4. `package.rs` 构造 `Manifest`，用 zip writer 写入 JSON 文件。
5. `validate.rs` 用 JSON Schema 验证包契约。
6. `bin/parse_bench.rs` 为 `parser` crate 提供可复现的吞吐量基准。

二次开发时建议遵循以下实践：

- 新增输出字段优先考虑 `events` 或 `streams` 的数据集，而不是随意扩大 `RawDemo`。
- 新增带 tick 的原始数据集时，必须同步更新 `merge.rs` 的 `shift_part`。
- 新增 CSV/proto 消息枚举或静态映射时，不要手工改 `csgoproto` 生成文件。
- 修改 demoparser 时优先通过 `CS2_PROF` 与 `parse_bench` 验证耗时变化，再通过 `CS2_CKSUM` 验证输出一致性。
- 修改 cs2df 导出逻辑时，通过 `Validate` 命令确保 ZIP schema 仍通过契约校验。