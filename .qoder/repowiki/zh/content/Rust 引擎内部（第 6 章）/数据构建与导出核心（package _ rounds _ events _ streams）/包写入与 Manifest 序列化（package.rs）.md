# 包写入与 Manifest 序列化（package.rs）

<cite>
**本文引用的文件**
- [package.rs](file://crates/cs2df/src/package.rs)
- [main.rs](file://crates/cs2df/src/main.rs)
- [check-versions.ts](file://scripts/check-versions.ts)
- [events.rs](file://crates/cs2df/src/events.rs)
- [parse.rs](file://crates/cs2df/src/parse.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [streams.rs](file://crates/cs2df/src/streams.rs)
- [merge.rs](file://crates/cs2df/src/merge.rs)
- [lib.rs](file://crates/cs2df/src/lib.rs)
</cite>

## 目录

1. [文档定位](#文档定位)
2. [项目结构中的模块位置](#项目结构中的模块位置)
3. [常量与工具版本元数据](#常量与工具版本元数据)
4. [数据结构与 JSON 命名约定](#数据结构与-json-命名约定)
5. [Demo SHA-256 流式哈希算法](#demo-sha-256-流式哈希算法)
6. [两个公共导出入口](#两个公共导出入口)
7. [分阶段数据构建与时序统计](#分阶段数据构建与时序统计)
8. [Manifest、MatchMeta 与 files 映射规则](#manifestmatchmeta-与-files-映射规则)
9. [ZipWriter 流式落盘流程](#zipwriter-流式落盘流程)
10. [从 main.rs 到 build_package_streaming 的完整调用链](#从-mainrs-到-build_package_streaming-的完整调用链)
11. [依赖关系分析](#依赖关系分析)
12. [常见问题与排查建议](#常见问题与排查建议)
13. [性能与扩展要点](#性能与扩展要点)
14. [结论](#结论)

## 文档定位

本文面向 cs2-demo-format 项目的贡献者，聚焦 `crates/cs2df/src/package.rs` 如何把解析后的演示数据转换为一套 ZIP 包。阅读者无需深入 Rust 语法细节，只要按“数据构建 → 清单生成 → ZIP 写盘 → 持久化”这条主线理解即可。

包模块承担四个关键职责：

| 职责 | 核心内容 |
|---|---|
| 版本契约 | 定义 schema 版本、导出器名称与版本、解析器名称与版本 |
| 数据契约 | 定义 `Manifest`、`MatchMeta`、`ExportOptions`、`ToolVersion`、`DemoRef` |
| 数据组装 | 调度各 `build_*` 函数并按空结果决定是否写入可选 JSON |
| 落盘策略 | 用 `NamedTempFile` + `ZipWriter` 流式写入，再交给外部闭包完成持久化 |

```mermaid
flowchart TD
    Cli["命令行参数"] --> Main["main.rs Export 分支"]
    Main --> PublicApi["export_demo_merged_to_file"]
    PublicApi --> TargetApi["export_demo_merged_with_target"]
    TargetApi --> Hash["计算 demo_hash"]
    Hash --> ParseStage{"单文件或分段合并"}
    ParseStage -->|单文件| ParseDemo["parse_demo"]
    ParseStage -->|多段| MergeParse["parse_and_merge"]
    ParseDemo --> Streaming["build_package_streaming"]
    MergeParse --> Streaming
    Streaming --> BuildPhases["players → rounds → events → shots → replay → duels"]
    BuildPhases --> ZipWrite["ZipWriter 流式写入"]
    ZipWrite --> Commit["commit 闭包持久化"]
```

**图表来源**
- [main.rs:110-170](file://crates/cs2df/src/main.rs#L110-L170)
- [package.rs:115-145](file://crates/cs2df/src/package.rs#L115-L145)
- [package.rs:147-206](file://crates/cs2df/src/package.rs#L147-L206)
- [package.rs:207-489](file://crates/cs2df/src/package.rs#L207-L489)

## 项目结构中的模块位置

`cs2df` crate 将演示格式 v3 的导出逻辑拆分为多个文件：

| 文件 | 角色 |
|---|---|
| [main.rs](file://crates/cs2df/src/main.rs) | 命令行解析、参数校验、进度输出、错误退出码 |
| [package.rs](file://crates/cs2df/src/package.rs) | 版本常量、导出数据结构、ZIP 打包入口 |
| [events.rs](file://crates/cs2df/src/events.rs) | match、players、rounds、kills、grenades 等事件构建 |
| [rounds.rs](file://crates/cs2df/src/rounds.rs) | 回合建模 |
| [streams.rs](file://crates/cs2df/src/streams.rs) | shots、replay、duels 等流式统计构建 |
| [merge.rs](file://crates/cs2df/src/merge.rs) | 分段 `.dem` 文件的解析与合并 |
| [parse.rs](file://crates/cs2df/src/parse.rs) | 单次 demo 解析、`RawDemo`、`ParseOptions`、`ProgressFn` |
| [lib.rs](file://crates/cs2df/src/lib.rs) | 对外暴露模块组合 |
| [batch.rs](file://crates/cs2df/src/batch.rs) | 批量导出工作器 |

包模块本身不直接依赖具体游戏实体协议类型，而是通过上述模块提供的构建函数消费 `RawDemo`。

**小节来源**
- [package.rs:1-25](file://crates/cs2df/src/package.rs#L1-L25)
- [main.rs:1-10](file://crates/cs2df/src/main.rs#L1-L10)

## 常量与工具版本元数据

模块顶层定义了五个公开常量，用于声明包的契约版本以及记录导出链路中的工具信息。

| 常量 | 值或来源 | 语义 |
|---|---|---|
| `SCHEMA_VERSION` | `"cs2-demo-format/3.1"` | 当前 manifest 所使用的 schema 版本标识 |
| `EXPORTER_NAME` | `"cs2df"` | 导出器的内部名称 |
| `EXPORTER_VERSION` | `env!("CARGO_PKG_VERSION")` | 编译期从 `Cargo.toml` 注入的 crate 版本 |
| `PARSER_NAME` | `"demoparser"` | 使用的演示解析库名称 |
| `PARSER_VERSION` | `"0.42.2+39942c7"` | 解析器固定版本字符串 |

`EXPORTER_VERSION` 使用 Cargo 宏在构建时读取包版本号，因此发布包中该字段会随 crate 版本变化。与之对应，`PARSER_NAME` 和 `PARSER_VERSION` 是手动维护的解析器识别字段；修改解析器版本时应同步确认下游消费者是否仍能正确消费。

### 三处版本同步校验关系

`schemas/index.ts` 被 `check-versions.ts` 解析并与其他发布源比对，但本模块直接参与发布的契约常量为：

```text
"cs2-demo-format/3.1"
```

该常量最终进入 `Manifest.schema_version`，形成 schema 版本与实际包写入行为之间的契约。若下游需要新增校验规则，常见做法是在 TypeScript 侧增加对 `cs2-demo-format/X.Y` 的断言，从而与常量保持一致。

**小节来源**
- [package.rs:26-32](file://crates/cs2df/src/package.rs#L26-L32)
- [package.rs:370-400](file://crates/cs2df/src/package.rs#L370-L400)
- [check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)

## 数据结构与 JSON 命名约定

### ToolVersion

`ToolVersion` 表示某个工具的“名称 + 版本”二元组。它同时服务于导出器和解析器。

| 字段 | 类型 | JSON 键名 |
|---|---|---|
| `name` | `String` | `name` |
| `version` | `String` | `version` |

由于整个结构体标注了 `#[serde(rename_all = "camelCase")]`，而这两个字段首字母已经小写，因此 JSON 键名不会发生驼峰变形。

### DemoRef

| 字段 | 类型 | 语义 |
|---|---|---|
| `hash` | `Option<String>` | 输入 demo 的 SHA-256 十六进制串；无法读取时为 `null` |
| `source_file_name` | `Option<String>` | 第一个 demo 路径的文件名；没有文件名时为 `null` |

### Manifest

这是包内 `manifest.json` 的直接映射。

| 字段 | 类型 | JSON 键名 |
|---|---|---|
| `schema_version` | `String` | `schemaVersion` |
| `exporter` | `ToolVersion` | `exporter` |
| `parser` | `ToolVersion` | `parser` |
| `demo` | `DemoRef` | `demo` |
| `map_name` | `String` | `mapName` |
| `tickrate` | `i64` | `tickRate` |
| `exported_at` | `String` | `exportedAt` |
| `files` | `BTreeMap<String, String>` | `files` |

### MatchMeta

这是包落盘完成后返回给调用方的运行期元数据。它不会被序列化进 ZIP，主要用于上层统计耗时、队伍信息与压缩设置。

| 字段 | 类型 | 说明 |
|---|---|---|
| `map_name` | `String` | 来自已构建的 `match_json.map_name` |
| `team_a_name` | `Option<String>` | A 队名称 |
| `team_a_score` | `i64` | A 队得分 |
| `team_b_name` | `Option<String>` | B 队名称 |
| `team_b_score` | `i64` | B 队得分 |
| `timings_seconds` | `BTreeMap<String, f64>` | 各阶段耗时 |
| `compress_level` | `u32` | 实际使用的压缩等级 |

### ExportOptions

| 字段 | 类型 | 默认值 | 来源 CLI 选项 |
|---|---|---:|---|
| `research` | `bool` | `false` | `--research` |
| `sample_rate` | `i64` | `8` | `--sample-rate` |
| `window_before_ms` | `i64` | `2000` | `--window-before` |
| `window_after_ms` | `i64` | `1000` | `--window-after` |
| `compress_level` | `u32` | `3` | `--compress-level` |

`Default` 实现仅负责字段初始值；CLI 层还会做范围检查，例如 `compress_level > 9` 时直接报错。

### serde(rename_all = "camelCase") 的影响

整个 `package` 模块中的 `Serialize` 结构体共享同一命名策略，因此：

- Rust 字段 `sample_rate` → JSON `sampleRate`
- Rust 字段 `window_before_ms` → JSON `windowBeforeMs`
- Rust 字段 `tickrate` → JSON `tickRate`
- Rust 字段 `team_a_name` → JSON `teamAName`
- Rust 字段 `compress_level` → JSON `compressLevel`
- Rust 字段 `bombs` → JSON `bombs`

需要注意：这一策略作用于所有带 `#[derive(Serialize)]` 的结构体。如果新增字段未保持 `snake_case`，就会得到意外的 JSON 键名，这也是建议在定义结构体后立即查看序列化产出的原因。

**小节来源**
- [package.rs:34-113](file://crates/cs2df/src/package.rs#L34-L113)
- [package.rs:370-400](file://crates/cs2df/src/package.rs#L370-L400)
- [package.rs:402-410](file://crates/cs2df/src/package.rs#L402-L410)
- [main.rs:27-89](file://crates/cs2df/src/main.rs#L27-L89)

## Demo SHA-256 流式哈希算法

`sha256_file` 采用流式方式计算单个 demo 文件的 SHA-256，避免一次性把完整文件载入内存。

| 步骤 | 实现方式 |
|---|---|
| 打开文件 | `File::open(path)`，失败透传 |
| 缓冲读入 | `BufReader::with_capacity(1 << 20, f)`，即 1 MiB 缓冲区 |
| 哈希实例 | `Sha256::new()` |
| 循环更新 | 每次最多读 1 MiB，非零则 `hasher.update(&buf[..n])` |
| 读取结束 | 读到 0 字节时跳出循环 |
| 输出 | `hex::encode(hasher.finalize())` |

### 单文件分支

当只有一个 demo 路径时，`demo_hash` 直接为 `sha256_file(dem_paths[0]).ok()`。这里的 `ok()` 会把 I/O 失败转换为 `None`，而不是向上抛出错误。

### 多文件拼接分支

当传入多个 `.dem` 分段文件时，算法先构造一个新的 `Sha256` 实例，然后依次计算每个文件的十六进制 SHA-256 串，再用 `h.update(hex_str.as_bytes())` 把这些十六进制文本作为原始字节拼接进去。全部成功后才 `hex::encode(h.finalize())`；任何一个文件读取失败都会把标志改为失败，最终返回 `None`。

```mermaid
flowchart TD
    Start(["开始计算 demo_hash"]) --> Count{"demo 数量"}
    Count -->|1| Single["读取单个文件"]
    Single --> ReadOk{"文件可读？"}
    ReadOk -->|否| ReturnNone["demo_hash 为 None"]
    ReadOk -->|是| EncodeSingle["SHA-256 转十六进制"]
    EncodeSingle --> ReturnSingle["返回单个十六进制串"]

    Count -->|多段| LoopStart["初始化 Sha256 与新栈"]
    LoopStart --> LoopNext["读取下一个 demo"]
    LoopNext --> FileOk{"读取成功？"}
    FileOk -->|否| FailAll["标记失败并终止"]
    FileOk -->|是| UpdateHash["把十六进制串写入哈希上下文"]
    UpdateHash --> MoreFiles{"还有更多 demo？"}
    MoreFiles -->|是| LoopNext
    MoreFiles -->|否| EncodeFinal["hex::encode"]
    FailAll --> ReturnNone
    EncodeFinal --> ReturnCombined["返回拼接后的十六进制串"]
```

**图表来源**
- [package.rs:115-142](file://crates/cs2df/src/package.rs#L115-L142)
- [package.rs:147-173](file://crates/cs2df/src/package.rs#L147-L173)

### 失败回退设计

该设计让 demo hash 成为一个可选诊断字段：

- 正常导出不会因为 demo 不可读而整体失败
- 可观测性通过 manifest 中的 `demo.hash` 保留
- 如果后续需要强制要求 demo 可读取，应改为 `Err` 传播，而不是静默降级

**小节来源**
- [package.rs:115-142](file://crates/cs2df/src/package.rs#L115-L142)

## 两个公共导出入口

### export_demo_merged_to_file

这是最常见的公开接口，签名为：

- 输入：demo 路径切片、目标 ZIP 路径、`&ExportOptions`、可选进度回调
- 返回：`(u64 bytes, MatchMeta)`

它的内部逻辑包括：

1. 从输出 ZIP 路径推导父目录；没有父目录时回退到当前目录。
2. 调用泛型版本 `export_demo_merged_with_target`，并把 `NamedTempFile.persist(out_zip)` 包装成 `commit` 闭包。
3. 忽略中间输出的临时路径，只保留字节数与 `MatchMeta`。

持久化失败会被转为 anyhow 错误，并附加包含目标路径上下文的提示。

### export_demo_merged_with_target

该函数接收一个泛型闭包 `F: FnOnce(NamedTempFile, &MatchMeta) -> Result<PathBuf>`，负责把临时 ZIP 文件交给外部决定如何持久化。

前置校验顺序如下：

1. 断言 `opts.sample_rate >= 1`，否则返回错误消息 `--sample-rate must be >= 1`。
2. 计算 `demo_hash`。
3. 构造 `ParseOptions`。
4. 根据是否有进度回调缩放子阶段进度为原值的 0.9 倍。
5. 单文件路径调用 `parse_demo`，多文件路径调用 `parse_and_merge`。
6. 解析完成后回调进度为 `"build package"` 且比例为 0.92。
7. 把 `raw`、首个 demo 路径、输出目录、`demo_hash`、窗口参数、压缩等级和 `commit` 传给 `build_package_streaming`。

```mermaid
sequenceDiagram
    participant Main as "main.rs"
    participant ToFile as "export_demo_merged_to_file"
    participant WithTarget as "export_demo_merged_with_target"
    participant Demo as "parse_demo / parse_and_merge"
    participant Package as "build_package_streaming"
    participant Temp as "NamedTempFile"

    Main->>ToFile: 传入 demo 路径与 ExportOptions
    ToFile->>WithTarget: 包裹 persist 闭包
    WithTarget->>WithTarget: sample_rate >= 1 断言
    WithTarget->>Demo: 计算 demo_hash 并解析
    Demo-->>WithTarget: RawDemo
    WithTarget->>Package: raw、demo_path、out_dir、options、commit
    Package->>Temp: 创建临时 ZIP 文件
    Package->>Temp: 流式写入各 JSON
    Package-->>WithTarget: (zip_bytes, out_path, meta)
    WithTarget->>Temp: commit(tmp, &meta)
    Temp-->>ToFile: 落盘路径
    ToFile-->>Main: (bytes, meta)
```

**图表来源**
- [package.rs:147-206](file://crates/cs2df/src/package.rs#L147-L206)

**小节来源**
- [package.rs:115-145](file://crates/cs2df/src/package.rs#L115-L145)
- [package.rs:147-206](file://crates/cs2df/src/package.rs#L147-L206)

## 分阶段数据构建与时序统计

`build_package_streaming` 是包数据构建的主调度器。它首先从原始 `RawDemo` 复制已有计时字段，并取出 tickrate、sample_rate，然后逐阶段构造数据。

### 阶段顺序与关键数据

| 阶段 | 主要输入 | 输出 |
|---|---|---|
| players | `raw.player_info` | `players.team_by_sid`、`players.rows` |
| rounds | round 起止与冻结帧、玩家信息、队伍映射 | `rounds`、`round_model` |
| kills/grenades/weapons/blinds/damages/clutches/economies/player_stats/bombs/match | 上一阶段及原始事件 | 各类事件行与匹配元信息 |
| shots | `raw.fires` | `shots` |
| replay | `raw.replay_cols`、 grenade 轨迹 | `replay` |
| duels | `raw.duel_cols`、`duel_windows`、窗口参数 | `duels` |

每个阶段都用 `Instant::now()` 记录开始时间，并在阶段末尾向 `timings` 写入形如 `package.players`、`package.rounds`、`package.events`、`package.shots`、`package.replay`、`package.duels` 的时间戳。

### 阶段间的依赖关系

- `build_rounds` 依赖 `team_map`，来源于 `players.team_by_sid`
- `build_grenades`、`build_weapons`、`build_blinds`、`build_damages`、`build_clutches`、`build_economies`、`build_player_stats`、`build_bombs`、`build_match` 共用 `players`、`round_model`、`rounds`
- `build_blinds` 使用基于闪光弹 ID 的查找表，由 `build_grenades` 的结果填充
- `build_replay` 同时使用 tickrate 与 sample_rate
- `build_duels` 依赖 window 参数和 kill、damage 数据

```mermaid
flowchart LR
    PlayerInfo["player_info"] --> Players["build_players"]
    Players --> TeamMap["team_by_sid"]
    TeamMap --> Rounds["build_rounds"]
    RawEvents["deaths、grenade_throws、blinds、hurts、economy_raw、bomb_events"] --> EventBuilders["build_kills<br/>build_grenades<br/>build_weapons<br/>build_blinds<br/>build_damages<br/>build_clutches<br/>build_economies<br/>build_player_stats<br/>build_bombs<br/>build_match"]
    Rounds --> EventBuilders
    Players --> EventBuilders
    Fires["fires"] --> Shots["build_shots"]
    ReplayCols["replay_cols"] --> Replay["build_replay"]
    DuelCols["duel_cols"] --> Duels["build_duels"]
    KillsAndDamages --> Duels
```

**图表来源**
- [package.rs:207-298](file://crates/cs2df/src/package.rs#L207-L298)
- [package.rs:300-338](file://crates/cs2df/src/package.rs#L300-L338)

**小节来源**
- [package.rs:207-338](file://crates/cs2df/src/package.rs#L207-L338)

## Manifest、MatchMeta 与 files 映射规则

### files 字段的必填项

`files` 是一个按插入顺序保持的 `BTreeMap`，其中 key 是逻辑文件标识，value 是 ZIP 内真实文件名。以下键总是插入，共 13 项：

| 键 | ZIP 文件名 |
|---|---|
| `match` | `match.json` |
| `players` | `players.json` |
| `rounds` | `rounds.json` |
| `playerStats` | `player-stats.json` |
| `playerEconomies` | `player-economies.json` |
| `kills` | `kills.json` |
| `damages` | `damages.json` |
| `blinds` | `blinds.json` |
| `bombs` | `bombs.json` |
| `grenades` | `grenades.json` |
| `clutches` | `clutches.json` |
| `shots` | `shots.json` |
| `replay` | `replay.json` |
| `duels` | `duels.json` |
| `weapons` | `weapons.json` |

### 可选三项的空判定

- `shots`：当 `build_shots` 返回 `Some` 时才插入 `shots` 键。
- `replay`：当 `build_replay` 返回 `Some` 时才插入 `replay` 键。
- `duels`：当 `build_duels` 返回 `Some` 时才插入 `duels` 键。

### weapons.json 的空集判定

weapons 使用 `!weapons.is_empty()` 而非 `Option` 判断。也就是说，只要武器列表存在且非空就写入。如果 weapons 是可空的 `Option<Vec<...>>`，则应在写入前统一解包或做 `is_some_and(|v| !v.is_empty())` 判定。

### map_name 的兜底

`map_name` 从 `raw.header.get("map_name")` 取字符串，去掉首尾空白后，空字符串会被替换为 `"unknown"`。这个兜底保证了 manifest 不会出现空的地图名。

### MatchMeta 的两个来源

`map_name` 来自已序列化的 `match_json`，因此它可能已被事件层处理过。队伍名称、队伍分数也来自 `match_json`。`compress_level` 直接来自导入的配置，不做进一步修正。

**小节来源**
- [package.rs:340-369](file://crates/cs2df/src/package.rs#L340-L369)
- [package.rs:370-400](file://crates/cs2df/src/package.rs#L370-L400)
- [package.rs:402-410](file://crates/cs2df/src/package.rs#L402-L410)

## ZipWriter 流式落盘流程

包写入的目标目录先通过 `std::fs::create_dir_all(target_dir)` 创建，随后在当前目录内创建一个 `NamedTempFile`。这样做可以在持久化之前保证 ZIP 不会残留损坏产物。

压缩策略如下：

| 条件 | 压缩方法 | 压缩等级 |
|---|---|---|
| `compress_level == 0` | `CompressionMethod::Stored` | 不设置 |
| `compress_level > 0` | `CompressionMethod::Deflated` | 设置 `compression_level(Some(compress_level as i64))` |

写入顺序是固定的 JSON 键顺序，并且始终比 `files` 中的条目更严格：

1. `manifest.json`
2. `match.json`
3. `players.json`
4. `rounds.json`
5. `player-stats.json`
6. `player-economies.json`
7. `kills.json`
8. `damages.json`
9. `blinds.json`
10. `bombs.json`
11. `grenades.json`
12. `clutches.json`
13. `shots.json`（仅 `Some`）
14. `weapons.json`（仅非空）
15. `replay.json`（仅 `Some`）
16. `duels.json`（仅 `Some`）

写入结束后执行 `zw.finish()` 和缓冲刷新，再从底层临时文件读取元数据长度，最后调用 `commit(tmp, &meta)`。

持久化完成后，代码会用 `package.writeZip` 统计从零开始的 ZIP 写入总耗时，而不是只统计 `start_file` 之后的部分。这使外部工具更容易对比“JSON 构建耗时”与“磁盘 I/O 耗时”。

```mermaid
flowchart TD
    CreateDir["确保输出目录存在"] --> Temp["创建 NamedTempFile"]
    Temp --> InitZw["初始化 BufWriter 与 ZipWriter"]
    InitZw --> SetOptions["选择 Stored 或 Deflated"]
    SetOptions --> WriteManifest["写入 manifest.json"]
    WriteManifest --> WriteCore["写入 core.json 文件"]
    WriteCore --> CheckShots{"有 shots？"}
    CheckShots -->|是| WriteShots["写入 shots.json"]
    CheckShots -->|否| CheckWeapons{"weapons 非空？"}
    WriteShots --> CheckWeapons
    CheckWeapons -->|是| WriteWeapons["写入 weapons.json"]
    CheckWeapons -->|否| CheckReplay{"有 replay？"}
    WriteWeapons --> CheckReplay
    CheckReplay -->|是| WriteReplay["写入 replay.json"]
    CheckReplay -->|否| CheckDuels{"有 duels？"}
    WriteReplay --> CheckDuels
    CheckDuels -->|是| WriteDuels["写入 duels.json"]
    CheckDuels -->|否| Finish["finish 并 flush"]
    WriteDuels --> Finish
    Finish --> Metadata["读取临时文件元数据长度"]
    Metadata --> Commit["commit(tmp, meta)"]
    Commit --> UpdateTiming["写入 package.writeZip"]
```

**图表来源**
- [package.rs:410-489](file://crates/cs2df/src/package.rs#L410-L489)

**小节来源**
- [package.rs:410-489](file://crates/cs2df/src/package.rs#L410-L489)

## 从 main.rs 到 build_package_streaming 的完整调用链

### main.rs 的关键行为

`main.rs` 的 `Export` 命令负责把用户参数转换成 `ExportOptions`。它在调用包模块前做了两层保护：

1. demo 文件不存在时报错并返回非零退出码。
2. `sample_rate < 1` 时打印错误并提前退出。
3. `compress_level > 9` 时打印错误并提前退出。

随后它根据第一个 demo 路径生成默认输出 ZIP 路径，构造进度回调，并调用 `export_demo_merged_to_file`。导出成功后会打印总字节数和耗时。

### 完整链路

```mermaid
sequenceDiagram
    participant User as "用户"
    participant Cli as "main.rs CLI"
    participant Api as "package 公共 API"
    participant Parser as "parse 与 merge"
    participant Builder as "build_package_streaming"
    participant Events as "events/build_*"
    participant Streams as "streams/build_*"
    participant Zip as "ZipWriter"

    User->>Cli: cs2df export --sample-rate --window-before ...
    Cli->>Cli: 检查 demo、sample_rate、compress_level
    Cli->>Api: export_demo_merged_to_file
    Api->>Api: 推导 out_dir
    Api->>Api: export_demo_merged_with_target + persist 闭包
    Api->>Parser: parse_demo 或 parse_and_merge
    Parser-->>Api: RawDemo
    Api->>Builder: build_package_streaming
    Builder->>Events: build_players → build_rounds → 其他事件
    Events->>Streams: build_shots、build_replay、build_duels
    Streams-->>Builder: 可选构建结果
    Builder->>Zip: 按固定顺序写入 JSON
    Zip-->>Builder: 完成并刷新
    Builder-->>Api: zip_bytes、out_zip、meta
    Api-->>Cli: bytes、meta
    Cli-->>User: 写出成功或错误退出码
```

**图表来源**
- [main.rs:110-170](file://crates/cs2df/src/main.rs#L110-L170)
- [package.rs:115-206](file://crates/cs2df/src/package.rs#L115-L206)
- [package.rs:207-489](file://crates/cs2df/src/package.rs#L207-L489)

### 耗时指标分布

最终 `MatchMeta.timings_seconds` 至少包含以下 `package.*` 阶段：

| 键 | 含义 |
|---|---|
| `package.players` | 玩家信息构建耗时 |
| `package.rounds` | 回合建模耗时 |
| `package.events` | kills、grenades、weapons、blinds、damages、clutches、economies、player_stats、bombs、match 构建总耗时 |
| `package.shots` | shots 构建耗时 |
| `package.replay` | replay 构建耗时 |
| `package.duels` | duels 构建耗时 |
| `package.writeZip` | 从零开始的 ZIP 构造与写盘耗时 |

上层还可以额外获得主进程级耗时，由 `main.rs` 在 `instant!` 前后测量。

**小节来源**
- [main.rs:110-170](file://crates/cs2df/src/main.rs#L110-L170)
- [package.rs:207-298](file://crates/cs2df/src/package.rs#L207-L298)
- [package.rs:476-489](file://crates/cs2df/src/package.rs#L476-L489)

## 依赖关系分析

包模块的依赖可以划分为四层：

| 层级 | 依赖 | 职责 |
|---|---|---|
| 运行时基础 | `std::collections`、`std::fs`、`std::io`、`std::path`、`std::time` | 集合、文件、I/O、路径、计时 |
| 错误与日期 | `anyhow`、`chrono` | 错误上下文、RFC 3339 时间戳 |
| 序列化 | `serde`、`serde_json` | 结构体 JSON 映射 |
| 哈希与压缩 | `sha2`、`hex`、`tempfile`、`zip` | SHA-256、十六进制、临时文件、ZIP |
| 业务构建层 | `events`、`rounds`、`streams`、`merge`、`parse`、`enums` | 游戏数据建模 |

```mermaid
graph TB
    Package["package.rs"]
    Enums["enums.rs"]
    Events["events.rs"]
    Rounds["rounds.rs"]
    Streams["streams.rs"]
    Merge["merge.rs"]
    Parse["parse.rs"]
    Anyhow["anyhow"]
    Serde["serde"]
    Sha2["sha2"]
    Hex["hex"]
    Tempfile["tempfile"]
    Zip["zip"]

    Package --> Enums
    Package --> Events
    Package --> Rounds
    Package --> Streams
    Package --> Merge
    Package --> Parse
    Package --> Anyhow
    Package --> Serde
    Package --> Sha2
    Package --> Hex
    Package --> Tempfile
    Package --> Zip
```

**图表来源**
- [package.rs:1-25](file://crates/cs2df/src/package.rs#L1-L25)

**小节来源**
- [package.rs:1-25](file://crates/cs2df/src/package.rs#L1-L25)

## 常见问题与排查建议

### compress_level 非零时的压缩选择

若 `compress_level == 0`，ZIP 使用无压缩的 `Stored` 方法；其余情况下使用 `Deflated`。压缩等级取值范围由 CLI 限制为 `0..=9`，但模块内只验证 `>= 1`，范围上限校验位于 `main.rs`。

排查建议：

1. 若发现 ZIP 体积接近纯文本大小之和，优先检查是否误传了 0。
2. 若发现体积异常大，确认 CLI 是否拦截了大于 9 的值。
3. 如果需要跳过解压测试场景，可将 `compress_level` 设为 0。

### demo_hash 为空的原因

`demo_hash` 为空通常有三种情况：

| 情况 | 表现 | 建议 |
|---|---|---|
| 单文件 demo 不可读 | `sha256_file` 抛错，`ok()` 降级为 `None` | 检查文件权限、路径、是否被其他进程占用 |
| 多段 demo 任意一段不可读 | 拼接哈希中断，整组变为 `None` | 检查分段完整性与路径 |
| 路径无效 | `File::open` 失败 | 核对 `main.rs` 的路径推导逻辑 |

注意：demo hash 不可读不会阻止导出，因此下游校验不应把 `demo.hash` 当作必判条件。

### sample_rate < 1 的抛错信息

两种路径会在不同层次拦截：

- `main.rs` 在启动时提前退出并打印 `ERROR: --sample-rate must be >= 1`
- `export_demo_merged_with_target` 使用 `anyhow::ensure!` 返回错误 `--sample-rate must be >= 1`

如果看到前者，说明错误发生在 CLI 层；如果看到后者，说明错误进入了 Rust 错误通道。

### ZIP 写入不完整

若 ZIP 被截断，可能发生在 `zip.start_file`、`serde_json::to_writer`、`zip.finish` 或 `BufferedWriter` 刷新阶段。排查时可观察：

- 日志是否到达 `writeZip` 计时
- 是否使用了事务式的 `NamedTempFile`
- 是否在持久化前触发了 panic 导致临时文件被删除

### 可选 JSON 缺失

| 预期 | 可能原因 |
|---|---|
| 缺少 `shots.json` | `build_shots` 返回 `None` |
| 缺少 `replay.json` | `build_replay` 返回 `None` |
| 缺少 `duels.json` | `build_duels` 返回 `None` |
| 缺少 `weapons.json` | `weapons` 数据为空集合 |
| 缺少 `bombs.json` 等必选项 | 不应该出现；若缺失需检查 `files.insert` 与 `zw.start_file` 的一致性 |

**小节来源**
- [package.rs:115-142](file://crates/cs2df/src/package.rs#L115-L142)
- [package.rs:147-206](file://crates/cs2df/src/package.rs#L147-L206)
- [package.rs:340-489](file://crates/cs2df/src/package.rs#L340-L489)
- [main.rs:110-170](file://crates/cs2df/src/main.rs#L110-L170)

## 性能与扩展要点

### 已知优化点

1. **1 MiB 流式哈希**：避免大 demo 全量内存占用。
2. **1 MiB 缓冲写 ZIP**：减少系统调用次数。
3. **`BTreeMap` 用于 timing 与 files**：顺序稳定，便于 diff。
4. **分阶段 `Instant` 计时**：便于定位慢的 `build_*`。
5. **`NamedTempFile` + 延迟持久化**：降低损坏风险。

### 可扩展方向

| 方向 | 实施建议 |
|---|---|
| 新 JSON 文件 | 先在 `build_package_streaming` 中插入 `files`，再追加 `zw.start_file` 分支 |
| 新 build 阶段 | 加入 `Instant` 计时、`timings` 写入，并在必要阶段间传递模型 |
| 新必填字段 | 同步更新 `Manifest`、ZIP 写入顺序与下游 schema |
| 新可选字段 | 保持与 `files` 插入判定一致，避免 ZIP 与 manifest 不一致 |
| 新的版本常量 | 同步 `SCHEMA_VERSION` 及相关 TypeScript schema 头 |

**小节来源**
- [package.rs:207-489](file://crates/cs2df/src/package.rs#L207-L489)

## 结论

`package.rs` 是整个 cs2-demo-format v3 导出流水线中把结构化游戏数据落盘为 ZIP 的核心模块。它对外仅提供两个稳定入口，把复杂的阶段构建、可选 JSON 判定、ZIP 写入与持久化决策集中在内部完成。对于贡献者而言，最需要牢记的是三条边界：

1. `files` 的键名必须与 ZIP 内文件名严格对应。
2. 可选 JSON 必须在 `files` 与 `zw.start_file` 两处同步控制。
3. demo hash 是诊断字段，其失败不会阻塞导出，但若需要强约束应由上层显式处理。