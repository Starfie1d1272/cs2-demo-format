# CLI 参数与目录扫描分组（第 4.4.1 节）

<cite>
**本文档引用的文件**
- [main.rs](file://crates/cs2df/src/main.rs)
- [batch.rs](file://crates/cs2df/src/batch.rs)
- [README.md](file://README.md)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本节说明 cs2df 的批量导出子命令 `export-batch`。它把指定目录下的所有 `.dem` 文件按“逻辑比赛”分组，并把同一场比赛的分片合并为一个 v3 ZIP 包。该实现由两部分组成：

- `main.rs` 中的 clap 参数定义与类型级校验前置；
- `batch.rs` 中的目录扫描、`.dem` 过滤、片段后缀解析、逻辑分组与任务构建。

文档围绕以下主题展开：

| 主题 | 覆盖范围 |
|---|---|
| 参数解析 | `ExportBatch` 的所有字段、默认值、可选性与位置参数语义 |
| 前置校验 | 目录、采样率、压缩级别、工作线程数的兜底校验 |
| 目录扫描 | 只读一级、文件判断、扩展名精确匹配 `.dem` |
| 逻辑分组 | `strip_part_suffix` 规则、BTreeMap 分组、同逻辑内部排序 |
| 输出行为 | 无 `.dem` 时的报错、CLI 示例与预期输出 |
| 适用场景 | HLTV GOTV 分片批量产出的优势 |

## 项目结构

`export-batch` 涉及的两个源文件职责清晰：

- `main.rs` 负责：命令行解析、`ExportBatch` 分支的前置校验、工作线程默认值推导、最终调用 `run_batch`。
- `batch.rs` 负责：`LogicalMapJob`、`strip_part_suffix`、`group_demos_in_dir`、批次报告与 ZIP 名称构造等辅助逻辑。

```mermaid
graph TB
    main["main.rs<br/>命令分发与前置校验"] --> batch["batch.rs<br/>目录扫描与逻辑分组"]
    batch --> pack["package::export_demo_merged_with_target<br/>导出为 v3 ZIP"]
    batch --> report["BatchReport<br/>JSON 汇总"]
```

**图表来源**
- [main.rs:20-115](file://crates/cs2df/src/main.rs#L20-L115)
- [batch.rs:1-65](file://crates/cs2df/src/batch.rs#L1-L65)

**章节来源**
- [main.rs:20-258](file://crates/cs2df/src/main.rs#L20-L258)
- [batch.rs:1-200](file://crates/cs2df/src/batch.rs#L1-L200)

## 核心组件

### Commands::ExportBatch 完整参数清单

| 参数 | 形式 | 类型 | 是否必需 | 默认值或语义 |
|---|---|---|---|---|
| `directory` | 位置参数 | `PathBuf` | 是 | 要扫描的目录，不递归进入子目录 |
| `--research` | 长参数 | `bool` | 否 | 额外生成 `duels.json` 完整计时窗口 |
| `--sample-rate` | 长参数 | `i64` | 否 | 默认 `8`，表示回放流采样率 |
| `--window-before` | 长参数 | `i64` | 否 | 默认 `2000`，锚点前毫秒窗口 |
| `--window-after` | 长参数 | `i64` | 否 | 默认 `1000`，锚点后毫秒窗口 |
| `--compress-level` | 长参数 | `u32` | 否 | 默认 `3`，ZIP DEFLATE 压缩级别 |
| `--workers` | 长参数 | `Option<usize>` | 否 | 未提供时取 `min(available_parallelism(), 4)`；必须至少为 1 |
| `--fail-fast` | 长参数 | `bool` | 否 | 第一个任务失败后提前结束批次 |
| `--descriptive` | 长参数 | `bool` | 否 | 使用包含日期、地图、队伍和比分的描述性 ZIP 文件名 |

其中，`--workers` 是唯一用 `Option<usize>` 表达的类型：当用户未传入时，`main.rs` 会在 `unwrap_or_else` 中计算默认并发数。其余布尔参数通过 clap 的 `#[arg(long)]` 控制，数值参数通过 `default_value_t` 注入默认值。

**章节来源**
- [main.rs:20-115](file://crates/cs2df/src/main.rs#L20-L115)

### main.rs 中的前置校验

`Commands::ExportBatch` 分支在调用 `run_batch` 之前执行一系列兜底校验。这些校验发生在 clap 应用 `default_value_t` 之后，因此不能仅依赖 clap 的类型解析来保证所有业务约束。

| 条件 | 错误消息 | 退出码 |
|---|---|---|
| 传入路径不是目录 | `ERROR: not a directory: {path}` | `ExitCode::from(1)` |
| `sample_rate < 1` | `ERROR: --sample-rate must be >= 1` | `ExitCode::from(1)` |
| `compress_level > 9` | `ERROR: --compress-level must be between 0 and 9` | `ExitCode::from(1)` |
| `workers == 0` | `ERROR: --workers must be >= 1` | `ExitCode::from(1)` |

需要注意两个特殊点：

1. `compress_level` 的声明类型是 `u32`。clap 可以正确拒绝负数，但无法区分合法范围外的 `u32` 大整数，例如远大于 9 的值。因此手工检查仍然保留 `compress_level > 9`。
2. `--workers` 为 `None` 时会退化为 `std::thread::available_parallelism()` 与 `4` 的最小值。虽然该平台几乎总是返回不小于 1 的线程数，但代码仍对 `workers < 1` 做兜底保护，以符合“必须至少一个工作线程”的业务不变量。

```mermaid
flowchart TD
    Start(["进入 ExportBatch 分支"]) --> DirCheck{"路径是目录吗"}
    DirCheck -->|否| ErrDir["打印<br/>ERROR: not a directory"]
    ErrDir --> ExitOne["退出码 1"]
    DirCheck -->|是| SampleCheck{"sample_rate >= 1 ?"}
    SampleCheck -->|否| ErrSample["打印<br/>ERROR: --sample-rate must be >= 1"]
    ErrSample --> ExitOne
    SampleCheck -->|是| CompressCheck{"compress_level <= 9 ?"}
    CompressCheck -->|否| ErrCompress["打印<br/>ERROR: --compress-level must be between 0 and 9"]
    ErrCompress --> ExitOne
    CompressCheck -->|是| WorkersResolve["解析 workers<br/>None 时使用 min(available_parallelism(), 4)"]
    WorkersResolve --> WorkerCheck{"workers >= 1 ?"}
    WorkerCheck -->|否| ErrWorker["打印<br/>ERROR: --workers must be >= 1"]
    ErrWorker --> ExitOne
    WorkerCheck -->|是| CallRun["调用 run_batch"]
    CallRun --> Done(["完成"])
```

**图表来源**
- [main.rs:200-237](file://crates/cs2df/src/main.rs#L200-L237)

### group_demos_in_dir 的实现要点

`group_demos_in_dir` 返回 `Vec<LogicalMapJob>`。其流程如下：

1. 使用 `std::fs::read_dir(dir)` 打开目录；若打开失败则向上传播错误。
2. 逐个读取条目，先 `entry?` 解包 IO 结果，再取 `entry.path()`。
3. 同时满足两个条件才加入候选集合：
   - `path.is_file()`；
   - `path.extension().and_then(|s| s.to_str()) == Some("dem")`。
4. 只对 `path` 本身排序一次，确保后续分组顺序可复现。
5. 用 `BTreeMap<String, Vec<(u32, PathBuf)>>` 保存每个逻辑键对应的分段路径。
6. 对每个 `logical_stem` 的内部分段使用稳定排序规则：先按段号比较，再按原始路径比较。
7. 转换为 `LogicalMapJob` 向量并返回。

重要细节：**扩展名比较的是字符串 `"dem"`**。这意味着：

- `.dem` 会被接受；
- `.demo`、`.Dem`、`.DEMO`、`.txt`、`match.p1.dem.bak` 不会被接受；
- 没有扩展名的文件不会被接受。

```mermaid
flowchart TD
    Scan(["开始扫描目录"]) --> Read["read_dir(directory)"]
    Read --> Loop{"还有条目吗"}
    Loop -->|是| IsFile{"是普通文件且扩展名等于 dem？"}
    IsFile -->|否| Loop
    IsFile -->|是| Collect["收集 PathBuf"]
    Collect --> Loop
    Loop -->|否| Sort["对所有候选路径排序"]
    Sort --> Group["按 base stem 归入 BTreeMap"]
    Group --> InnerSort["同逻辑内按段号与路径排序"]
    InnerSort --> Jobs["构造 LogicalMapJob 列表"]
    Jobs --> End(["返回 jobs"])
```

**图表来源**
- [batch.rs:33-64](file://crates/cs2df/src/batch.rs#L33-L64)

**章节来源**
- [batch.rs:33-64](file://crates/cs2df/src/batch.rs#L33-L64)

### strip_part_suffix 的正则语义

`strip_part_suffix` 不使用正则表达式，而是基于 `rfind("-p")` 从右侧查找形如 `-p` 的后缀标记。其规则如下：

1. 从右侧查找最后一个 `-p`。
2. 截取 `-p` 之后的字符作为后缀。
3. 后缀非空且全部为 ASCII 数字时，解析为 `u32`。
4. 解析成功时返回 `(原串前缀, Some(编号))`；否则返回 `(原串, None)`。

| 输入 stem | 返回值 |
|---|---|
| `de_dust2-p2` | `(de_dust2, Some(2))` |
| `match.p1` | `(match, Some(1))` |
| `demo` | `(demo, None)` |
| `match-pab` | `(match-pab, None)` |
| `-p` 后的文本含非数字字符 | `(原 stem, None)` |

该函数处理的是 **文件名基名**，不带扩展名。因此 `de_dust2-p2.dem` 的文件基名是 `de_dust2-p2`，扩展名是 `dem`，两者分别被独立处理：扩展名用于决定是否纳入扫描，基名用于确定逻辑归属和分段编号。

```mermaid
flowchart TD
    Input["输入 stem"] --> Rfind["右侧查找 -p"]
    Rfind --> Found{"找到 -p？"}
    Found -->|否| ReturnBase["返回 (stem, None)"]
    Found -->|是| Suffix["取出 -p 之后的文本"]
    Suffix --> Empty{"后缀非空吗"}
    Empty -->|否| ReturnBase
    Empty -->|是| Digits{"全部是 ASCII 数字？"}
    Digits -->|否| ReturnBase
    Digits -->|是| Parse["解析为 u32"]
    Parse --> Ok{"解析成功？"}
    Ok -->|否| ReturnBase
    Ok -->|是| ReturnSplit["返回 (base_stem, Some(number))"]
```

**图表来源**
- [batch.rs:22-32](file://crates/cs2df/src/batch.rs#L22-L32)

**章节来源**
- [batch.rs:22-32](file://crates/cs2df/src/batch.rs#L22-L32)

### 同逻辑内部排序与 jobs 升序

分组完成后，`parts.sort_by` 的排序键是：

```rust
a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1))
```

含义：

- 主键 `a.0` 是 `u32` 段号；
- 次键 `a.1` 是 `PathBuf`，使相同段号的两条记录仍能稳定排序。

由于 `groups` 是 `BTreeMap<String, ...>`，遍历顺序已经是 `logical_stem` 升序；循环中依次 `push` 到 `jobs`，因此最终的 `Vec<LogicalMapJob>` 已经按键升序排列。无需额外对 `jobs` 整体排序。

```mermaid
flowchart TD
    A["(1, p1.dem)"] --> Inner
    B["(2, p2.dem)"] --> Inner
    C["(2, p2-alt.dem)"] --> Inner
    Inner["sort_by 主键 u32<br/>次键 PathBuf"] --> Order["稳定顺序：<br/>(1, p1.dem), (2, p2.dem), (2, p2-alt.dem)"]
    Order --> Job["写入 LogicalMapJob.parts"]
```

**图表来源**
- [batch.rs:54-63](file://crates/cs2df/src/batch.rs#L54-L63)

**章节来源**
- [batch.rs:54-63](file://crates/cs2df/src/batch.rs#L54-L63)

### 无 .dem 文件的报错路径

`group_demos_in_dir` 会调用 `run_batch`，而批处理入口会在 `jobs` 为空时失败。当前实现使用的失败路径是：

```
no .dem files found in {directory}
```

它是通过 `anyhow::bail!` 产生错误，并由 `main.rs` 中的错误打印分支统一输出：

```
ERROR: {error:#}
```

因此终端实际看到的是一行以 `ERROR:` 开头的 anyhow 错误信息，而不是单独的文案。如果希望更贴近用户直觉，可以把该分支改为显式 `anyhow::bail!("no .dem files found in {}", dir.display())`，但仍应由外层统一格式化。

```mermaid
sequenceDiagram
    participant CLI as "命令行"
    participant Main as "main.rs"
    participant Batch as "batch.rs"
    participant Run as "run_batch"
    CLI->>Main: export-batch ./demos
    Main->>Main: 目录、采样率、压缩级别、workers 校验
    Main->>Batch: run_batch
    Batch->>Batch: group_demos_in_dir
    Batch->>Run: 构建 jobs
    Run-->>Batch: jobs 为空
    Batch-->>Main: anyhow::bail!("no .dem files found in {dir}")
    Main->>CLI: ERROR: no .dem files found in ./demos
```

**图表来源**
- [main.rs:225-237](file://crates/cs2df/src/main.rs#L225-L237)
- [batch.rs:33-64](file://crates/cs2df/src/batch.rs#L33-L64)

**章节来源**
- [main.rs:200-237](file://crates/cs2df/src/main.rs#L200-L237)

## 架构总览

下图展示 `export-batch` 从命令行到最终输出的端到端链路。

```mermaid
graph TB
    subgraph "命令行层"
        ArgCli["clap 解析 ExportBatch"]
        Pre["main.rs 前置校验"]
    end

    subgraph "批处理层"
        Group["group_demos_in_dir"]
        Strip["strip_part_suffix"]
        Map["BTreeMap 逻辑分组"]
        Sort["同逻辑段号排序"]
    end

    subgraph "导出层"
        Run["run_batch"]
        Export["package::export_demo_merged_with_target"]
        Report["BatchReport + report.json"]
    end

    ArgCli --> Pre
    Pre --> Run
    Run --> Group
    Group --> Strip
    Group --> Map
    Map --> Sort
    Sort --> Export
    Export --> Report
```

**图表来源**
- [main.rs:20-115](file://crates/cs2df/src/main.rs#L20-L115)
- [main.rs:200-237](file://crates/cs2df/src/main.rs#L200-L237)
- [batch.rs:1-64](file://crates/cs2df/src/batch.rs#L1-L64)

## 关键组件详解

### LogicalMapJob 数据模型

`LogicalMapJob` 表示一个“逻辑比赛”及其参与的分片路径。

| 字段 | 类型 | 含义 |
|---|---|---|
| `logical_stem` | `String` | 逻辑键，来自 `strip_part_suffix` 提取的 `base_stem` |
| `parts` | `Vec<PathBuf>` | 已排序的比赛分段路径 |

```mermaid
classDiagram
    class LogicalMapJob {
        +string logical_stem
        +PathBuf[] parts
    }

    class BatchItemRow {
        +string demo
        +string zip
        +bool ok
        +string error
        +float duration_seconds
        +uint64 demo_bytes
        +uint64 zip_bytes
        +uint32 compress_level
        +map timings_seconds
    }

    class AggregateTimings {
        +usize count
        +map total
        +map average
    }

    class BatchReport {
        +string created_at
        +usize total
        +usize ok
        +usize failed
        +float duration_seconds
        +uint64 demo_bytes
        +uint64 zip_bytes
        +float demo_megabytes_per_second
        +float zip_megabytes_per_second
        +float compression_ratio
        +AggregateTimings timings_seconds
        +BatchItemRow[] items
    }

    BatchReport "1" --> "*" BatchItemRow : "包含"
    BatchReport "1" --> "1" AggregateTimings : "统计"
```

**图表来源**
- [batch.rs:15-17](file://crates/cs2df/src/batch.rs#L15-L17)
- [batch.rs:66-96](file://crates/cs2df/src/batch.rs#L66-L96)

**章节来源**
- [batch.rs:15-96](file://crates/cs2df/src/batch.rs#L15-L96)

### 目录扫描分组序列图

下图展示一个目录中多个分片的典型分组过程。

```mermaid
sequenceDiagram
    participant User as "使用者"
    participant Main as "main.rs"
    participant Scanner as "group_demos_in_dir"
    participant Stripper as "strip_part_suffix"
    participant Jobs as "jobs"

    User->>Main: export-batch ./demos --workers 4
    Main->>Main: is_dir / sample_rate / compress_level / workers
    Main->>Scanner: scan directory
    Scanner->>Scanner: read_dir 一级目录
    Scanner->>Scanner: is_file 且 extension == "dem"
    Scanner->>Stripper: de_dust2-p2
    Stripper-->>Scanner: (de_dust2, Some(2))
    Scanner->>Jobs: 归入 BTreeMap[de_dust2]
    Scanner->>Jobs: sort_by 主键 编号 次键 路径
    Jobs-->>Main: 已升序 LogicalMapJob 列表
    Main->>User: run_batch 逐任务导出
```

**图表来源**
- [batch.rs:22-64](file://crates/cs2df/src/batch.rs#L22-L64)
- [main.rs:200-237](file://crates/cs2df/src/main.rs#L200-L237)

### CLIAPI 等价行为

给定命令：

```bash
cs2df export-batch ./demos --workers 4 --research --compress-level 6
```

等价语义如下：

| 配置 | 值 |
|---|---|
| 目标目录 | `./demos` |
| 是否递归 | 否 |
| 采样率 | 默认 `8` |
| `--research` | 开启 |
| `--window-before` | 默认 `2000` |
| `--window-after` | 默认 `1000` |
| `--compress-level` | `6` |
| `--workers` | `4` |
| `--fail-fast` | 关闭 |
| `--descriptive` | 关闭 |

#### 输出目录内容预期

对于同一个逻辑比赛的多个 `.dem` 分片，工具将它们合并为一个 v3 ZIP 包。包内通常包含：

- 必选文件：`manifest.json`、`match.json`、`players.json`、`rounds.json`、`player-stats.json`、`player-economies.json`、`kills.json`、`damages.json`、`blinds.json`、`bombs.json`、`grenades.json`、`clutches.json`；
- 可选流文件：`shots.json`、`replay.json`；
- 研究导出：`duels.json`。

此外，批处理会为每场比赛写入一个 ZIP，并在批次输出目录中生成 `report.json`，汇总每个 demo 的成功状态、耗时、大小和阶段耗时。

```mermaid
graph LR
    Demo[".dem 分片"] --> Merge["按逻辑比赛合并"]
    Merge --> Zip["单个 v3 ZIP"]
    Zip --> Manifest["manifest.json"]
    Zip --> Match["match.json"]
    Zip --> Players["players.json"]
    Zip --> Rounds["rounds.json"]
    Zip --> Stats["player-stats.json"]
    Zip --> Econ["player-economies.json"]
    Zip --> Kill["kills.json"]
    Zip --> Dam["damages.json"]
    Zip --> Blind["blinds.json"]
    Zip --> Bomb["bombs.json"]
    Zip --> Gren["grenades.json"]
    Zip --> Clutch["clutches.json"]
    Zip --> Shot["shots.json"]
    Zip --> Replay["replay.json"]
    Zip --> Duel["duels.json"]
```

**图表来源**
- [README.md:31-65](file://README.md#L31-L65)

### 常见错误路径与解决方式

| 触发条件 | 报错原文或表现 | 解决方式 |
|---|---|---|
| 传入路径不存在或非目录 | `ERROR: not a directory: {path}` | 确认 `./demos` 存在且确实是目录；不要用 `.dem` 文件路径 |
| `--sample-rate 0` | `ERROR: --sample-rate must be >= 1` | 改为正数，例如默认值 `8` |
| `--compress-level 10` | `ERROR: --compress-level must be between 0 and 9` | 改为 `0` 到 `9` 之间的整数 |
| `--workers 0` | `ERROR: --workers must be >= 1` | 删除该参数以使用默认并发，或传入正数 |
| 目录中没有 `.dem` | `ERROR: no .dem files found in {directory}` | 放入真实 `.dem` 文件；不要只放 `.demo`、`.txt`、`.zip` |
| 混入 `.txt` | 不参与分组，也不会导致错误 | 正常情况；需要排除其他无关文件 |
| 混入 `.demo` | 不参与分组，扩展名必须严格为 `.dem` | 重命名为 `.dem`，或从 `--sample-rate` 等业务角度理解该限制并非错误 |
| 同名不同段的分片未编号 | 段号为 `None`，按排序规则落到同逻辑组 | 将分片命名为 `match-p1.dem`、`match-p2.dem` 以获得稳定的顺序 |

特别需要区分“不匹配 `.dem`”与“路径无效”。目录校验失败会立即返回退出码 `1`；而 `.txt`、`.demo` 等只会静默跳过，不会报错。

**章节来源**
- [main.rs:200-237](file://crates/cs2df/src/main.rs#L200-L237)
- [batch.rs:33-64](file://crates/cs2df/src/batch.rs#L33-L64)

### 为什么适合 HLTV GOTV 分片批量产出

HLTV 与 CS2 GOV 服务器经常把一场比赛拆成多段录制。这段实现的适配点包括：

1. **自动发现分片。** 只要分片位于同一目录且命名遵循 `name-pN.dem`，就会自动按 `name` 归组。
2. **编号驱动排序。** 段号优先，使 `…-p1.dem` 一定排在 `…-p2.dem` 之前；路径次键保证了相同编号也能稳定排序。
3. **单文件逻辑键。** `base_stem` 去掉 `-pN` 后缀，使多个分片映射为一个 `LogicalMapJob`，避免产生重复比赛条目。
4. **并行导出。** `--workers` 允许按逻辑比赛并行处理，从而充分利用多核导出大批分片目录。
5. **研究模式与可控压缩。** `--research` 生成 `duels.json`；`--compress-level` 让脚本在保证体积或导出速度之间灵活选择。
6. **非递归设计。** 只读一级目录，避免误扫上级或同级归档目录，符合“某场比赛分片放在固定目录”的 HLTV/GOTV 布局习惯。

需要注意的是：如果一批 `.dem` 文件并不共享同一个 base stem，它们会被拆成多个 `LogicalMapJob`。这是期望行为，但运维脚本应保证 HLTV 分片命名保持一致，例如 `match-p1.dem`、`match-p2.dem`，而不是 `matchA-p1.dem` 与 `matchB-p2.dem`。

**章节来源**
- [batch.rs:22-64](file://crates/cs2df/src/batch.rs#L22-L64)
- [README.md:124-141](file://README.md#L124-L141)

## 依赖关系分析

`export-batch` 的直接依赖集中在 `main.rs` 与 `batch.rs` 两处。

```mermaid
graph TD
    Cli["Commands::ExportBatch"] --> Main["main.rs 前置校验"]
    Main --> Batch["batch.rs"]
    Batch --> Groups["BTreeMap<String, Vec<(u32, PathBuf)>>"]
    Batch --> Strip["strip_part_suffix"]
    Batch --> Sort["同逻辑 parts 排序"]
    Batch --> Pack["package 导出 v3 ZIP"]
    Batch --> Report["BatchReport 与 report.json"]
```

**图表来源**
- [main.rs:20-115](file://crates/cs2df/src/main.rs#L20-L115)
- [main.rs:200-237](file://crates/cs2df/src/main.rs#L200-L237)
- [batch.rs:1-64](file://crates/cs2df/src/batch.rs#L1-L64)

**章节来源**
- [main.rs:20-258](file://crates/cs2df/src/main.rs#L20-L258)
- [batch.rs:1-200](file://crates/cs2df/src/batch.rs#L1-L200)

## 性能考量

| 维度 | 说明 |
|---|---|
| 目录扫描 | 仅读取一级目录，不做递归，IO 次数与 `.dem` 数量线性相关 |
| 排序复杂度 | `sort` 对路径向量排序，时间复杂度近似 O(n log n) |
| 分组复杂度 | `BTreeMap` 插入近似 O(k log k)，其中 k 为不同逻辑键数量 |
| 内部排序 | 每个逻辑组内部的 `parts` 单独排序，总代价不超过全局排序上界 |
| 并发控制 | `--workers` 限制并发逻辑比赛任务；默认值为硬件逻辑线程数与 `4` 的最小值 |
| 内存占用 | 主要内存来自路径列表、BTreeMap 以及运行时任务缓冲 |
| I/O 特点 | 扫描为只读；真正写磁盘发生在 `run_batch` 与 ZIP 生成阶段 |

在超大目录中，若目录条目很多但只有少量 `.dem`，仍以 `read_dir` 迭代成本为主。若目录包含大量嵌套归档或误放大目录，建议在上层脚本中只传真正存放 GOTV 分片的扁平目录。

## 故障排查指南

### 校验失败排查

| 现象 | 原因 | 验证方法 |
|---|---|---|
| `ERROR: not a directory` | 使用了文件路径或空路径 | 用 `ls -ld ./demos` 确认路径是目录 |
| `ERROR: --sample-rate must be >= 1` | 传入了 `0` 或负数 | 删除该参数改用默认值 `8` |
| `ERROR: --compress-level must be between 0 and 9` | `u32` 值超过 `9` | 改为 `3`、`6` 或 `9` |
| `ERROR: --workers must be >= 1` | 显式传入 `0` | 移除 `--workers` 或传入 `2` 以上 |
| `ERROR: no .dem files found` | 没有匹配 `extension() == "dem"` 的文件 | 列出目录并核对扩展名是否为小写 `.dem` |

### 分组异常排查

| 现象 | 可能原因 | 修复方式 |
|---|---|---|
| `de_dust2-p2.dem` 与 `de_dust2-p1.dem` 没有合并 | 文件不在同一目录 | 把同源分片放入同一 `export-batch` 目录 |
| 分片顺序错乱 | 没有 `-pN` 后缀，只能按路径排序 | 规范化命名，例如 `match-p1.dem`、`match-p2.dem` |
| `.demo` 没有被识别 | 扩展名不是 `.dem` | 重命名为 `.dem` |
| `.txt` 出现在输出中 | 不符合 `is_file() && extension() == "dem"` | 移出目录或删除；日志不会报错 |
| 同一逻辑下出现相同段号 | 文件名含相同 `-pN` | 修正编号冲突 |

### 输出问题排查

| 现象 | 原因 | 建议 |
|---|---|---|
| 只有一个 ZIP | 目录内只有单个逻辑比赛 | 正常行为 |
| 有多个 ZIP | 目录内有不同 base stem | 检查是否混入了其他比赛分片 |
| 缺少 `duels.json` | 未传入 `--research` | 添加 `--research` 重新运行 |
| 压缩包偏大 | 使用默认 `--compress-level 3` | 改为 `--compress-level 6` 或 `9` |
| 导出速度慢 | `--workers` 过低或未设置 | 根据 CPU 核心数调高 `--workers` |

**章节来源**
- [main.rs:200-237](file://crates/cs2df/src/main.rs#L200-L237)
- [batch.rs:22-64](file://crates/cs2df/src/batch.rs#L22-L64)

## 结论

`export-batch` 的核心价值在于：**把物理上的多个 `.dem` 文件还原为逻辑上的多个比赛**。它把目录扫描、扩展名精确匹配、分段后缀解析、键升序分组与段号稳定排序集中在一起，形成一条可预测的流水线。

关键点可以总结为：

- `directory` 是必需的、非递归位置参数。
- `main.rs` 的手工商量校验覆盖 claps `default_value_t` 无法保证的范围。
- `--sample-rate` 默认 `8`，`--compress-level` 默认 `3`，`--workers` 默认 `min(available_parallelism(), 4)`。
- `group_demos_in_dir` 只做一级扫描，并以 `.dem` 作为唯一扩展名门槛。
- `strip_part_suffix` 按右侧 `-p` 加纯数字段号切割，得到 `(base_stem, Option<u32>)`。
- 同逻辑内先按段号排序，再按路径排序；最终 `jobs` 按键升序。
- 没有 `.dem` 时用 anyhow 报错终止。
- 对于 HLTV 与 GOTV 的分片录制方式，`export-batch` 能直接以目录为单位批量产出标准 v3 ZIP，同时提供 `--research`、`--compress-level` 与 `--workers` 供生产环境调优。