# export-batch 子命令详解（第 4.4 节）

<cite>
**本文引用的文件**
- [main.rs](file://crates/cs2df/src/main.rs)
- [batch.rs](file://crates/cs2df/src/batch.rs)
- [lib.rs](file://crates/cs2df/src/lib.rs)
- [README.zh-CN.md](file://README.zh-CN.md)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构定位](#项目结构定位)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能权衡说明](#性能权衡说明)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：参数、示例与输出字段](#附录参数示例与输出字段)

## 引言

`export-batch` 是 `cs2df` 批量处理入口。它扫描指定目录中的 `.dem` 文件，把同一个比赛的多个分段 `...-p1.dem`、`...-p2.dem` 归并为一个逻辑导出任务，然后使用多线程并行解析和压缩。每个成功条目写入一个 ZIP；全部完成后写出包含吞吐、耗时、阶段时间统计和逐条目信息的 `report.json`。默认压缩级别为 `3`，在生成速度和压缩包体积之间提供了实测折中。

本节聚焦“批量扫描”和“并行导出”，覆盖参数清单、目录分组、描述性文件名、并发模型、数据行字段、聚合规则、唯一输出名策略，以及 `--fail-fast` 与普通继续模式的区别。

## 项目结构定位

`export-batch` 由 CLI 子命令定义和批处理实现共同组成：

- CLI 定义与参数校验位于 `crates/cs2df/src/main.rs` 的 `ExportBatch` 分支。
- 批量导入、队列、报告、分组和名称生成逻辑位于 `crates/cs2df/src/batch.rs`。
- 包模块通过 `crates/cs2df/src/lib.rs` 的 `pub mod batch;` 暴露出去，主程序从 `cs2df::batch::{run_batch, strip_part_suffix}` 引用。
- `README.zh-CN.md` 对外描述该命令的基本用法和默认压缩级别含义。

```mermaid
graph TB
    Cli["命令行入口<br/>crates/cs2df/src/main.rs"] --> ExportBatch["ExportBatch 子命令"]
    ExportBatch --> ValidateParams["参数校验与默认线程数"]
    ValidateParams --> RunBatch["run_batch 批处理器<br/>crates/cs2df/src/batch.rs"]
    RunBatch --> GroupJobs["group_demos_in_dir<br/>逻辑分组"]
    RunBatch --> Workers["Rayon/线程池工作单元"]
    Workers --> PackageExport["export_demo_merged_with_target<br/>package 模块"]
    RunBatch --> ReportFile["report.json"]
    GroupJobs --> WorkerJob["LogicalMapJob<br/>logical_stem + parts"]
```

**图表来源**
- [main.rs:50-107](file://crates/cs2df/src/main.rs#L50-L107)
- [main.rs:201-241](file://crates/cs2df/src/main.rs#L201-L241)
- [batch.rs:34-89](file://crates/cs2df/src/batch.rs#L34-L89)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)

**小节来源**
- [main.rs:50-107](file://crates/cs2df/src/main.rs#L50-L107)
- [main.rs:201-241](file://crates/cs2df/src/main.rs#L201-L241)
- [batch.rs:34-89](file://crates/cs2df/src/batch.rs#L34-L89)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [README.zh-CN.md:150-188](file://README.zh-CN.md#L150-L188)

## 核心组件

本节列出 `export-batch` 直接涉及的核心类型和职责边界。

| 组件 | 位置 | 职责 |
|---|---|---|
| `Commands::ExportBatch` | `main.rs` | 声明 `directory` 及 `--research`、`--sample-rate`、`--window-before`、`--window-after`、`--compress-level`、`--workers`、`--fail-fast`、`--descriptive` 等参数。 |
| `strip_part_suffix` | `batch.rs` | 剥离 `-pN` 段号后缀，得到逻辑 stem。 |
| `LogicalMapJob` | `batch.rs` | 表示一个逻辑比赛：`logical_stem` 加上按顺序排列的分段路径列表。 |
| `group_demos_in_dir` | `batch.rs` | 非递归读取目录中的 `.dem`，按去后缀键排序归组。 |
| `build_descriptive_name` / `sanitize_filename` | `batch.rs` | 生成人类可读且可安全落盘的 ZIP 文件名。 |
| `commit_unique_zip` | `batch.rs` | 基于候选序列和临时文件原子落盘，避免同名冲突。 |
| `BatchItemRow` | `batch.rs` | 单条 demo 的导出结果行。 |
| `AggregateTimings` | `batch.rs` | 按阶段汇总 total 与 average。 |
| `BatchReport` | `batch.rs` | 全局报告，含吞吐、数量、时间聚合和全部条目。 |
| `run_batch` | `batch.rs` | 构造线程池、分派任务、收集报告并写 `report.json`。 |

**小节来源**
- [main.rs:50-107](file://crates/cs2df/src/main.rs#L50-L107)
- [batch.rs:16-22](file://crates/cs2df/src/batch.rs#L16-L22)
- [batch.rs:34-89](file://crates/cs2df/src/batch.rs#L34-L89)
- [batch.rs:92-114](file://crates/cs2df/src/batch.rs#L92-L114)
- [batch.rs:117-131](file://crates/cs2df/src/batch.rs#L117-L131)
- [batch.rs:134-145](file://crates/cs2df/src/batch.rs#L134-L145)
- [batch.rs:147-167](file://crates/cs2df/src/batch.rs#L147-L167)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)

## 架构总览

`export-batch` 的数据流程分为四个阶段：

1. **CLI 构建与校验**：解析 `ExportBatch` 子命令，校验 `sample_rate >= 1`、`compress_level <= 9`，计算默认 `workers`。
2. **目录扫描与分组**：`group_demos_in_dir` 扫描 `.dem` 文件，剥离 `-pN` 后缀并按 base key 归入 `BTreeMap`。同一 logical stem 的多段路径再按段号排序，保证确定性。
3. **并发执行**：`run_batch` 以 `workers.max(1).min(jobs.len())` 个线程从共享 `Mutex`+`VecDeque` 队列取任务。每条任务的导出被 `catch_unwind` 包裹；成功、下游错误、panic 均转换为 `BatchItemRow`。
4. **报告聚合**：合并所有行、按 `demo` 排序、汇总 ok/failed、计算 `AggregateTimings`、压缩比和吞吐，最后写入 `report.json`。

```mermaid
flowchart TD
    Start(["入口：cs2df export-batch"]) --> ParseCli["解析 directory 与布尔/数值选项"]
    ParseCli --> Validate["校验 sample_rate、compress_level、workers"]
    Validate --> ScanDir["group_demos_in_dir 扫描 .dem"]
    ScanDir --> EmptyCheck{"找到 .dem？"}
    EmptyCheck -->|否| FailEarly["报错退出"]
    EmptyCheck -->|是| Group["strip_part_suffix 归组<br/>key 排序 + part 排序"]
    Group --> ThreadPool["创建 workers 个工作线程"]
    ThreadPool --> QueuePop["互斥锁保护下的 VecDeque 取队头任务"]
    QueuePop --> ExecJob["catch_unwind 调用打包函数"]
    ExecJob --> OkBranch{"是否成功？"}
    OkBranch -->|是| ItemOk["记录 BatchItemRow ok=true"]
    OkBranch -->|否| ItemFail["记录 BatchItemRow ok=false"]
    ItemOk --> Continue{"是否需要 fail_fast？"}
    ItemFail --> Continue
    Continue -->|否| NextJob["继续消费剩余 job"]
    Continue -->|是| StopAll["设置 AtomicBool stop"]
    StopAll --> DrainThreads["已退出的工作线程提前终止"]
    NextJob --> Collect["收集全部结果行"]
    DrainThreads --> Collect
    Collect --> SortItems["按 demo 字符串排序"]
    SortItems --> Aggregate["aggregate_timings 计算 total 与 average"]
    Aggregate --> WriteReport["写入 report.json"]
    WriteReport --> Exit(["返回 0 或 1"])
```

**图表来源**
- [main.rs:201-241](file://crates/cs2df/src/main.rs#L201-L241)
- [batch.rs:34-89](file://crates/cs2df/src/batch.rs#L34-L89)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)

## 详细组件分析

### 参数清单与 CLI 行为

`ExportBatch` 接受一个必需的位置参数 `directory`，并用以下命名选项控制行为。

| 参数 | 类型 | 默认值 | 语义 |
|---|---|---:|---|
| `directory` | 路径 | 无，必填 | 扫描包含 `.dem` 文件的目录，不递归进入子目录。 |
| `--research` | 布尔 | 否 | 额外导出全 tick 交火窗口相关数据。 |
| `--sample-rate` | 整数 | `8` | 回放流的采样频率，单位赫兹。CLI 要求大于等于 `1`。 |
| `--window-before` | 整数 | `2000` | 每个锚点之前保留的回放毫秒窗口。 |
| `--window-after` | 整数 | `1000` | 每个锚点之后保留的回放毫秒窗口。 |
| `--compress-level` | 整数 | `3` | DEFLATE 压缩级别，范围为 `0–9`。 |
| `--workers` | 可选 usize | `min(logical CPU count, 4)` | 最大并行导出工作单元数量。 |
| `--fail-fast` | 布尔 | 否 | 遇到第一个失败后不再派发新任务。 |
| `--descriptive` | 布尔 | 否 | 根据地图、队伍、比分生成 `{date}_{map}_{team_a}-vs-{team_b}_{score_a}-{score_b}.zip`。 |

`main.rs` 负责三类校验：输入目录不存在时报错；`sample_rate < 1` 报错；`compress_level > 9` 报错。若未显式传入 `--workers`，则用 `std::thread::available_parallelism()` 的逻辑线程数减到最多 `4`；如果最终得到小于 `1` 的值，也报错。

注意：`run_batch` 内部还会把 `workers` 约束为 `≥ 1` 且不超过实际任务数，因此即使 CLI 传入很大，也不会创建工作单元多于逻辑导出的线程。

**小节来源**
- [main.rs:50-107](file://crates/cs2df/src/main.rs#L50-L107)
- [main.rs:201-241](file://crates/cs2df/src/main.rs#L201-L241)

### 目录扫描与逻辑分组

`group_demos_in_dir` 的行为可以概括为“先扫描、再分组、再排序”。

1. 只枚举 `dir` 的直接内容；仅当对象是文件且扩展名为 `dem` 时加入候选列表。
2. 对候选路径排序，减少文件系统遍历不确定性。
3. 对每个路径求 file stem，并把 `-pN` 段号剥离。段号存在时作为 `(u32, PathBuf)` 二元组存入以 base 为 key 的 `BTreeMap`。
4. 对每组内部按段号为主键、原始路径为次键排序；然后取出路径列表构造成 `LogicalMapJob`。
5. `BTreeMap` 天然按键排序，因此逻辑比赛顺序稳定确定。

`strip_part_suffix` 采用从右向左查找 `-p` 的方式：后缀必须非空且全是 ASCII 数字时才被视为合法段号。否则返回原 stem 与 `None`，这样普通 `.dem` 会被视为单段比赛，段号为默认 `0`。

```mermaid
flowchart LR
    Dir["目录句柄"] --> ReadDir["读取直出项"]
    ReadDir --> IsDem{"是文件且扩展名为 dem？"}
    IsDem -->|否| Drop["丢弃"]
    IsDem -->|是| Collect["收集路径"]
    Collect --> SortPaths["按完整路径排序"]
    SortPaths --> ForPath["逐个处理路径"]
    ForPath --> Stem["提取 file stem"]
    Stem --> Suffix{"结尾是 -pN？"}
    Suffix -->|是| SplitBase["base = stem 前缀<br/>num = u32"]
    Suffix -->|否| UseAsBase["base = stem<br/>num = None"]
    SplitBase --> Insert["插入 BTreeMap[base]"]
    UseAsBase --> Insert
    Insert --> SortParts["组内按 num、path 排序"]
    SortParts --> Job["生成 LogicalMapJob"]
    Job --> Done(["稳定的作业列表"])
```

**图表来源**
- [batch.rs:34-89](file://crates/cs2df/src/batch.rs#L34-L89)

**小节来源**
- [batch.rs:16-22](file://crates/cs2df/src/batch.rs#L16-L22)
- [batch.rs:34-89](file://crates/cs2df/src/batch.rs#L34-L89)

### descriptive 文件名生成

当 `--descriptive` 启用时，每个逻辑导出不会落入固定 `"{logical_stem}.zip"`，而是先生成偏好名称 `preferred`，再用 `commit_unique_zip` 选择实际可用名称。

`build_descriptive_name` 的步骤是：

1. 用 `meta.map_name` 调用 `sanitize_filename`。
2. 分别解析 `team_a_name` 和 `team_b_name`；缺失时用空字符串。
3. 读取 `team_a_score` 和 `team_b_score`。
4. 若两个队名都非空，生成 `{date_str}_{map}_{team_a}-vs-{team_b}_{score_a}-{score_b}.zip`。
5. 否则回退到 `{date_str}_{map_name}_{score_a}-{score_b}_{stem}.zip`。

`sanitize_filename` 会把空格和 `<`、`>`、`:`、`"`、`/`、`\`、`|`、`?`、`*` 等替换为下划线，再把连续多个下划线归并为单个下划线，最后修剪首尾下划线。这使地图名或队名中的特殊字符不会破坏文件名合法性。

日期串并非使用系统时间，而是来自当前 demo 分段的元数据修改时间，格式化为 `%Y-%m-%d`；无法获取时使用 `unknown`。

```mermaid
flowchart TD
    Entry["build_descriptive_name(meta, stem, date_str)"] --> SanitizeMap["sanitize_filename(map_name)"]
    SanitizeMap --> TeamA["sanitize(team_a_name)<br/>或缺失时空串"]
    TeamA --> TeamB["sanitize(team_b_name)<br/>或缺失时空串"]
    TeamB --> BothPresent{"两队名都非空？"}
    BothPresent -->|是| FullName["{date}_{map}_{a}-vs-{b}_{aScore}-{bScore}.zip"]
    BothPresent -->|否| FallbackName["{date}_{map}_{aScore}-{bScore}_{stem}.zip"]
    FullName --> Output(["返回偏好文件名"])
    FallbackName --> Output
```

**图表来源**
- [batch.rs:151-180](file://crates/cs2df/src/batch.rs#L151-L180)

**小节来源**
- [batch.rs:134-145](file://crates/cs2df/src/batch.rs#L134-L145)
- [batch.rs:147-167](file://crates/cs2df/src/batch.rs#L147-L167)
- [batch.rs:190-200](file://crates/cs2df/src/batch.rs#L190-L200)

### 唯一输出名策略

`commit_unique_zip` 解决的是“多个 worker 同时写出不同 ZIP”时的命名冲突。

其策略分为三部分：

1. 从偏好名中提取扩展名；没有时默认 `.zip`。
2. 从偏好名提取基名；为空时改用 sanitized stem，仍为空则回退到 `export`。
3. 构造候选列表：首选名称、`{base}_{fallback}`、`{base}_{fallback}_2`……直到 `{base}_{fallback}_999`。

落盘使用 `NamedTempFile`：

- `persist_noclobber` 尝试写入目标路径。
- 如果返回 `AlreadyExists`，则复用临时文件继续尝试下一个候选名。
- 其他 I/O 错误包装为 anyhow 错误。
- 全部候选耗尽后抛出“无法分配唯一输出名”的错误。

这种设计让并发 worker 不必全局锁定整个输出名空间，只要发生真实冲突就自动降级到带序号的后备名。

**小节来源**
- [batch.rs:169-238](file://crates/cs2df/src/batch.rs#L169-L238)

### 并发模型

`run_batch` 使用标准库 `std::thread::scope` 构建短期线程组：

| 同步机制 | 用途 | 关键行为 |
|---|---|---|
| `Mutex<VecDeque>` | 任务队列 | 工作单元从中 `pop_front`；空队列时线程退出。 |
| `Mutex<Vec>` | 结果集 | 各线程 push `BatchItemRow`。 |
| `AtomicBool` | 中断信号 | 仅在 `--fail-fast` 时被设为 true。 |
| `Mutex<()>` | 描述名协调锁 | 保证 `build_descriptive_name` + `commit_unique_zip` 的命名检查与实际落盘在临界区内完成。 |
| `catch_unwind` | 异常隔离 | 单条 demo panic 被捕获为 `Err(payload)`，不影响其他 worker。 |

循环体中的中断判断发生在每次取任务前，而任务本身已经取走后才真正运行；因此 `--fail-fast` 表示“不再领取新任务”，不是“立即抢占正在执行的任务”。

当任务成功时，会打印形如 `ok {demo} -> {zip} {MB}s` 的行；失败时打印 `FAIL ... (duration)s`，并在需要时设置中断标记。无论成功、下游错误还是 panic，都会向结果向量追加对应的 `BatchItemRow`，避免漏报。

```mermaid
sequenceDiagram
    participant Scheduler as "run_batch"
    participant Queue as "Mutex VecDeque"
    participant Worker as "工作线程"
    participant Exporter as "export_demo_merged_with_target"
    participant Writer as "commit_unique_zip"
    participant Results as "Mutex Vec"

    Scheduler->>Queue: 初始化 jobs
    loop 每个工作单元
        Worker->>Queue: pop_front()
        alt 队列中仍有 job
            Worker->>Exporter: 解析并导出
            alt descriptive 模式
                Worker->>Writer: 获取唯一.zip 路径
            else 普通模式
                Worker->>Writer: 持久化 {logical_stem}.zip
            end
            Exporter-->>Worker: zip_bytes + final_path + meta
            Worker->>Results: 追加 BatchItemRow ok=true
        else 队列为空
            Worker->>Worker: 退出循环
        end
    end
    Scheduler->>Results: 收集所有行并排序
```

**图表来源**
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)

**小节来源**
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)

### BatchItemRow 字段语义

`BatchItemRow` 使用 `serde(rename_all = "camelCase")` 输出为 JSON 的小驼峰字段。

| 字段 | 类型 | 成功状态 | 失败状态 | 语义 |
|---|---|---|---|---|
| `demo` | `String` | 有值 | 有值 | 首个分段路径。 |
| `zip` | `Option<String>` | 输出文件名 | `None` | 最终 ZIP 文件名。 |
| `ok` | `bool` | `true` | `false` | 是否成功导出。 |
| `error` | `Option<String>` | `None` | 错误信息或 panic 摘要 | 下游错误或 panic 消息。 |
| `duration_seconds` | `f64` | round3 | round3 | 从开始执行到落盘结束的时长。 |
| `demo_bytes` | `u64` | 源字节合计 | 源字节合计 | 全部分段 `metadata.len()` 之和。 |
| `zip_bytes` | `u64` | 实际压缩大小 | `0` | 最终 ZIP 文件大小。 |
| `compress_level` | `Option<u32>` | `Some(level)` | `None` | 元数据中的压缩级别。 |
| `timings_seconds` | `Option<BTreeMap<String,f64>>` | 阶段耗时 | `None` | 各阶段的秒数映射。 |

失败情况下，`zip`、`compress_level`、`timings_seconds` 均为 `None`，`zip_bytes` 为 `0`，便于消费者按 `ok` 过滤统计。

**小节来源**
- [batch.rs:92-114](file://crates/cs2df/src/batch.rs#L92-L114)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)

### AggregateTimings 聚合规则

`aggregate_timings(report)` 只做一件事：把所有 `ok=true` 且有 `timings_seconds` 的条目汇总为 total 与 average。

规则要点如下：

1. 只考虑 `r.ok == true` 且 `timings_seconds.is_some()` 的行。
2. 如果没有这样的行，返回 `count=0`、`total` 和 `average` 均为空映射。
3. 用 `BTreeSet` 收集所有阶段键，确保键序稳定。
4. 对每个阶段键，从每行取对应值，缺省视为 `0.0` 累加。
5. 用 `round_f64(sum, 3)` 得到三位小数的 total。
6. average 由 rounded total 除以行数再 round 到三位小数。
7. `count` 等于经过 ok 过滤后的行数，而不是总条目数。

这个设计意味着：某行失败或没有阶段计时不会影响其他行的计数基数，但会稀释平均值的规模，因为除数来自“可聚合的成功行数量”。

```mermaid
flowchart TD
    Input["BatchItemRow 切片"] --> Filter["筛选 ok=true<br/>且 timings_seconds 存在"]
    Filter --> HasRows{"存在可聚合行？"}
    HasRows -->|否| Empty["返回 count=0<br/>empty totals and averages"]
    HasRows -->|是| Keys["收集全部阶段键"]
    Keys --> Loop["对每个阶段键"]
    Loop --> Sum["累加各行对应值，缺省为 0"]
    Sum --> RoundTotal["round3(total)"]
    RoundTotal --> Avg["rounded total ÷ count"]
    Avg --> RoundAvg["round3(average)"]
    RoundAvg --> Output["AggregateTimings"]
```

**图表来源**
- [batch.rs:117-131](file://crates/cs2df/src/batch.rs#L117-L131)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)

**小节来源**
- [batch.rs:117-131](file://crates/cs2df/src/batch.rs#L117-L131)

### 全局报告与吞吐指标

`run_batch` 在所有线程结束后，先把结果向量重新上锁、取所有权、按 `demo` 字符串排序，再汇总：

- `total`：条目总数。
- `ok`：`ok=true` 的数量。
- `failed`：`total - ok`。
- `duration_seconds`：外层起止时间的 round3 秒数。
- `demo_bytes`、`zip_bytes`：全部条目的字段级求和。
- `demo_megabytes_per_second`、`zip_megabytes_per_second`：使用本地 helper 计算，小于等于 `0` 的时长统一返回 `0.0`。
- `compression_ratio`：`demo_bytes > 0` 时输出 `zip_bytes / demo_bytes` 的 round4 比值；否则为 `None`。
- `timings_seconds`：`aggregate_timings(&items)` 的结果。
- `items`：排序后的 `BatchItemRow` 列表。

最终 JSON 由 `serde_json::to_string_pretty` 生成，写入 `report.json`，并打印汇总行：`{ok_count} ok, {fail_count} failed, {dt:.1}s total, {demo MB} MB demo data`。当存在失败时返回 `Ok(false)`，`main` 据此返回退出码 `1`。

**小节来源**
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)
- [main.rs:201-241](file://crates/cs2df/src/main.rs#L201-L241)

## 依赖关系分析

批处理的依赖方向比较清晰：CLI 负责协议，`batch.rs` 负责编排和数据，底层导出由 `package` 模块提供，名称和时间工具来自标准库、`chrono`、`tempfile` 和 `anyhow`。

```mermaid
graph TB
    MainRs["main.rs<br/>ExportBatch"] --> BatchRs["batch.rs<br/>run_batch 及数据结构"]
    BatchRs --> PackageMod["package 模块<br/>export_demo_merged_with_target"]
    BatchRs --> EventsMod["events 模块<br/>round_f64"]
    BatchRs --> Tempfile["tempfile::NamedTempFile"]
    BatchRs --> Chrono["chrono::Local"]
    BatchRs --> Anyhow["anyhow::Result"]
    BatchRs --> Stdio["标准库进程输出"]
    LibRs["lib.rs"] --> MainRs
    LibRs --> BatchRs
```

**图表来源**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [main.rs:50-107](file://crates/cs2df/src/main.rs#L50-L107)
- [batch.rs:1-15](file://crates/cs2df/src/batch.rs#L1-L15)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)

## 性能权衡说明

### workers 与吞吐

默认线程数是逻辑 CPU 数向下取至 `4`。这是一个保守上限，因为 demo 导出不仅使用 CPU，还要做大量磁盘读、JSON 序列化、Protobuf-like 解包和 ZIP 压缩。增大 `--workers` 会增加 I/O 争用：

| workers 水平 | 优势 | 风险 |
|---|---|---|
| `1` | 最可预测；无并发写入竞争；调试简单。 | 无法利用多核 I/O 并行性，吞吐低。 |
| 默认 `min(n, 4)` | 多数现代机器上能平衡解析、压缩和磁盘。 | 在小盘或多段长连接场景仍可能受磁盘带宽限制。 |
| `n` 或更大 | 更多 CPU 可同时处理独立 demo。 | 相同目录下并行 `write` ZIP 时，SSD/NVMe 可能成为瓶颈，延迟反而升高。 |

推荐做法是先用默认值测量 `demo_megabytes_per second`；如果 demo 很小、CPU 空闲较多，可以提高 `workers`；如果每个 demo 很大且位于同一物理盘，应优先保持较低并发，或在 `export-batch` 之外把目录拆分。

### compress_level 与吞吐

默认级别是 `3`：

| 级别范围 | 特点 | 适用场景 |
|---|---|---|
| `0` | 最快，基本不解压式压缩。 | 只需快速验证结构、传输成本高于存储成本。 |
| `1–3` | 速度与体积的良好折中。`3` 是仓库文档推荐起点。 | 日常批量导出、归档分析。 |
| `4–6` | 体积继续下降，CPU 明显上升。 | 存储空间昂贵、后续读取频繁且追求长期稳定性。 |
| `7–9` | 体积接近极限，CPU 开销最高。 | 最小归档体积优先级极高且单次批量可接受更长耗时。 |

压缩级别越高，单 worker 执行时间通常越长，`duration_seconds` 也会变大。对整体吞吐的影响取决于 I/O 与 CPU 的相对瓶颈：I/O 主导时提高压缩级别对吞吐提升有限；CPU 主导时，更低的级别往往能带来更大吞吐增益。

### 吞吐量观测方式

可通过报告中的几个字段交叉评估：

1. `demo_megabytes_per_second`：反映输入数据的吞吐。
2. `zip_megabytes_per_second`：反映产出输出的吞吐。
3. `compression_ratio`：体积缩放比例。
4. `items[].duration_seconds` 的中位数或平均值：反映单条 demo 的工作单元耗时。
5. `AggregateTimings.total`：查看哪个阶段占用最多时间。

## 故障排查指南

### 常见错误及触发位置

| 现象 | 可能原因 | 代码位置线索 |
|---|---|---|
| “not a directory” | `directory` 指向的文件而非目录。 | `main.rs` 的 `ExportBatch` 分支。 |
| “no .dem files found in …” | 目录存在但没有 `.dem` 文件。 | `run_batch` 中 `jobs.is_empty()`。 |
| “--sample-rate must be >= 1” | `--sample-rate` 传入小于 `1` 的值。 | `main.rs` 参数校验。 |
| “--compress-level must be between 0 and 9” | 压缩级别大于 `9`。 | `main.rs` 参数校验。 |
| “--workers must be >= 1” | 计算出的默认或传入 `workers` 小于 `1`。 | `main.rs` 的 workers 校验。 |
| `FAIL …` 且 `error` 有值 | 单条 demo 的解析或导出失败。 | `run_batch` 的 `Ok(Err(...))` 分支。 |
| `FAIL … panic:` | demo 导出过程中发生 panic。 | `catch_unwind` 的 `Err` 分支。 |
| “could not allocate unique output name …” | 偏好名和 `1..=999` 全部候选均已存在。 | `commit_unique_zip`。 |

### --fail-fast 与默认继续模式的差异

| 行为 | 默认模式 | `--fail-fast` |
|---|---|---|
| 遇到失败后 | 继续从队列领取剩余 job。 | 将 `stop` 设为 `true`。 |
| 正在运行的 job | 不受影响，继续跑完。 | 不受影响，继续跑完。 |
| 尚未领取的 job | 正常调度。 | 下次取队前检查 `stop`，提前退出。 |
| 结果集合 | 仍然包含失败行。 | 同样包含失败行。 |
| 退出码 | 任一行失败时为 `1`。 | 任一行失败时为 `1`。 |
| 报告 | 仍写全量 `report.json`。 | 仍写全量 `report.json`。 |

需要注意一个重要细节：`--fail-fast` 并不能保证“最多只导出一个失败”。线程取任务与执行之间存在异步窗口；一个 worker 已经取走的任务会继续执行，只是不会再有新的失败任务被领取。

### 描述性命名冲突

如果 `--descriptive` 产生的偏好名已经被占满，并且 `_2` 至 `_999` 也冲突，则会报错退出。此时应确认目标目录没有残留历史 ZIP，或者改为普通命名模式，再清理后重试。

### 报告可信度

- `duration_seconds` 从 worker 开始执行算起，包含解析、序列化、压缩和落盘。
- `demo_bytes` 使用 `fs::metadata(len)`，不包含 ZIP。
- `zip_bytes` 来自导出器返回值。
- 失败行的 `zip_bytes` 为 `0`，因此报告层面的 `zip_bytes` 总和不应用来估算失败条目。
- `timing` 仅在 `ok=true` 且携带 `timings_seconds` 时进入聚合。

**小节来源**
- [main.rs:201-241](file://crates/cs2df/src/main.rs#L201-L241)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)
- [batch.rs:169-238](file://crates/cs2df/src/batch.rs#L169-L238)

## 结论

`export-batch` 的价值在于把一组零散 `.dem` 文件变成可审计、可回归的批量产物。它用 `strip_part_suffix` 和 `BTreeMap` 保证逻辑分组与顺序稳定，用 `Mutex`+`VecDeque` 组织有限并发，用 `catch_unwind` 防止单条 demo panic 拖垮整体批处理，再通过 `AggregateTimings` 和 `BatchReport` 给出统一的吞吐和阶段度量。

实践中建议优先信任默认 `--workers` 和默认 `--compress-level 3`，并用 `report.json` 中的 `demo_megabytes_per_second`、`zip_megabytes_per_second` 和 `AggregateTimings` 进行实证调优。需要归档体积时再逐步提高压缩级别；需要快速发现脏数据时可开启 `--fail-fast`，但要记住它只会阻止新任务派发，而非抢占正在进行的工作单元。

## 附录：参数、示例与输出字段

### CLI 示例

官方中文 README 给出的基础形式是：

```bash
cs2df export-batch ./demos --workers 4 --descriptive
```

其他典型组合包括：

| 目标 | 命令形态 |
|---|---|
| 按默认线程数和压缩级别批量导出 | `cs2df export-batch ./demos` |
| 只关注前几场失败、尽快停止 | `cs2df export-batch ./demos --fail-fast` |
| 更重压缩、减小体积 | `cs2df export-batch ./demos --compress-level 6` |
| Research 导出并生成描述名 | `cs2df export-batch ./demos --research --descriptive` |

### 描述性文件名的决策

| 条件 | 输出名称模式 |
|---|---|
| 两队名都存在 | `{date}_{map}_{team_a}-vs-{team_b}_{score_a}-{score_b}.zip` |
| 缺少任一队名 | `{date}_{map}_{score_a}-{score_b}_{stem}.zip` |
| `date` 为空 | 来自 demo 文件修改时间的 `yyyy-mm-dd` 或 `unknown`。 |

### 报告顶层字段

| 字段 | 类型 | 含义 |
|---|---|---|
| `createdAt` | `String` | RFC3339 报告生成时间。 |
| `total` | `usize` | 处理的逻辑 demo 数量。 |
| `ok` | `usize` | 成功数量。 |
| `failed` | `usize` | 失败数量。 |
| `durationSeconds` | `f64` | 总运行秒数，round3。 |
| `demoBytes` | `u64` | 所有条目 `demo_bytes` 的和。 |
| `zipBytes` | `u64` | 所有条目 `zip_bytes` 的和。 |
| `demoMegabytesPerSecond` | `f64` | 输入吞吐。 |
| `zipMegabytesPerSecond` | `f64` | 输出吞吐。 |
| `compressionRatio` | `Option<f64>` | `zipBytes / demoBytes`，round4。 |
| `timingsSeconds` | `AggregateTimings` | 阶段 `total` 与 `average`。 |
| `items` | `BatchItemRow[]` | 按 `demo` 排序的逐条结果。 |

### AggregateTimings 字段

| 字段 | 类型 | 含义 |
|---|---|---|
| `count` | `usize` | 成功且有计时的条目数。 |
| `total` | `BTreeMap<String,f64>` | 各阶段 round3 总耗时。 |
| `average` | `BTreeMap<String,f64>` | 各阶段 round3 平均耗时。 |

**小节来源**
- [README.zh-CN.md:150-188](file://README.zh-CN.md#L150-L188)
- [main.rs:50-107](file://crates/cs2df/src/main.rs#L50-L107)
- [batch.rs:92-131](file://crates/cs2df/src/batch.rs#L92-L131)
- [batch.rs:147-180](file://crates/cs2df/src/batch.rs#L147-L180)
- [batch.rs:243-453](file://crates/cs2df/src/batch.rs#L243-L453)