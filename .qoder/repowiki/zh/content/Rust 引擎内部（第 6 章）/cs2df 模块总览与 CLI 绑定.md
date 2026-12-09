# cs2df 模块总览与 CLI 绑定

<cite>
**本文档引用的文件**
- [lib.rs](file://crates/cs2df/src/lib.rs)
- [main.rs](file://crates/cs2df/src/main.rs)
- [batch.rs](file://crates/cs2df/src/batch.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [events.rs](file://crates/cs2df/src/events.rs)
- [package.rs](file://crates/cs2df/src/package.rs)
- [parse.rs](file://crates/cs2df/src/parse.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [streams.rs](file://crates/cs2df/src/streams.rs)
- [validate.rs](file://crates/cs2df/src/validate.rs)
- [Cargo.toml](file://crates/cs2df/Cargo.toml)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

`cs2df` 是 Counter-Strike 2 比赛回放（`.dem` 文件）到 cs2-demo-format v3 ZIP 包（`v3-mid/manifest.json` + `players.json` + `rounds.json` + `kills.json` 等）的 Rust crate。它对外提供三条命令行子命令：`export`、`export-batch`、`validate`，内部由九个模块化 `pub mod` 协作完成解析、事件构建、数据流压缩与校验。

对于需要在导出流水线中增删功能的贡献者，本文重点说明：

- `lib.rs` 九个公开模块的职责边界、跨模块调用方向与 `pub` 面约束；
- `main.rs` 中 `Cli` 结构体与 `Commands` enum 通过 clap derive 映射到的全部选项、默认值与范围校验逻辑；
- `ParseOptions` 从 main → parse 的传递链与默认值；
- 错误处理约定（`anyhow::Result`）与进度回调 `ProgressFn` 的使用位置；
- 数据流转起点：demo 路径 → CLI → `export_demo_merged_to_file` → 后续数据构建。

## 项目结构

`cs2df` crate 位于 `crates/cs2df/`，其入口被声明为二进制可执行文件 `cs2df`（对应 `src/main.rs`），同时 `src/lib.rs` 暴露出可供其他 crate（如测试或外部集成）重用的库接口。整体源文件组织如下：

```mermaid
graph TB
    subgraph "crate cs2df"
        Main["main.rs<br/>CLI 与导出编排"]
        Lib["lib.rs<br/>pub mod 聚合"]
        Parse["parse.rs<br/>demo 解析 / RawDemo"]
        Merge["merge.rs<br/>多分段合并"]
        Package["package.rs<br/>ExportOptions / ZIP 打包"]
        Events["events.rs<br/>事件构建器"]
        Rounds["rounds.rs<br/>回合模型"]
        Streams["streams.rs<br/>replay / duels / shots 流"]
        Enums["enums.rs<br/>GrenadeType / Side / TeamKey"]
        Batch["batch.rs<br/>批量导出报表"]
        Validate["validate.rs<br/>ZIP 包 schema 校验"]
    end

    Lib --> Parse
    Lib --> Merge
    Lib --> Package
    Lib --> Events
    Lib --> Rounds
    Lib --> Streams
    Lib --> Enums
    Lib --> Batch
    Lib --> Validate
    Main --> Lib
    Main --> Batch
    Main --> Package
    Main --> Validate
```

**图表来源**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [main.rs:1-10](file://crates/cs2df/src/main.rs#L1-L10)

`lib.rs` 仅做“再导出”（re-export）式聚合，没有业务逻辑，因此对使用者的 `pub` 面完全等价于这九个模块的组合。新增模块需在此处增加一行 `pub mod xxx;`，否则外部无法访问。

**本节来源**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [Cargo.toml:1-10](file://crates/cs2df/Cargo.toml#L1-L10)

## 核心组件

| 模块 | 职责边界 | 关键公开 API | 主要被谁引用 |
| --- | --- | --- | --- |
| `parse` | 把 `.dem` 解析成中间结构 `RawDemo`；管理 `Huffman` 查找表缓存、属性名映射、采样率与窗口参数 | `ParseOptions`、`ProgressFn`、`parse_demo` | `package`、`merge` |
| `merge` | 多段 GOTV `-p1.dem ... -p2.dem` 按 tick 归并后输出统一 `RawDemo` | `parse_and_merge` | `package`、`batch` |
| `package` | 组合各阶段数据、计算 hash、写 zip manifest 与 JSON 条目 | `ExportOptions`、`MatchMeta`、`export_demo_merged_to_file`、`export_demo_merged_with_target` | `main`、`batch` |
| `events` | 将原始事件行（死亡、伤害、闪光、炸弹等）组装成 `build_*` 函数族 | `build_players`、`build_kills`、`build_rounds`、`build_bombs`… | `package` |
| `rounds` | 回合标记聚合与 `RoundModel` 窗格查询 | `RoundModel`、`resolve_round_attempts` | `events`、`package` |
| `streams` | 时序列（tick/x/y/z/yaw/pitch/health/armor/equipValue 等）与 delta 编码、位标志常量 | `ReplayColumns`、`DuelColumns`、`build_replay`、`build_shots`、`build_duels` | `package` |
| `enums` | 全局枚举与归一化函数（`GrenadeType`、`Side`、`TeamKey`、`BombEventKind`） | 各类 `enum` + `from_*` / `normalize_*` 工厂 | 几乎所有模块 |
| `batch` | 扫描目录、分组逻辑地图 job、并发导出、生成 `BatchReport` | `run_batch`、`strip_part_suffix`、`aggregate_timings` | `main` |
| `validate` | 解压 zip、加载内嵌/外置 schema、逐字段校验并报告 warning/error | `validate_zip`、`load_validators` | `main` |

**本节来源**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [package.rs:1-20](file://crates/cs2df/src/package.rs#L1-L20)
- [parse.rs:1-30](file://crates/cs2df/src/parse.rs#L1-L30)
- [batch.rs:1-20](file://crates/cs2df/src/batch.rs#L1-L20)
- [validate.rs:1-20](file://crates/cs2df/src/validate.rs#L1-L20)

## 架构总览

下图展示从 demo 路径到最终 ZIP 包的完整调用链，标注了每个阶段的入口与返回产物。

```mermaid
flowchart TD
    DemoPaths["demo 路径 Vec&lt;PathBuf&gt;"] --> Cli["Cli::parse()"]
    Cli --> Match{"Commands::Export ?"}
    Match -->|"是"| CheckFiles["文件存在性 + sample_rate >= 1 + compress_level <= 9"]
    CheckFiles --> BuildOpts["构造 ExportOptions"]
    BuildOpts --> ExportFile["export_demo_merged_to_file(demo_paths, out_zip, opts, progress?)"]
    Match -->|"否且是 ExportBatch"| BatchScan["group_demos_in_dir + run_batch(workers, fail_fast, descriptive)"]
    Match -->|"Validate"| ValidateZip["validate_zip(zip, spec?, strict)"]

    ExportFile --> OneOrMany{"dem_paths.len() == 1 ?"}
    OneOrMany -->|"是"| Single["parse_demo(single, ParseOptions, ProgressFn?)"]
    OneOrMany -->|"否"| Multi["parse_and_merge(multi, ParseOptions, ProgressFn?)"]

    Single --> Stream["build_package_streaming(...)"]
    Multi --> Stream
    Stream --> Players["build_players(player_info)"]
    Players --> Rounds["build_rounds(...)"]
    Rounds --> EvBuild["build_kills / grenades / weapons / blinds / damages / clutches / economies / player_stats / bombs / match"]
    EvBuild --> Shots["build_shots(fires, ...)"]
    Shots --> Replay["build_replay(replay_cols, grenade_trajectories, ...)"]
    Replay --> Duels["build_duels(duel_cols, duel_windows, ...)"]
    Duels --> ZipWriter["zip.write(...) + manifest.json + sha256"]
    ZipWriter --> BytesMeta["返回 (bytes, MatchMeta)"]
    BytesMeta --> Done["ExitCode::SUCCESS"]

    BatchScan --> Done
    ValidateZip --> Done
```

**图表来源**
- [main.rs:130-200](file://crates/cs2df/src/main.rs#L130-L200)
- [package.rs:110-200](file://crates/cs2df/src/package.rs#L110-L200)
- [package.rs:200-330](file://crates/cs2df/src/package.rs#L200-L330)
- [batch.rs:1-60](file://crates/cs2df/src/batch.rs#L1-L60)

## 详细组件分析

### CLI 绑定与 `Cli` / `Commands` 结构

`main.rs` 使用 clap 的 derive 模式定义 CLI。顶层 `Cli` 仅包含一个带 `#[command(subcommand)]` 字段的 `command: Commands`，使所有实际选项下沉到子命令上。`Cli` 自带 `name = "cs2df"`、`version` 与 `about`。

#### `Commands::Export` 子命令

| 字段（参数名） | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `demo` | `Vec<PathBuf>` | 必填（`required = true`） | `.dem` 路径；多个表示同一个 match 的 GOTV 分段，将被合并 |
| `output` / `-o` `--output` | `Option<PathBuf>` | `None`（自动推导 `<demo>.zip`） | 输出 zip 路径 |
| `research` | `bool` | `false` | 是否额外输出 `duels.json`（full-tick 战斗窗口） |
| `sample_rate` | `i64` | `8` | replay 流采样率（Hz） |
| `window_before` | `i64` | `2000` | 锚点前 duels 窗口（ms） |
| `window_after` | `i64` | `1000` | 锚点后 duels 窗口（ms） |
| `compress_level` | `u32` | `3` | ZIP DEFLATE 压缩等级 |
| `quiet` / `-q` `--quiet` | `bool` | `false` | 抑制进度输出 |

范围校验（在 `match Commands::Export { … }` 分支内实现）：

- 遍历 `&demo`，若任一路径不存在则打印 `ERROR: demo not found:` 并返回 `ExitCode::from(1)`；
- 若 `sample_rate < 1`，打印 `ERROR: --sample-rate must be >= 1` 并退出；
- 若 `compress_level > 9`，打印 `ERROR: --compress-level must be between 0 and 9` 并退出；

默认输出文件名推导：取 `demo[0]` 的文件名，调用 `strip_part_suffix(...)` 去掉末尾 `-pN` 后缀（见 `batch.rs`），再以 `{default_stem}.zip` 命名。

时间统计：使用 `Instant::now()` 记录起点，成功时计算 `dt = t0.elapsed().as_secs_f64()`，并打印 `wrote {out} ({MB}) in {dt:.1}s`。

#### `Commands::ExportBatch` 子命令

| 字段（参数名） | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `directory` | `PathBuf` | 必填 | 扫描目录（非递归） |
| `research` | `bool` | `false` | 是否额外输出 `duels.json` |
| `sample_rate` | `i64` | `8` | replay 采样率 |
| `window_before` | `i64` | `2000` | 锚点前 duels 窗口（ms） |
| `window_after` | `i64` | `1000` | 锚点后 duels 窗口（ms） |
| `compress_level` | `u32` | `3` | ZIP DEFLATE 压缩等级 |
| `workers` | `Option<usize>` | `min(logical_cpu_count, 4)` | 并发 worker 数 |
| `fail_fast` | `bool` | `false` | 遇错即停 |
| `descriptive` | `bool` | `false` | 输出 `date_map_teams_score.zip` 描述性文件名 |

校验与默认：

- `!directory.is_dir()` → `ERROR: not a directory:` → 退出码 1；
- `sample_rate < 1` → `ERROR: --sample-rate must be >= 1`；
- `compress_level > 9` → `ERROR: --compress-level must be between 0 and 9`；
- `workers` 缺省时取 `std::thread::available_parallelism().map(|n| n.get().min(4)).unwrap_or(1)`；
- `workers < 1` → `ERROR: --workers must be >= 1`；

随后调用 `run_batch(&directory, &opts, workers, fail_fast, descriptive)`，按返回值区分 `Ok(true)` → `ExitCode::SUCCESS`、`Ok(false)` → 1、`Err` → 打印错误并 1。

#### `Commands::Validate` 子命令

| 字段（参数名） | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `zip` | `PathBuf` | 必填 | 待校验的 .zip 包 |
| `spec` | `Option<PathBuf>` | `None` | 自定义 `spec/` 目录；未指定时使用内嵌 schemas |
| `strict` | `bool` | `false` | 警告也视为错误 |

校验：

- `!zip.exists()` → `ERROR: file not found:`；
- `spec` 存在但不在目录内 → `ERROR: spec directory not found:`；
- 之后调用 `validate_zip(&zip, spec.as_deref(), strict)`，语义与 batch 一致（`true`→0，`false`/`Err`→1）。

#### `main` 流程

```mermaid
sequenceDiagram
    participant Shell as "Shell"
    participant Main as "main.rs::main"
    participant Cli as "clap Cli::parse"
    participant Pkg as "package::export_demo_merged_to_file"
    participant Prs as "parse::parse_demo / merge::parse_and_merge"
    participant Bld as "package::build_package_streaming"

    Shell->>Cli: 解析命令行参数
    Cli-->>Main: Cli { command }
    alt Commands::Export
        Main->>Main: 校验 demo / sample_rate / compress_level
        Main->>Main: 推断默认 output 路径
        Main->>Pkg: export_demo_merged_to_file(demo, out, opts, progress?)
        Pkg->>Prs: parse_demo 或 parse_and_merge
        Prs-->>Pkg: RawDemo
        Pkg->>Bld: build_package_streaming(raw, dem_path, out_dir, ...)
        Bld-->>Pkg: (bytes, path, MatchMeta)
        Pkg-->>Main: Ok((bytes, meta))
        Main->>Main: 计算耗时并 print 结果
        Main-->>Shell: ExitCode::SUCCESS 或 1
    else Commands::ExportBatch
        Main->>Main: 校验 directory / workers
        Main->>Main: run_batch(directory, opts, workers, ...)
        Main-->>Shell: ExitCode::SUCCESS 或 1
    else Commands::Validate
        Main->>Main: 校验 zip / spec
        Main->>Main: validate_zip(zip, spec, strict)
        Main-->>Shell: ExitCode::SUCCESS 或 1
    end
```

**图表来源**
- [main.rs:130-258](file://crates/cs2df/src/main.rs#L130-L258)
- [package.rs:110-200](file://crates/cs2df/src/package.rs#L110-L200)
- [batch.rs:1-60](file://crates/cs2df/src/batch.rs#L1-L60)

**本节来源**
- [main.rs:1-130](file://crates/cs2df/src/main.rs#L1-L130)
- [main.rs:130-258](file://crates/cs2df/src/main.rs#L130-L258)

### 进度回调类型 `progress_cb` 与 `ProgressFn`

`main.rs` 中定义本地闭包作为进度回调，并通过 `Option<&ProgressFn<'_>>` 传入下游：

- 签名：`|stage: &str, frac: f32| -> ()`，格式化为 `  [{percent}] {stage}`；
- 当 `quiet` 为真时传 `None`，跳过一切进度输出；
- 在 `Export` 分支中 `let progress_cb = ...`，并传给 `export_demo_merged_to_file`；

`parse.rs` 中定义了公共类型别名：

- `type ProgressFn<'a> = &'a dyn Fn(&str, f32);`

下游 `package.rs` 在 `export_demo_merged_to_file` 内再包装一层 `scaled_cb`，把 0–0.9 的比例乘以 0.9，留出 0.9–1.0 留给后续的 `build package` 阶段，再转发给传入的 `progress`（可能为 `None`）。因此调用方只需关心“当前已完成比例”，无需感知上游/下游阶段划分。

**本节来源**
- [main.rs:160-190](file://crates/cs2df/src/main.rs#L160-L190)
- [parse.rs:40-46](file://crates/cs2df/src/parse.rs#L40-L46)
- [package.rs:155-190](file://crates/cs2df/src/package.rs#L155-L190)

### `Instant` 计时与 `ExitCode` 约定

- `Instant`：`use std::time::Instant;`，在 `Export` 分支开头记录 `t0 = Instant::now()`，成功后 `t0.elapsed().as_secs_f64()` 得到秒级浮点耗时；
- `ExitCode`：`use std::process::ExitCode;`，成功用 `ExitCode::SUCCESS`，失败统一 `ExitCode::from(1)`，错误详情通过 `eprintln!("ERROR: {e:#}")` 输出（`{e:#}` 借助 anyhow 的 `Debug` 展开链）。

**本节来源**
- [main.rs:1-10](file://crates/cs2df/src/main.rs#L1-L10)
- [main.rs:185-200](file://crates/cs2df/src/main.rs#L185-L200)
- [main.rs:235-258](file://crates/cs2df/src/main.rs#L235-L258)

### `ParseOptions` 的传递链与默认值

`ParseOptions` 定义于 `parse.rs`，携带四个字段：

| 字段 | 类型 | 默认值（`Default`） | 含义 |
| --- | --- | --- | --- |
| `sample_rate` | `i64` | `8` | replay 流采样率（Hz） |
| `research` | `bool` | `false` | 是否启用 duels 研究（full-tick 窗口） |
| `window_before_ms` | `i64` | `2000` | 锚点前窗口（ms） |
| `window_after_ms` | `i64` | `1000` | 锚点后窗口（ms） |

传递路径：

1. `main.rs` 中从 CLI 字段（`sample_rate`、`research`、`window_before`、`window_after`、`compress_level`）构造 `ExportOptions`；
2. `package.rs` 的 `export_demo_merged_to_file` → `export_demo_merged_with_target` 内部再把 `ExportOptions` 转成 `ParseOptions`；
3. `ParseOptions` 被传给 `parse_demo(...)` 或 `parse_and_merge(...)`；
4. `ParseOptions` 再进入 `first_pass::ParserInputs`（`wanted_ticks`、`parse_grenades`、`parse_weapons` 等），最终影响底层 demoparser 的解析行为。

**本节来源**
- [parse.rs:40-60](file://crates/cs2df/src/parse.rs#L40-L60)
- [package.rs:155-170](file://crates/cs2df/src/package.rs#L155-L170)
- [main.rs:170-190](file://crates/cs2df/src/main.rs#L170-L190)

### 错误处理约定

全 crate 遵循 `anyhow::Result<T>` 作为返回类型（`parse.rs`、`package.rs`、`batch.rs`、`validate.rs`、`merge.rs` 均采用），在 `main.rs` 中以三个统一的模式消费：

| 调用 | 成功语义 | 失败语义 |
| --- | --- | --- |
| `export_demo_merged_to_file` | `Ok((bytes, meta))` → 打印大小/耗时 → 0 | `Err(e)` → `ERROR: {e:#}` → 1 |
| `run_batch` | `Ok(true)` → 0，`Ok(false)` → 1 | `Err(e)` → `ERROR: {e:#}` → 1 |
| `validate_zip` | `Ok(true)` → 0，`Ok(false)` → 1 | `Err(e)` → `ERROR: {e:#}` → 1 |

此外，`package.rs` 内还显式使用 `anyhow::ensure!` 进行前置断言（例如 `opts.sample_rate >= 1`），并在持久化 zip 时通过 `.with_context(...)` 附加上下文消息。`parse.rs` 中 demoparser 的失败会经由 `.map_err(...)` 包裹为 `demoparser error: {e}`。

**本节来源**
- [main.rs:185-200](file://crates/cs2df/src/main.rs#L185-L200)
- [main.rs:225-258](file://crates/cs2df/src/main.rs#L225-L258)
- [package.rs:120-130](file://crates/cs2df/src/package.rs#L120-L130)
- [parse.rs:160-190](file://crates/cs2df/src/parse.rs#L160-L190)

### 数据流转起点：demo 路径 → CLI → `export_demo_merged_to_file` → 后续构建

```mermaid
flowchart LR
    A["demo: Vec&lt;PathBuf&gt;"] --> B["Cli::parse() 解构"]
    B --> C["校验 demo 存在 / sample_rate >= 1 / compress_level <= 9"]
    C --> D["构造 ExportOptions"]
    D --> E["export_demo_merged_to_file"]
    E --> F{"dem_paths.len() == 1 ?"}
    F -->|"是"| G["parse_demo(single, ParseOptions, ProgressFn?)"]
    F -->|"否"| H["parse_and_merge(dem_paths, ParseOptions, ProgressFn?)"]
    G --> I["build_package_streaming"]
    H --> I
    I --> J["build_players / build_rounds / build_kills / build_grenades / build_weapons / build_blinds / build_damages / build_clutches / build_economies / build_player_stats / build_bombs / build_match"]
    J --> K["build_shots / build_replay / build_duels"]
    K --> L["zip + manifest.json + SHA256"]
```

**图表来源**
- [package.rs:110-330](file://crates/cs2df/src/package.rs#L110-L330)
- [main.rs:130-200](file://crates/cs2df/src/main.rs#L130-L200)

### 模块间依赖关系图

```mermaid
graph TB
    subgraph "对外 pub 面"
        Lib["lib.rs<br/>pub mod *"]
    end

    Main["main.rs"] --> Lib
    Main --> BatchMod["batch.rs"]
    Main --> PackageMod["package.rs"]
    Main --> ValidateMod["validate.rs"]

    PackageMod --> ParseMod["parse.rs"]
    PackageMod --> EventsMod["events.rs"]
    PackageMod --> RoundsMod["rounds.rs"]
    PackageMod --> StreamsMod["streams.rs"]
    PackageMod --> EnumsMod["enums.rs"]
    PackageMod --> MergeMod["merge.rs"]

    BatchMod --> PackageMod
    BatchMod --> EventsMod
    EventsMod --> EnumsMod
    EventsMod --> RoundsMod
    StreamsMod --> EnumsMod
    StreamsMod --> EventsMod
    RoundsMod --> EnumsMod
    ValidateMod --> EnumsMod
```

**图表来源**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [main.rs:1-10](file://crates/cs2df/src/main.rs#L1-L10)
- [package.rs:1-20](file://crates/cs2df/src/package.rs#L1-L20)
- [batch.rs:1-20](file://crates/cs2df/src/batch.rs#L1-L20)
- [streams.rs:1-10](file://crates/cs2df/src/streams.rs#L1-L10)
- [events.rs:1-12](file://crates/cs2df/src/events.rs#L1-L12)
- [rounds.rs:1-8](file://crates/cs2df/src/rounds.rs#L1-L8)

### 关键类型结构

```mermaid
classDiagram
    class ParseOptions {
        +i64 sample_rate
        +bool research
        +i64 window_before_ms
        +i64 window_after_ms
        +default()
    }

    class ExportOptions {
        +bool research
        +i64 sample_rate
        +i64 window_before_ms
        +i64 window_after_ms
        +u32 compress_level
        +default()
    }

    class MatchMeta {
        +String map_name
        +Option~String~ team_a_name
        +i64 team_a_score
        +Option~String~ team_b_name
        +i64 team_b_score
        +BTreeMap~String,f64~ timings_seconds
        +u32 compress_level
    }

    class RawDemo {
        +BTreeMap~String,f64~ timings
        +HashMap~String,String~ header
        +i64 tickrate
        +i64 sample_rate
        +i64 match_start_tick
        +Option~String~ team_a_name
        +Option~String~ team_b_name
        +Vec~PlayerInfoRow~ player_info
        +Vec~RoundMarkerRow~ round_starts
        +Vec~DeathRawRow~ deaths
        +Vec~FireRawRow~ fires
        +ReplayColumns replay_cols
        +Vec~i64~ replay_ticks
        +DuelColumns duel_cols
        +Vec~(i64,i64)~ duel_windows
        +Vec~EconomyRawRow~ economy_raw
        +Vec~i64~ freeze_ticks
    }

    class ProgressFn {
        <<trait reference>>
        +call(stage: &str, frac: f32)
    }

    ParseOptions <.. ExportOptions : "被 package.rs 转为"
    ExportOptions --> ParseOptions : "构造"
    ExportOptions --> MatchMeta : "产出"
    RawDemo ..> ProgressFn : "parse_demo 接收"
```

**图表来源**
- [parse.rs:40-60](file://crates/cs2df/src/parse.rs#L40-L60)
- [package.rs:60-110](file://crates/cs2df/src/package.rs#L60-L110)

### 模块职责详表

| 模块 | 关键类型/函数 | `pub` 面 | 被 `main.rs` 直接引入？ |
| --- | --- | --- | --- |
| `batch` | `LogicalMapJob`、`BatchItemRow`、`BatchReport`、`AggregateTimings`、`strip_part_suffix`、`run_batch`、`group_demos_in_dir`、`aggregate_timings` | 部分 | 是（`run_batch`、`strip_part_suffix`） |
| `enums` | `GrenadeType`、`Side`、`TeamKey`、`BombEventKind`、`EconomyType`、`normalize_*`、`round_end_reason_from_code` | 大部分 | 否（经 `events`/`package`/`streams` 间接使用） |
| `events` | `Pos3`、`PlayerRow`、`PlayerDirectory`、`build_players`、`build_kills`、`build_grenades`、`build_blinds`、`build_bombs`、`build_damages`、`build_clutches`、`build_economies`、`build_player_stats`、`build_weapons`、`build_match`、`round_f64` | 函数族与数据结构 | 否 |
| `package` | `SCHEMA_VERSION`、`EXPORTER_NAME`、`ToolVersion`、`DemoRef`、`Manifest`、`ExportOptions`、`MatchMeta`、`export_demo_merged_to_file`、`export_demo_merged_with_target` | 常量 + 结构体 + 两个 `export_*` | 是（`export_demo_merged_to_file`、`ExportOptions`） |
| `parse` | `ProgressFn`、`ParseOptions`、`RawDemo`、`parse_demo` | 三个关键符号 | 否（经 `package`） |
| `rounds` | `RoundMarkerRow`、`SideSampleRow`、`PlayerInfoRow`、`RoundWindow`、`RoundModel`、`resolve_round_attempts` | 结构体 + 解析函数 | 否 |
| `streams` | `ReplayColumns`、`DuelColumns`、`StringDict`、`ANGLE_SCALE` 等常量、`build_replay`、`build_shots`、`build_duels`、`delta_encode` | 列结构与构建函数 | 否 |
| `validate` | `REQUIRED_KEYS`、`OPTIONAL_KEYS`、`REPLAY_COLS`、`embedded_schema_str`、`load_validators`、`validate_zip` | 校验 API | 是（`validate_zip`） |

**本节来源**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [batch.rs:1-200](file://crates/cs2df/src/batch.rs#L1-L200)
- [package.rs:1-110](file://crates/cs2df/src/package.rs#L1-L110)
- [parse.rs:40-60](file://crates/cs2df/src/parse.rs#L40-L60)
- [validate.rs:1-80](file://crates/cs2df/src/validate.rs#L1-L80)

## 依赖关系分析

```mermaid
graph TB
    CargoToml["Cargo.toml"]
    Demoparser["demoparser<br/>parser crate"]
    Clap["clap 4.5 derive"]
    Serde["serde + serde_json"]
    Zip["zip + flate2"]
    Anyhow["anyhow"]
    JsonSchema["jsonschema"]
    Rayon["rayon"]
    Sha2["sha2 + hex"]
    MemMap["memmap2"]
    Chrono["chrono"]
    AHash["ahash"]
    Tempfile["tempfile"]

    CargoToml --> Demoparser
    CargoToml --> Clap
    CargoToml --> Serde
    CargoToml --> Zip
    CargoToml --> Anyhow
    CargoToml --> JsonSchema
    CargoToml --> Rayon
    CargoToml --> Sha2
    CargoToml --> MemMap
    CargoToml --> Chrono
    CargoToml --> AHash
    CargoToml --> Tempfile
```

**图表来源**
- [Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)

| 依赖 | 用途 | 使用位置 |
| --- | --- | --- |
| `parser` (demoparser) | 底层 demo 帧/实体/属性解析，提供 `Parser`、`ParsingMode`、`DemoOutput`、`ParserInputs`、`FRIENDLY_NAMES_MAPPING` | `parse.rs` |
| `clap`（derive） | CLI 定义（`Parser`、`Subcommand`、`arg`、`command`） | `main.rs` |
| `serde` / `serde_json` | 序列化 `Manifest`、`BatchReport`、`RawDemo` 及 schema 校验 | `package.rs`、`batch.rs`、`validate.rs` |
| `zip` / `flate2` | 写入 ZIP 与 deflate 压缩 | `package.rs`、`batch.rs` |
| `anyhow` | `Result` + `Context` + `bail` + `ensure` | 所有模块 |
| `jsonschema` | 根据 spec schema 校验生成的 JSON 文件 | `validate.rs` |
| `rayon` | 并发（在 `batch.rs` 中驱动并行 worker） | `batch.rs` |
| `sha2` / `hex` | ZIP 内文件的 SHA256 摘要 | `package.rs` |
| `memmap2` | 内存映射读取大型 `.dem` | `parse.rs` |
| `chrono` | 时间戳与日期格式化（批次报告 `created_at`、描述性文件名） | `batch.rs` |
| `ahash` | `AHashMap` 加速属性名映射 | `parse.rs` |
| `tempfile` | 临时文件 + 原子持久化 | `package.rs`、`batch.rs` |

**本节来源**
- [Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [parse.rs:1-30](file://crates/cs2df/src/parse.rs#L1-L30)
- [package.rs:1-20](file://crates/cs2df/src/package.rs#L1-L20)
- [batch.rs:1-15](file://crates/cs2df/src/batch.rs#L1-L15)

## 性能考量

以下为通用建议，不针对具体代码片段：

- **采样率调优**：`sample_rate` 越大，`replay` 流的数据量与 CPU 开销越高，默认 8 Hz 已兼顾体积与精度；
- **duels 窗口宽度**：`window_before` / `window_after` 决定 `duels.json` 的 tick 密度，过大将显著增大 ZIP；
- **压缩等级**：`compress_level` 在 0–9 之间线性递增压缩比但降低吞吐，默认 3 是折中；
- **并发 worker**：`export-batch` 默认 `min(logical_cpu_count, 4)`，I/O 密集场景可适当提高，CPU 受限时应下调；
- **单段 vs 多段**：单 `.dem` 走 `parse_demo`，多段走 `parse_and_merge`，后者需维护多路有序游标，额外有合并开销；
- **Mmap 输入**：`parse_demo` 使用 `memmap2::MmapOptions` 直接映射大文件，避免整文件读入堆；
- **Huffman 表**：`parse.rs` 中通过 `OnceLock` 一次性创建 `create_huffman_lookup_table`，多线程复用无重复分配；
- **增量时间统计**：`build_package_streaming` 每一阶段用 `Instant::now()` 累计耗时，并把结果回写进 `MatchMeta.timings_seconds`，便于定位瓶颈阶段。

## 故障排查指南

常见错误与定位方式：

| 症状 | 检查点 | 对应位置 |
| --- | --- | --- |
| `ERROR: demo not found: ...` | 输入的 `.dem` 路径是否存在 | `main.rs` 的 `Commands::Export` 分支 |
| `ERROR: --sample-rate must be >= 1` | `sample_rate` 默认 `8`，传入负值或 0 | `main.rs` + `package.rs` 的 `anyhow::ensure!` |
| `ERROR: --compress-level must be between 0 and 9` | `compress_level` 默认 `3`，必须 `<= 9` | `main.rs` |
| `ERROR: not a directory: ...` | `export-batch` 的 `directory` 必须是真实目录 | `main.rs` 的 `ExportBatch` 分支 |
| `ERROR: --workers must be >= 1` | worker 数计算结果为 0 | `main.rs` 的 `ExportBatch` 分支 |
| `ERROR: file not found: ...` | `validate` 的 `zip` 不存在 | `main.rs` 的 `Validate` 分支 |
| `ERROR: spec directory not found: ...` | 自定义 `--spec` 路径无效 | `main.rs` 的 `Validate` 分支 |
| 导出后 ZIP 内容不完整 | 查看 `match.json` 中的 `timings_seconds` 各阶段耗时 | `package.rs::build_package_streaming` |
| 验证时报 schema 不符合 | 确认 `spec/` 目录下的 `.schema.json` 名称与 `manifest` 键名一致 | `validate.rs::embedded_schema_str` / `load_validators` |

调试技巧：

- 加 `--quiet=false`（默认开启）以观察每个 `stage` 的百分比进度，从而判断卡在哪个阶段；
- 使用 `--verbose` 等价思路：先运行 `export` 后检查生成的 `match.json` 的 `timings_seconds` 字段；
- 如需复现，固定 `--compress-level 0` 可快速验证内容正确性与压缩无关的问题。

**本节来源**
- [main.rs:130-258](file://crates/cs2df/src/main.rs#L130-L258)
- [package.rs:200-330](file://crates/cs2df/src/package.rs#L200-L330)
- [validate.rs:1-80](file://crates/cs2df/src/validate.rs#L1-L80)

## 结论

`cs2df` 的 `lib.rs` 以极简的九条 `pub mod` 声明聚合了完整的导出管线：`parse` 负责从 `.dem` 抽取原始流，`merge` 处理 GOTV 分段，`package` 充当装配中心，`events` / `rounds` / `streams` 分别完成离散事件、回合模型与时序列的构建，`enums` 提供共享常量与归一化工具，`batch` 提供批处理与报告能力，`validate` 独立保证输出合约。`main.rs` 通过 clap derive 将这三条 CLI 子命令精准映射到上述模块，并以 `anyhow::Result` + 统一 `ExitCode` 约定收敛全部错误出口。贡献者在扩展功能时，优先明确要落在哪个模块、需要新增哪些 `pub` 符号以及是否需要更新 `lib.rs` 的再导出列表。