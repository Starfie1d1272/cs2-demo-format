# 批处理与工作线程（batch / merge / validate / enums）

<cite>
**本文档引用的文件**
- [crates/cs2df/src/main.rs](file://crates/cs2df/src/main.rs)
- [crates/cs2df/src/batch.rs](file://crates/cs2df/src/batch.rs)
- [crates/cs2df/src/merge.rs](file://crates/cs2df/src/merge.rs)
- [crates/cs2df/src/package.rs](file://crates/cs2df/src/package.rs)
- [crates/cs2df/src/parse.rs](file://crates/cs2df/src/parse.rs)
- [crates/cs2df/src/validate.rs](file://crates/cs2df/src/validate.rs)
- [crates/cs2df/src/enums.rs](file://crates/cs2df/src/enums.rs)
- [crates/cs2df/Cargo.toml](file://crates/cs2df/Cargo.toml)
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
10. [附录：report.json 结构与样例](#附录取报json-结构与样例)

## 引言

本模块文档面向贡献者，聚焦 `cs2-demo-format` Rust 实现中的四条关键能力：

- **批量导出**：扫描目录、按 `demo` 主名与 `-pN` 分段后缀分组、并行运行 Rayon 风格的线程池任务、生成 `date_map_teams_score.zip` 等描述性文件名，并输出聚合统计 `report.json`。
- **GOTV 多段合并**：将同一场比赛的多个 `.dem` 分段在 tick 时间线上对齐、补间隙、裁剪重复回合事件，最终输出一份完整的数据流。
- **ZIP 校验**：读取 ZIP 中的 JSON 文件，使用内置或外部 JSON Schema 验证包内容，支持 `--strict` 将警告升级为错误，以及通过 `--spec` 注入自定义 spec 目录覆盖默认行为。
- **枚举桥接**：统一映射弹药类型、投弹器类别、炸弹事件、经济类型等内部符号到持久化命名，使解析层、事件构建层与 JSON 流之间保持稳定的数据契约。

这些组件共同支撑 `Export`、`ExportBatch` 与 `Validate` 三个命令行子命令。

## 项目结构

本次涉及的代码集中在 `crates/cs2df/src` 目录下，其中入口 `main.rs` 负责解析 CLI；`batch.rs` 提供批量导出调度；`merge.rs` 处理多段 demo 合并；`validate.rs` 执行 ZIP schema 校验；`enums.rs` 提供通用枚举；`package.rs` 负责构建 ZIP 包；`parse.rs` 调用底层 demoparser 并组装 `RawDemo`。

```mermaid
graph TB
    Main["CLI 入口<br/>main.rs"]
    Batch["批量调度<br/>batch.rs"]
    Package["ZIP 打包<br/>package.rs"]
    Merge["GOTV 合并<br/>merge.rs"]
    Parse["演示解析<br/>parse.rs"]
    Validate["ZIP 校验<br/>validate.rs"]
    Enums["类型与枚举<br/>enums.rs"]

    Main --> Batch
    Main --> Package
    Main --> Validate

    Batch --> Package
    Package --> Merge
    Package --> Parse
    Parse --> Enums
    Merge --> Parse
    Validate --> Enums
```

**图表来源**
- [crates/cs2df/src/main.rs:1-258](file://crates/cs2df/src/main.rs#L1-L258)
- [crates/cs2df/src/batch.rs:1-453](file://crates/cs2df/src/batch.rs#L1-L453)
- [crates/cs2df/src/merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)
- [crates/cs2df/src/package.rs:1-489](file://crates/cs2df/src/package.rs#L1-L489)
- [crates/cs2df/src/validate.rs:1-200](file://crates/cs2df/src/validate.rs#L1-L200)
- [crates/cs2df/src/enums.rs:1-334](file://crates/cs2df/src/enums.rs#L1-L334)

本节为结构性概览，不直接分析具体源码片段，因此不提供“章节来源”。

## 核心组件

| 组件 | 主要职责 | 关键接口 | 相关入口 |
|---|---|---|---|
| `batch.rs` | 扫描 `--directory`、对 demo 进行逻辑分组与并行导出、生成 `report.json` | `run_batch`、`group_demos_in_dir`、`strip_part_suffix`、`build_descriptive_name` | `Commands::ExportBatch` |
| `merge.rs` | 将多条 GOTV 分段拼成单一 `RawDemo`，完成 tick 对齐与重复事件清理 | `merge_raw`、`shift_part`、`max_tick`、`round_of` | `package.rs` 在分片数大于 1 时调用 |
| `validate.rs` | 打开 ZIP、读取 JSON、加载 schema 并返回是否通过 | `load_validators`、`validate_zip`、`embedded_schema_str` | `Commands::Validate` |
| `enums.rs` | 定义团队、队伍侧、手雷类型、炸弹事件与经济类型 | `GrenadeType`、`BombEventKind`、`TeamKey`、`Side`、`EconomyType` | 被解析、事件、流与持久化层共享 |

**章节来源**
- [crates/cs2df/src/batch.rs:1-453](file://crates/cs2df/src/batch.rs#L1-L453)
- [crates/cs2df/src/merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)
- [crates/cs2df/src/validate.rs:1-200](file://crates/cs2df/src/validate.rs#L1-L200)
- [crates/cs2df/src/enums.rs:1-334](file://crates/cs2df/src/enums.rs#L1-L334)

## 架构总览

### 端到端调用链

#### 单段或多段导出调用链

用户通过 `export_demo_merged_to_file` 发起一次导写，当传入路径数量为 1 时走单文件解析；多段时分派到 `parse_and_merge`，得到合并后的 `RawDemo`，再进入包构建流程。

```mermaid
flowchart TD
    Entry["main.rs Export 命令"]
    ValidateArgs["校验路径、采样率与压缩级别"]
    SingleOrMultiple{"演示路径数量"}
    SingleParse["解析单个 demo"]
    MultiMerge["解析多段并合并"]
    BuildPackage["构建 ZIP 包"]
    CommitOutput["写入目标 zip 文件"]

    Entry --> ValidateArgs
    ValidateArgs --> SingleOrMultiple
    SingleOrMultiple -->|"仅一个文件"| SingleParse
    SingleOrMultiple -->|"多段 GOTV 文件"| MultiMerge
    SingleParse --> BuildPackage
    MultiMerge --> BuildPackage
    BuildPackage --> CommitOutput
```

**图表来源**
- [crates/cs2df/src/main.rs:60-180](file://crates/cs2df/src/main.rs#L60-L180)
- [crates/cs2df/src/package.rs:115-200](file://crates/cs2df/src/package.rs#L115-L200)
- [crates/cs2df/src/parse.rs:1-200](file://crates/cs2df/src/parse.rs#L1-L200)
- [crates/cs2df/src/merge.rs:150-254](file://crates/cs2df/src/merge.rs#L150-L254)

#### 批量导出调用链

`ExportBatch` 先校验参数，再计算工作线程数：若未指定 `--workers`，则以逻辑 CPU 数与 4 的最小值作为默认线程数。随后将每个逻辑 demo 组推入由 `std::thread` 提供的有界队列，并通过 `fail_fast` 原子标志短路剩余任务。每个线程捕获 panic，把成功结果和失败原因都收进结果向量，最后统一排序、聚合耗时、写出 `report.json`。

```mermaid
sequenceDiagram
    participant CLI as "CLI"
    participant Batch as "batch.run_batch"
    participant Worker as "工作线程"
    participant Package as "package.export_demo_merged_with_target"
    participant FileSys as "文件系统"

    CLI->>Batch: "directory, opts, workers, fail_fast, descriptive"
    Batch->>Batch: "group_demos_in_dir"
    Batch->>FileSys: "读目录并筛选 .dem"
    FileSys-->>Batch: "逻辑 demo 组列表"
    Batch->>Worker: "按 workers 创建线程池"
    loop "直到队列为空"
        Worker->>Package: "导出逻辑 demo 组"
        Package-->>Worker: "zip_bytes, final_zip_path, meta"
        Worker->>Batch: "收集 BatchItemRow"
    end
    Batch->>FileSys: "序列化 report.json"
    Batch-->>CLI: "是否存在失败项"
```

**图表来源**
- [crates/cs2df/src/batch.rs:100-453](file://crates/cs2df/src/batch.rs#L100-L453)
- [crates/cs2df/src/main.rs:200-258](file://crates/cs2df/src/main.rs#L200-L258)

**章节来源**
- [crates/cs2df/src/main.rs:60-258](file://crates/cs2df/src/main.rs#L60-L258)
- [crates/cs2df/src/batch.rs:100-453](file://crates/cs2df/src/batch.rs#L100-L453)

## 详细组件分析

### 批量导出模块 batch.rs

`batch.rs` 承担从目录扫描到并行调度的全部编排职责。其职责边界清晰：目录遍历与分组、临时文件与唯一名称生成、报告聚合与落盘；真正的事件解析与 ZIP 构造委托给 `package.rs`。

#### group_demos_in_dir 的实现细节

`group_demos_in_dir` 接收目录路径，遍历该目录顶层，跳过子目录，只接受扩展名为 `dem` 的普通文件，然后以文件名为键放入 `BTreeMap<String, Vec<(u32, PathBuf)>>`。这一步天然满足以下要求：

- **非递归遍历**：使用 `std::fs::read_dir`，不进入子树。
- **自动分组**：同一主名 `de_mirage` 的不同分段归入同一个 `Vec`。
- **稳定排序**：先按分段序号比较，再按路径比较，使同组顺序确定。
- **无分段时兜底序号**：`strip_part_suffix` 未能匹配时记录 `0`。

| 阶段 | 输入 | 处理 | 输出 |
|---|---|---|---|
| 目录读取 | `&Path` 目录句柄 | 逐条 `read_dir` | 原始条目序列 |
| 过滤 | 条目 | 判断 `is_file()` 且扩展名为 `dem` | `Vec<PathBuf>` |
| 提取主名 | 文件路径 | 取出 `file_stem` | `String` |
| 分段解析 | 主名 | 调用 `strip_part_suffix` | 基准名与可选序号 |
| 分组 | 基准名与路径 | 插入 `BTreeMap` | 逻辑 demo 组 |
| 排序 | 每组分片 | 按序号及路径比较 | `LogicalMapJob` |

#### strip_part_suffix 的分段识别规则

`strip_part_suffix` 从右向左寻找 `-p` 分割点，取出其后字符，并要求满足：

1. 后缀非空；
2. 全部为 ASCII 数字；
3. 可成功解析为 `u32`。

只有三者均成立时，才返回 `(基准部分, Some(序号))`；否则把整个原始字符串当作基准部分，序号为 `None`。此设计保证了像 `de_mirage-p1.dem` 能正确切分为 `de_mirage` 与 `1`，而普通文件名仍安全回退。

#### 工作线程池与 fail_fast

`run_batch` 没有直接使用 `rayon` 的 API，而是在函数体内部通过 `std::thread::scope` 拉起固定数量的线程：

- 工作线程数取 `workers.max(1).min(jobs.len())`，保证至少 1 个，不超过任务数。
- 任务通过带互斥锁的 `VecDeque` 队列拉取，避免竞争。
- `fail_fast` 为真时，任一任务置位 `AtomicBool stop`；其他线程下次循环读取该标记后提前退出。
- 每个工作任务使用 `catch_unwind` 包裹导出调用，使下游 panic 不会直接崩溃进程。
- `descriptive` 为真时，使用 `file_date_str(first_dem)` 与 `build_descriptive_name(meta, stem, date_str)` 生成 `日期_地图_队伍A-vs-队伍B_比分.zip`；为假时生成 `逻辑主名.zip`。
- 所有结果行按 `demo` 字段排序，再汇总总时长、字节数、压缩比与分项耗时。

`BatchItemRow` 使用 `camelCase` 重命名，便于上层消费统一的 JSON 结构；`BatchReport` 则提供整体时间窗口、字节吞吐、压缩比率以及每项明细。

#### report.json 字段说明

| 字段 | 含义 |
|---|---|
| `createdAt` | 报告生成时的 RFC 3339 时间戳 |
| `total` | 处理的逻辑 demo 总数 |
| `ok` | 成功导出数 |
| `failed` | 失败数 |
| `durationSeconds` | 整批耗时 |
| `demoBytes` | 所有源 demo 字节总和 |
| `zipBytes` | 所有输出 ZIP 字节总和 |
| `demoMegabytesPerSecond` | demo 字节/总耗时 |
| `zipMegabytesPerSecond` | zip 字节/总耗时 |
| `compressionRatio` | zip 字节除以 demo 字节，可能为空 |
| `timingsSeconds` | 成功任务的各阶段耗时合计与平均 |
| `items` | 每项日志对应的明细行 |

`AggregateTimings` 对成功的 `BatchItemRow` 中存在的计时键求和与求均值，键集合取自所有已出现的时间项，并使用 `round_f64(sum, 3)` 控制浮点显示精度。

**章节来源**
- [crates/cs2df/src/batch.rs:15-100](file://crates/cs2df/src/batch.rs#L15-L100)
- [crates/cs2df/src/batch.rs:180-453](file://crates/cs2df/src/batch.rs#L180-L453)
- [crates/cs2df/src/main.rs:200-258](file://crates/cs2df/src/main.rs#L200-L258)

### GOTV 合并模块 merge.rs

GOTV 会把一场比赛切成若干分段文件。如果直接分别解析每份 `.dem`，每份只会包含自身范围内的回合和事件，无法获得完整比赛视图。因此需要在时间线层面对齐后再合并。

#### 为何必须合并

合并的必要性体现在三方面：

1. **tick 空间连续化**：第 N 段结尾之后不是零时刻，而是上一段最后有效 tick 附近，需要整体平移后续段落。
2. **重叠区间裁剪**：分段边界会同时包含相邻两段各自末尾的一些回合事件，合并时必须保留靠前段的权威事件并裁剪后段的重复部分。
3. **全局指标聚合**：`timings` 等数值字段需在合并过程中做加法累加，而不是简单拼接。

#### parse_and_merge 与 merge_raw 的流程

`merge_raw` 是实际合并逻辑的核心：

- 空输入报错；
- 单个分段直接返回原值，减少复制；
- 首轮计算每个分段的 `running` 偏移量。若分段本身提供了正 `tickrate`，使用该值；否则回退为 `64`。
- 下一段的起始偏移等于“当前段最大 tick + tickrate × GAP_SECONDS”，即预留一段间隔用于容错与回放对齐。
- 第二轮对索引大于 0 的分段执行裁剪：用 `round_of(total_rounds_played, is_end)` 得到回合编号，保留编号严格大于前一截断点的记录，并用最近 `round_freeze_ends.tick` 决定 `keep` 判断阈值，删除更早的生命、伤害、燃烧、闪光、炸弹、烟雾、投掷物轨迹、武器持续段、经济与侧边样本等。
- 将所有段依次合并，遇到重复 key 时对 `timings` 做舍入相加；同时维护 `replay_ticks` 与 `freeze_ticks` 的去重集合。

```mermaid
flowchart TD
    Start["merge_raw(parts)"]
    EmptyCheck{"是否为空"}
    OneCheck{"是否仅一段"}
    FirstLoop["计算 running 偏移"]
    Gap["按 tickrate 与 GAP_SECONDS 预留间隔"]
    SecondLoop["裁剪重复回合及其关联事件"]
    Truncation["基于上一截断点与冻结结束 tick 去重"]
    MergeTimings["合并 timings 并做 round_f64"]
    Deduplicate["去重 replay_ticks 与 freeze_ticks"]
    Done["返回 RawDemo"]

    Start --> EmptyCheck
    EmptyCheck -->|"是"| Error["返回错误"]
    EmptyCheck -->|"否"| OneCheck
    OneCheck -->|"是"| Done
    OneCheck -->|"否"| FirstLoop
    FirstLoop --> Gap
    Gap --> SecondLoop
    SecondLoop --> Truncation
    Truncation --> MergeTimings
    MergeTimings --> Deduplicate
    Deduplicate --> Done
```

**图表来源**
- [crates/cs2df/src/merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)

#### 时间对齐语义

- `round_of` 区分“回合开始类”与“回合结束类”事件，后者直接用 `total_rounds_played`，前者视为下一个回合，这影响重复判定。
- `shift_tick` 仅在 tick 大于 0 时偏移，避免把 `0` 或负哨兵误改。
- `max_tick` 扫描各类轮次、死亡、爆炸、回放帧与决斗窗口的 tick，确保偏移计算覆盖所有时间载体。
- `GAP_SECONDS = 8` 表示相邻分段之间保留约 8 秒的逻辑缓冲，用以缓解 GOTV 切分边界造成的事件缺失或重复。

**章节来源**
- [crates/cs2df/src/merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)

### ZIP 校验模块 validate.rs

校验模块保证产出的 v3 ZIP 包符合 cs2-demo-format 的数据契约。它既支持嵌入到二进制中的 schema，也允许用户通过 `--spec` 目录完全替换。

#### embedded_schema_str 的内嵌 schema 管理

`embedded_schema_str` 使用编译期常量宏把 `manifest.schema.json`、`match.schema.json`、`players.schema.json`、`rounds.schema.json`、`playerStats.schema.json`、`playerEconomies.schema.json`、`kills.schema.json`、`damages.schema.json`、`blinds.schema.json`、`bombs.schema.json`、`grenades.schema.json`、`clutches.schema.json`、`shots.schema.json`、`replay.schema.json`、`duels.schema.json`、`weapons.schema.json` 等资源静态载入，并建立关键字到 schema 文本的查找表。这带来两点优势：

1. 发布产物自带 schema，不依赖仓库相对位置；
2. 运行时只需 O(1) 查找即可获得校验规则。

`REQUIRED_KEYS` 列出必须存在的文件键，`OPTIONAL_KEYS` 列出可选额外键，`REPLAY_COLS`、`DUEL_COLS`、`SHOT_COLS` 等常量定义了回放、决斗与射击流列的白名单。

#### load_validators 的外部 spec 优先级

`load_validators` 的行为由 `spec_dir` 控制：

- 若提供 `--spec` 目录，则遍历该目录下的 `*.schema.json`，逐个解析为 `jsonschema::Validator` 并以不带扩展名的文件名存入 `HashMap`。此时只使用外部 schema，不再使用内嵌规则。
- 若未提供，则将 `manifest`、全部 `REQUIRED_KEYS`、全部 `OPTIONAL_KEYS` 组合成候选键集，对每个键调用 `embedded_schema_str` 获取文本，并用 draft-7 解析器构建校验器。

这种设计的优先级非常明确：**外部 `--spec` 目录优先于内嵌 schema**。

#### validate_zip 的校验流程

| 步骤 | 检查内容 | 失败影响 |
|---|---|---|
| 打印路径 | 记录待校验 ZIP 名称 | 无 |
| 加载 validators | 外部目录或内嵌 schema | 出错则返回错误 |
| 打开 ZIP | 构建 `ZipArchive` | 出错返回错误 |
| 收集文件名 | 读取全部 ZIP 内文件名 | 用于后续存在性检查 |
| manifest.json 存在性 | 必须存在 | 加入错误 |
| manifest.json 解析 | 可解析为 JSON | 缺少则继续后续失败累积 |
| manifest.json schema | 校验 `manifest` 结构 | 错误追加 |
| schemaVersion | 必须为 `cs2-demo-format/3.0` 或 `3.1` | 错误追加 |
| files 必填键 | `REQUIRED_KEYS` 必须在文件中声明 | 缺失加错误 |
| files 未知键 | 不在必填与可选键集中 | 错误追加 |
| files 引用文件 | 必须存在于 ZIP 中 | 必填缺失为错误，可选缺失为警告 |
| 严格模式 | `strict` 为真时警告升级为错误 | 改变返回状态 |

`push_err` 与 `push_warn` 负责把诊断信息追加到 `errors` 或 `warnings`，并由 `finish` 根据 `strict` 决定最终布尔返回值。这样即便某个关键 JSON 缺失，也不会提前中止整个 ZIP 的校验。

**章节来源**
- [crates/cs2df/src/validate.rs:1-200](file://crates/cs2df/src/validate.rs#L1-L200)
- [crates/cs2df/src/main.rs:230-258](file://crates/cs2df/src/main.rs#L230-L258)

### 枚举模块 enums.rs

枚举模块承担三类桥接作用：

1. **协议字面量桥接**：将 Rust 枚举转换为 JSON 字段值，例如 `TeamKey` 映射为 `teamA`/`teamB`，`Side` 映射为 `t`/`ct`。
2. **多种来源归类桥接**：`GrenadeType` 可从武器名、投射物 class 名或库存物品名推断，便于上游不同信号源产生一致分类。
3. **事件语义归一桥接**：`BombEventKind` 描述下包、拆包、引爆等生命周期；`normalize_hitgroup`、`normalize_round_end_reason` 将游戏内各种拼写与代码值统一为标准标签。

#### GrenadeType

`GrenadeType` 是一个 `#[serde(rename_all = "lowercase")]` 枚举，包含闪光弹、烟雾弹、燃烧瓶、火焰榴弹、高爆榴弹与诱饵手雷。它对外暴露三个解析辅助：

- `from_weapon`：从 `smokegrenade`、`flashbang`、`hegrenade`、`molotov`、`incgrenade`、`decoy` 映射。
- `from_projectile_class`：从 `CSmokeGrenadeProjectile`、`CFlashbangProjectile`、`CHEGrenadeProjectile`、`CMolotovProjectile`、`CDecoyProjectile` 映射。
- `from_inventory_item`：从 `Smoke Grenade`、`Flashbang`、`High Explosive Grenade`、`Incendiary Grenade`、`Molotov`、`Decoy Grenade` 映射。

当任意来源无法识别时返回 `None`，由调用方决定丢弃还是降级，避免污染下游统计数据。

#### BombEventKind

`BombEventKind` 使用 snake_case 重命名，包含：

- `plant_begin`
- `plant_abort`
- `planted`
- `defuse_begin`
- `defuse_abort`
- `defused`
- `exploded`
- `dropped`
- `picked_up`

这些名称对应炸弹在 `bomb_events` 流水中的状态转换，为 `bombs.schema.json` 与 `packaging/build_bombs` 层提供稳定的事件词表。

#### 其他常用枚举与归一化函数

| 名称 | 用途 | 重要特征 |
|---|---|---|
| `TeamKey` | 队伍标识 | 提供 `opposite` 取反 |
| `Side` | T 或 CT | 提供 `opposite` 取反 |
| `EconomyType` | 经济回合分类 | pistol、eco、semi、force、full |
| `normalize_hitgroup` | 命中区域归一 | 把 head、chest、stomach、left_arm、right_arm、left_leg、right_leg、gear、neck、generic 等拼写统一到标准字符串 |
| `normalize_round_end_reason` | 回合结束原因归一 | 优先按数字代码映射，其次按文本键映射，最后回退为 time_ran_out |

这些类型共同构成解析层、事件层与输出层之间的数据类型契约，避免散落字符串硬编码导致的字段漂移。

**章节来源**
- [crates/cs2df/src/enums.rs:1-334](file://crates/cs2df/src/enums.rs#L1-L334)
- [crates/cs2df/src/parse.rs:1-100](file://crates/cs2df/src/parse.rs#L1-L100)

## 依赖关系分析

Rust crate 的依赖关系决定了模块间耦合程度。`cs2df` crate 直接引入 `parser` 作为演示解析后端，并依赖 `rayon` 以便未来进一步并发优化，同时依赖 `chrono`、`zip`、`jsonschema`、`anyhow`、`tempfile` 等基础设施。

```mermaid
graph LR
    Cs2df["cs2df"]
    Parser["parser"]
    Clap["clap"]
    Serde["serde 与 serde_json"]
    Zip["zip"]
    Flate["flate2"]
    JsonSchema["jsonschema"]
    Anyhow["anyhow"]
    Tempfile["tempfile"]
    Chrono["chrono"]
    AHash["ahash"]
    Sha2["sha2"]
    Hex["hex"]

    Cs2df --> Parser
    Cs2df --> Clap
    Cs2df --> Serde
    Cs2df --> Zip
    Cs2df --> Flate
    Cs2df --> JsonSchema
    Cs2df --> Anyhow
    Cs2df --> Tempfile
    Cs2df --> Chrono
    Cs2df --> AHash
    Cs2df --> Sha2
    Cs2df --> Hex
```

**图表来源**
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)

模块级依赖如下：

| 依赖方向 | 说明 |
|---|---|
| `main` → `batch`、`package`、`validate` | CLI 分派 |
| `batch` → `package` | 实际导出由 `package` 完成 |
| `package` → `merge`、`parse`、`streams`、`rounds`、`events`、`enums` | 解析、合并与多流构建 |
| `merge` → `parse` | 合并对象模型 |
| `parse` → `enums` | 解析阶段消费枚举 |
| `validate` → `enums` | 校验辅助常量与归一类型 |
| `package`、`batch` → `enums` | 打包名与输出契约 |

潜在风险点包括：

- `merge.rs` 显式列举所有需平移的 tick 字段，新增事件类型时需同步修改 `shift_part`。
- `validate.rs` 的 `REQUIRED_KEYS`、`OPTIONAL_KEYS` 与嵌入式 schema 列表需保持人工同步。
- `batch.rs` 的工作线程数默认逻辑为 `available_parallelism().min(4)`，在高核机器上有意限制并发以避免 I/O 过载。

**章节来源**
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/cs2df/src/merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)
- [crates/cs2df/src/validate.rs:1-120](file://crates/cs2df/src/validate.rs#L1-L120)
- [crates/cs2df/src/batch.rs:180-453](file://crates/cs2df/src/batch.rs#L180-L453)

## 性能考量

- **批量并发度**：默认线程数为逻辑 CPU 数与 4 的最小值，有助于在大核服务器上限制磁盘随机写并发。可通过 `--workers` 手动提高或降低。
- **失败短路**：`fail_fast` 在第一个任务失败后设置原子停止标志，空闲线程下次拉取任务前即退出，缩短长目录下的无效等待。
- **时间统计聚合**：`aggregate_timings` 只对成功项收集 `timings_seconds`，避免把失败任务拖慢平均计算。
- **合并阶段的内存布局**：`merge_raw` 先做两轮切片，再把第二个及以后的 `RawDemo` 迭代融合到首个对象中；大量事件 vector 的 retain 操作会在分段较多时增加内存驻留。对于极大分段文件，建议分批处理并关注峰值内存。
- **ZIP 校验 I/O**：`validate_zip` 一次性构建 ZIP 文件名集合，并在首次缺少 `manifest.json` 时尽早返回，避免无谓解析。
- **Schema 加载**：内嵌 schema 由编译期资源提供，避免了运行时从仓库相对路径查找文件的额外开销；使用 `--spec` 时则由文件系统读取，更适合 CI 中以固定版本覆盖校验规则。

[本节为通用性能指导，不直接分析具体源码行，因此不提供“章节来源”。]

## 故障排查指南

| 现象 | 常见原因 | 定位方式 |
|---|---|---|
| 批量导出报 “no .dem files found” | 目录为空或扩展名不是小写 `dem` | 检查 `group_demos_in_dir` 的文件扩展判断 |
| 输出 ZIP 名字重复 | 同目录下已有同名文件 | `commit_unique_zip` 会自动追加 `_fallback` 及数字后缀 |
| 某一项 panic 但未中断全部任务 | 工作线程内使用了 `catch_unwind` | 查看 `report.json` 中该项的 `error` 字段 |
| `--fail-fast` 未按预期停止 | 停止标志在队列消费前检查 | 确认失败任务已进入结果收集分支 |
| `--spec` 未生效 | 路径不存在或被提前报错 | `main.rs` 在调用 `validate_zip` 前先校验 spec 目录 |
| strict 模式下正常警告变成失败 | `--strict` 将 warning 转为 error | 查看校验输出中的警告详情 |
| 多段合并后仍有重复回合 | 边界 tick 未覆盖到新事件字段 | 核对 `merge.rs` 中的 `shift_part` 与 `round_freeze_ends` 裁剪逻辑 |
| 时间轴错位 | 某段 `tickrate` 不符合预期 | 确认 `GAP_SECONDS`、`max_tick` 与 `shift_part` 是否覆盖全部 tick 字段 |
| 校验报 unknown key | `manifest.files` 中出现非必填与非可选键 | 检查 `REQUIRED_KEYS` 与 `OPTIONAL_KEYS` |

**章节来源**
- [crates/cs2df/src/batch.rs:180-453](file://crates/cs2df/src/batch.rs#L180-L453)
- [crates/cs2df/src/merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)
- [crates/cs2df/src/validate.rs:1-200](file://crates/cs2df/src/validate.rs#L1-L200)
- [crates/cs2df/src/main.rs:200-258](file://crates/cs2df/src/main.rs#L200-L258)

## 结论

`batch.rs`、`merge.rs`、`validate.rs` 与 `enums.rs` 共同构成了 `cs2-demo-format` 数据出口的稳定支柱：

- 批量导出把用户输入、目录扫描、线程调度、命名策略和报告聚合整合成一个鲁棒的流水线。
- GOTV 合并通过 tick 平移、gap 预留、回合编号对齐与重复区间裁剪，把物理分段还原为统一逻辑时间线。
- ZIP 校验以内嵌 schema 为默认契约，同时开放 `--spec` 覆盖能力，并通过 `--strict` 精确控制警告严重性。
- 枚举模块把引擎侧、事件侧与协议侧的不同命名统一到稳定词表，降低跨层数据漂移概率。

贡献者在扩充分组、合并策略、校验规则或新流输出时，应优先保证以上四个组件间的字段契约、时间语义与错误传播保持一致。

[本节为总结内容，不直接分析具体源码行，因此不提供“章节来源”。]

## 附录：report.json 结构与样例

### 顶层字段结构

| 字段 | 类型 | 说明 |
|---|---|---|
| `createdAt` | string | 报告生成时间 |
| `total` | number | 逻辑 demo 总数 |
| `ok` | number | 成功项数 |
| `failed` | number | 失败项数 |
| `durationSeconds` | number | 整体耗时 |
| `demoBytes` | number | demo 总字节 |
| `zipBytes` | number | zip 总字节 |
| `demoMegabytesPerSecond` | number | demo 吞吐 |
| `zipMegabytesPerSecond` | number | zip 吞吐 |
| `compressionRatio` | number 或 null | 压缩后体积与源体积之比 |
| `timingsSeconds` | object | 成功项耗时聚合 |
| `items` | array | 每项明细 |

### 单项行结构

`BatchItemRow` 使用 camelCase 序列化，包含源 demo 路径、产出 zip 名、是否成功、错误消息、耗时、demo 体积、zip 体积、压缩等级以及分项耗时表。

### AggregateTimings 结构

`AggregateTimings` 提供：

- `count`：参与统计的成功项数；
- `total`：各阶段耗时合计；
- `average`：各阶段平均耗时。

### 样例 report.json

```json
{
  "createdAt": "2026-12-09T08:10:00+00:00",
  "total": 2,
  "ok": 2,
  "failed": 0,
  "durationSeconds": 8.421,
  "demoBytes": 524288000,
  "zipBytes": 62914560,
  "demoMegabytesPerSecond": 62.266,
  "zipMegabytesPerSecond": 7.472,
  "compressionRatio": 0.12,
  "timingsSeconds": {
    "count": 2,
    "total": {
      "first_pass": 1.204,
      "second_pass": 3.500,
      "build_package": 2.000
    },
    "average": {
      "first_pass": 0.602,
      "second_pass": 1.750,
      "build_package": 1.000
    }
  },
  "items": [
    {
      "demo": "/data/de_mirage_001.p1.dem",
      "zip": "2026-12-09_de_mirage_T-vs-CT_13-11.zip",
      "ok": true,
      "error": null,
      "durationSeconds": 4.100,
      "demoBytes": 262144000,
      "zipBytes": 31457280,
      "compress_level": 3,
      "timings_seconds": {
        "first_pass": 0.550,
        "second_pass": 2.100,
        "build_package": 1.050
      }
    },
    {
      "demo": "/data/de_nuke.p1.dem",
      "zip": "2026-12-09_de_nuke_T-vs-CT_8-9.zip",
      "ok": true,
      "error": null,
      "durationSeconds": 3.600,
      "demoBytes": 262144000,
      "zipBytes": 31457280,
      "compress_level": 3,
      "timings_seconds": {
        "first_pass": 0.654,
        "second_pass": 1.400,
        "build_package": 1.350
      }
    }
  ]
}
```

**章节来源**
- [crates/cs2df/src/batch.rs:85-453](file://crates/cs2df/src/batch.rs#L85-L453)