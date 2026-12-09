# GOTV 多段合并实现（第 4.7 节）

<cite>
**本文档引用的文件**
- [crates/cs2df/src/main.rs](file://crates/cs2df/src/main.rs)
- [crates/cs2df/src/package.rs](file://crates/cs2df/src/package.rs)
- [crates/cs2df/src/merge.rs](file://crates/cs2df/src/merge.rs)
- [crates/cs2df/src/parse.rs](file://crates/cs2df/src/parse.rs)
- [crates/cs2df/src/batch.rs](file://crates/cs2df/src/batch.rs)
- [README.zh-CN.md](file://README.zh-CN.md)
- [README.md](file://README.md)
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

本节说明 cs2df 如何将 HLTV/GOTV 分段录像合并为单份 v3 ZIP。GOTV 在较长或高分辨率比赛中可能把同一场比赛切分为多个连续片段；每个片段以 `-pN` 后缀编号，其中 `p1` 是主机视角片段，后续片段由其他服务器补录。cs2df 的导出命令同时接受这些片段路径，按 tick 时间线对齐、去重、偏移后，再统一进入回合、事件和流数据构建流程，最终写出单一 `manifest.json` + `rounds.json` + 各类事件与列式流的 ZIP 包。

这一实现的关键点包括：段名解析规则、逐段解析、tick 偏移对齐、重复事件过滤、窗口扩张边界处理，以及多段输入时在命令行打印「合并 N 段 → out.zip」提示的流程控制。

[无源码引用；本小节为总体背景说明]

## 项目结构

与多段合并直接相关的源文件集中在纯 Rust 参考导出器中：

| 文件 | 职责 |
|---|---|
| `main.rs` | CLI 参数解析、文件存在性校验、输出路径推导、多段合并提示信息，并调用打包入口 |
| `package.rs` | 暴露 `export_demo_merged_to_file`，内部依据片段数量选择单段解析或多段 `parse_and_merge` |
| `merge.rs` | 提供 `parse_and_merge` 和 `merge_raw`，负责解析全部段、tick 对齐、去重和结果合并 |
| `parse.rs` | 提供 `parse_demo` 和 `RawDemo` 数据结构，供每段分别解析 |
| `batch.rs` | 提供 `strip_part_suffix`，用于批量扫描和日志显示中的逻辑 stem 提取 |

```mermaid
graph TB
    Main["main.rs<br/>CLI 入口"] --> Package["package.rs<br/>导出入口"]
    Package --> Parser["parse.rs<br/>parse_demo 与 RawDemo"]
    Package --> Merger["merge.rs<br/>parse_and_merge 与 merge_raw"]
    Batch["batch.rs<br/>strip_part_suffix"] --> Main
    Batch --> Package
    Merger --> Parser
    Package --> Streams["rounds/events/streams<br/>包构建阶段"]
    Streams --> Output["out.zip"]
```

**图表来源**
- [main.rs:90-160](file://crates/cs2df/src/main.rs#L90-L160)
- [package.rs:100-185](file://crates/cs2df/src/package.rs#L100-L185)
- [merge.rs:201-254](file://crates/cs2df/src/merge.rs#L201-L254)
- [batch.rs:24-36](file://crates/cs2df/src/batch.rs#L24-L36)

**章节来源**
- [main.rs:1-200](file://crates/cs2df/src/main.rs#L1-L200)
- [package.rs:1-200](file://crates/cs2df/src/package.rs#L1-L200)
- [merge.rs:1-254](file://crates/cs2df/src/merge.rs#L1-L254)
- [parse.rs:1-200](file://crates/cs2df/src/parse.rs#L1-L200)
- [batch.rs:1-60](file://crates/cs2df/src/batch.rs#L1-L60)

## 核心组件

### 分段 demo 的背景

HLTV 记录的高清比赛通常体积较大，GOTV 会以连续片段方式录制。主机视角片段一般排在第一位，并以 `-p1` 命名；随后的记录片段依次使用 `-p2`、`-p3` 等后缀。这样做的目的是降低单文件写入压力、提高录制稳定性，也让不同机位的数据可以拼接。对消费者而言，这种编号不是语义上的回合划分，而是物理录像分割；因此工具需要恢复一个完整的时间线，而不是分别导出多个独立包。

文档快速开始示例明确展示了多段写法：把 `match-p1.dem` 和 `match-p2.dem` 一起传给 `cs2df export`，即可得到合并后的 v3 ZIP。中文说明也指出，tick 时间线会自动对齐，且 recording resume 附近产生的重复回合事件会被自动过滤。

**章节来源**
- [README.md:90-115](file://README.md#L90-L115)
- [README.zh-CN.md:88-113](file://README.zh-CN.md#L88-L113)

### 段号解析：`strip_part_suffix`

`strip_part_suffix(stem)` 返回两个值：逻辑基名和可选段号。其解析规则如下：

1. 从字符串末尾向前查找最后一次出现的子串 `-p`。
2. 如果找到该位置，取出 `-p` 之后的剩余部分作为后缀。
3. 后缀非空，并且全部为 ASCII 数字时，才视为有效段号。
4. 成功解析时返回基名字符串和 `Some(num)`。
5. 否则原样返回原始 `stem` 和 `None`。

该规则保证普通文件名不会被误判为分段；例如不含 `-p`、含 `-p` 但后面不是纯数字、或后缀为空时，函数都返回未修改的原始名称。批量导入路径会使用相同逻辑，把所有 `.dem` 文件按逻辑基名分组，并把带段号的项按数值排序后再交给导出流程。

需要注意两点：

- 只检查最后一个 `-p` 之后的字符是否为 ASCII 数字，不使用泛型 Unicode 数字判断。
- 段号通过 `u32` 解析；即使文件名中有前导零，也会按数值比较排序，但日志和分组仍使用这个数值。

```mermaid
flowchart TD
    Start["输入 stem"] --> Find["查找最后 -p 的位置"]
    Find --> Found{"是否找到 -p"}
    Found -->|否| NoPart["返回原始 stem<br/>None"]
    Found -->|是| Suffix["取 -p 之后后缀"]
    Suffix --> Empty{"后缀是否非空"}
    Empty -->|否| NoPart
    Empty -->|是| Ascii{"全部为 ASCII 数字？"}
    Ascii -->|否| NoPart
    Ascii -->|是| Parse["解析为 u32"]
    Parse --> Ok{"解析成功？"}
    Ok -->|是| ReturnBase["返回 (base, Some(num))"]
    Ok -->|否| NoPart
```

**图表来源**
- [batch.rs:24-36](file://crates/cs2df/src/batch.rs#L24-L36)

**章节来源**
- [batch.rs:24-36](file://crates/cs2df/src/batch.rs#L24-L36)
- [batch.rs:38-60](file://crates/cs2df/src/batch.rs#L38-L60)

### 合并主流程：`parse_and_merge` 与 `merge_raw`

`parse_and_merge(dem_paths, opts, progress)` 接收多段路径、解析选项和进度回调，然后：

1. 计算段落总数 `n`。
2. 按输入顺序逐段调用 `parse_demo`。
3. 每段独立解析为 `RawDemo`，并存入 `Vec<RawDemo>`。
4. 全部解析成功后调用 `merge_raw(parts)`。

进度回调会把 `[part i/n] stage` 映射到全局进度区间 `(i + frac) / n`，使每段的进度均匀分配。

`merge_raw` 的核心步骤如下：

1. 空输入返回错误。
2. 单段输入直接返回该段，避免多余移动。
3. 遍历各段，累计运行时偏移量 `running`。
4. 对每一段执行 `shift_part`，用 `running` 修正时间轴。
5. 用 `max_tick` 计算当前段已覆盖的最大 tick。
6. 用当前段 tickrate 乘以 GAP_SECONDS 作为安全间隙，更新下一段的起始运行时间。
7. 对第二段及之后进行回合前缀裁剪。
8. 将后续段的所有事件行、采样、经济数据和 tick 列表追加到首个结果中。
9. 用 `BTreeSet<i64>` 对 `replay_ticks` 和 `freeze_ticks` 做 tick 级去重。
10. 返回统一的 `RawDemo`。

```mermaid
flowchart TD
    Start(["parse_and_merge 入口"]) --> CheckPaths{"是否有多个路径"}
    CheckPaths -->|是| LoopParse["逐段调用 parse_demo"]
    LoopParse --> PushParts["累积 RawDemo 列表"]
    PushParts --> CallMerge["调用 merge_raw"]
    CheckPaths -->|否| SinglePath["按单段流程处理"]
    CallMerge --> EmptyCheck{"parts 是否为空"}
    EmptyCheck -->|是| Error["返回 no parts 错误"]
    EmptyCheck -->|否| OneCheck{"是否只有一段"}
    OneCheck -->|是| ReturnOne["直接返回该段"]
    OneCheck -->|否| OffsetLoop["按顺序累加 running 偏移并 shift_part"]
    OffsetLoop --> TrimLoop["对 i > 0 的段裁剪历史回合"]
    TrimLoop --> MergeExtend["将所有事件追加到 merged"]
    MergeExtend --> DedupTicks["replay_ticks 与 freeze_ticks 去重"]
    DedupTicks --> ReturnMerged(["返回合并结果"])
```

**图表来源**
- [merge.rs:201-254](file://crates/cs2df/src/merge.rs#L201-L254)
- [merge.rs:115-200](file://crates/cs2df/src/merge.rs#L115-L200)

**章节来源**
- [merge.rs:115-200](file://crates/cs2df/src/merge.rs#L115-L200)
- [merge.rs:201-254](file://crates/cs2df/src/merge.rs#L201-L254)

### 关键数据类型：`RawDemo`

`RawDemo` 是单段 demo 的中间产物，也是多段合并的目标载体。它保存头信息、tickrate、玩家信息、回合标记、死亡、受伤、火焰、致盲、炸弹事件、手雷爆炸与投掷、烟雾与燃烧结束、武器使用时间窗、回放列数据、决斗列数据、冻结 tick、回合侧采样和经济快照。

多段合并时，除 tick 序列外，多数集合被整体追加；重复 tick 只影响 `replay_ticks` 和 `freeze_ticks` 这类离散时间基准。

```mermaid
classDiagram
    class RawDemo {
        +timings BTreeMap~String,f64~
        +header HashMap~String,String~
        +tickrate i64
        +sample_rate i64
        +match_start_tick i64
        +team_a_name Option~String~
        +team_b_name Option~String~
        +player_info Vec~PlayerInfoRow~
        +round_starts Vec~RoundMarkerRow~
        +round_freeze_ends Vec~RoundMarkerRow~
        +round_ends Vec~RoundMarkerRow~
        +deaths Vec~DeathRawRow~
        +hurts Vec~HurtRawRow~
        +fires Vec~FireRawRow~
        +blinds Vec~BlindRawRow~
        +bomb_events Vec~BombRawEvent~
        +grenade_detonations Vec~GrenadeDetonationRaw~
        +inferno_expires Vec~GrenadeExpireRaw~
        +smoke_expires Vec~GrenadeExpireRaw~
        +grenade_throws Vec~GrenadeThrowRaw~
        +grenade_trajectories Vec~GrenadeTrajectoryRaw~
        +inferno_fires Vec~InfernoFireRaw~
        +weapon_spans Vec~WeaponSpanRaw~
        +replay_cols ReplayColumns
        +replay_ticks Vec~i64~
        +duel_cols DuelColumns
        +duel_windows Vec~Tuple~
        +round_side_samples Vec~SideSampleRow~
        +economy_raw Vec~EconomyRawRow~
        +freeze_ticks Vec~i64~
    }
```

**图表来源**
- [parse.rs:61-100](file://crates/cs2df/src/parse.rs#L61-L100)

**章节来源**
- [parse.rs:61-100](file://crates/cs2df/src/parse.rs#L61-L100)

## 架构总览

多段合并的控制流从 CLI 出发，先完成基础校验，再根据段落数量选择单段解析或 `parse_and_merge`，最后统一进入包构建阶段。

```mermaid
sequenceDiagram
    participant User as "用户"
    participant Cli as "main.rs CLI"
    participant Pkg as "package.rs"
    participant Merge as "merge.rs"
    participant Pars as "parse.rs"
    participant Build as "build_package_streaming"
    participant Out as "out.zip"

    User->>Cli: "cs2df export match-p1.dem match-p2.dem"
    Cli->>Cli: "校验文件存在、样本率与压缩级别"
    Cli->>Cli: "打印合并 N 段 → out.zip"
    Cli->>Pkg: "export_demo_merged_to_file"
    Pkg->>Pkg: "计算 demo hash"
    Pkg->>Merge: "dem_paths.len() > 1 时调用 parse_and_merge"
    Merge->>Pars: "逐段 parse_demo"
    Pars-->>Merge: "RawDemo 列表"
    Merge->>Merge: "tick 对齐与去重"
    Merge-->>Pkg: "单个 RawDemo"
    Pkg->>Build: "统一构建 rounds / events / streams"
    Build->>Out: "写入 ZIP"
```

**图表来源**
- [main.rs:90-160](file://crates/cs2df/src/main.rs#L90-L160)
- [package.rs:100-185](file://crates/cs2df/src/package.rs#L100-L185)
- [merge.rs:201-254](file://crates/cs2df/src/merge.rs#L201-L254)

**章节来源**
- [main.rs:90-160](file://crates/cs2df/src/main.rs#L90-L160)
- [package.rs:100-185](file://crates/cs2df/src/package.rs#L100-L185)
- [merge.rs:201-254](file://crates/cs2df/src/merge.rs#L201-L254)

## 详细组件分析

### CLI 多段触发点与输出路径推导

`Commands::Export` 的 `demo` 字段接受多个 `.dem` 路径，并在循环中对每个路径执行存在性检查。若任一文件不存在，则打印 `ERROR: demo not found:` 并返回退出码 1。随后对样本率和压缩级别做边界校验。

默认输出 ZIP 路径基于第一个 `.dem` 的文件名茎推导，并先用 `strip_part_suffix(first_stem)` 去除段号后缀，使 `match-p1.dem` 生成 `match.zip`，而不是 `match-p1.zip`。当 `demo.len() > 1` 时，命令会先打印类似 `合并 N 段 → out.zip` 的信息，再调用 `export_demo_merged_to_file`。

```mermaid
flowchart TD
    Entry["进入 Export 分支"] --> Exists["逐个检查 .dem 是否存在"]
    Exists --> ExistsOk{"全部存在？"}
    ExistsOk -->|否| ExitErr["打印错误并返回失败退出码"]
    ExistsOk -->|是| Validate["校验 sample_rate 与 compress_level"]
    Validate --> Stem["取第一个 .dem 文件名茎"]
    Stem --> Strip["strip_part_suffix 推导 default_stem"]
    Strip --> Print{"是否多于一段"}
    Print -->|是| Notice["打印 合并 N 段 → out.zip"]
    Print -->|否| SkipNotice["跳过合并提示"]
    Notice --> CallPack["调用 export_demo_merged_to_file"]
    SkipNotice --> CallPack
    CallPack --> Result{"打包是否成功"}
    Result -->|是| Size["打印字节数与耗时"]
    Result -->|否| Fail["打印错误并返回失败退出码"]
```

**图表来源**
- [main.rs:90-160](file://crates/cs2df/src/main.rs#L90-L160)
- [batch.rs:24-36](file://crates/cs2df/src/batch.rs#L24-L36)

**章节来源**
- [main.rs:90-160](file://crates/cs2df/src/main.rs#L90-L160)
- [batch.rs:24-36](file://crates/cs2df/src/batch.rs#L24-L36)

### 单段与多段分流

`package.rs` 的 `export_demo_merged_with_target` 先根据段落长度选择解析路径：

- 单段：直接调用 `parse_demo`。
- 多段：调用 `merge.rs` 提供的 `parse_and_merge`。

两种路径最终都返回 `RawDemo`，再由 `build_package_streaming` 统一生成 `match.json`、`players.json`、`rounds.json`、事件 JSON 和可选的 `shots.json`、`replay.json`、`duels.json`。多段模式的演示文件哈希还会把所有段落文件的十六进制摘要连接后再次求 SHA-256，便于在多段场景下唯一标识整场比赛。

**章节来源**
- [package.rs:100-185](file://crates/cs2df/src/package.rs#L100-L185)

### tick 对齐与时间偏移

`merge_raw` 使用一个递增变量 `running` 表示下一个片段相对于起始时间轴的偏移。对于第 `i` 个片段，偏移量等于前面所有片段的 `max_tick` 加上 `tickrate * GAP_SECONDS`。GAP_SECONDS 常量为 8 秒，作用是为相邻分段的回放或状态重建留下缓冲空间。

`max_tick` 综合了回合结束、回合冻结结束、手雷投掷及其销毁 tick、replay tick、freeze tick、武器与决斗列数据等，取最大值。这意味着时间窗口不会仅由最早可见事件决定，也不会被某条孤立的早期事件压缩。

`shift_part` 对所有含 tick 字段的事件结构执行加法偏移。若待偏移值为 0，则不修改；若大于 0，则统一加上 `off`。武器跨度、手雷轨迹、燃烧体起止时间、回合侧采样和经济快照也会被同步偏移。回放列和决斗列通过各自的 tick 移动方法进行处理。

这种设计的优点是在保留各段独立 tick 的同时，构造出一个单调递增的全局时间轴。缺点是多段之间的时间范围可能被安全间隙拉宽，从而在下游产生额外的空帧或更长的回放区间。

```mermaid
flowchart LR
    Part1["第 1 段<br/>startTick = 0"] --> Max1["计算 max_tick"]
    Max1 --> Gap["增加 tickrate × 8 秒间隙"]
    Gap --> Running2["running = max_tick + 安全间隙"]
    Running2 --> Shift2["第 2 段所有 tick += running"]
    Shift2 --> Max2["第 2 段新的最大 tick"]
    Max2 --> End(["最终全局窗口覆盖两段之和与间隙"])
```

**图表来源**
- [merge.rs:12-37](file://crates/cs2df/src/merge.rs#L12-L37)
- [merge.rs:38-50](file://crates/cs2df/src/merge.rs#L38-L50)
- [merge.rs:51-115](file://crates/cs2df/src/merge.rs#L51-L115)

**章节来源**
- [merge.rs:12-50](file://crates/cs2df/src/merge.rs#L12-L50)
- [merge.rs:51-115](file://crates/cs2df/src/merge.rs#L51-L115)

### 重复事件与回放 tick 去重

`merge_raw` 的幂等判定主要作用于两类离散 tick 序列：

- `replay_ticks`
- `freeze_ticks`

这两个集合使用 `BTreeSet<i64>` 初始化为第一段内容，随后对其他段的 tick 追加进集合同时完成去重。由于 `BTreeSet` 保持有序，写入后可以重新收集为递增数组。

事件行本身采用的是简单追加策略：死亡、受伤、火焰、致盲、炸弹、手雷投掷、手雷爆炸、烟雾与燃烧结束、武器跨度、回合侧采样和经济快照都会直接 `extend`。因此，如果两条分段在同一个全局 tick、同一 `playerIndex`、同一事件类型上产生重复记录，它们会同时出现在合并结果中。消费端若要严格去重，应在读取 `rounds.json` 与事件表后进行二次过滤；该合并实现并未在每个 event 行层面建立键索引。

这与 README 中“重复回合事件从 recording resume 处被自动过滤”的描述略有差异：README 侧重业务流程效果，实际代码中的严格幂等判定集中在 `replay_ticks` 和 `freeze_ticks` 上，而大多数 event 行仍允许增量追加，再由后续批次阶段的筛选规则限制重复输出。

```mermaid
flowchart TD
    Init["用第一段初始化 replay_ticks<br/>freeze_ticks 集合"] --> ForEach["遍历后续段落"]
    ForEach --> ExtendEvents["追加所有事件行"]
    ExtendEvents --> InsertTicks["向集合插入 replay tick<br/>与 freeze tick"]
    InsertTicks --> Next{"还有段落？"}
    Next -->|是| ForEach
    Next -->|否| Collect["从 BTreeSet 收集有序 tick 数组"]
    Collect --> Done(["返回合并结果"])
```

**图表来源**
- [merge.rs:115-200](file://crates/cs2df/src/merge.rs#L115-L200)
- [merge.rs:201-254](file://crates/cs2df/src/merge.rs#L201-L254)

**章节来源**
- [merge.rs:115-200](file://crates/cs2df/src/merge.rs#L115-L200)

### 回合裁剪与窗口扩张边界

对索引大于 0 的段落，`merge_raw` 会用 `prev_max` 裁剪历史回合数据。`prev_max` 由之前段落中 `round_of(total_rounds_played, is_end)` 的最大值维护。

`round_of` 的行为是：

- 若 `is_end` 为真，直接返回 `total_rounds_played`。
- 否则返回 `total_rounds_played + 1`。

这种差异对应“已结束回合”与“即将开始的回合”边界定义，使回合起止能够跨越同一回合的开始、冻结结束与结束三个时间点。

`prev_max` 更新发生在第二轮迭代中：每段内先从已结束的回合中更新 `prev_max`，再对 `round_ends`、`round_starts`、`round_freeze_ends` 按 `round_of(...) > prev_max` 做 `retain`。接着，计算下一段首个有效冻结结束 tick，并用它裁剪该段中更早的死亡、受伤、火焰、致盲、炸弹、手雷等事件。这样做可避免把已经属于前一回合末尾的内容复制到下一段开头。

由于相邻段落之间插入了 8 秒安全间隙，最终输出包的 tick 窗口通常会比两端实际事件跨度更大。这个窗口扩张会影响回放流长度、计时统计、ZIP 体积与下游可视化区间。调试时应优先核对 `rounds.json` 的首尾 tick 与 `replay.json` 总长度。

**章节来源**
- [merge.rs:12-37](file://crate/s/cs2df/src/merge.rs#L12-L37)
- [merge.rs:51-115](file://crates/cs2df/src/merge.rs#L51-L115)
- [merge.rs:115-200](file://crates/cs2df/src/merge.rs#L115-L200)

### 合并完成后统一构建 rounds、events 与 streams

无论输入是一段还是多段，`export_demo_merged_with_target` 都会返回单一的 `RawDemo`，然后进入 `build_package_streaming`。此时 `rounds`、`events` 和 `streams` 的构建不再感知原始段落数量：

- `rounds.json` 来自 `rounds` 模块的回合构建。
- `kills`、`damages`、`blinds`、`bombs`、`grenades`、`clutches` 等事件来自 `events` 模块。
- `shots.json`、`replay.json`、`duels.json` 来自 `streams` 模块。
- 元数据包括 schema 版本、导出器版本、解析器版本、地图名、tickrate 和时间戳。

多段的主要影响在合并阶段已经结束：tick 已被对齐、安全间隙已被加入、历史回合已被裁剪、回放和冻结 tick 已去重。此后构建阶段把合并结果当作一份完整的 demo 处理。

**章节来源**
- [package.rs:160-200](file://crates/cs2df/src/package.rs#L160-L200)
- [parse.rs:61-100](file://crates/cs2df/src/parse.rs#L61-L100)

### 返回值语义

| 函数 | 成功返回值 | 失败原因 |
|---|---|---|
| `strip_part_suffix` | `(逻辑基名, 可选段号)` | 无；始终返回二元组，段号缺失时用 `None` 表示 |
| `parse_and_merge` | 单个 `RawDemo` | 任一段 `parse_demo` 失败；内部转发底层 `anyhow::Result` |
| `merge_raw` | 单个 `RawDemo` | `parts.is_empty()` 时报错；多段时逐步推进不会因空段提前失败 |
| `export_demo_merged_to_file` | `(输出字节数, MatchMeta)` | 文件持久化失败、SHA-256 失败、包构建失败 |
| `export_demo_merged_with_target` | `(字节数, PathBuf, MatchMeta)` | 解析、构建或 commit 失败 |

CLI 层将 `export_demo_merged_to_file` 的 `Err` 转换为标准错误输出与退出码 1；成功时还会打印输出文件大小与总耗时。

**章节来源**
- [merge.rs:115-254](file://crates/cs2df/src/merge.rs#L115-L254)
- [package.rs:100-200](file://crates/cs2df/src/package.rs#L100-L200)
- [main.rs:90-160](file://crates/cs2df/src/main.rs#L90-L160)

## 依赖关系分析

```mermaid
graph LR
    MainRs["main.rs"] --> PkgRs["package.rs"]
    MainRs --> BatchRs["batch.rs"]
    PkgRs --> MergeRs["merge.rs"]
    PkgRs --> ParseRs["parse.rs"]
    PkgRs --> Rounds["rounds 模块"]
    PkgRs --> Events["events 模块"]
    PkgRs --> Streams["streams 模块"]
    MergeRs --> ParseRs
    MergeRs --> EventsMod["events::round_f64"]
    ParseRs --> Demoparser["demoparser 库"]
```

**图表来源**
- [main.rs:1-20](file://crates/cs2df/src/main.rs#L1-L20)
- [package.rs:1-40](file://crates/cs2df/src/package.rs#L1-L40)
- [merge.rs:1-10](file://crates/cs2df/src/merge.rs#L1-L10)
- [parse.rs:1-40](file://crates/cs2df/src/parse.rs#L1-L40)

主要外部依赖包括 clap CLI 参数解析、serde 序列化、zip 输出、memmap2 内存映射、anyhow 错误传播、ahash 哈希表和 rayon 并行支持。多段合并本身串行解析各段，因此 `rayon` 主要用于批量导出或更高层并发任务，而非当前 `parse_and_merge` 内的单场比赛解析。

**章节来源**
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)

## 性能考量

多段合并的性能瓶颈主要来自三部分：

1. **解析次数随段落数线性增长。** `parse_and_merge` 对每个 `.dem` 调用一次 `parse_demo`。若输入为 `N` 段，则会执行 `N` 次完整 demo 解析。
2. **内存占用随段落数线性增长。** 所有段都被保存在 `Vec<RawDemo>` 中，直到 `merge_raw` 开始把后续段事件追加进首个 `merged`。中间峰值约为 N 份 `RawDemo`；完成合并后只有合并结果保留在包构建阶段。
3. **重复 tick 去重使用 `BTreeSet`。** 插入复杂度接近 O(log M)，其中 M 是已有 tick 数量；最终排序输出为线性收集。相比哈希集合，它保留了时间顺序，但对极大回放 tick 集合仍存在额外内存分配。

时间复杂度方面：

| 阶段 | 行为 | 近似复杂度 |
|---|---|---|
| `parse_and_merge` | 逐段解析 | O(N) 次解析 |
| `merge_raw` 偏移 | 对每段各事件行执行 `shift_tick` | O(各事件行数 × N) |
| 回合裁剪 | `retain` 多轮过滤 | O(回合与事件行数 × N) |
| 追加与去重 | `extend` + `BTreeSet::insert` | O(M log M) |
| 输出构建 | `build_package_streaming` | 与最终包大小相关 |

空间复杂度方面：

- 中间状态：`Vec<RawDemo>` 持有 N 份完整解析结果。
- 合并目标：单个 `RawDemo`。
- Tick 去重：最多占用全部重复 tick 的去重集合。
- 最终 ZIP：取决于玩家数量、回合数量和列式流密度，尤其是 `replay.json` 和 `duels.json`。

优化建议：

- 对超大 N 分批提交，或在应用层对单场比赛分段上限做输入检查。
- 若下游只关心少数事件类型，可评估只解析必要属性的解析配置，减少 `RawDemo` 内存。
- 关注 `replay_ticks` 和 `freeze_ticks` 的基数；大量重复 tick 会使 `BTreeSet` 增长明显。
- 对导出吞吐要求较高的场景，优先验证 `compress_level` 与 `sample_rate`，因为这两个参数直接影响最终 ZIP 大小与流数据量。

[无具体源码引用；本小节为通用性能讨论]

## 故障排查指南

### 段号未按序排列

如果传入的顺序不符合 `-p1`、`-p2`、`-p3` 的时间顺序，`parse_and_merge` 会按输入顺序处理，而不是按文件名排序。虽然 `strip_part_suffix` 只识别 `-p` 后全为 ASCII 数字的段号，但它不参与 `parse_and_merge` 的顺序决策。

排查方式：

1. 确认实际传入顺序符合游戏回放时间顺序。
2. 如果用 `batch` 导入，注意它会按数值排序；若文件名带有额外后缀或包含非 ASCII 数字，`strip_part_suffix` 会退回返回 `None`，此时所有无段号文件都会被归入 `group_demos_in_dir` 的数字为 0 的组，并依靠后续 `sort_by` 保证稳定性。
3. 合并结果中的全局 tick 可能异常增大，应检查首尾片段是否正确连接。

**章节来源**
- [batch.rs:24-60](file://crates/cs2df/src/batch.rs#L24-L60)
- [merge.rs:201-254](file://crates/cs2df/src/merge.rs#L201-L254)

### 段间 tick 空洞

8 秒安全间隙会导致两段之间出现没有真实事件的时间窗口。这是设计行为，但不是“空洞故障”，除非下游把它解释为比赛暂停或系统丢失 tick。

排查方式：

1. 查看 `rounds.json` 的 tick 范围。
2. 查看 `replay.json` 的长度是否与两端实际事件间隔匹配。
3. 若某段 `tickrate` 为 0，合并实现会用固定 64 作为安全间隙基数；这可能导致跨平台或特殊 demo 下的间隙估算偏差。
4. 若相邻分段本身不应留白，应考虑上游录制是否产生不必要停顿，或者检查 demo 头部 tickrate 是否不可信。

**章节来源**
- [merge.rs:6-9](file://crates/cs2df/src/merge.rs#L6-L9)
- [merge.rs:51-115](file://crates/cs2df/src/merge.rs#L51-L115)

### 合并后事件计数异常

合并后事件计数的异常可能由以下因素造成：

- 某些事件行采用直接追加，未在 tick、playerIndex 或事件类型上做行级去重。
- 重复回放 tick 已被 `BTreeSet` 去重，但死亡、受伤、火焰、致盲、炸弹、手雷、经济学样本等事件行未被同样约束。
- 裁剪逻辑只剔除早于下一段首个有效冻结结束的 tick，并不阻止两个片段对同一回合边界的共同覆盖。
- 回合编号来源于 `total_rounds_played` 和 `is_end`；如果某个 demo 头部记录不完整，`round_of` 的结果可能无法准确定位裁剪边界。

排查步骤：

1. 先确认 `rounds.json` 的回合数是否符合预期。
2. 对比单段导出与多段导出的事件行数量，锁定新增条目集中发生在哪些回合。
3. 检查失败或异常 demo 的 tickrate、`match_start_tick` 和 player info。
4. 若怀疑 `rfind("-p")` 被误用，确认文件名中没有包含 `-p` 的数字后缀以外的混合符号；否则解析会退回到原 stem，批量分组仍可工作，但合并逻辑不受文件名后缀影响。

**章节来源**
- [merge.rs:115-200](file://crates/cs2df/src/merge.rs#L115-L200)
- [batch.rs:24-36](file://crates/cs2df/src/batch.rs#L24-L36)

### 文件找不到与参数非法

- 任意 `.dem` 不存在时，CLI 打印 `ERROR: demo not found:` 并退出码 1。
- `--sample-rate` 小于 1 时打印 `ERROR: --sample-rate must be >= 1`。
- `--compress-level` 大于 9 时打印 `ERROR: --compress-level must be between 0 and 9`。
- `merge_raw` 收到空列表时返回 `merge_raw: no parts`。
- 任何 `parse_demo` 失败会通过 anyhow 携带底层错误向上抛出，最终在主流程中被格式化输出。

**章节来源**
- [main.rs:90-160](file://crates/cs2df/src/main.rs#L90-L160)
- [package.rs:100-120](file://crates/cs2df/src/package.rs#L100-L120)
- [merge.rs:115-123](file://crates/cs2df/src/merge.rs#L115-L123)

## 结论

cs2df 的多段合并实现以清晰的分层设计把 GOTV 分段问题收敛为一条可控时间线：CLI 负责输入提示与基础校验；`package.rs` 决定是否进入 `parse_and_merge`；`merge.rs` 负责逐段解析、tick 偏移、回合裁剪和离散 tick 去重；最终统一交给 rounds、events 与 streams 构建出单一 v3 ZIP。

这一实现的优点是接口简洁、边界语义明确：`-p` 段号解析具有最小假设，时间轴通过 `max_tick + tickrate × 8 秒` 保守扩张，回看 tick 通过平衡树去重并保持有序。缺点是事件行未实现 tick × player × event 级别的幂等过滤器，且多段内存与解析代价随段落数线性增长。使用者应特别留意段序、tick 空洞、tickrate 可信度与事件计数一致性，并结合 `rounds.json`、`replay.json` 与包级校验工具共同验证最终结果。

[无具体源码引用；本小节为总结性结论]