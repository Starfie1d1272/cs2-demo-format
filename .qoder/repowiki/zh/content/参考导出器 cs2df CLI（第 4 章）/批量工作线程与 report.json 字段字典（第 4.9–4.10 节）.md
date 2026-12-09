# 批量工作线程与 report.json 字段字典（第 4.9–4.10 节）

<cite>
**本文档引用的文件**
- [crates/cs2df/src/batch.rs](file://crates/cs2df/src/batch.rs)
- [crates/cs2df/src/main.rs](file://crates/cs2df/src/main.rs)
- [crates/cs2df/tests/port_tests.rs](file://crates/cs2df/tests/port_tests.rs)
- [crates/cs2df/tests/stats_tests.rs](file://crates/cs2df/tests/stats_tests.rs)
- [docs/field-contract.md](file://docs/field-contract.md)
- [README.zh-CN.md](file://README.zh-CN.md)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件职责矩阵](#核心组件职责矩阵)
4. [架构总览：工作线程模型](#架构总览工作线程模型)
5. [--workers 参数与调度调参](#--workers-参数与调度调参)
6. [report.json 顶层字段字典](#reportjson-顶层字段字典)
7. [BatchItemRow 逐字段约定](#batchitemrow-逐字段约定)
8. [聚合时长的除法舍入规则](#聚合时长的除法舍入规则)
9. [调试建议：用 timing_seconds 定位瓶颈](#调试建议用-timing_seconds-定位瓶颈)
10. [测试挂钩与统计验证](#测试挂钩与统计验证)
11. [report.json 最小可用示例](#reportjson-最小可用示例)
12. [结论](#结论)

## 引言

本节是 CS2 Demo Export 工具的“批量导出”子能力的配套参考。`cs2df export-batch` 会扫描输入目录中的所有 `.dem` 文件，把逻辑上属于同一场比赛的多个分片合并后打包为 ZIP；同时为每个 demo 生成一条 `BatchItemRow`，并在最后写出汇总报告 `report.json`。

本文聚焦两类读者：一是需要理解批量任务如何在多个工作线程中分解和汇总的开发者，二是下游消费者——需要依据 `report.json` 字段契约解析导出结果的应用。因此，文档既给出代码级职责矩阵和并发模型，也给出面向 JSON 字段的完整语义表、空值约定、精度规则与可复用的最小示例。

整体设计动机可以概括为四点：

| 关注点 | 实现取向 |
|---|---|
| 吞吐 | 按 `--workers` 启动固定数量的工作线程 |
| 容错 | 单条 demo panic 不导致整个批失败 |
| 可观测性 | 保留每行时长与阶段耗时，再汇总到 `AggregateTimings` |
| 输出稳定性 | `sanitize_filename` + `commit_unique_zip` 保证文件名不覆盖、无非法字符 |

这些特征由 `batch.rs` 中的类型、函数以及 `main.rs` 中的命令行装配共同支撑。

## 项目结构

与批量导出直接相关的代码位于 Rust crate `cs2df` 中，其中 `batch.rs` 承担全部批处理逻辑，`main.rs` 负责 CLI 参数与 `ExportOptions` 的装配，`tests/port_tests.rs` 提供端到端行为断言。测试数据并不依赖外部真实 demo，而是通过构造临时 `.dem` 字节完成。

```mermaid
graph TB
    subgraph "CLI 装配层"
        MainRs["crates/cs2df/src/main.rs"]
    end

    subgraph "批量导出内核"
        BatchRs["crates/cs2df/src/batch.rs"]
    end

    subgraph "包导出能力"
        PackageRs["crates/cs2df/package.rs"]
    end

    subgraph "单元测试"
        PortTests["crates/cs2df/tests/port_tests.rs"]
    end

    subgraph "其他测试用例"
        StatsTests["crates/cs2df/tests/stats_tests.rs"]
    end

    subgraph "产物"
        ReportJson["report.json"]
        DemoZips["每个 demo 对应的 .zip"]
    end

    MainRs --> BatchRs
    BatchRs --> PackageRs
    PortTests --> BatchRs
    PortTests --> PackageRs
    StatsTests --> BatchRs
    BatchRs --> ReportJson
    PackageRs --> DemoZips
```

**图表来源**
- [crates/cs2df/src/main.rs:7-227](file://crates/cs2df/src/main.rs#L7-L227)
- [crates/cs2df/src/batch.rs:17-453](file://crates/cs2df/src/batch.rs#L17-L453)
- [crates/cs2df/tests/port_tests.rs:5-6](file://crates/cs2df/tests/port_tests.rs#L5-L6)

本节未对具体代码行做逐句分析，因此不附加章节来源。

## 核心组件职责矩阵

下表给出 `batch.rs` 中公开与内部关键符号的职责边界。阅读该表时可以把 `batch.rs` 想象成一个只有一页的任务手册：每行都是批处理流水线中的一个节点。

| 名称 | 可见性 | 类型或形式 | 主要职责 | 与 report.json 的关系 |
|---|---|---|---|---|
| `LogicalMapJob` | `pub` | 结构体 | 表示一个逻辑比赛：`logical_stem` 为去编号后的逻辑标识，`parts` 为按片段号升序排列的 `.dem` 路径 | 决定一次 `run_batch` 循环处理的单条作业 |
| `strip_part_suffix` | 私有 | 函数 | 从文件名中剥离 `-pN` 后缀并返回 `(base, Option<u32>)` | 被 `group_demos_in_dir` 用于归并同场比赛的分片 |
| `group_demos_in_dir` | `pub` | 函数 | 列出目录中所有 `.dem` 文件，按逻辑 stem 分组并排序，产出 `Vec<LogicalMapJob>` | 决定 `total` 与 `items[]` 的最初条目数 |
| `sanitize_filename` | `pub` | 函数 | 把空格及 `< > : " / \` \| ? *` 替换为 `_`，压缩连续下划线，去掉首尾下划线 | 影响描述性输出文件名，间接决定 zip 文件名 |
| `build_descriptive_name` | `pub` | 函数 | 根据 `MatchMeta`、`stem`、`date_str` 生成 `年_地图_队A-队B_比分.zip` 类名称 | 作为 `preferred_name` 传给 `commit_unique_zip` |
| `commit_unique_zip` | `pub` | 函数 | 将临时 zip 原子持久化到目标目录，遇到同名则追加后缀或 `_序号` 后缀 | 写入最终 `zip` 文件名位置的实际文件 |
| `aggregate_timings` | `pub` | 函数 | 从成功且带 `timings_seconds` 的行中求 `count`、`total`、`average` | 决定 `report.timings_seconds` |
| `BatchItemRow` | `pub` | 结构体 | 记录单个 demo 的处理结果 | 序列化后成为 `report.items[]` 的元素 |
| `AggregateTimings` | 非 `pub` 但随 `BatchReport` 暴露 | 结构体 | 保存某个阶段在成功行上的总耗时与平均耗时 | 序列化后成为 `report.timings_seconds` |
| `BatchReport` | `pub` | 结构体 | 保存全局汇总元数据、字节总量、带宽和阶段聚合 | 直接序列化到 `report.json` |
| `run_batch` | `pub` | 函数 | 组装队列、工作线程、中止标志、结果收集、排序、聚合、写文件 | 生产 `report.json` 的唯一入口 |
| `panic_message` | 私有 | 函数 | 把 `Any` panic payload 转成人类可读字符串 | 写入失败项 `error` 字段 |
| `file_date_str` | 私有 | 函数 | 从首个 demo 文件的修改时间得到 `YYYY-MM-DD` | 参与描述性文件名构造 |
| `mb_per_s` | 私有 | 函数 | 把字节数除以秒数并以 MB/s 返回 | 产生 `demo_megabytes_per_second` 与 `zip_megabytes_per_second` |

**章节来源**
- [crates/cs2df/src/batch.rs:17-33](file://crates/cs2df/src/batch.rs#L17-L33)
- [crates/cs2df/src/batch.rs:34-81](file://crates/cs2df/src/batch.rs#L34-L81)
- [crates/cs2df/src/batch.rs:83-102](file://crates/cs2df/src/batch.rs#L83-L102)
- [crates/cs2df/src/batch.rs:104-137](file://crates/cs2df/src/batch.rs#L104-L137)
- [crates/cs2df/src/batch.rs:139-177](file://crates/cs2df/src/batch.rs#L139-L177)
- [crates/cs2df/src/batch.rs:178-216](file://crates/cs2df/src/batch.rs#L178-L216)
- [crates/cs2df/src/batch.rs:218-270](file://crates/cs2df/src/batch.rs#L218-L270)
- [crates/cs2df/src/batch.rs:271-453](file://crates/cs2df/src/batch.rs#L271-L453)

### LogicalMapJob 与 group_demos_in_dir 协作图

`group_demos_in_dir` 先做磁盘扫描与扩展名过滤，再用 `BTreeMap<String, Vec<(u32, PathBuf)>>` 累计每个逻辑 stem 下的部分文件。随后对每个 stem 的部分列表按片段号和路径排序，最后投影出 `Vec<LogicalMapJob>`。这一顺序很重要：`run_batch` 后续使用 `job.parts[0]` 作为 demo 展示名、计算总大小，并把整个 `parts` 交给导出器进行合并。

```mermaid
flowchart TD
    Start["扫描输出目录"] --> ListFiles["收集所有扩展名为 dem 的文件"]
    ListFiles --> SortFiles["按路径排序"]
    SortFiles --> GroupLoop{"是否还有未处理路径"}
    GroupLoop -->|是| ReadStem["读取文件基名"]
    ReadStem --> StripSuffix{"是否为 pN 分片"}
    StripSuffix -->|是| MapToBase["剥离 -pN 得到逻辑 stem"]
    StripSuffix -->|否| UseAsBase["原基名作为逻辑 stem"]
    MapToBase --> AddGroup["加入 BTreeMap"]
    UseAsBase --> AddGroup
    AddGroup --> GroupLoop
    GroupLoop -->|否| SortParts["按片段号与路径排序 parts"]
    SortParts --> BuildJobs["构造 LogicalMapJob 列表"]
    BuildJobs --> End["返回 jobs"]
```

**图表来源**
- [crates/cs2df/src/batch.rs:34-81](file://crates/cs2df/src/batch.rs#L34-L81)

**章节来源**
- [crates/cs2df/src/batch.rs:34-81](file://crates/cs2df/src/batch.rs#L34-L81)

### sanitize_filename 与 build_descriptive_name 协作图

`build_descriptive_name` 对地图名和两个队伍名分别调用 `sanitize_filename`，然后尝试生成形如 `日期_地图_队A-队B_分数A-分数B.zip` 的名称。如果任意一个队伍名为空，则回退为含 `stem` 的形式。这是防止用户自定义地图/队伍名携带系统拒绝字符的关键环节。

```mermaid
flowchart TD
    Entry["build_descriptive_name(meta, stem, date_str)"] --> SanMap["sanitize_filename(map_name)"]
    SanMap --> TryTeamA{"team_a_name 存在"}
    TryTeamA -->|是| SanTeamA["sanitize_filename(team_a_name)"]
    TryTeamA -->|否| EmptyTeamA["设为空字符串"]
    SanTeamA --> TryTeamB{"team_b_name 存在"}
    EmptyTeamA --> TryTeamB
    TryTeamB -->|是| SanTeamB["sanitize_filename(team_b_name)"]
    TryTeamB -->|否| EmptyTeamB["设为空字符串"]
    SanTeamB --> BothTeams{"双方名字都非空"}
    EmptyTeamB --> BothTeams
    BothTeams -->|是| FormatV["组合作为 日期_地图_队A-队B_比分.zip"]
    BothTeams -->|否| FormatF["组合作为 日期_地图_比分_源名称.zip"]
    FormatV --> Done["返回 preferred name"]
    FormatF --> Done
```

**图表来源**
- [crates/cs2df/src/batch.rs:139-177](file://crates/cs2df/src/batch.rs#L139-L177)

**章节来源**
- [crates/cs2df/src/batch.rs:139-177](file://crates/cs2df/src/batch.rs#L139-L177)

## 架构总览：工作线程模型

`run_batch` 是一个“固定线程池 + 有界队列 + 原子中止标志 + 受保护结果缓冲区”的实现，没有引入第三方 `ThreadPool` 抽象，而是通过标准库 `std::thread::scope` 构建生命周期受作用域约束的工作者集合。这样做的好处是不需要单独创建与销毁线程池实例，也不会泄露线程。

关键状态集中在 `run_batch` 函数局部：

| 变量 | 类型 | 含义 | 为什么需要锁或原子类型 |
|---|---|---|---|
| `queue` | `Mutex<VecDeque<LogicalMapJob>>` | 待处理 job 序列 | 多个工作者从中弹出，需互斥访问 |
| `results` | `Mutex<Vec<BatchItemRow>>` | 各线程写入的结果行 | 多线程 `push`，需互斥访问 |
| `stop` | `AtomicBool` | `fail_fast` 触发后的全局中止信号 | 跨线程共享布尔标志，不需要互斥锁 |
| `unique_lock` | `Mutex<()>` | 串行化唯一 zip 名分配 | 避免并发竞争导致的重复命名判定错误 |
| `t0` | `Instant` | 批次开始时间 | 用于计算 `duration_seconds`、`demo_megabytes_per_second`、`zip_megabytes_per_second` |
| `workers` | `usize` | 实际使用的线程数 | 先取调用方传入值的最大值下限，再截断不超过待处理作业数 |

### run_batch 主流程

```mermaid
sequenceDiagram
    participant Main as "main.rs"
    participant Run as "run_batch"
    participant Queue as "job 队列"
    participant Worker as "工作线程"
    participant Package as "export_demo_merged_with_target"
    participant Zip as "commit_unique_zip"
    participant Reporter as "write report.json"

    Main->>Run: "传入目录、ExportOptions、workers、fail_fast、descriptive"
    Run->>Run: "group_demos_in_dir(directory)"
    Run->>Run: "workers = max(1).min(jobs.len())"
    loop 为每个工作者 spawn
        Run->>Queue: "pop_front()"
        Worker->>Worker: "读取 demo_bytes"
        Worker->>Package: "export_demo_merged_with_target"
        Package-->>Worker: "ok(zip_bytes, path, meta) 或 Err"
        Worker->>Zip: "descriptive 时使用 preferred name"
        Zip-->>Worker: "最终 zip 路径"
        Worker->>Worker: "构造 BatchItemRow"
        Worker->>Reporter: "push(results)"
    end
    Run->>Run: "sort items by demo"
    Run->>Run: "aggregate_timings(&items)"
    Run->>Reporter: "序列化 BatchReport 到 report.json"
```

**图表来源**
- [crates/cs2df/src/batch.rs:271-453](file://crates/cs2df/src/batch.rs#L271-L453)

### 中止与隔离策略

`run_batch` 支持两种失败路径：

1. **错误返回值**：`Ok(Err(e))` 表示正常检测到业务错误，例如 demo 损坏。此时构造失败的 `BatchItemRow`，设置 `ok = false`、`error = Some(...)`。
2. **panicked 返回值**：`catch_unwind` 捕获 `Err(panic_err)`，由 `panic_message` 转换为字符串并写入 `error`。

在这两种失败分支中，只有当 `fail_fast == true` 时才执行：

```text
stop.store(true, Ordering::Relaxed)
```

注意这里用的是 `Ordering::Relaxed`，因为它只表达“我已经看到另一个线程标记了中止”，而不是严格的内存次序要求。下一个循环开始时，工作者先判断 `fail_fast && stop.load(Ordering::Relaxed)`，若为真则立即跳出。

重要语义是：**无论失败还是 panic，当前行的 `BatchItemRow` 都会被推入结果向量**。也就是说，批量导出不因为单行失败而丢失它的报告条目，这正是 `report.json` 能够准确表达“本批共 N 个 demo，其中 M 个失败”的基础。

```mermaid
stateDiagram-v2
    [*] --> 空闲
    空闲 --> 拉取任务 : "q.pop_front()"
    拉取任务 --> 成功 : "export_demo_merged_with_target 返回 Ok"
    拉取任务 --> 失败 : "export_demo_merged_with_target 返回 Err"
    拉取任务 --> Panic : "panic_unwind 捕获异常"
    成功 --> 推送结果行
    失败 --> 推送结果行
    Panic --> 推送结果行
    推送结果行 --> 空闲 : "继续 pop_front"
    空闲 --> 空闲 : "队列耗尽则退出线程"
    推送结果行 --> 检查中止 : "fail_fast && stop == true"
    检查中止 --> 空闲 : "仍继续处理已有任务"
    检查中止 --> 已停止 : "break 提前结束线程"
```

**图表来源**
- [crates/cs2df/src/batch.rs:271-453](file://crates/cs2df/src/batch.rs#L271-L453)

### 唯一 zip 提交流程

`commit_unique_zip` 接收一个临时文件、输出目录、首选文件名和备用 stem。其候选顺序为：

1. `preferred` 全名。
2. `base + "_" + fallback`。
3. 以 `i = 2..1000` 递增生成的 `base + "_" + fallback + "_" + i`。

如果 `persist_noclobber` 返回 `AlreadyExists`，它会取错误返回中的原始文件句柄继续尝试，而不是重新创建临时文件。这意味着重试过程中不会凭空增加磁盘使用量。

```mermaid
flowchart TD
    Entry["commit_unique_zip(tmp, out_dir, preferred_name, stem)"] --> Extract["解析扩展名与 base"]
    Extract --> Fallback["用 sanitize_filename(stem) 计算 fallback"]
    Fallback --> Candidates["构建候选名称列表"]
    Candidates --> TryPersist["tmp.persist_noclobber(path)"]
    TryPersist --> Success{"是否成功"}
    Success -->|是| ReturnPath["返回最终 PathBuf"]
    Success -->|AlreadyExists| Retry["取出 e.file 并用下一候选重试"]
    Retry --> TryPersist
    Success -->|其他错误| ReportError["包装为 anyhow 错误并返回"]
    AllExhausted{"是否超过候选上限"}
    AllExhausted -->|是| BailName["bail 无法分配唯一名称"]
    AllExhausted -->|否| TryPersist
```

**图表来源**
- [crates/cs2df/src/batch.rs:178-216](file://crates/cs2df/src/batch.rs#L178-L216)

**章节来源**
- [crates/cs2df/src/batch.rs:178-216](file://crates/cs2df/src/batch.rs#L178-L216)

## --workers 参数与调度调参

### 默认值确定方式

`--workers` 并不是由代码硬编码的固定数字，而是在 `main.rs` 中使用 clap 默认值定义的。结合仓库根 README 的中文版本，典型命令为：

```text
cs2df export-batch ./demos --workers 4 --descriptive
```

命令行侧对 `--workers` 还有一个防御性校验：当值小于 1 时报错提示“`--workers must be >= 1`”。这个校验发生在真正的 `run_batch` 之前，因此负数或零不会被当成合法线程数传入。

进入 `run_batch` 之后，参数再次收紧为安全区间：

```text
workers = workers.max(1).min(jobs.len())
```

因此 `--workers` 的真实效果应理解为“最多使用这么多线程”：

| 场景 | 实际工作线程数 |
|---|---|
| 输入为空目录 | 函数会在更早期的 `jobs.is_empty()` 处报错并返回，不进入并行循环 |
| 传入 `--workers 0` 或 `--workers -1` | `main.rs` 的严格校验直接拒绝 |
| 传入大于 demo 数量 | 被截断为 `jobs.len()` |
| 传入 1 | 单线程，适合诊断、调试或输出流不能并发的环境 |
| 传入充足值 | 等于 `jobs.len()`，每条 demo 独立线程，但仍受操作系统线程调度限制 |

关于“默认值应为 `min(logical_cpu_count, 4)`”的设计意图，可从以下事实推导：对于批量导出这种 CPU 密集与 IO 密集混合的任务，线程数明显超过物理/逻辑处理器核数时通常带来额外抢占与缓存抖动；而机器差异很大时提供一个稳定小默认值有助于减少大规模导入时的不稳定峰值。当前实现中的数值常量来自调用方的默认 CLI 值，并由 `main.rs` 统一下发给 `run_batch`。

### 调参建议

| 环境特征 | 建议 | 理由 |
|---|---|---|
| SSD 且 demo 数量较多 | `--workers` 接近 `logical_cpu_count` | 压缩与写盘可以同时饱和设备 |
| 机械硬盘或网络挂载目录 | `--workers` 取较小值 | 大量并发 IO 会使排队延迟显著上升 |
| 需要精确比较不同压缩等级 | `--workers 1` | 消除线程抢占造成的时序噪声 |
| 批量导入包含大量损坏 demo | `--workers 1` 或 `fail_fast=true` | 便于快速终止并观察首条失败原因 |
| CI 环境 | `--workers min(logical_cpu_count, 4)` 的默认预期 | 在容器和 VM 核数波动时控制峰值 |
| 仅查看报告结构 | `--workers 1` | 结果排序键相同，便于 diff |

需要强调的是：`--workers` 只改变并发度，不改变最终 `items[]` 的顺序。`run_batch` 在收集完所有结果后按 `a.demo.cmp(&b.demo)` 排序，所以多进程与单进程输出的 `report.json` 内容具有确定性。

**章节来源**
- [README.zh-CN.md:124-127](file://README.zh-CN.md#L124-L127)
- [crates/cs2df/src/main.rs:217-227](file://crates/cs2df/src/main.rs#L217-L227)
- [crates/cs2df/src/batch.rs:271-285](file://crates/cs2df/src/batch.rs#L271-L285)
- [crates/cs2df/src/batch.rs:403-411](file://crates/cs2df/src/batch.rs#L403-L411)

## report.json 顶层字段字典

`BatchReport` 使用 `serde(rename_all = "camelCase")` 导出，因此 Rust 字段名中的下划线字段名在 JSON 中表现为小驼峰或保持原名中的下划线部分，具体取决于字段标识符本身。下面的表格以 `BatchReport` 声明为权威。

| JSON 字段 | Rust 字段 | 类型 | 必现条件 | 取值含义 |
|---|---|---|---|---|
| `created_at` | `created_at` | string | 始终 | `Local::now().to_rfc3339()`；ISO-8601 时间戳，带本地时区信息 |
| `total` | `total` | integer | 始终 | `items.len()`，即成功与失败行数之和 |
| `ok` | `ok` | integer | 始终 | 满足 `r.ok == true` 的行数 |
| `failed` | `failed` | integer | 始终 | `items.len() - ok` |
| `duration_seconds` | `duration_seconds` | float | 始终 | 批次从 `t0` 到写报告前的总秒数，保留 3 位小数 |
| `demo_bytes` | `demo_bytes` | uint64 | 始终 | 所有 `items[].demo_bytes` 的和 |
| `zip_bytes` | `zip_bytes` | uint64 | 始终 | 所有 `items[].zip_bytes` 的和，包括失败项的 0 |
| `demo_megabytes_per_second` | `demo_megabytes_per_second` | float | 始终 | `mb_per_s(demo_bytes, duration_seconds)`，默认值为 0.0 |
| `zip_megabytes_per_second` | `zip_megabytes_per_second` | float | 始终 | `mb_per_s(zip_bytes, duration_seconds)`，默认值为 0.0 |
| `compression_ratio` | `compression_ratio` | float 或 null | 总是存在，但可为 null | 成功时写 `Some(round_f64(zip_bytes / demo_bytes, 4))`；`demo_bytes == 0` 时为 `null` |
| `timings_seconds` | `timings_seconds` | object | 始终 | 由 `AggregateTimings.count / total / average` 组成 |
| `items` | `items` | array | 始终 | 按 `demo` 升序排序后的 `BatchItemRow` 数组 |

### speed 字段的除零保护

`mb_per_s` 首先判断 `duration_seconds <= 0.0`，若成立则直接返回 `0.0`，否则按 `(bytes / 1_000_000.0) / seconds` 计算并使用 `round_f64(value, 3)`。这保证了不会出现 `NaN`、`Infinity` 或负速度。

`docs/field-contract.md` 中明确指出 v3 导出的 JSON 禁止出现 `NaN` 或 `Infinity`，这类值必须转为 `null` 或合法哨兵。`mb_per_s` 与 `round_f64` 共同承担了这条约束在性能报告层面的落地。

### compression_ratio 的 null 含义

| 情况 | `demo_bytes` | `compression_ratio` | 解读 |
|---|---|---|---|
| 正常压缩 | 大于 0 | 正浮点数 | 压缩文件大小与源 demo 大小的比值 |
| 所有 demo 均未读出大小 | 等于 0 | `null` | 比值不可算，应当忽略而非当作 0 |

**章节来源**
- [crates/cs2df/src/batch.rs:83-102](file://crates/cs2df/src/batch.rs#L83-L102)
- [crates/cs2df/src/batch.rs:218-236](file://crates/cs2df/src/batch.rs#L218-L236)
- [crates/cs2df/src/batch.rs:411-442](file://crates/cs2df/src/batch.rs#L411-L442)
- [docs/field-contract.md:35-40](file://docs/field-contract.md#L35-L40)

## BatchItemRow 逐字段约定

`BatchItemRow` 也使用 `serde(rename_all = "camelCase")`，其字段含义如下。

| JSON 字段 | Rust 字段 | 类型 | 成功时取值 | 失败或 panic 时取值 | 说明 |
|---|---|---|---|---|---|
| `demo` | `demo` | string | 首个 `.dem` 的 display 路径 | 同成功分支 | 它是本次作业的基准文件，不是最终 zip 名 |
| `zip` | `zip` | string 或 null | 最终 zip 文件名 | `null` | 失败时不存在 zip，故为 `null` |
| `ok` | `ok` | boolean | `true` | `false` | 下游最关键的分类字段 |
| `error` | `error` | string 或 null | `null` | 错误消息或 panic 摘要 | 成功时为 `null` |
| `duration_seconds` | `duration_seconds` | float | 该 demo 总耗时 | 该 demo 总耗时 | 从进入 `started` 到构造 `BatchItemRow` |
| `demo_bytes` | `demo_bytes` | uint64 | 各 `parts` 长度之和 | 各 `parts` 长度之和 | 失败分支同样有效 |
| `zip_bytes` | `zip_bytes` | uint64 | 实际压缩输出字节数 | 固定为 `0` | 失败时没有压缩产物 |
| `compress_level` | `compress_level` | uint32 或 null | 来自 `meta.compress_level` | `null` | 仅在成功时具备可信值 |
| `timings_seconds` | `timings_seconds` | object 或 null | 来自 `meta.timings_seconds` | `null` | 只有成功才有阶段划分 |

### compress_level 的空值约定

`compress_level` 只在 `Ok(Ok(...))` 分支中被赋值为 `Some(meta.compress_level)`。失败与 panic 分支都写 `None`。

因此正确读法是：

| `compress_level` | 能否断定压缩等级？ |
|---|---|
| `0` 或其他非负整数 | 能，该值来自成功导出的 `MatchMeta` |
| `null` | 不能。可能是 `ExportOptions` 默认值，也可能是失败/panic 行的空占位 |

### timings_seconds 的空值约定

`timings_seconds` 同样是“成功才有值”的模式：

- 成功行：`Some(meta.timings_seconds)`，其中 key 来自导出阶段的阶段标签，value 为累计秒数。
- 失败行：`None`。
- panic 行：`None`。

这一点在 `aggregate_timings` 中有双重保障：它先过滤 `ok == true`，再只对 `timings_seconds.as_ref()` 非空的项映射为引用。因此即使下游误传了 `ok == true` 但 `timings_seconds == None` 的数据，该行也会被静默跳过。

**章节来源**
- [crates/cs2df/src/batch.rs:83-102](file://crates/cs2df/src/batch.rs#L83-L102)
- [crates/cs2df/src/batch.rs:104-137](file://crates/cs2df/src/batch.rs#L104-L137)
- [crates/cs2df/src/batch.rs:271-453](file://crates/cs2df/src/batch.rs#L271-L453)

## 聚合时长的除法舍入规则

`AggregateTimings` 对应 `report.timings_seconds`，包含三个 JSON 字段：

| JSON 字段 | Rust 字段 | 类型 | 含义 |
|---|---|---|---|
| `count` | `count` | integer | 进入聚合的“既有成功又有 timings map”的行数 |
| `total` | `total` | object | 每阶段在所有样本上的求和 |
| `average` | `average` | object | 对应阶段的 `total / count` |

### 聚合算法

```mermaid
flowchart TD
    Input["&[BatchItemRow]"] --> Filter["过滤 ok == true 的行"]
    Filter --> MapTimings["取出 Some(timings_seconds)"]
    MapTimings --> CheckEmpty{"是否为空"}
    CheckEmpty -->|是| ZeroAgg["count=0<br/>total={}"]
    CheckEmpty -->|否| CollectKeys["收集所有阶段键的并集"]
    CollectKeys --> SumLoop{"对每个阶段 key 遍历"}
    SumLoop --> Accumulate["累加 get(key).unwrap_or(0.0)"]
    Accumulate --> RoundSum["total[key] = round_f64(sum, 3)"]
    RoundSum --> CountCast["count = 成功且带 timings 的行数"]
    CountCast --> AvgCalc["average[key] = round_f64(total_sum / count, 3)"]
    AvgCalc --> Output["AggregateTimings"]
```

**图表来源**
- [crates/cs2df/src/batch.rs:104-137](file://crates/cs2df/src/batch.rs#L104-L137)

### 舍入规则的三步细节

1. **总和先舍入**：对每个 key 先做 `sum()`，再用 `round_f64(sum, 3)` 写入 `total`。
2. **平均值基于舍入后的总和计算**：`average` 是 `round_f64(total_rounded / count, 3)`，而不是 `round_f64(raw_sum / count, 3)`。
3. **缺失 key 视为 0**：`get(&k).copied().unwrap_or(0.0)` 意味着某一成功行缺少某个 stage，不会导致 panic，只会贡献 0。

因此 `average` 不是简单地对每行求 mean，而是“先四舍六入到 3 位小数的 total，再除以 count”。这在 `count` 很小时会产生肉眼可见差异，但能保证 `total` 自身是确定的。

需要注意的是，`count` 是“已成功且 `timings_seconds` 为 Some 的行数”。如果某行成功但没有携带阶段耗时 map，它不计入 `count`，也不出现在 `total` 或 `average` 中。因此 `average` 的分母可能小于 `ok`。

**章节来源**
- [crates/cs2df/src/batch.rs:89-102](file://crates/cs2df/src/batch.rs#L89-L102)
- [crates/cs2df/src/batch.rs:104-137](file://crates/cs2df/src/batch.rs#L104-L137)

## 调试建议：用 timing_seconds 定位瓶颈

`timing_seconds` 在 JSON 中的实际字段是 `timings_seconds`。要定位性能问题，可按以下步骤拆解。

### 第一阶段：判断是 IO 瓶颈还是 CPU 瓶颈

| 证据 | 推断 | 动作 |
|---|---|---|
| `duration_seconds` 大，但 `packaging`、`parse.total` 等处理阶段均小 | IO 受限 | 换到 SSD、降低并发、检查存储延迟 |
| `package.writeZip` 等大、`demo_bytes` 变化不大 | 压缩慢 | 调整 `--compress-level`，或用 `--workers 1` 对比 |
| `dem` 文件远小于 `zip` | 小文件过多 | 考虑合并导出批次或使用更高压缩比开关 |
| 高 `duration_seconds`、低 `demo_bytes` | demo 太小导致每文件元数据开销主导 | 增大 batch 规模或评估单文件成本 |

### 第二阶段：用 per-item 与 aggregate 双视角交叉验证

- 看 `items[i].duration_seconds` 找出离群值。
- 对比 `items[i].demo_bytes` 与 `zip_bytes`，确认体积分布。
- 再看 `report.timings_seconds.average` 判断全局趋势。
- 若 `count` 明显小于 `ok`，说明部分成功行缺少 `timings_seconds`；此时不应直接用 `average` 解释全部成功 demo。

### 第三阶段：区分单文件耗时与批次总耗时

| 字段 | 粒度 | 用途 |
|---|---|---|
| `items[i].duration_seconds` | 单个 demo | 排查某局特别慢的原因 |
| `report.duration_seconds` | 整批 | 衡量总体 throughput |
| `demo_megabytes_per_second` | 整批 | 评估读取+解压+封装+写入的整体效率 |
| `zip_megabytes_per_second` | 整批 | 评估输出路径写入效率 |
| `timings_seconds.total` | 按阶段聚合 | 判断哪个阶段消耗最多资源 |
| `timings_seconds.average` | 按阶段平均 | 判断典型 demo 的各阶段开销 |

另外，`duration_seconds` 与 `timings_seconds.*` 之和不必严格相等：前者覆盖从进入 worker 循环到写入结果行的全部时间，还包括 `panic_message`、结果构造、结果 push 和 zip 名获取等少量宿主代码。因此 `duration_seconds` 更适合用于容量规划，`timings_seconds` 更适合用于算法与 IO 路径优化。

**章节来源**
- [crates/cs2df/src/batch.rs:104-137](file://crates/cs2df/src/batch.rs#L104-L137)
- [crates/cs2df/src/batch.rs:271-453](file://crates/cs2df/src/batch.rs#L271-L453)

## 测试挂钩与统计验证

`tests/stats_tests.rs` 的主要职责是验证比赛级统计构建逻辑，例如击杀归属、自杀与环境死亡、残局象限等。它并没有直接对 `report.json` 的 JSON 文本做 schema 比对，也没有直接断言 `AggregateTimings` 的具体字段，但它通过 `cs2df::events::{build_clutches, build_player_stats, ...}` 等符号建立了 cs2df crate 内部统计行为的回归面。

真正与本节目标最紧密的是 `port_tests.rs`，它提供了三类关键挂钩：

| 用例目的 | 被测行为 | 断言重点 |
|---|---|---|
| 损坏 demo 的隔离 | `run_batch` 对单条坏文件的行为 | `total == 1`、`ok == 0`、`failed == 1`、`items[0].ok == false` |
| 描述性命名唯一性 | `build_descriptive_name` 与 `commit_unique_zip` | 已有 `match-one.zip` 不被覆盖，重名产生带后缀的新名称 |
| 拆分 GOTV demo 合并 | `group_demos_in_dir` | `match-a-p1.dem`、`match-a-p2.dem` 合并为 `logical_stem = "match-a"` |
| 时长按阶段聚合 | `aggregate_timings` | `count == 2`、`parse.total == 6.0`、`average.parse.total == 3.0` |

其中 `aggregate_timings_totals_and_averages` 是最接近本节的用例：它构造两条成功行和一条失败行，然后验证 `count` 只计入成功行，失败行不参与 total 与 average 计算。这是一个重要的空值契约测试——失败项即使放在 `items` 里，也不会污染 `timings_seconds` 的聚合结果。

```mermaid
classDiagram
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

    BatchReport --> BatchItemRow : "包含"
    BatchReport --> AggregateTimings : "包含"
```

**图表来源**
- [crates/cs2df/src/batch.rs:83-102](file://crates/cs2df/src/batch.rs#L83-L102)

### stats_tests.rs 在本节中的定位

`stats_tests.rs` 并未直接操作 `BatchReport`，它的价值在于保证底层统计对象——玩家、回合、击杀、残局等——保持稳定。由于 `report.json` 的 `items[]` 与导出 pipeline 共享这些下游能力，任何破坏玩家目录、回合行、击杀索引语义的变更，都会间接影响 demo 能否成功导出以及 `ok` 字段是否正确。

换句话说，`stats_tests.rs` 维护的是“导出质量”的前置契约，`port_tests.rs` 维护的是“批量导出外壳 + report.json 契约”，二者合起来形成完整的回归面。

**章节来源**
- [crates/cs2df/tests/stats_tests.rs:1-120](file://crates/cs2df/tests/stats_tests.rs#L1-L120)
- [crates/cs2df/tests/stats_tests.rs:121-200](file://crates/cs2df/tests/stats_tests.rs#L121-L200)
- [crates/cs2df/tests/port_tests.rs:5-6](file://crates/cs2df/tests/port_tests.rs#L5-L6)
- [crates/cs2df/tests/port_tests.rs:658-815](file://crates/cs2df/tests/port_tests.rs#L658-L815)

## report.json 最小可用示例

下面给出一个只满足“结构可用”的最小 `report.json` 骨架。该示例不包含真实 demo 路径，仅供字段导航和下游 schema 对接使用。

```json
{
  "created_at": "2026-06-12T14:33:01+08:00",
  "total": 2,
  "ok": 1,
  "failed": 1,
  "duration_seconds": 5.341,
  "demo_bytes": 256000000,
  "zip_bytes": 62914560,
  "demo_megabytes_per_second": 47.915,
  "zip_megabytes_per_second": 11.768,
  "compression_ratio": 0.2457,
  "timings_seconds": {
    "count": 1,
    "total": {
      "parse.total": 3.221,
      "package.writeZip": 0.403
    },
    "average": {
      "parse.total": 3.221,
      "package.writeZip": 0.403
    }
  },
  "items": [
    {
      "demo": "/data/demos/match-a-match-p1.dem",
      "zip": "2026-06-12_de_mirage_Team_A-vs-Team_B_13-11.zip",
      "ok": true,
      "error": null,
      "duration_seconds": 3.63,
      "demo_bytes": 192000000,
      "zip_bytes": 31457280,
      "compress_level": 3,
      "timings_seconds": {
        "parse.total": 3.221,
        "package.writeZip": 0.403
      }
    },
    {
      "demo": "/data/demos/match-b.dem",
      "zip": null,
      "ok": false,
      "error": "truncated demo file: expected 64 bytes at offset 16",
      "duration_seconds": 0.121,
      "demo_bytes": 64000000,
      "zip_bytes": 0,
      "compress_level": null,
      "timings_seconds": null
    }
  ]
}
```

### 关键字段判读清单

| 检查项 | 期望 |
|---|---|
| `ok + failed == total` | 成立 |
| `items.len() == total` | 成立 |
| 成功项 `zip` 非 null | 成立 |
| 失败项 `ok` 为 false | 成立 |
| 失败项 `zip_bytes` 为 0 | 成立 |
| 失败项 `compress_level` 为 null | 成立 |
| 失败项 `timings_seconds` 为 null | 成立 |
| `timings_seconds.count` 不计数失败行 | 成立 |
| `compression_ratio` 为 `null` 时 `demo_bytes` 必须为 0 | 成立 |
| `created_at` 为 ISO-8601 字符串 | 成立 |

**章节来源**
- [crates/cs2df/src/batch.rs:83-102](file://crates/cs2df/src/batch.rs#L83-L102)
- [crates/cs2df/src/batch.rs:104-137](file://crates/cs2df/src/batch.rs#L104-L137)
- [crates/cs2df/src/batch.rs:271-453](file://crates/cs2df/src/batch.rs#L271-L453)
- [crates/cs2df/tests/port_tests.rs:658-815](file://crates/cs2df/tests/port_tests.rs#L658-L815)

## 结论

`batch.rs` 把批量 demo 导出抽象为一个清晰的流水线：先按 `-pN` 后缀归并为 `LogicalMapJob`，再用固定数量的工作线程依次取出作业，在 `export_demo_merged_with_target` 周围用 `catch_unwind` 隔离异常，把成功与失败统一收敛为 `BatchItemRow`，最后排序、求和、按阶段聚合并写出 `report.json`。

对使用者而言，最值得记住的四条约定是：

1. `ok` 是唯一可靠的单行成败标记；`zip`、`compress_level`、`timings_seconds` 在失败时均为 `null`。
2. `duration_seconds` 是端到端单行耗时，`timings_seconds` 是导出流程的阶段视图，二者不必完全相等。
3. `AverageTimings.average` 基于“先对阶段总和做 `round_f64(sum, 3)`，再除以成功且带 timings map 的行数”得到。
4. 调参优先从 `--workers 1` 开始建立基线，再按磁盘与 demo 规模提升并发，并用 `report.json` 中的 `*per_second` 与 `compression_ratio` 做横向对比。

这套契约由 `run_batch`、`aggregate_timings`、`sanitize_filename`、`build_descriptive_name`、`commit_unique_zip` 与 `group_demos_in_dir` 共同实现，并被 `port_tests.rs` 中的损坏隔离、描述性命名冲突、split demo 合并与时长按阶段聚合用例所覆盖。