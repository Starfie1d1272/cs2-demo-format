# 参考导出器 cs2df CLI（第 4 章）

<cite>
**本文档引用的文件**   
- [Cargo.toml](file://Cargo.toml)
- [crates/cs2df/Cargo.toml](file://crates/cs2df/Cargo.toml)
- [README.md](file://README.md)
- [README.zh-CN.md](file://README.zh-CN.md)
- [crates/cs2df/src/main.rs](file://crates/cs2df/src/main.rs)
- [crates/cs2df/src/package.rs](file://crates/cs2df/src/package.rs)
- [crates/cs2df/src/parse.rs](file://crates/cs2df/src/parse.rs)
- [crates/cs2df/src/merge.rs](file://crates/cs2df/src/merge.rs)
- [crates/cs2df/src/batch.rs](file://crates/cs2df/src/batch.rs)
- [crates/cs2df/src/streams.rs](file://crates/cs2df/src/streams.rs)
- [crates/cs2df/src/validate.rs](file://crates/cs2df/src/validate.rs)
</cite>

## 目录

1. [简介](#简介)
2. [安装方式](#安装方式)
3. [命令总览](#命令总览)
4. [export 子命令详解](#export-子命令详解)
5. [export-batch 子命令详解](#export-batch-子命令详解)
6. [validate 子命令详解](#validate-子命令详解)
7. [单段 Demo 导出实现](#单段-demo-导出实现)
8. [GOTV 多段合并实现](#gotv-多段合并实现)
9. [研究画像与 duels 窗口计算](#研究画像与-duels-窗口计算)
10. [批量处理与工作线程](#批量处理与工作线程)
11. [输出报告 report.json 字段字典](#输出报告-reportjson-字段字典)
12. [常见错误排查与性能调优](#常见错误排查与性能调优)
13. [结论](#结论)

## 简介

`cs2df` 是 `cs2-demo-format` 仓库中的纯 Rust 参考导出器。它把 Counter-Strike 2 的 `.dem` 文件转成版本化的 ZIP 包：包含 `manifest.json`、`match.json`、`players.json`、`rounds.json`、事件表、聚合表和列式流数据。消费者用 JSON Schema 或 TypeScript 解析器验证该包，而不是直接消费原始 demo。

从用户角度，这个二进制提供三类能力：

| 能力 | 入口命令 | 主要用途 |
|---|---|---|
| 单场或多段导出 | `cs2df export` | 把一个或多个分段 GOTV demo 合并并写入一个 v3 ZIP |
| 批量导出 | `cs2df export-batch` | 扫描目录中的 `.dem`，并行产出多个 ZIP 与 `report.json` |
| 结果校验 | `cs2df validate` | 用内嵌或外部 JSON Schema 校验 ZIP 是否符合 `cs2-demo-format/3.0` 或 `/3.1` |

本手册同时面向普通使用者和二次开发者：既说明命令行语义、默认值与返回值，也给出对应源码模块，方便后续修改导出器或扩展子命令。

[本节为总体介绍，不直接分析具体源码行]

## 安装方式

### GitHub Releases 预编译二进制

官方说明提供三个预编译平台：macOS Apple Silicon、Linux x64、Windows x64。下载后可以直接执行：

```bash
./cs2df --version
cs2df export match.dem
cs2df export-batch ./demos --workers 4
cs2df validate match.zip --strict
```

预编译二进制已经内置 JSON Schema，因此 `validate` 无需额外指定 spec 目录即可工作。

### 源码构建

项目是一个 Cargo workspace，核心导出器位于 `crates/cs2df`。顶层 `Cargo.toml` 声明 workspace 成员；`crates/cs2df/Cargo.toml` 使用 `name = "cs2df"` 并把 `[bin] path` 指向 `src/main.rs`：

```toml
[[bin]]
name = "cs2df"
path = "src/main.rs"
```

Release profile 在 workspace 根配置中启用了 `lto = "thin"`，因此推荐使用 Release 模式构建：

```bash
cargo build --release -p cs2df
```

构建产物路径通常为 `target/release/cs2df`。该二进制依赖 demoparser 作为 crate 而非进程，运行时无外部 parser 依赖。

[本节引用 README 的安装说明，但未直接解读源码]

**章节来源**
- [README.md:168-177](file://README.md#L168-L177)
- [README.zh-CN.md:168-178](file://README.zh-CN.md#L168-L178)
- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)

## 命令总览

`cs2df` 使用 clap derive 定义 CLI，顶层结构只要求一个子命令。当前公开命令为三组：

```mermaid
flowchart TD
    CS2DF["cs2df"] --> EXPORT["export"]
    CS2DF --> BATCH["export-batch"]
    CS2DF --> VALIDATE["validate"]

    EXPORT --> D1["demo: Vec&lt;PathBuf&gt;<br/>必填位置参数"]
    EXPORT --> O1["--output<br/>可选输出 ZIP"]
    EXPORT --> R1["--research<br/>启用 duels.json"]
    EXPORT --> S1["--sample-rate<br/>默认 8"]
    EXPORT --> W1["--window-before<br/>默认 2000 ms"]
    EXPORT --> A1["--window-after<br/>默认 1000 ms"]
    EXPORT --> C1["--compress-level<br/>默认 3"]
    EXPORT --> Q1["--quiet/-q"]

    BATCH --> BD["directory: PathBuf"]
    BATCH --> BR["--research"]
    BATCH --> BS["--sample-rate"]
    BATCH --> BW1["--window-before"]
    BATCH --> BA1["--window-after"]
    BATCH --> BC["--compress-level"]
    BATCH --> W2["--workers"]
    BATCH --> FF["--fail-fast"]
    BATCH --> DS["--descriptive"]

    VALIDATE --> VP["zip: PathBuf"]
    VALIDATE --> VS["--spec"]
    VALIDATE --> ST["--strict"]
```

**图示来源**
- [crates/cs2df/src/main.rs:1-200](file://crates/cs2df/src/main.rs#L1-L200)

所有命令退出码由 `main()` 返回：

| 退出状态 | 含义 |
|---|---|
| `0` | `Export`、`ExportBatch`、`Validate` 成功 |
| `1` | 参数非法、Demo 缺失、ZIP 缺失、Schema 校验失败、批量任务未全部成功 |

CLI 还暴露 `--version` 与 clap 自动生成的 `--help`。各子命令的 `about` 文案用于提示其输入形式，例如 `export` 说明可以把一个比赛的多个分段传入并合并。

**章节来源**
- [crates/cs2df/src/main.rs:1-200](file://crates/cs2df/src/main.rs#L1-L200)
- [crates/cs2df/src/main.rs:201-258](file://crates/cs2df/src/main.rs#L201-L258)

## export 子命令详解

`cs2df export` 是核心导出入口。它可以处理单个 `.dem`，也可以接收同一个比赛的多个分段，例如 `match-p1.dem`、`match-p2.dem`，并在内部合并为一个 ZIP。

### 调用示例

```bash
# 标准导出
cs2df export match.dem

# 输出到自定义路径
cs2df export match.dem --output matches/match.zip

# 多段 GOTV 合并
cs2df export match-p1.dem match-p2.dem --output matches/merged.zip

# Research 导出
cs2df export match.dem --research --sample-rate 16

# 抑制进度条
cs2df export match.dem --quiet
```

### 参数语义

| 参数 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `demo` | `Vec<PathBuf>` | 无，必填 | 一个或多个 `.dem` 路径。多个文件会被当作同一场比赛的分段处理 |
| `--output, -o` | `Option<PathBuf>` | `<第一份输入的 stem>.zip` | ZIP 输出路径。若省略，写在第一个 demo 所在目录 |
| `--research` | `bool` | `false` | 是否生成 `duels.json` 全 tick 交战窗口 |
| `--sample-rate` | `i64` | `8` | replay 采样频率，单位 Hz。必须 ≥ 1 |
| `--window-before` | `i64` | `2000` | kill / damage 锚点前保留的 duels 窗口长度，单位毫秒 |
| `--window-after` | `i64` | `1000` | anchor 后保留的 duels 窗口长度，单位毫秒 |
| `--compress-level` | `u32` | `3` | ZIP DEFLATE 压缩级别 0–9 |
| `--quiet, -q` | `bool` | `false` | 不输出进度回调信息 |

`main()` 会在进入真实导出逻辑前做前置校验：

1. 检查每个 `demo` 是否存在，缺失时立即返回 1。
2. 若 `--sample-rate < 1`，返回 1。
3. 若 `--compress-level > 9`，返回 1。
4. 通过 `strip_part_suffix` 从首个 demo stem 去掉 `-pN` 后缀，形成默认输出文件名。
5. 当 `demo.len() > 1` 时打印“合并 N 段”提示。
6. 非 `--quiet` 时使用基于阶段的进度回调，比例按 0.9 缩放，剩余 0.1 交给打包阶段。

成功后 CLI 打印 ZIP 绝对路径、大小（MB）和耗时秒数，并以 `ExitCode::SUCCESS` 结束。失败时打印 anyhow 堆栈，并以 1 结束。

**章节来源**
- [crates/cs2df/src/main.rs:33-138](file://crates/cs2df/src/main.rs#L33-L138)
- [crates/cs2df/src/main.rs:139-190](file://crates/cs2df/src/main.rs#L139-L190)

## export-batch 子命令详解

`cs2df export-batch` 适合离线批处理大量 demo。它会读取目标目录中的 `.dem`，按 basename + optional `-pN` 分段编号分组，然后在工作线程中并行导出 ZIP，并在最后写出一个聚合 `report.json`。

### 调用示例

```bash
cs2df export-batch ./demos

cs2df export-batch ./matches --workers 4 --research --compress-level 6

cs2df export-batch ./replays --descriptive --fail-fast

cs2df export-batch ./half-matches --research --sample-rate 16 --window-before 3000
```

### 参数语义

| 参数 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `directory` | `PathBuf` | 无，必填 | 扫描目录；递归关闭 |
| `--research` | `bool` | `false` | 每个 demo 均启用 `duels.json` |
| `--sample-rate` | `i64` | `8` | 同 `export` |
| `--window-before` | `i64` | `2000` | 同上 |
| `--window-after` | `i64` | `1000` | 同上 |
| `--compress-level` | `u32` | `3` | 同 `export` |
| `--workers` | `Option<usize>` | `min(逻辑 CPU 数, 4)` | 并行 worker 数；强制 ≤ 1 时报错 |
| `--fail-fast` | `bool` | `false` | 遇到首个失败 demo 后立即停止批处理 |
| `--descriptive` | `bool` | `false` | ZIP 名称改为 `date_map_teams_score.zip` |

默认 worker 数量取自 `std::thread::available_parallelism()`，并与 4 取较小值；显式传 0 会报 `--workers must be >= 1`。

### 目录分组行为

`group_demos_in_dir()` 只做非递归遍历，筛选扩展名为 `.dem` 的普通文件，再按 stem 分组：

- 普通 demo：`match.dem` → logical stem `match`，part 编号 0。
- HLTV 分段：`match-p1.dem`、`match-p2.dem` → logical stem `match`，part 编号分别为 1、2。
- 分组后先按 part 数字排序，再以稳定的 log stem 顺序加入 job 列表。

这意味着 `export-batch` 不会跨不同 basename 的文件合并，也不会递归进入子目录。

### 失败语义

```mermaid
flowchart TD
    Start(["export-batch"]) --> Scan["读取目录并过滤 .dem"]
    Scan --> Group["按 stem + -pN 分组"]
    Group --> Worker["启动 workers 个任务"]
    Worker --> Run{"task 成功?"}
    RowOk["记录 BatchItemRow<br/>ok=true"] --> Worker
    RowFail{"--fail-fast"} -->|"否"| Worker
    RowFail -->|"是"| Stop["终止更多任务并记录失败"]
    Stop --> Report["写出 report.json"]
    Worker --> Report
    Report --> ExitCheck{"所有 item ok?"}
    ExitCheck -->|"是"| OK["退出码 0"]
    ExitCheck -->|"否"| FAIL["退出码 1"]
```

**图示来源**
- [crates/cs2df/src/batch.rs:1-200](file://crates/cs2df/src/batch.rs#L1-L200)
- [crates/cs2df/src/main.rs:201-258](file://crates/cs2df/src/main.rs#L201-L258)

批量任务的最终退出码不是简单由单个 worker 决定，而是基于报告行判断：只要存在 `ok=false` 的记录就返回 1。`--fail-fast` 只是提前中断更多队列任务，不改变“任何失败即整体失败”的最终语义。

**章节来源**
- [crates/cs2df/src/batch.rs:1-200](file://crates/cs2df/src/batch.rs#L1-L200)
- [crates/cs2df/src/main.rs:201-258](file://crates/cs2df/src/main.rs#L201-L258)

## validate 子命令详解

`cs2df validate` 不执行 demo 解析，只读取已产出的 ZIP 并按 JSON Schema 校验内容。

### 调用示例

```bash
cs2df validate match.zip

cs2df validate match.zip --strict

cs2df validate output.zip --spec /my/custom/spec

cs2df validate match.zip --strict --spec ./alt-specs
```

### 参数语义

| 参数 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `zip` | `PathBuf` | 无，必填 | 待校验 ZIP |
| `--spec` | `Option<PathBuf>` | 内嵌 schema | 指向本地 `spec/` 目录；文件命名需为 `xxx.schema.json` |
| `--strict` | `bool` | `false` | 将警告提升为错误 |

`main()` 会优先检查两个文件系统前提：

1. `zip` 不存在 → 打印 “file not found” 并返回 1。
2. `--spec` 指定但目录不存在 → 打印 “spec directory not found” 并返回 1。

### 注入外部 spec

`load_validators(spec_dir)` 决定了 Schema 来源：

- 若提供 `--spec`，则读取该目录下每个 `*.schema.json`，用 `jsonschema::draft7::new` 构造 validator，key 取自文件名去掉 `.schema.json` 的后缀。
- 若未提供，则使用 `embedded_schema_str()` 内嵌的 schema，覆盖 `manifest` 及 required、optional keys。

这允许二次开发者在不改动二进制的前提下替换、收紧或调试某个 JSON Schema。注意外部 schema 需要满足 JSON Draft 7 语法；格式非法时会打印 `{key}: invalid schema — {error}` 并失败。

### strict 模式

校验内部收集 `errors` 与 `warnings`，由 `finish(&errors, &warnings, strict)` 决定是否成功。`--strict` 使 warning 变成错误，从而让非致命结构问题也导致退出码 1。

```mermaid
sequenceDiagram
    participant User as "用户"
    participant CLI as "main.rs"
    participant Validator as "validate.rs"
    participant Zip as "ZIP 归档"
    participant Schema as "jsonschema"

    User->>CLI: "cs2df validate zip --spec X --strict"
    CLI->>CLI: 检查 zip 与 spec 是否存在
    CLI->>Validator: "validate_zip(zip, spec, strict)"
    Validator->>Validator: "load_validators(spec)"
    alt 有 spec 目录
        Validator->>Schema: "draft7(new file)"
    else 没有 spec 目录
        Validator->>Schema: "draft7(embedded schema)"
    end
    Validator->>Zip: "打开 manifest.json"
    Zip-->>Validator: "manifest JSON"
    Validator->>Schema: "验证 manifest"
    Validator->>Validator: "检查 schemaVersion 是否为 3.0 或 3.1"
    Validator->>Validator: "校验 required/optional files"
    Validator-->>CLI: "Result<bool>"
    CLI-->>User: "退出码 0 或 1"
```

**图示来源**
- [crates/cs2df/src/validate.rs:1-200](file://crates/cs2df/src/validate.rs#L1-L200)
- [crates/cs2df/src/main.rs:238-258](file://crates/cs2df/src/main.rs#L238-L258)

**章节来源**
- [crates/cs2df/src/validate.rs:1-200](file://crates/cs2df/src/validate.rs#L1-L200)
- [crates/cs2df/src/main.rs:238-258](file://crates/cs2df/src/main.rs#L238-L258)

## 单段 Demo 导出实现

单段 Demo 导出分为四层：CLI → package → parse → demoparser；写入层由 package 负责。

```mermaid
flowchart LR
    A["main.rs<br/>export 分支"] --> B["package.rs<br/>export_demo_merged_to_file"]
    B --> C["package.rs<br/>parse_demo(...)"]
    C --> D["parse.rs<br/>Demoparser 包装"]
    D --> E["demoparser<br/>first_pass + second_pass"]
    E --> F["RawDemo"]
    B --> G["build_package_streaming"]
    G --> H["events.rs<br/>build_*"]
    G --> I["streams.rs<br/>shots/replay/duels"]
    B --> J["package.rs<br/>zip 写入 manifest + 文件"]
```

**图示来源**
- [crates/cs2df/src/main.rs:139-190](file://crates/cs2df/src/main.rs#L139-L190)
- [crates/cs2df/src/package.rs:120-200](file://crates/cs2df/src/package.rs#L120-L200)
- [crates/cs2df/src/parse.rs:1-120](file://crates/cs2df/src/parse.rs#L1-L120)

### ParseOptions

`ParseOptions` 是 CLI 与解析层之间的契约：

| 字段 | 含义 |
|---|---|
| `sample_rate` | replay 采样率，用于限制每帧写入的数据量 |
| `research` | 是否构建 `DuelColumns` 与 duels 窗口 |
| `window_before_ms` | duel 窗口相对于 anchor 的前延 |
| `window_after_ms` | duel 窗口相对于 anchor 的后延 |

默认值是 8、`false`、2000、1000，与 CLI 默认值保持一致。

### RawDemo 数据结构

`RawDemo` 是所有中间态数据的集合。它不直接序列化 ZIP，而是由 `events.rs` 和 `streams.rs` 的消费函数转换为规范 JSON 结构。关键字段包括：

| 字段类别 | 代表字段 | 作用 |
|---|---|---|
| 元信息 | `tickrate`、`sample_rate`、`match_start_tick` | 控制时间轴与采样 |
| 比赛实体 | `team_a_name`、`team_b_name`、`player_info` | 队伍与玩家目录 |
| 回合边界 | `round_starts`、`round_freeze_ends`、`round_ends` | 回合生命周期标记 |
| 事件 | `deaths`、`hurts`、`fires`、`blinds`、`bomb_events` | 正式回合事件 |
| 投掷物 | `grenade_detonations`、`inferno_expires`、`smoke_expires`、`grenade_throws`、`grenade_trajectories`、`inferno_fires` | 手雷与燃烧弹 |
| 武器 | `weapon_spans` | 持枪时间段 |
| 流数据 | `replay_cols`、`replay_ticks`、`duel_cols`、`duel_windows` | replay 与 duels 列数组 |
| 经济 | `economy_raw`、`round_side_samples`、`freeze_ticks` | 经济与冻结时间采样 |

### Demoparser 封装

`run_parser_ex` 负责：

1. 补齐必要属性，例如 `tick` 与 `steamid`。
2. 把 user-friendly 名解析回底层属性名。
3. 维护 Huffman 查找表，避免重复初始化。
4. 构建 `ParserInputs`，设置 player/other props、wanted ticks/events、huffman table。
5. 创建 `Parser` 并调用 `parse_demo`。

异常统一经过 anyhow 转换：缺少 huffman table、属性解析失败、以及 demoparser 自身错误都会被带上上下文。

**章节来源**
- [crates/cs2df/src/parse.rs:1-120](file://crates/cs2df/src/parse.rs#L1-L120)
- [crates/cs2df/src/package.rs:1-200](file://crates/cs2df/src/package.rs#L1-L200)

## GOTV 多段合并实现

GOTV 分段录像通常由服务器在不同时间点切分录制，如 `-p1.dem`、`-p2.dem`。如果分别导出，回合时间线可能断开或重复。`merge.rs` 把这些片段合并成一个合法 `RawDemo`。

### 合并流程

```mermaid
flowchart TD
    P["parts: Vec&lt;RawDemo&gt;"] --> Empty{"为空?"}
    Empty -->|"是"| Err1["bail no parts"]
    Empty -->|"否"| One{"仅一段?"}
    One -->|"是"| Ret["直接返回该段"]
    One -->|"否"| Shift["对每个 part 累加 tick 偏移"]
    Shift --> Gap["running += max_tick + tickrate × GAP_SECONDS"]
    Gap --> Trim["跳过上一个部分最后出现的回合"]
    Trim --> MergeTimings["累加 timings_seconds"]
    MergeTimings --> Dedup["去重 replay_ticks / freeze_ticks"]
    Dedup --> Extend["extend_from replay + duel columns"]
    Extend --> Done["输出合并后的 RawDemo"]
```

**图示来源**
- [crates/cs2df/src/merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)

### tick 对齐机制

合并的核心问题是“第二个 segment 从头开始读时，它的 tick 会从 0 附近继续”。解法是在第一次遍历时维护 `running` offset：

1. 对每个 part 调用 `shift_part`，把所有含 tick 的字段加上当前 offset。
2. 用 `max_tick` 估计该片段覆盖到的最大 tick。
3. 下一个片段的 offset 为 `max_tick + tickrate × GAP_SECONDS`。
4. `GAP_SECONDS` 常量目前为 8，留出恢复/断点区间缓冲。

`max_tick` 扫描 `round_ends`、`round_freeze_ends`、`grenade_throws`（含 destroy_tick）、`replay_ticks`、`freeze_ticks`，以及两列 stream 的 `max_tick`。如果某部分没有有效 tickrate，回退到 64。

### 重复事件过滤

`shift_part` 之后还需要裁剪“上一段末尾已经发生过的回合”。代码逻辑为：

1. 对第 1 段之后的每个 part，按 `total_rounds_played` 与 `round_of(... is_end)` 计算当前 round 号。
2. 用 `prev_max` 保存已处理的最大 round 号，并用 `retain` 丢弃小于等于 `prev_max` 的回合相关条目。
3. 找到下一段最早的 `round_freeze_ends.tick`，以此为下限裁剪事件表，防止 recording resume 附近的事件被重复写入。
4. 对后续 part 继续推进 `prev_max`。

### Replay 与 Duel 列的去重合并

`ReplayColumns` 与 `DuelColumns` 都实现 `extend_from`，但策略不同：

- `ReplayColumns::extend_from` 会对 `weapon_dict` 和 `place_dict` 重新映射索引，使合并后的 `weapon_codes`、`place_codes` 仍指向前端词典中的正确位置。
- `DuelColumns::extend_from` 直接拼接各列，因为 duels 通常来自较短的研究窗口，且 `merge.rs` 已在 tick 上做了偏移与去重。

此外，`replay_ticks` 和 `freeze_ticks` 使用 `BTreeSet` 去重，避免相同 tick 重复写入。

**章节来源**
- [crates/cs2df/src/merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)
- [crates/cs2df/src/streams.rs:40-160](file://crates/cs2df/src/streams.rs#L40-L160)

## 研究画像与 duels 窗口计算

`--research` 控制是否构建完整交战窗口。默认情况下 `research=false`，只生成必需的 match/players/rounds、事件与 replay 流；开启后会额外生成 `duels.json`。

### 关键路径

```mermaid
flowchart LR
    A["parse.rs<br/>RunDemo 采集"] --> B["streams.rs<br/>build_duels"]
    B --> C["DuelColumns"]
    C --> D["package.rs<br/>JSON 序列化"]
    D --> E["manifest duels"]
    A --> F["streams.rs<br/>build_replay"]
    F --> G["ReplayColumns"]
    G --> H["manifest replay"]
```

**图示来源**
- [crates/cs2df/src/streams.rs:1-200](file://crates/cs2df/src/streams.rs#L1-L200)
- [crates/cs2df/src/package.rs:1-120](file://crates/cs2df/src/package.rs#L1-L120)

### Duels 窗口计算

`DuelsColumns` 保存以下字段：

| 列 | 类型 | 说明 |
|---|---|---|
| `ticks` | `Vec<i64>` | duel 窗口的 tick 序列 |
| `steamids` | `Vec<Option<u64>>` | 关联玩家 steam ID |
| `x/y/z` | `Vec<Option<f32>>` | 坐标 |
| `yaw/pitch` | `Vec<Option<f32>>` | 视角 |
| `health` | `Vec<Option<f32>>` | 血量 |
| `flash_duration` | `Vec<Option<f32>>` | 闪身残留时长 |
| `flags` | `Vec<Option<i64>>` | 可选标志位 |

战斗窗口由 `build_duels` 根据 kill/damage anchor 展开：

1. 以 kill 或 damage 作为锚点。
2. 向前取 `window_before_ms`，向后取 `window_after_ms`。
3. 把该窗口内的 tick、玩家身份、坐标、视角、HP 等采集进 `DuelColumns`。
4. 合并后通过 `package.rs` 写出 `duels.json`。

由于 duels 是全 tick 分辨率，而 replay 默认是 8 Hz 采样，两者互补：`replay.json` 更适合回放界面渲染，`duels.json` 更适合反应时间与交战窗口分析。

### 流编码约定

`streams.rs` 中还定义了数值与位标志：

- `ANGLE_SCALE = 10`
- `COORD_SCALE = 1`
- FLAG 常量从 `FLAG_ALIVE` 到 `FLAG_IS_IN_RELOAD`，供 flags 位图使用。

`delta_encode` 会把递增时间序列转为差分数组，下游解码时使用前缀和还原。这对减少高频整数流的体积很关键。

**章节来源**
- [crates/cs2df/src/streams.rs:1-200](file://crates/cs2df/src/streams.rs#L1-L200)
- [crates/cs2df/src/package.rs:1-120](file://crates/cs2df/src/package.rs#L1-L120)

## 批量处理与工作线程

批量处理的关键抽象是 `LogicalMapJob`：

```text
{
  logical_stem: "match",
  parts: ["match-p1.dem", "match-p2.dem"]
}
```

`group_demos_in_dir` 返回 job 列表，随后由 `run_batch` 驱动 worker 池。每个 job 都会传给 `export_demo_merged_with_target`，后者支持自定义提交函数，便于批量场景下产生唯一 ZIP 文件名。

### 文件名规则

| 选项 | 输出文件样式 |
|---|---|
| 默认 | `<stem>.zip` 或按逻辑 stem 生成 |
| `--descriptive` | `date_map_teams_score.zip` |

描述性名称生成过程会：

1. 从 `MatchMeta` 取出 `map_name`、`team_a_name`、`team_b_name`、分数。
2. 用 `sanitize_filename` 清理危险字符，如 `: < > " / \ | ? *`，并把连续 `_` 收敛为一个。
3. 若两端队伍名都存在，使用 `A-vs-B` 形式；否则回退到带 score 与原 stem 的形式。
4. 时间戳来自 `Local::now()` 格式串，避免跨平台冒号问题。

### 唯一提交

`commit_unique_zip` 接受一个 preferred name，若同名 ZIP 已存在，会通过附加后缀生成新名字。这一设计可以避免第二次批量导出覆盖首次结果。

### 工作线程模型

`batch.rs` 使用标准库并发原语组织 worker：

- `workers` 决定最多并发任务。
- `fail_fast` 用原子布尔标志阻止新任务入队。
- 每项结果写入 `BatchItemRow`，包含 demo 路径、ZIP 路径、成功标记、错误消息、耗时、input/output 字节、压缩级别和各 stage timing。
- `aggregate_timings` 汇总成功项的各 stage 耗时总和与均值，并四舍五入到三位小数。
- 最终构造 `BatchReport`，写入 JSON。

```mermaid
classDiagram
    class LogicalMapJob {
        +logical_stem String
        +parts Vec~PathBuf~
    }

    class BatchItemRow {
        +demo String
        +zip Option~String~
        +ok bool
        +error Option~String~
        +duration_seconds f64
        +demo_bytes u64
        +zip_bytes u64
        +compress_level Option~u32~
        +timings_seconds Option~BTreeMap~
    }

    class AggregateTimings {
        +count usize
        +total BTreeMap
        +average BTreeMap
    }

    class BatchReport {
        +created_at String
        +total usize
        +ok usize
        +failed usize
        +duration_seconds f64
        +demo_bytes u64
        +zip_bytes u64
        +demo_megabytes_per_second f64
        +zip_megabytes_per_second f64
        +compression_ratio Option~f64~
        +timings_seconds AggregateTimings
        +items Vec~BatchItemRow~
    }

    LogicalMapJob --> BatchReport : "驱动 items"
    BatchItemRow --> AggregateTimings : "参与汇总"
    BatchReport --> AggregateTimings : "包含"
```

**图示来源**
- [crates/cs2df/src/batch.rs:1-200](file://crates/cs2df/src/batch.rs#L1-L200)

**章节来源**
- [crates/cs2df/src/batch.rs:1-200](file://crates/cs2df/src/batch.rs#L1-L200)

## 输出报告 report.json 字段字典

`report.json` 由批量导出写出，结构为 `BatchReport`，包含聚合指标与每个 demo 的明细行。

### 顶层字段

| 字段 | 类型 | 语义 |
|---|---|---|
| `created_at` | String | 批次报告生成时间 |
| `total` | usize | 扫描到的逻辑 demo 总数 |
| `ok` | usize | 成功导出的 demo 数 |
| `failed` | usize | 失败的 demo 数 |
| `duration_seconds` | f64 | 整个批量过程耗时 |
| `demo_bytes` | u64 | 所有 input demo 总字节 |
| `zip_bytes` | u64 | 所有 output ZIP 总字节 |
| `demo_megabytes_per_second` | f64 | input 吞吐 MB/s |
| `zip_megabytes_per_second` | f64 | output 吞吐 MB/s |
| `compression_ratio` | Option~f64~ | ZIP 与 demo 总体积比值，可为空 |
| `timings_seconds` | AggregateTimings | 各阶段耗时合计与平均 |
| `items` | Vec~BatchItemRow~ | 每个 demo 的明细 |

### AggregateTimings

| 字段 | 类型 | 语义 |
|---|---|---|
| `count` | usize | 参与统计的成功 demo 数 |
| `total` | BTreeMap~String,f64~ | 各阶段耗时总和 |
| `average` | BTreeMap~String,f64~ | 各阶段耗时平均值 |

键来源于单个 demo 的 `timings_seconds`。空批次会返回 count 0 与空映射，而不是 panic。

### BatchItemRow

| 字段 | 类型 | 语义 |
|---|---|---|
| `demo` | String | 逻辑 demo stem 或实际输入名 |
| `zip` | Option~String~ | 成功时输出 ZIP 路径 |
| `ok` | bool | 是否成功 |
| `error` | Option~String~ | 失败时的错误信息 |
| `duration_seconds` | f64 | 该 demo 总耗时 |
| `demo_bytes` | u64 | 该 demo 输入字节 |
| `zip_bytes` | u64 | 该 ZIP 输出字节 |
| `compress_level` | Option~u32~ | 使用的压缩级别 |
| `timings_seconds` | Option~BTreeMap~ | 各 stage 秒级耗时 |

这些字段使二次开发者可以判断瓶颈出现在 demo 读取、demoparser、事件构建、replay/duels 构建还是 ZIP 写入。

**章节来源**
- [crates/cs2df/src/batch.rs:1-200](file://crates/cs2df/src/batch.rs#L1-L200)

## 常见错误排查与性能调优

### 典型错误与定位

| 现象 | CLI 输出 | 原因与修复 |
|---|---|---|
| demo 不存在 | `ERROR: demo not found: ...` | `export` 先检查每个 `demo` 是否存在；修正路径或使用 glob 前先确认 |
| `--sample-rate` 太小 | `ERROR: --sample-rate must be >= 1` | CLI 与 `export_demo_merged_with_target` 双重保护。设为 ≥ 1 |
| `--compress-level` 过大 | `ERROR: --compress-level must be between 0 and 9` | DEFALTE 限制为 0–9 |
| `--workers` 非法 | `ERROR: --workers must be >= 1` | batch 分支强制 worker ≥ 1 |
| ZIP 缺失 | `ERROR: file not found: ...` | `validate` 不接受目录 |
| spec 不存在 | `ERROR: spec directory not found: ...` | `--spec` 必须指向有效目录 |
| schema 格式错误 | `{key}: invalid schema — ...` | 外部 `*.schema.json` 不符合 Draft 7 |
| unsupported schemaVersion | `manifest.json: unsupported schemaVersion '...'` | 仅接受 `cs2-demo-format/3.0` 与 `/3.1` |
| 必需 key 缺失 | `manifest.files: missing required key '{key}'` | ZIP 缺少契约要求文件 |

### sample_rate

- 默认 8 Hz 已经在回放质量与数据体积之间取得平衡。
- 增大到 16 Hz 会让 `replay.json` 更流畅，但线性增加内存与文件大小。
- `duels.json` 是全 tick 分辨率，不会因为 sample_rate 变小而变平滑；窗口宽度由 `window_before` / `window_after` 决定。

建议：回放分析保持 8；高精度回放 UI 可试 16；研究批量导出可先用 8 观察体积差异。

### compress_level

默认是 3，原因是 DEMO 导出本身已有较多解压与压缩成本，过高的压缩级别会增加 CPU，而不一定显著降低已结构化 JSON ZIP 的体积。

| 场景 | 建议 |
|---|---|
| 批量速度优先 | 默认 3 或更低 |
| 归档与长期存储 | `--compress-level 6` 或 `--compress-level 9` |
| 快速 diff | 避免 9；小文件差异对比收益有限 |
| 低核机器 | 高压缩级别会降低吞吐，应降低 workers |

### workers

默认值为 `min(逻辑 CPU 数, 4)`。推荐策略：

| CPU | 初始 workers | 调整方向 |
|---|---|---|
| 2–4 | 1–2 | 高 IO 或大 replay/duels 场景适当下调 |
| 8 | 2–4 | 通常接近磁盘与 demoparser 并发瓶颈 |
| 16+ | 4 | 进一步上调不一定线性提速 |

如果批处理时磁盘写满，应先减小 `workers`，再考虑 `--descriptive` 带来的额外文件名与写入开销。

### research 组合

`--research` 会额外构建 duels 数据。若单机内存不足或 ZIP 过大，应先确认 `--sample-rate` 是否高于预期；replay 与 duels 同时导出时体积增长最明显。对批量任务，可以用小规模目录测试后再扩大 workers。

### 多段合并异常

若发现重复回合事件或回合时间线跳变，优先检查：

1. 分段文件名是否遵循 `<base>-p<number>.dem`。
2. 服务端录制间隔是否远大于 8 秒缓冲。
3. `merge.rs` 中 `GAP_SECONDS`、`round_of`、`prev_max` 逻辑是否与新的 GOTV 切片语义兼容。
4. 是否需要针对新版本 HLS/GOTV 调整 tick 裁剪阈值。

**章节来源**
- [crates/cs2df/src/main.rs:100-258](file://crates/cs2df/src/main.rs#L100-L258)
- [crates/cs2df/src/merge.rs:1-160](file://crates/cs2df/src/merge.rs#L1-L160)
- [crates/cs2df/src/validate.rs:1-200](file://crates/cs2df/src/validate.rs#L1-L200)

## 结论

`cs2df` CLI 提供了三条清晰职责链：`export` 负责单次或合并导出，`export-batch` 负责并行批量导出与聚合报告，`validate` 负责协议合规性检查。三者共享同一套 `ExportOptions`、`ParseOptions`、`RawDemo`、`ReplayColumns`、`DuelColumns` 与 JSON Schema 契约。

对使用者而言，最值得记住的参数关系是：

1. `--research` 决定 `duels.json` 是否产出。
2. `--sample-rate` 影响 replay 流密度。
3. `--window-before` 与 `--window-after` 决定 duel 窗口范围。
4. `--compress-level` 调节 ZIP 速度与体积权衡。
5. `--workers` 决定批量吞吐上限。
6. `--spec` 与 `--strict` 决定外部 schema 与警告处理方式。

对二次开发者而言，扩展点主要包括：扩展 CLI subcommand、修改 `ExportOptions`、接入新的 events 流、改进 merge 的多段合并语义、替换 JSON Schema，以及基于 `BatchReport.timings_seconds` 定位导出瓶颈。

[本节为总结，不直接分析具体源码行]