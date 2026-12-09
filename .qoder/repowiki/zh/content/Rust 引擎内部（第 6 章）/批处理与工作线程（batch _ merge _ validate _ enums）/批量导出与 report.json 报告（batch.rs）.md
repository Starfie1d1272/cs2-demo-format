# 批量导出与 report.json 报告（batch.rs）

<cite>
**本文引用的文件**
- [crates/cs2df/src/batch.rs](file://crates/cs2df/src/batch.rs)
- [crates/cs2df/src/main.rs](file://crates/cs2df/src/main.rs)
- [crates/cs2df/src/package.rs](file://crates/cs2df/src/package.rs)
- [crates/cs2df/src/lib.rs](file://crates/cs2df/src/lib.rs)
- [crates/cs2df/Cargo.toml](file://crates/cs2df/Cargo.toml)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构与文件职责](#项目结构与文件职责)
3. [核心数据结构](#核心数据结构)
4. [架构总览](#架构总览)
5. [run_batch 完整调用链](#run_batch-完整调用链)
6. [目录扫描与 GOTV 分段分组](#目录扫描与-gotv-分段分组)
7. [描述性文件名生成与安全化规则](#描述性文件名生成与安全化规则)
8. [唯一 ZIP 输出策略](#唯一-zip-输出策略)
9. [报告聚合与 report.json 语义](#报告聚合与-reportjson-语义)
10. [端到端入口与批处理执行流程](#端到端入口与批处理执行流程)
11. [依赖关系分析](#依赖关系分析)
12. [性能注意事项](#性能注意事项)
13. [故障排查指南](#故障排查指南)
14. [结论](#结论)

## 简介

`crates/cs2df/src/batch.rs` 是 `cs2-demo-format` Rust crate 中负责“批量导出”的核心模块。它把“输入目录中的若干 `.dem` 演示文件”按逻辑比赛地图进行分组，使用多线程工作池并行完成解析、事件构建与 ZIP 打包，最后汇总一份 `report.json` 供下游系统（如 TypeScript 工具链或外部验证脚本）消费。

对贡献者而言，理解该模块的关键在于以下五条主线：

1. **参数边界**：CLI 子命令 `export-batch` 把长选项转换为 `ExportOptions`、工作者数量、失败短路开关以及是否使用描述性文件名。
2. **分组算法**：非递归读取目录、仅接受 `.dem`、以文件名 `stem` 为键归入 `BTreeMap`，再把 `-p1`/`-p2` 后缀还原为有序的分段序列。
3. **并发调度**：`run_batch` 不直接依赖 Rayon API，而是用固定数量工作线程、共享队列与 `Mutex<VecDeque>` 实现工作池；每个任务被 `catch_unwind` 包裹，防止单场 panic 拖垮整批。
4. **产出契约**：每个条目记录 demo 大小、zip 大小、耗时、压缩等级及阶段计时；最终汇总为 `BatchReport`。
5. **安全路径**：默认输出位于 `<out_dir>/report.json`；ZIP 通过临时文件 + `persist_noclobber` 避免覆盖已有结果。

## 项目结构与文件职责

```mermaid
graph TB
    Main["main.rs<br/>CLI 参数与出口分发"] --> Batch["batch.rs<br/>批量导出编排"]
    Batch --> Package["package.rs<br/>合并解析、打包与 MatchMeta"]
    Package --> Merge["merge.rs<br/>多段 .dem 合并"]
    Package --> Parse["parse.rs<br/demo 解析"]
    Package --> Events["events.rs<br/>match / rounds / events"]
    Package --> Streams["streams.rs<br/>replay / duels / shots"]
    Batch --> Report["batch.rs<br/>BatchItemRow / BatchReport / 聚合"]
    Main --> Validate["validate.rs<br/>校验 v3 ZIP"]
```

**图表来源**
- [crates/cs2df/src/main.rs:1-40](file://crates/cs2df/src/main.rs#L1-L40)
- [crates/cs2df/src/batch.rs:1-20](file://crates/cs2df/src/batch.rs#L1-L20)
- [crates/cs2df/src/package.rs:1-40](file://crates/cs2df/src/package.rs#L1-L40)
- [crates/cs2df/src/lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)

| 文件 | 主要职责 |
| --- | --- |
| [main.rs](file://crates/cs2df/src/main.rs) | 定义 `Cli`、`Commands::ExportBatch`、`--workers`、`--fail-fast`、`--descriptive` 等参数，构造 `ExportOptions` 并调用 `run_batch`。 |
| [batch.rs](file://crates/cs2df/src/batch.rs) | 目录扫描、`.dem` 分组、GOTV 分段名解析、描述性文件名、唯一命名、工作线程循环、panic 捕获、`BatchItemRow`/`BatchReport` 聚合、`report.json` 落盘。 |
| [package.rs](file://crates/cs2df/src/package.rs) | 暴露 `ExportOptions`、`MatchMeta`、`export_demo_merged_with_target`、流式打包与 `commit` 回调。 |
| [lib.rs](file://crates/cs2df/src/lib.rs) | 对外公开 `batch`、`package` 等模块。 |
| [Cargo.toml](file://crates/cs2df/Cargo.toml) | 声明 `rayon`、`serde_json`、`tempfile`、`chrono`、`zip`、`anyhow` 等运行时依赖。 |

**章节来源**
- [crates/cs2df/src/lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [crates/cs2df/src/main.rs:1-30](file://crates/cs2df/src/main.rs#L1-L30)
- [crates/cs2df/src/batch.rs:1-15](file://crates/cs2df/src/batch.rs#L1-L15)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)

## 核心数据结构

### LogicalMapJob：逻辑地图任务

`LogicalMapJob` 表示一个待处理的“逻辑地图”。同一场比赛可能被分割成多个 GOTV 部分（例如 `match-p1.dem`、`match-p2.dem`），这些部分应被归到同一个逻辑映射下并按序号合并。

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `logical_stem` | `String` | 去掉 `-pN` 分段后缀后的 base stem，作为分组键与输出基础名。 |
| `parts` | `Vec<PathBuf>` | 按 `(序号, PathBuf)` 排序后提取出的演示文件路径，序号升序用于恢复正确顺序。 |

注意：`group_demos_in_dir` 内部先把 `(u32, PathBuf)` 元组存入 `BTreeMap<String, Vec<(u32, PathBuf)>>`，再在写入 `jobs` 时丢弃序号，只保留路径向量。

**章节来源**
- [crates/cs2df/src/batch.rs:12-17](file://crates/cs2df/src/batch.rs#L12-L17)
- [crates/cs2df/src/batch.rs:39-90](file://crates/cs2df/src/batch.rs#L39-L90)

### BatchItemRow：单场比赛结果行

`BatchItemRow` 会被序列化到 `report.json` 的 `items` 数组中。所有字段都标注了 `#[serde(rename_all = "camelCase")]`，因此 JSON 字段名为小驼峰形式，例如 `demoBytes`、`zipBytes`、`compressLevel`、`timingsSeconds`。

| 字段 | JSON 名 | 类型 | 含义与取值规则 |
| --- | --- | --- | --- |
| `demo` | `demo` | `String` | 第一个参与合并的 demo 文件的显示路径。 |
| `zip` | `zip` | `Option<String>` | 成功时写入输出 zip 的文件名；失败时为 `None`。 |
| `ok` | `ok` | `bool` | true 表示本次处理成功。 |
| `error` | `error` | `Option<String>` | 失败时包含错误文本；成功时为 `None`。 |
| `duration_seconds` | `durationSeconds` | `f64` | 从启动到退出 worker 闭包的时长，经 `round_f64(..., 3)` 取三位小数。 |
| `demo_bytes` | `demoBytes` | `u64` | 各 part 文件大小之和，失败场景同样计入。 |
| `zip_bytes` | `zipBytes` | `u64` | 成功后为 zip 文件字节数；失败场景强制为 `0`。 |
| `compress_level` | `compressLevel` | `Option<u32>` | 成功后回填来自 `meta.compress_level`，失败时为 `None`。 |
| `timings_seconds` | `timingsSeconds` | `Option<BTreeMap<String, f64>>` | 成功后回填阶段计时；失败时为 `None`。 |

**章节来源**
- [crates/cs2df/src/batch.rs:92-104](file://crates/cs2df/src/batch.rs#L92-L104)
- [crates/cs2df/src/batch.rs:312-357](file://crates/cs2df/src/batch.rs#L312-L357)
- [crates/cs2df/src/batch.rs:358-412](file://crates/cs2df/src/batch.rs#L358-L412)

### AggregateTimings：阶段计时聚合器

`AggregateTimings` 不包含 serde 重命名属性，其字段按原始字面量序列化：

| 字段 | 类型 | 计算方式 |
| --- | --- | --- |
| `count` | `usize` | 成功条目中拥有非空 `timings_seconds` 的记录数。 |
| `total` | `BTreeMap<String, f64>` | 对每条成功记录的同名 key 求和后以 3 位小数四舍五入；key 取自所有成功条目的键集合。 |
| `average` | `BTreeMap<String, f64>` | `total / count` 后再以 3 位小数四舍五入。 |

若没有任何成功条目，则返回 `count = 0`、`total` 和 `average` 均为空 map，而不是抛出错误。

**章节来源**
- [crates/cs2df/src/batch.rs:106-112](file://crates/cs2df/src/batch.rs#L106-L112)
- [crates/cs2df/src/batch.rs:114-153](file://crates/cs2df/src/batch.rs#L114-L153)

### BatchReport：批次总报告

`BatchReport` 使用 `#[serde(rename_all = "camelCase")]`，是 `report.json` 顶层对象的 JSON 结构。

| 字段 | JSON 名 | 类型 | 语义 |
| --- | --- | --- | --- |
| `created_at` | `createdAt` | `String` | 使用 `Local::now().to_rfc3339()` 生成。 |
| `total` | `total` | `usize` | 全部任务数，等于 items 长度。 |
| `ok` | `ok` | `usize` | `ok == true` 的条目数。 |
| `failed` | `failed` | `usize` | `total - ok`。 |
| `duration_seconds` | `durationSeconds` | `f64` | `t0` 到 run batch 结束的时间，三位小数。 |
| `demo_bytes` | `demoBytes` | `u64` | 所有 item 的 `demoBytes` 之和。 |
| `zip_bytes` | `zipBytes` | `u64` | 所有 item 的 `zipBytes` 之和。 |
| `demo_megabytes_per_second` | `demoMegabytesPerSecond` | `f64` | `mb_per_s(demo_bytes, duration_seconds)`。 |
| `zip_megabytes_per_second` | `zipMegabytesPerSecond` | `f64` | `mb_per_s(zip_bytes, duration_seconds)`。 |
| `compression_ratio` | `compressionRatio` | `Option<f64>` | `demo_bytes > 0` 时为 `zip_bytes / demo_bytes`，四位小数；否则为 `None`。 |
| `timings_seconds` | `timingsSeconds` | `AggregateTimings` | 由 `aggregate_timings(&items)` 聚合。 |
| `items` | `items` | `Vec<BatchItemRow>` | 经 `a.demo.cmp(&b.demo)` 稳定排序。 |

其中 `mb_per_s(total_bytes, duration_seconds)` 在时长小于等于 `0.0` 时返回 `0.0`，否则计算 `total_bytes / 1_000_000.0 / duration_seconds` 并以 3 位小数四舍五入。

**章节来源**
- [crates/cs2df/src/batch.rs:114-127](file://crates/cs2df/src/batch.rs#L114-L127)
- [crates/cs2df/src/batch.rs:236-246](file://crates/cs2df/src/batch.rs#L236-L246)
- [crates/cs2df/src/batch.rs:413-453](file://crates/cs2df/src/batch.rs#L413-L453)

### ExportOptions：跨模块共享的导出配置

`ExportOptions` 定义于 `package.rs`，被 CLI 与批量导出共同使用：

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `research` | `bool` | `false` | 是否在包中包含 `duels.json`。 |
| `sample_rate` | `i64` | `8` | replay 采样率（Hz），必须大于等于 1。 |
| `window_before_ms` | `i64` | `2000` | 决斗窗口锚点前的毫秒范围。 |
| `window_after_ms` | `i64` | `1000` | 决斗窗口锚点后的毫秒范围。 |
| `compress_level` | `u32` | `3` | ZIP DEFLATE 压缩等级，`0` 表示存储模式。 |

`MatchMeta` 携带导出的队伍信息、比分与阶段计时，同时回传给 `commit` 回调以便生成描述性文件名。

**章节来源**
- [crates/cs2df/src/package.rs:63-95](file://crates/cs2df/src/package.rs#L63-L95)

## 架构总览

下图展示 CLI → 批量导出 → 分包 → ZIP 写入的端到端关系，重点标明 `run_batch` 内部的异常隔离点与 `report.json` 落盘位置。

```mermaid
graph TB
    Cli["Cli::parse()"] --> ExportBatch["Commands::ExportBatch"]
    ExportBatch --> BuildOpts["构造 ExportOptions<br/>sampleRate / windowBeforeMs / windowAfterMs / compressLevel / research"]
    BuildOpts --> RunBatch["batch.run_batch(directory, opts, workers, fail_fast, descriptive)"]
    RunBatch --> Group["group_demos_in_dir"]
    Group --> Jobs["Vec&lt;LogicalMapJob&gt;"]
    Jobs --> Scope["std::thread::scope 工作线程"]
    Scope --> Task{"有 job ?"}
    Task -->|否| Break["break 退出线程"]
    Task -->|是| CatchUnwind["catch_unwind + AssertUnwindSafe"]
    CatchUnwind --> Target["package.export_demo_merged_with_target"]
    Target --> Commit["commit 回调<br/>descriptive 时 commit_unique_zip"]
    Commit --> Result["收集 BatchItemRow"]
    Result --> Aggregate["aggregate_timings 与汇总"]
    Aggregate --> ReportPath["directory/report.json"]
    ReportPath --> ExitCode{"fail_count == 0 ?"}
    ExitCode -->|是| Success["ExitCode::SUCCESS"]
    ExitCode -->|否| Failure["ExitCode::FAILURE"]
```

**图表来源**
- [crates/cs2df/src/main.rs:44-124](file://crates/cs2df/src/main.rs#L44-L124)
- [crates/cs2df/src/main.rs:201-238](file://crates/cs2df/src/main.rs#L201-L238)
- [crates/cs2df/src/batch.rs:247-453](file://crates/cs2df/src/batch.rs#L247-L453)
- [crates/cs2df/src/package.rs:84-150](file://crates/cs2df/src/package.rs#L84-L150)

## run_batch 完整调用链

### 步骤一：CLI 参数转换

`main.rs` 中的 `Cli::Parser` 定义了两个关键子命令：

- `Export`：导出单个演示或多段演示，参数包括 `output`、`research`、`sample_rate`、`window_before`、`window_after`、`compress_level`、`quiet`。
- `ExportBatch`：导出目录下全部 `.dem` 文件，新增 `directory`、`workers`、`fail_fast`、`descriptive` 三个批量参数。

当用户执行 `ExportBatch` 分支时，CLI 首先做边界检查：

| 检查 | 失败行为 |
| --- | --- |
| 路径不是目录 | `eprintln` 并返回 `ExitCode::from(1)`。 |
| `sample_rate < 1` | `eprintln` 并返回 `ExitCode::from(1)`。 |
| `compress_level > 9` | `eprintln` 并返回 `ExitCode::from(1)`。 |
| 未提供 `workers` 时默认 | `min(available_parallelism(), 4)`。 |
| `workers < 1` | `eprintln` 并返回 `ExitCode::from(1)`。 |

随后构造 `ExportOptions`，再调用 `run_batch(&directory, &opts, workers, fail_fast, descriptive)`。返回值语义为：

- `Ok(true)` → `ExitCode::SUCCESS`。
- `Ok(false)` → `ExitCode::from(1)`。
- `Err(e)` → 打印错误并返回 `ExitCode::from(1)`。

**章节来源**
- [crates/cs2df/src/main.rs:68-124](file://crates/cs2df/src/main.rs#L68-L124)
- [crates/cs2df/src/main.rs:201-238](file://crates/cs2df/src/main.rs#L201-L238)

### 步骤二：进入 run_batch

`run_batch` 接收五个参数：目录、导出选项、工作者数量、失败短路开关、描述性文件名开关。执行顺序如下：

1. 调用 `group_demos_in_dir` 得到 `jobs`；若为空，立即 `bail!`，错误消息包含目录路径。
2. 对 `workers` 做 `max(1).min(jobs.len())`，保证至少 1 个工作线程且不超过任务数。
3. 初始化：
   - `queue`: `Mutex<VecDeque<LogicalMapJob>>`。
   - `results`: `Mutex<Vec<BatchItemRow>>`。
   - `stop`: `AtomicBool::new(false)`，标记 fail fast 中断。
   - `unique_lock`: `Mutex<()>`，串行化描述性文件名的命名冲突。
   - `t0`: 总耗时起点。
4. 通过 `std::thread::scope` 创建固定数量的工作线程。

**章节来源**
- [crates/cs2df/src/batch.rs:247-268](file://crates/cs2df/src/batch.rs#L247-L268)

### 步骤三：worker 循环与 fail_fast 中断

每个线程进入 `loop`，迭代顺序为：

1. 如果 `fail_fast && stop.load(Relaxed)`，`break`。
2. 获取队列锁并 `pop_front()`；若没有任务则 `break` 退出该线程。
3. 取得 `job.parts[0]` 作为首个 demo 路径。
4. 统计 `demo_bytes`：遍历 `job.parts`，对每个路径调用 `metadata().len()`，无法读取的 part 计为 `0`。
5. 构建 `part_refs: Vec<&Path>`，用于传入后续导出函数。
6. 调用 `catch_unwind(AssertUnwindSafe(|| ...))`，在其中执行：
   - `export_demo_merged_with_target(&part_refs, directory, opts, None, commit)`。
   - 回调中根据 `descriptive` 决定输出路径生成策略。

回调行为差异：

| `descriptive` | 行为 |
| --- | --- |
| `true` | 用 `file_date_str(first_dem)` 生成 `%Y-%m-%d` 日期字符串，再调用 `build_descriptive_name(meta, logical_stem, date_str)` 得到 preferred name，然后持锁调用 `commit_unique_zip(tmp, directory, preferred_name, logical_stem)`。 |
| `false` | 拼接 `directory/logical_stem.zip`，并直接 `tmp.persist(&path)`。 |

**章节来源**
- [crates/cs2df/src/batch.rs:269-295](file://crates/cs2df/src/batch.rs#L269-L295)
- [crates/cs2df/src/batch.rs:296-342](file://crates/cs2df/src/batch.rs#L296-L342)

### 步骤四：三种结果分支

`catch_unwind` 的结果分三类处理：

#### 正常成功：`Ok(Ok((zip_bytes, final_zip_path, meta)))`

- 计算 `duration_seconds`。
- 从 `final_zip_path` 取出文件名作为 `zip` 字段。
- 打印 `ok first_demo -> zip_name  x.xMB y.y s`。
- 构造 `BatchItemRow`，`ok = true`，`zip = Some(zip_name)`，`zip_bytes` 来自返回元组，`compress_level = Some(meta.compress_level)`，`timings_seconds = Some(meta.timings_seconds)`。

#### 正常失败：`Ok(Err(e))`

- 计算 `duration_seconds`。
- 打印 `FAIL demo-name error  (y.y s)`。
- 如果 `fail_fast` 为真，调用 `stop.store(true, Relaxed)`。
- 构造 `BatchItemRow`，`ok = false`，`zip = None`，`error = Some(e.to_string())`，`zip_bytes = 0`，`compress_level = None`，`timings_seconds = None`。

#### 线程 panic：`Err(panic_err)`

- 通过 `panic_message` 尝试 downcast 出 `&str` 或 `String` 包装的消息，否则使用 `panic: unknown payload`。
- 打印 `FAIL demo-name panic message  (y.y s)`。
- 如果 `fail_fast` 为真，调用 `stop.store(true, Relaxed)`。
- 构造失败的 `BatchItemRow`，内容与上述失败分支相同。

无论哪种情况，最终都会 `results.lock().unwrap().push(row)`，因此单条任务失败不会中断其他工作线程的继续调度。

**章节来源**
- [crates/cs2df/src/batch.rs:296-412](file://crates/cs2df/src/batch.rs#L296-L412)
- [crates/cs2df/src/batch.rs:236-245](file://crates/cs2df/src/batch.rs#L236-L245)

### 步骤五：收尾与报告落盘

线程阻塞结束后：

1. 计算总耗时 `dt = t0.elapsed().as_secs_f64()`。
2. `results.into_inner().unwrap()` 拿到结果向量，再按 `a.demo.cmp(&b.demo)` 排序。
3. 累加 `demo_bytes`、`zip_bytes`、`ok_count`、`fail_count`。
4. 计算 `timings_agg = aggregate_timings(&items)`。
5. 构造 `BatchReport`，字段见前一节。
6. 计算 `report_path = directory.join("report.json")` 并通过 `serde_json::to_string_pretty` 写入。
7. 打印写入路径、`{ok} ok, {failed} failed, {dt:.1}s total, {MB} MB demo data`。
8. 返回 `Ok(fail_count == 0)`。

这里值得强调：**即使存在失败，`report.json` 仍会被写入**。只有当失败数为 0 时才会向 CLI 返回 `Ok(true)`。

**章节来源**
- [crates/cs2df/src/batch.rs:413-453](file://crates/cs2df/src/batch.rs#L413-L453)

## 目录扫描与 GOTV 分段分组

`group_demos_in_dir(dir)` 的职责是把一个目录中所有可用的 `.dem` 文件整理为有序的 `LogicalMapJob`。

### 非递归扫描

实现使用 `std::fs::read_dir(dir)`，不做递归遍历。每次 `entry?` 后判断：

- `path.is_file()`。
- `path.extension().and_then(|s| s.to_str()) == Some("dem")`。

只有两者同时满足才加入 `dem_files`。这意味着目录下的子目录、非 `.dem` 文件都会被忽略。

### 先排序再分组

扫描完成后对 `dem_files` 进行默认排序，即按完整路径字典序排序。这是稳定的前置条件，使同一目录下的同名或相似名称 demo 顺序可预期。

### BTreeMap 分组

用一个 `BTreeMap<String, Vec<(u32, PathBuf)>>` 保存分组，键为 base stem：

- 从路径取 `file_stem()`；若为空则降级为 `"demo"`。
- 调用 `strip_part_suffix(stem)` 得到 `(base, part_num)`。
- `groups.entry(base).or_default().push((part_num.unwrap_or(0), path))`。

由于 `BTreeMap` 按键有序，最终 `jobs` 中的 `logical_stem` 也是有序的，有利于报告可读性。

### strip_part_suffix 的分段解析

`strip_part_suffix` 实现 GOTV 分段命名的解析，接受 `...-p1.dem`、`...-p2.dem` 这类形式。

| 条件 | 返回值 |
| --- | --- |
| `rfind("-p")` 找到位置 `pos`，且 `stem[pos+2..]` 非空且全为 ASCII 数字 | `(&stem[..pos], Some(u32))` |
| 找不到 `-p` | `(stem, None)` |
| 后缀不是纯数字 | `(stem, None)` |

也就是说，`match-p1.dem` 会解析成 base `match-p`、序号 `Some(1)`；而普通 demo 如 `my_match.dem` 会返回 `(my_match.dem, None)`。

### 最终 jobs 构造

对每个 `logical_stem`：

1. 复制 parts。
2. `sort_by` 先按序号 `a.0.cmp(&b.0)`，序号相同时再按路径比较。
3. 取 `.map(|(_, p)| p)` 去除序号，构造 `LogicalMapJob`。

```mermaid
flowchart TD
    Start(["group_demos_in_dir"]) --> ReadDir["std::fs::read_dir(dir)"]
    ReadDir --> LoopEntry["逐个 entry"]
    LoopEntry --> IsFile{"path.is_file() ?"}
    IsFile -->|否| Skip["跳过"]
    IsFile -->|是| Ext{"extension == dem ?"}
    Ext -->|否| Skip
    Ext -->|是| Push["加入 dem_files"]
    Skip --> Next["下一个 entry"]
    Push --> Next
    Next --> DoneRead{"读完结束?"}
    DoneRead -->|否| LoopEntry
    DoneRead -->|是| Sort["dem_files.sort()"]
    Sort --> InitGroup["BTreeMap init"]
    InitGroup --> ForEach["遍历 dem_files"]
    ForEach --> Stem["file_stem() 默认 demo"]
    Stem --> Suffix["strip_part_suffix(stem)"]
    Suffix --> Bucket["按 base stem 放入 BTreeMap"]
    Bucket --> More{"还有 demo ?"}
    More -->|是| ForEach
    More -->|否| SortParts["按 part 序号排序"]
    SortParts --> Jobs["构造 LogicalMapJob 列表"]
    Jobs --> Ok(["返回 jobs"])
```

**图表来源**
- [crates/cs2df/src/batch.rs:29-90](file://crates/cs2df/src/batch.rs#L29-L90)
- [crates/cs2df/src/batch.rs:19-27](file://crates/cs2df/src/batch.rs#L19-L27)

**章节来源**
- [crates/cs2df/src/batch.rs:19-90](file://crates/cs2df/src/batch.rs#L19-L90)

## 描述性文件名生成与安全化规则

### build_descriptive_name 的输出格式

`build_descriptive_name(meta, stem, date_str)` 依据 `MatchMeta` 中的地图名、两支队伍名和比分生成 zip 基础名。

内部预处理：

| 来源 | 处理方式 |
| --- | --- |
| `meta.map_name` | 始终经过 `sanitize_filename`。 |
| `meta.team_a_name` | 非 `None` 时 `sanitize_filename`，否则为空串。 |
| `meta.team_b_name` | 非 `None` 时 `sanitize_filename`，否则为空串。 |
| `meta.team_a_score` | 原样作为 `{scoreA}`。 |
| `meta.team_b_score` | 原样作为 `{scoreB}`。 |

输出公式：

- 若 team_a 与 team_b 都非空：
  ```
  {date_str}_{map_name}_{teamA}-vs-{teamB}_{scoreA}-{scoreB}.zip
  ```
- 否则任一缺失：
  ```
  {date_str}_{map_name}_{scoreA}-{scoreB}_{stem}.zip
  ```

`stem` 是 `logical_stem`，因此对于普通 demo 会使用 demo 文件的基本名。

### sanitize_filename 的规则

`sanitize_filename(s)` 按字符替换，并把连续 `_` 去重、再剪掉首尾 `_`。

需要替换为 `_` 的字符集包括：空格、`<`、`>`、冒号 `:`、双引号 `"`、斜杠 `/`、反斜杠 `\`、竖线 `|`、问号 `?`、星号 `*`。

处理后有两个规范化阶段：

1. 循环 `while out.contains("__")`，反复用单下划线替换双下划线。这是针对替换后可能产生相邻 `_` 的情况。
2. `out.trim_matches('_')` 去掉首尾所有 `_`。

结果是既不会含文件系统危险字符，也不会出现多余或首尾下划线。

**章节来源**
- [crates/cs2df/src/batch.rs:155-191](file://crates/cs2df/src/batch.rs#L155-L191)

## 唯一 ZIP 输出策略

`commit_unique_zip(tmp, out_dir, preferred_name, stem)` 负责解决“多工作线程同时写同名文件”和“已有输出文件冲突”的问题。

### 后缀与 base 推导

1. 优先扩展名：取 `preferred` 的 extension；若无扩展名，则使用 `.zip`。
2. base 名：取 `file_stem()`，去掉空字符串后才转为 String；若为空，则退回到 `sanitize_filename(stem)`；若仍然为空，回退为固定字符串 `export`。
3. fallback 备用 base 也来自 `sanitize_filename(stem)`，再次遇到空串时同样回退为 `export`。

### 候选命名列表

`candidates` 初始包含两个候选：

- `format!("{base}{suffix}")`。
- `format!("{base}_{fallback}{suffix}")`。

随后循环 `for i in 2..1000`，追加 `format!("{base}_{fallback}_{i}{suffix}")`。因此最多尝试 1000 个候选名。

### persist_noclobber 冲突处理

遍历候选时：

- `tmp.persist_noclobber(&path)` 成功：返回 `Ok(path)`。
- 错误为 `AlreadyExists`：把临时文件句柄回收到 `tmp = e.file`，继续尝试下一个候选名。
- 其他错误：通过 `with_context` 附加目标路径后返回错误。
- 所有候选都失败：`bail!("could not allocate unique output name for {preferred_name}")`。

`persist_noclobber` 是关键：原子地尝试落盘而不删除已有文件，这样并发 worker 可以用同一个临时文件句柄重试，不会出现 A 覆盖 B 的竞争。

```mermaid
flowchart TD
    Entry(["commit_unique_zip"]) --> Prefer["推导 suffix 与 base"]
    Prefer --> BaseEmpty{"file_stem 为空 ?"}
    BaseEmpty -->|是| FallbackBase["sanitize stem 或 export"]
    BaseEmpty -->|否| UseStem["使用 file_stem"]
    UseStem --> Candidates["构造候选名：base / base_fallback"]
    FallbackBase --> Candidates
    Candidates --> LoopI["i from 2 到 999"]
    LoopI --> CandidateNames["base_fallback_i"]
    CandidateNames --> TryPersist["tmp.persist_noclobber(path)"]
    TryPersist --> PersistOk{"持久化成功 ?"}
    PersistOk -->|是| ReturnPath["返回输出路径"]
    PersistOk -->|AlreadyExists| Recycle["回收 tmp = e.file 并继续"]
    PersistOk -->|OtherError| ErrContext["附加上下文后返回错误"]
    Recycle --> NextCandidate["下一个候选名"]
    NextCandidate --> LoopEnd{"超过 1000 ?"}
    LoopEnd -->|否| TryPersist
    LoopEnd -->|是| Bail["bail: 无法分配唯一名称"]
```

**图表来源**
- [crates/cs2df/src/batch.rs:193-235](file://crates/cs2df/src/batch.rs#L193-L235)

**章节来源**
- [crates/cs2df/src/batch.rs:193-235](file://crates/cs2df/src/batch.rs#L193-L235)

## 报告聚合与 report.json 语义

### 汇总字段计算方法

收尾阶段按以下方式汇总：

| 报告字段 | 计算公式 |
| --- | --- |
| `total` | `items.len()` |
| `ok` | `items.iter().filter(r => r.ok).count()` |
| `failed` | `items.len() - ok` |
| `duration_seconds` | `t0.elapsed().as_secs_f64()` 并取三位小数 |
| `demo_bytes` | `items` 中所有 `demo_bytes` 之和 |
| `zip_bytes` | `items` 中所有 `zip_bytes` 之和 |
| `demo_megabytes_per_second` | `mb_per_s(demo_bytes, dt)` |
| `zip_megabytes_per_second` | `mb_per_s(zip_bytes, dt)` |
| `compression_ratio` | `demo_bytes > 0 ? round_f64(zip_bytes / demo_bytes, 4) : None` |
| `timings_seconds` | `aggregate_timings(&items)` |

`AggregateTimings` 的计算细节是：

1. 收集所有 `ok` 且 `timings_seconds.is_some()` 的条目引用。
2. 若列表为空，返回 `count = 0`、`total = {}`、`average = {}`。
3. 收集所有成功条目中出现过的 key 到 `BTreeSet`，保证键有序。
4. 对每个 key 求和，四舍五入到 3 位小数后写入 `total`。
5. `average[k] = round_f64(total[k] / count, 3)`。

### report.json 的生产位置与内容

| 属性 | 说明 |
| --- | --- |
| 生产位置 | `<directory>/report.json`，其中 `directory` 是 `ExportBatch --directory` 指定的路径。 |
| 格式化 | `serde_json::to_string_pretty`。 |
| 顶层对象 | `BatchReport`，序列化时使用 camelCase。 |
| items | `BatchItemRow` 数组，按 `demo` 字典序排序。 |
| timingsSeconds | `AggregateTimings`，含 `count`、`total`、`average`。 |

一个概念型 `report.json` 样例对象如下，便于外部消费者理解结构（字段名保持 camelCase）：

| 字段 | 示例值 |
| --- | --- |
| `createdAt` | RFC3339 时间戳，如 `2026-05-17T12:30:00+08:00`。 |
| `total` | 整数，代表任务总数。 |
| `ok` | 整数，成功任务数。 |
| `failed` | 整数，失败任务数。 |
| `durationSeconds` | 浮点秒数，保留 3 位小数。 |
| `demoBytes` | 整数，所有 demo 字节总和。 |
| `zipBytes` | 整数，所有 zip 字节总和。 |
| `demoMegabytesPerSecond` | 浮点，`demoBytes` 吞吐速率。 |
| `zipMegabytesPerSecond` | 浮点，`zipBytes` 吞吐速率。 |
| `compressionRatio` | 可选浮点，zip 与 demo 比值，保留 4 位小数。 |
| `timingsSeconds.count` | 整数，有计时的成功条目数。 |
| `timingsSeconds.total` | 对象，键名如 `package.players`、`package.rounds`、`package.events`、`package.shots`、`package.replay`、`package.duels`、`package.writeZip` 对应的累计秒数。 |
| `timingsSeconds.average` | 对象，同上 key 的平均秒数。 |
| `items[]` | 数组元素，参见下表。 |

单个 `items[]` 元素的约定：

| 字段 | 成功时 | 失败时 |
| --- | --- | --- |
| `demo` | demo 路径 | 相同 |
| `zip` | zip 文件名 | `null` |
| `ok` | `true` | `false` |
| `error` | `null` | 错误消息字符串 |
| `durationSeconds` | 实际耗时 | 实际耗时 |
| `demoBytes` | 实际大小 | 实际大小 |
| `zipBytes` | zip 字节数 | `0` |
| `compressLevel` | `compress_level` | `null` |
| `timingsSeconds` | `MatchMeta.timings_seconds` | `null` |

### package.writeZip 的特殊性

`build_package_streaming` 开始时克隆 `raw.timings`，随后在各阶段插入 `package.players`、`package.rounds`、`package.events`、`package.shots`、`package.replay`、`package.duels` 等计时；最后写入 ZIP 并统计 `package.writeZip`。这个字段在 `run_batch` 里属于 `meta.timings_seconds`，所以也会出现在 `items[].timingsSeconds` 中，并被纳入 `BatchReport.timingsSeconds` 的 average 计算。

**章节来源**
- [crates/cs2df/src/batch.rs:114-153](file://crates/cs2df/src/batch.rs#L114-L153)
- [crates/cs2df/src/batch.rs:413-453](file://crates/cs2df/src/batch.rs#L413-L453)
- [crates/cs2df/src/package.rs:209-305](file://crates/cs2df/src/package.rs#L209-L305)
- [crates/cs2df/src/package.rs:399-489](file://crates/cs2df/src/package.rs#L399-L489)

## 端到端入口与批处理执行流程

完整的执行链可以从 CLI 一直追踪到 ZIP 落盘：

```mermaid
sequenceDiagram
    participant U as "命令行用户"
    participant M as "main.rs"
    participant B as "batch.rs"
    participant P as "package.rs"
    participant FS as "文件系统"

    U->>M: cs2df export-batch <dir> --workers N --fail-fast --descriptive
    M->>M: 校验目录、sample_rate、compress_level、workers
    M->>B: run_batch(directory, ExportOptions, workers, fail_fast, descriptive)
    B->>B: group_demos_in_dir
    B->>B: std::thread::scope 工作线程
    loop 每个 worker
        B->>P: export_demo_merged_with_target(part_refs, dir, opts, None, commit)
        P->>P: parse_demo 或 parse_and_merge
        P->>P: build_package_streaming
        P->>FS: NamedTempFile.new_in(out_dir)
        P->>FS: ZipWriter.start_file(...)
        P-->>B: (zip_bytes, final_zip_path, meta)
        alt descriptive = true
            B->>B: commit_unique_zip(tmp, directory, preferred_name, stem)
            B->>FS: tmp.persist_noclobber(path)
        else descriptive = false
            B->>FS: tmp.persist(directory/logical_stem.zip)
        end
    end
    B->>B: 收集 BatchItemRow 并 sort by demo
    B->>FS: directory/report.json
    B-->>M: Ok(all_ok)
    M-->>U: ExitCode::SUCCESS 或 ExitCode::FAILURE
```

**图表来源**
- [crates/cs2df/src/main.rs:44-124](file://crates/cs2df/src/main.rs#L44-L124)
- [crates/cs2df/src/main.rs:201-238](file://crates/cs2df/src/main.rs#L201-L238)
- [crates/cs2df/src/batch.rs:247-453](file://crates/cs2df/src/batch.rs#L247-L453)
- [crates/cs2df/src/package.rs:84-150](file://crates/cs2df/src/package.rs#L84-L150)
- [crates/cs2df/src/package.rs:399-489](file://crates/cs2df/src/package.rs#L399-L489)

值得注意的是，`export_demo_merged_to_file` 只是 `export_demo_merged_with_target` 的薄封装：它把 `out_zip` 的父目录作为 `out_dir`，并以 `tmp.persist(out_zip)` 作为 commit 回调；而 `run_batch` 直接调用带 commit 的版本，因此批处理可以完全控制输出文件名。

## 依赖关系分析

Rust 层模块之间通过 `crate::` 引用耦合，外层依赖则由 Cargo 声明。

```mermaid
graph LR
    Cs2DfLib["cs2df lib.rs"] --> BatchMod["batch"]
    Cs2DfLib --> PackageMod["package"]
    Cs2DfLib --> ParseMod["parse"]
    Cs2DfLib --> MergeMod["merge"]
    Cs2DfLib --> RoundMod["rounds"]
    Cs2DfLib --> StreamMod["streams"]
    Cs2DfLib --> EventMod["events"]
    Cs2DfLib --> EnumMod["enums"]
    Cs2DfLib --> ValidateMod["validate"]
    BatchMod --> PackageMod
    PackageMod --> ParseMod
    PackageMod --> MergeMod
    PackageMod --> EventMod
    PackageMod --> StreamMod
    PackageMod --> RoundMod
```

**图表来源**
- [crates/cs2df/src/lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [crates/cs2df/src/batch.rs:1-15](file://crates/cs2df/src/batch.rs#L1-L15)
- [crates/cs2df/src/package.rs:1-40](file://crates/cs2df/src/package.rs#L1-L40)

### 运行时依赖影响

| 依赖 | 在 batch.rs 中的作用 |
| --- | --- |
| `rayon` | 已在 `Cargo.toml` 声明；当前实现使用 `std::thread::scope` 而非 `par_iter`。 |
| `serde` 与 `serde_json` | `BatchItemRow`、`AggregateTimings`、`BatchReport` 可序列化并写入 `report.json`。 |
| `chrono` | 本地时间 `Local::now().to_rfc3339()` 与文件修改时间转 `%Y-%m-%d`。 |
| `tempfile` | `NamedTempFile` 与 `persist_noclobber`。 |
| `anyhow` | 统一错误上下文与 `bail!`。 |
| `zip` | 实际打包逻辑在 `package.rs`，但 `batch.rs` 依赖 `ExportOptions` 中的 `compress_level`。 |
| `flate2` | zip 压缩后端。 |
| `sha2` 与 `hex` | demo hash 计算发生在 `package.rs`。 |

这里明确一个重要事实：**尽管 `Cargo.toml` 引入 `rayon`，`batch.rs` 当前使用的是标准库线程池模型。** 如果贡献者计划改用 `Rayon` 的 `par_iter`，需要注意以下几点：

1. `par_iter` 本身支持 `catch_unwind` 风格的分区隔离，但不能直接把 `catch_unwind` 嵌套在 `par_iter` 的闭包里并依赖 `AtomicBool` 停止所有 worker，因为 Rayon 的工作粒度与 `std::thread::scope` 不同。
2. `fail_fast` 当前由 `work_loop` 顶部 `if fail_fast && stop.load(Relaxed) { break; }` 驱动；迁移到 `par_iter` 时应改为 `take_while` 配合共享状态或 `ScopeGuard`。
3. `commit_unique_zip` 已经持有 `unique_lock`，因此在 `par_iter` 下仍能串行生成唯一文件名。
4. 结果收集目前使用 `Mutex<Vec<BatchItemRow>>`，在高并发大任务数场景下可考虑 `parking_lot::Mutex` 或 `rayon::sync::Mutex`。

**章节来源**
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/cs2df/src/batch.rs:269-412](file://crates/cs2df/src/batch.rs#L269-L412)
- [crates/cs2df/src/batch.rs:247-268](file://crates/cs2df/src/batch.rs#L247-L268)

## 性能注意事项

以下为通用建议，基于 `batch.rs` 当前实现特征。

1. **工作者数量**：默认 `min(available_parallelism(), 4)`。对 SSD 上大量小 demo，过多 worker 可能造成随机 IO 竞争；对机械盘则更需谨慎提高 `--workers`。
2. **`demo_bytes` 预扫描**：每个任务在处理前都会对所有 parts 调用 `metadata`。重复调用成本通常很低，但如果 single-part-per-job 优化成立，可缓存 `metadata`。
3. **`Mutex<VecDeque>` 竞争**：当 worker 数量远大于 job 数量时，队列访问很快空闲；但当 job 很少、worker 很多时，`pop_front` 会成为热点。此时应当让 `max(1).min(jobs.len())` 真正起效。
4. **`unique_lock` 串行化**：仅在 `descriptive = true` 时持有，且只在文件命名冲突时频繁命中。若大量输出到相同 base name，`commit_unique_zip` 内部候选循环会递增下标，整体代价可控。
5. **`report.json` 单次写入**：在全部线程结束后一次性 pretty-print 写入，IO 开销集中在末尾。
6. **`mb_per_s` 为零保护**：避免除零导致 `NaN` 污染报告；这是设计良好的防御。
7. **`round_f64` 多次调用**：`duration_seconds`、各阶段计时、聚合 sum 与 average 中都调用 `round_f64(sum, 3)`，应在 `rounds.rs` 中确认其实现精度，以避免浮点误差累积。
8. **`AggregateTimings` 的 keys 扫描**：首次遍历 `rows` 的所有 key，第二次再求和与平均，复杂度为 `O(keys × rows)`。对正常 demo 来说 key 数量较小，不会成为瓶颈。
9. **`zip` 写入时机**：`build_package_streaming` 在 `commit` 回调之前完成 `ZipWriter.finish()` 与 `flush()`，因此 `zip_bytes` 反映的是完整压缩包。
10. **tempfile 磁盘空间**：`NamedTempFile::new_in(target_dir)` 会在目标目录创建临时文件，若磁盘剩余空间不足，将在创建或写入时报错，并通过 `with_context` 携带 target_dir。

## 故障排查指南

### 工作线程耗尽或长时间空闲

**症状**：`ExportBatch` 在几个 task 完成后卡住，或进度没有继续推进。

**可能原因**：

- `workers` 过大而 jobs 较少，虽然 `max(1).min(jobs.len())` 限制了最大值，但仍可能存在 I/O 等待。
- 某次 `export_demo_merged_with_target` 长时间卡在 parse 或写入。

**排查方向**：

- 降低 `--workers`。
- 观察终端中每行 `FAIL demo-name error (x.x s)` 与 `ok demo -> zip x.xMB y.y s`，判断哪些 demo 耗时异常。
- 检查 `report.items` 中 `durationSeconds` 最大的条目。

**相关代码位置**

- [crates/cs2df/src/main.rs:214-222](file://crates/cs2df/src/main.rs#L214-L222)
- [crates/cs2df/src/batch.rs:253-256](file://crates/cs2df/src/batch.rs#L253-L256)
- [crates/cs2df/src/batch.rs:269-295](file://crates/cs2df/src/batch.rs#L269-L295)

### 并发 panic 传播

**症状**：某个 worker 中发生 panic，但批处理没有立即中止，而是继续完成其它任务。

**实际行为**：`run_batch` 对每个 job 用 `catch_unwind(AssertUnwindSafe(|| ...))` 包围 `export_demo_merged_with_target` 调用，因此：

- 线程 panic 会被捕获为 `Err(payload)`。
- 错误信息由 `panic_message` 格式化，能识别 `&str` 或 `String`，否则输出 `panic: unknown payload`。
- 如果 `fail_fast = true`，会把 `stop` 置为 `true`，从而让其余 worker 在下一次循环开头提前 `break`。
- 当前任务仍会进入失败分支，记录 `ok = false`、`error = Some(msg)`，并最终推入 `results`。

**结论**：单场演示的 panic **不会导致整个 `run_batch` 提前退出**；它是“线程内短路、任务级错误”的语义。

```mermaid
flowchart TD
    Spawn["工作线程开始"] --> LoopStart["loop 头部"]
    LoopStart --> FailFastCheck{"fail_fast<br/>&& stop == true ?"}
    FailFastCheck -->|是| ExitThread["break 退出线程"]
    FailFastCheck -->|否| PopQueue["queue.pop_front()"]
    PopQueue --> JobFound{"有 job ?"}
    JobFound -->|否| ExitThread
    JobFound -->|是| RunTask["catch_unwind 执行导出"]
    RunTask --> TaskOk{"结果类型 ?"}
    TaskOk -->|Ok(Ok)| Success["ok=true 记录 zip_bytes 与 timings"]
    TaskOk -->|Ok(Err)| FailFastStore{"fail_fast ?"}
    TaskOk -->|Err(panic)| PanicMsg["panic_message 格式化"]
    PanicMsg --> StoreStop{"fail_fast ?"}
    FailFastStore -->|是| SetStop["stop.store(true)"]
    FailFastStore -->|否| NoStop["不设置"]
    StoreStop --> FailRow["ok=false 记录 error"]
    NoStop --> FailRow
    Success --> Push["results.push(row)"]
    FailRow --> Push
    Push --> LoopStart
    ExitThread --> End(["线程结束"])
```

**图表来源**
- [crates/cs2df/src/batch.rs:269-412](file://crates/cs2df/src/batch.rs#L269-L412)
- [crates/cs2df/src/batch.rs:236-245](file://crates/cs2df/src/batch.rs#L236-L245)

**章节来源**
- [crates/cs2df/src/batch.rs:236-245](file://crates/cs2df/src/batch.rs#L236-L245)
- [crates/cs2df/src/batch.rs:269-412](file://crates/cs2df/src/batch.rs#L269-L412)

### fail_fast = false 下的错误收集

**语义**：即使某场比赛解析失败、`ExportOptions` 校验失败、或 zip 写入失败，只要 panic 未被抛出：

- 对应 `BatchItemRow.ok = false`。
- 对应 `BatchItemRow.error` 包含 `e.to_string()`。
- 工作线程继续从队列取下一个 job。
- 结束时 `fail_count` 可能大于 0，`run_batch` 返回 `Ok(false)`，CLI 返回 `ExitCode::from(1)`。
- `report.json` **仍然被写入**，包含 `failed` 计数、`items` 和 `timingsSeconds`。

这使 `fail_fast = false` 成为更适合自动流水线运行的模式：CI 可以通过退出码判断“是否有失败”，也可以单独下载 `report.json` 定位出错 demo。

**章节来源**
- [crates/cs2df/src/batch.rs:358-412](file://crates/cs2df/src/batch.rs#L358-L412)
- [crates/cs2df/src/batch.rs:444-453](file://crates/cs2df/src/batch.rs#L444-L453)
- [crates/cs2df/src/main.rs:224-238](file://crates/cs2df/src/main.rs#L224-L238)

### 磁盘空间不足导致 tempfile 写入失败

**症状**：日志中出现类似 “failed to create temp zip in …” 的错误。

**触发点**：

1. `build_package_streaming` 调用 `NamedTempFile::new_in(target_dir)`，并通过 `with_context` 附加目录路径。
2. `commit_unique_zip` 调用 `tmp.persist_noclobber(&path)`，失败时通过 `with_context` 附加目标路径。
3. `export_demo_merged_to_file` 中的 `tmp.persist(out_zip)` 失败时，错误被转换为 anyhow 错误。

**建议**：

- 确保 `out_dir`（batch 中为传入的 `directory`）所在分区有足够剩余空间。
- 临时文件会占用接近目标 zip 大小的空间。
- 对 `--descriptive` 模式，`commit_unique_zip` 会在候选路径全部存在时继续递增下标，因此磁盘不足更可能出现在 `NewTempFile` 阶段而非命名冲突阶段。
- 关注错误上下文中的目录或文件路径，快速定位目标位置。

**章节来源**
- [crates/cs2df/src/package.rs:399-407](file://crates/cs2df/src/package.rs#L399-L407)
- [crates/cs2df/src/batch.rs:193-235](file://crates/cs2df/src/batch.rs#L193-L235)
- [crates/cs2df/src/package.rs:124-133](file://crates/cs2df/src/package.rs#L124-L133)

### demo 未被分组或 report.json 未生成

**场景一**：`no .dem files found in <directory>`。

- 原因：`read_dir` 为空、或目录下不存在扩展名严格为 `dem` 的文件、或扫描到了子目录。
- 解决：确认目标路径确实是目录，并确认文件名以 `.dem` 结尾（大小写敏感）。

**场景二**：`--workers must be >= 1`。

- 原因：`workers` 显式为负值或 `available_parallelism` 回退失败后小于 1。

**场景三**：`report.json` 生成位置不符合预期。

- `batch.rs` 使用 `directory.join("report.json")`，即 CLI `--directory` 指定的目录，而不是 zip 输出目录。若 `ExportBatch --directory` 指向 `/data/demos`，则报告落在 `/data/demos/report.json`。

**场景四**：`ExportOptions` 校验失败。

- `export_demo_merged_with_target` 顶部有 `ensure!(opts.sample_rate >= 1, "--sample-rate must be >= 1")`，但该检查在 worker 闭包内，因此表现为任务级失败而非进程提前退出。

**章节来源**
- [crates/cs2df/src/batch.rs:249-251](file://crates/cs2df/src/batch.rs#L249-L251)
- [crates/cs2df/src/batch.rs:444-453](file://crates/cs2df/src/batch.rs#L444-L453)
- [crates/cs2df/src/package.rs:124-126](file://crates/cs2df/src/package.rs#L124-L126)

## 结论

`batch.rs` 把“目录扫描 → 逻辑分组 → 多线程导出 → 唯一命名 → 报告聚合”串联为一个幂等、容错的批处理单元。其设计有几个重要特性值得贡献者掌握：

1. **失败边界清晰**：单场任务的 panic、解析错误或 zip 持久化失败都被隔离进 `BatchItemRow`，并在 `fail_fast = true` 时才通过 `AtomicBool` 终止工作线程。
2. **报告始终写入**：即便存在失败，`directory/report.json` 也会被 pretty-print 写出，方便事后回溯。
3. **并发命名安全**：`commit_unique_zip` 使用 `persist_noclobber` + 候选列表，天然兼容多线程并发输出。
4. **数据契约稳定**：`BatchItemRow` 与 `BatchReport` 的 JSON 结构通过 `Serialize` 与 `rename_all = "camelCase"` 固化，适合被 TypeScript 工具链消费。
5. **并发模型可扩展**：当前基于 `std::thread::scope`，`Cargo.toml` 已包含 `rayon`，若改用 `par_iter`，需要重新设计 `fail_fast` 的短路策略，并保持 `unique_lock` 的串行命名语义。

对希望扩展自定义导出输出的贡献者，最常见的切入点是：

- 在 `ExportOptions` 上增加新的布尔或数值参数；
- 在 `run_batch` 的任务闭包中复用 `export_demo_merged_with_target` 的 commit 回调；
- 将新字段加入 `MatchMeta` 或 `BatchItemRow`；
- 在 `commit_unique_zip` 之外扩展 `build_descriptive_name`，或在 `BuildOptions` 级别添加新的命名策略；
- 通过 `BatchReport` 补充新的聚合指标，并在 `aggregate_timings` 中决定是否纳入 average 计算。