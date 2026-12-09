# GOTV 多段合并（merge.rs）

<cite>
**本文档引用的文件**
- [merge.rs](file://crates/cs2df/src/merge.rs)
- [parse.rs](file://crates/cs2df/src/parse.rs)
- [events.rs](file://crates/cs2df/src/events.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [package.rs](file://crates/cs2df/src/package.rs)
- [main.rs](file://crates/cs2df/src/main.rs)
- [lib.rs](file://crates/cs2df/src/lib.rs)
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

HLTV/GOTV 采集端会为同一场比赛的不同队伍分别录制一份 `.dem` 分片，例如 `match-p1.dem`、`match-p2.dem`。这些分片的最大特征是：每个分片只记录自己这一视角的 tick 时间线，其 `tick` 字段相对于"本场全局时间零点"是**不一致**的——第 N 回合在 p1 里可能从 tick=0 开始，而在 p2 中该回合却可能出现在更后面的偏移位置。如果直接把这些分片逐段导出为 v3 ZIP，就会产生三个典型问题：

- **回合重复**：p1 末尾的回合与 p2 开头的同一回合同时进入输出表；
- **tick 起始偏移错乱**：p2 的帧被当作绝对时间为 0 的起点，导致跨段事件顺序颠倒；
- **回合编号错乱**：`total_rounds_played` 在各分片中各自递增，合并后没有归一化。

`crates/cs2df/src/merge.rs` 正是为解决上述问题而存在：它把若干 `RawDemo` 分片拼接为**单一、时间轴对齐、回合编号无重复**的 `RawDemo`，供上层 `package.rs` 再包装成 v3 ZIP。

**Section sources**
- [merge.rs:1-200](file://crates/cs2df/src/merge.rs#L1-L200)
- [package.rs:160-190](file://crates/cs2df/src/package.rs#L160-L190)

## 项目结构

`merge.rs` 位于 `cs2df` crate 内部，通过 `lib.rs` 的模块声明对外暴露。它与 `parse.rs`（解析层）、`events.rs`（数值舍入工具）、`rounds.rs`（回合模型）、`package.rs`（打包流程）以及 `main.rs`（CLI）共同构成完整链路。

```mermaid
graph TB
    subgraph "CS2DF Crate"
        main["main.rs<br/>CLI 入口"]
        package["package.rs<br/>export_demo_merged_*"]
        merge["merge.rs<br/>merge_raw / parse_and_merge"]
        parse["parse.rs<br/>parse_demo / RawDemo"]
        events["events.rs<br/>round_f64"]
        rounds["rounds.rs<br/>RoundMarkerRow"]
    end

    main --> package
    package --> merge
    package --> parse
    merge --> parse
    merge --> events
    parse --> rounds
```

**Diagram sources**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [package.rs:20](file://crates/cs2df/src/package.rs#L20)
- [merge.rs:1-8](file://crates/cs2df/src/merge.rs#L1-L8)

**Section sources**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [package.rs:1-30](file://crates/cs2df/src/package.rs#L1-L30)
- [merge.rs:1-8](file://crates/cs2df/src/merge.rs#L1-L8)

## 核心组件

`merge.rs` 对外暴露两个公共函数，以及若干私有辅助函数：

| 名称 | 可见性 | 作用 |
| --- | --- | --- |
| `merge_raw` | `pub` | 接收已解析的 `RawDemo` 片段向量，执行对齐、裁剪与合并，返回单个 `RawDemo` |
| `parse_and_merge` | `pub` | CLI 侧接口：逐个调用 `parse_demo` 得到 `Vec<RawDemo>`，再交给 `merge_raw` |
| `max_tick` | private | 扫描一个 `RawDemo` 的所有列，取其时间线最大值，用于计算下一段的偏移 |
| `shift_tick` | private | 对 `t > 0` 的时间戳施加偏移，避免移动绝对时间为 0 的起始帧 |
| `shift_part` | private | 对一个 `RawDemo` 的全部时间列整体平移 `off` |
| `round_of` | private | 按 `is_end` 语义把 `total_rounds_played` 转为"全局回合序号" |

`RawDemo` 结构体定义在 `parse.rs`，包含时间相关的列（`replay_ticks`、`freeze_ticks`、`duel_windows`、各类事件行的 `tick`/`start_tick`/`end_tick`、`economy_raw.tick` 等）和 `timings` 累计字典。

**Section sources**
- [merge.rs:9-200](file://crates/cs2df/src/merge.rs#L9-L200)
- [parse.rs:56-92](file://crates/cs2df/src/parse.rs#L56-L92)

## 架构总览

下图展示了一次 `cs2df export match-p1.dem match-p2.dem` 命令如何落到 `RawDemo`。

```mermaid
sequenceDiagram
    participant User as "用户 CLI"
    participant Main as "main.rs"
    participant Package as "package.rs"
    participant Merge as "merge.rs"
    participant Parse as "parse.rs"

    User->>Main: cs2df export match-p1.dem match-p2.dem
    Main->>Package: export_demo_merged_to_file(dem_paths, out_zip, opts, progress)
    Package->>Package: build ParseOptions (sample_rate, research, windows)
    Package->>Merge: parse_and_merge(dem_paths, &opts, progress)
    loop 对每个分片 path
        Merge->>Parse: parse_demo(path, &opts, Some(cb))
        Parse-->>Merge: RawDemo{tickrate, round_*, event rows, timings}
    end
    Merge->>Merge: merge_raw(parts)
    Merge-->>Package: RawDemo(merged)
    Package->>Package: build_package_streaming(&raw, ...)
    Package-->>User: v3 ZIP 压缩包
```

**Diagram sources**
- [main.rs:166](file://crates/cs2df/src/main.rs#L166)
- [package.rs:160-190](file://crates/cs2df/src/package.rs#L160-L190)
- [merge.rs:230-254](file://crates/cs2df/src/merge.rs#L230-L254)

**Section sources**
- [merge.rs:230-254](file://crates/cs2df/src/merge.rs#L230-L254)
- [package.rs:160-190](file://crates/cs2df/src/package.rs#L160-L190)

## 详细组件分析

### `parse_and_merge`：公共入口

该函数的职责是"先解析，后合并"。它的行为如下：

1. 遍历输入的 `dem_paths` 切片，按索引 `i` 构造进度回调 `cb`，回调中的百分比按 `(i + frac) / n` 平滑分布到整个区间；
2. 依次调用 `parse_demo` 得到每个分片的 `RawDemo`，放入 `parts`；
3. 调用 `merge_raw(parts)` 并透传结果。

需要注意，当分片数量为 0 时，本函数**不会报错**，而是把空向量交给 `merge_raw`，由后者抛出 `"merge_raw: no parts"`。

**Section sources**
- [merge.rs:230-254](file://crates/cs2df/src/merge.rs#L230-L254)

### `merge_raw`：三段式流水线

`merge_raw` 是整个模块的核心，其内部可划分为三个阶段：

#### 阶段一：分段偏移计算（`shift_part` + `running` 累加）

对于非空且元素数大于 1 的分片集合，函数从 `running = 0` 开始，对每个分片：

- 用 `shift_part(part, running)` 把所有时间列整体平移 `running` 个 tick；
- 取 `tr = if part.tickrate > 0 { part.tickrate } else { 64 }`，即 `tickrate` 为 0 时使用 64 作为回退值；
- 更新 `running = max_tick(part) + tr * GAP_SECONDS`，其中 `GAP_SECONDS` 是常量 8。

`GAP_SECONDS = 8` 的意义：它为相邻两段之间留出 8 秒的"安全间隙"，防止前一段末尾的 Grenade 爆炸、烟雾残留等长尾事件误入下一段的时间窗。注意这里的 tick 计数是以**当前段自己的 tickrate** 为准，因此多段混用不同 tickrate 时会按各自的节奏累加。

#### 阶段二：重复回合裁剪（`prev_max` + `retain`）

第二个阶段以 `prev_max = 0` 初始，遍历所有分片：

- 仅对 `idx > 0` 的段执行裁剪；
- 对 `round_ends`、`round_starts`、`round_freeze_ends` 三张表分别做 `retain`，保留条件为 `round_of(r.total_rounds_played, is_end) > prev_max`；
- 计算 `trim_before`：从本段的 `round_freeze_ends` 中取所有 `tick > 0` 的行，取其最小 tick；若 `trim_before > 0`，则对以下全部列做同样的裁剪：`deaths`、`hurts`、`fires`、`blinds`、`bomb_events`、`grenade_detonations`、`inferno_expires`、`smoke_expires`、`grenade_throws`、`grenade_trajectories`、`inferno_fires`、`weapon_spans`、`round_side_samples`、`economy_raw`；
- 随后基于 `round_ends` 更新 `prev_max`，传给下一段。

这一段的关键在于：`round_of(total_rounds_played, true)` 直接返回 `total_rounds_played`（用于 `round_ends`），而 `round_of(total_rounds_played, false)` 返回 `total_rounds_played + 1`（用于 `round_starts` 与 `round_freeze_ends`）。这一 +1 的设计使"回合开始"和"回合冻结结束"能排在对应编号行之后，从而在相邻分片间正确衔接。

#### 阶段三：累积合并

最终阶段取出第一个 `RawDemo` 作为 `merged` 基座，然后用 `BTreeSet` 去重收集 `replay_ticks` 与 `freeze_ticks`，再对后续每个分片：

- 对 `timings` 按 key 做加法，并用 `round_f64(..., 3)` 统一精度为 3 位小数；
- 对所有列表型列使用 `extend`/`extend_from` 追加；
- 最后把 `BTreeSet` 重新收集回 `Vec` 赋值给 `replay_ticks`、`freeze_ticks`，保证有序无重复。

```mermaid
flowchart TD
    Start(["merge_raw 入口"]) --> Empty{"parts 为空?"}
    Empty -->|是| Bail["bail!(\"merge_raw: no parts\")"]
    Empty -->|否| One{"parts.len() == 1?"}
    One -->|是| ReturnOne["返回唯一分片本身"]
    One -->|否| LoopShift["遍历各部分：<br/>shift_part + 计算 running"]
    LoopShift --> LoopTrim["遍历各部分(idx>0)：<br/>round_of 去重 + trim_before 裁剪"]
    LoopTrim --> MergeLoop["取出首个作为 merged"]
    MergeLoop --> Timings["逐项累加 timings 并 round_f64(..., 3)"]
    Timings --> Extend["extend 所有列表列"]
    Extend --> Dedup["replay_ticks / freeze_ticks BTreeSet 去重"]
    Dedup --> Ok(["返回 merged"])
    Bail --> End(["退出"])
    ReturnOne --> End
    Ok --> End
```

**Diagram sources**
- [merge.rs:133-228](file://crates/cs2df/src/merge.rs#L133-L228)

**Section sources**
- [merge.rs:133-228](file://crates/cs2df/src/merge.rs#L133-L228)

### `max_tick`：单段时间线上界

`max_tick(raw)` 遍历多个数据源取最大值：

1. `raw.round_ends` 的每行 `tick`；
2. `raw.round_freeze_ends` 的每行 `tick`；
3. `raw.grenade_throws` 的 `tick` 与 `destroy_tick`；
4. `raw.replay_ticks`；
5. `raw.freeze_ticks`；
6. 最后再与 `raw.replay_cols.max_tick()` 和 `raw.duel_cols.max_tick()` 比较。

这保证了任意一列的尾部都不会被后续偏移"截掉"，尤其覆盖了 Replay/Duel 这两组**独立列对象**的最大 tick。

**Section sources**
- [merge.rs:21-50](file://crates/cs2df/src/merge.rs#L21-L50)

### `shift_tick` 与 `shift_part`：安全偏移

`shift_tick(t, off)` 只有在 `*t > 0` 时才执行 `*t += off`。这个判断极为重要：HLTV/GOTV 中 `tick == 0` 表示绝对时间零点（通常为比赛开始帧），若对它也施加偏移，就会破坏全包的绝对时间基准，导致后续 `build_rounds`、`build_kills` 等阶段无法正确定位回合。

`shift_part` 是 `shift_tick` 的批量应用者：它对 `round_starts`、`round_freeze_ends`、`round_ends`、`deaths`、`hurts`、`fires`、`blinds`、`bomb_events`、`grenade_detonations`、`inferno_expires`、`smoke_expires`、`grenade_throws`、`grenade_trajectories`、`inferno_fires`、`weapon_spans`、`round_side_samples`、`economy_raw` 逐一平移，并对 `replay_cols.shift_ticks(off)`、`duel_cols.shift_ticks(off)`、`replay_ticks`、`freeze_ticks`、`duel_windows` 分别处理，因为它们的 tick 字段名或存储形式不同。若 `off == 0` 则提前 `return` 以跳过零开销。

**Section sources**
- [merge.rs:52-132](file://crates/cs2df/src/merge.rs#L52-L132)

### `round_of`：回合序号语义

```mermaid
flowchart TD
    Start(["round_of(total_rounds_played, is_end)"]) --> IsEnd{"is_end?"}
    IsEnd -->|true| RtnA["返回 total_rounds_played"]
    IsEnd -->|false| RtnB["返回 total_rounds_played + 1"]
    RtnA --> End(["返回"])
    RtnB --> End
```

**Diagram sources**
- [merge.rs:12-18](file://crates/cs2df/src/merge.rs#L12-L18)

`is_end=true` 对应 `round_ends` 行，此时 `total_rounds_played` 已经指向"本回合结束后的已玩回合数"，所以可直接作为全局序号；`is_end=false` 对应 `round_starts` / `round_freeze_ends`，它们的 `total_rounds_played` 尚处于"开始前"的上一号，需要 +1 才能与其他标记对齐。这种"两端不对称"的处理是理解合并后回合编号是否正确的前提。

**Section sources**
- [merge.rs:12-18](file://crates/cs2df/src/merge.rs#L12-L18)

### `timings` 累计与 `round_f64`

`timings` 是一个 `BTreeMap<String, f64>`，用于累计如玩家存活时长、武器持有时长等统计量。合并时对每条 key 求和后调用 `round_f64(v, 3)` 归一化为 3 位小数。`round_f64` 在遇到非有限数（NaN/Inf）时返回 `0.0`，避免污染下游 JSON。

**Section sources**
- [merge.rs:210-216](file://crates/cs2df/src/merge.rs#L210-L216)
- [events.rs:24-32](file://crates/cs2df/src/events.rs#L24-L32)

## 依赖关系分析

```mermaid
graph LR
    lib["lib.rs"] --> merge_mod["merge.rs"]
    lib --> parse_mod["parse.rs"]
    lib --> events_mod["events.rs"]
    lib --> rounds_mod["rounds.rs"]
    lib --> package_mod["package.rs"]

    merge_mod -->|use crate::parse::{parse_demo, RawDemo, ParseOptions}| parse_mod
    merge_mod -->|use crate::events::round_f64| events_mod
    merge_mod -->|crate::rounds 中的 RoundMarkerRow| rounds_mod
    package_mod -->|use crate::merge::parse_and_merge| merge_mod
    package_mod -->|use crate::parse::parse_demo| parse_mod
```

**Diagram sources**
- [lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)
- [merge.rs:1-8](file://crates/cs2df/src/merge.rs#L1-L8)
- [package.rs:20](file://crates/cs2df/src/package.rs#L20)

关键耦合点：

- `merge.rs` 对 `parse.rs` 有强依赖（`parse_demo`、`RawDemo`、`ParseOptions`、`ProgressFn`）；
- `merge.rs` 对 `events.rs` 的依赖仅限于 `round_f64`，依赖面极小，便于复用；
- `merge.rs` 不直接依赖 `rounds.rs`，但 `RawDemo.round_*` 中的类型来自 `rounds.rs`；
- `package.rs` 是 `merge.rs` 的唯一调用方（`parse_and_merge`），并以 `ParseOptions` 透传采样窗口参数。

**Section sources**
- [merge.rs:1-8](file://crates/cs2df/src/merge.rs#L1-L8)
- [package.rs:20](file://crates/cs2df/src/package.rs#L20)

## 性能考量

- `max_tick` 是对各列的一次线性扫描，复杂度为 `O(Σ列长度)`；由于只读且不分配中间容器，开销可控。
- `shift_part` 是 `O(Σ列长度)` 原地修改，但存在大量重复的 `for r in &mut ...` 循环，可读性优先于极致优化；若分片数量很多，热点集中在该函数。
- 裁剪阶段的 `retain` 同样是原地过滤，`O(n)`；`trim_before` 分支内的 13 条 `retain` 会重复触发谓词判断，属于典型的"可合并但当前未合并"的实现。
- 最终合并阶段对 `replay_ticks`、`freeze_ticks` 使用 `BTreeSet` 去重并排序，时间复杂度为 `O(N log N)`；对 `timings` 使用 `BTreeMap::entry` 实现 O(log K) 的单 key 累加。
- 内存方面，`merge_raw` 会把所有分片同时驻留内存直到合并完成，大文件下需留意峰值内存占用。

**Section sources**
- [merge.rs:21-228](file://crates/cs2df/src/merge.rs#L21-L228)

## 故障排查指南

下表汇总了与本次文档目标一致的典型排障点及其成因与建议。

| 现象 | 根因 | 定位位置 | 建议 |
| --- | --- | --- | --- |
| 边界回合丢失（结尾回合缺失或少 1 个回合） | `GAP_SECONDS = 8` 过小，相邻段的 Grenade/Duel 长尾事件被前一段"吞掉" | [merge.rs:8](file://crates/cs2df/src/merge.rs#L8) | 增大 `GAP_SECONDS`，并检查 Grenade destroy_tick 是否落入下一段 |
| `tickrate` 为 0 的分段出现 tick 错位 | 代码在 `tickrate <= 0` 时使用 64 作为回退，实际服务器可能是 128/256，导致 `running` 增量偏小 | [merge.rs:142-145](file://crates/cs2df/src/merge.rs#L142-L145) | 校验输入 dem 的 `tickrate`，确保不为 0；若确认为低质量采集，应修正上游 tickrate 标注 |
| 回合编号错乱或 `round_of` 判断反了 | `round_of` 对 `is_end=false` 做了 +1 补偿；若把 `round_starts` 误判为 `is_end=true`，会少编 1 号 | [merge.rs:12-18](file://crates/cs2df/src/merge.rs#L12-L18)、[merge.rs:156-163](file://crates/cs2df/src/merge.rs#L156-L163) | 确认三张表的 `is_end` 取值与 `rounds.rs` 中 `RoundMarkerRow` 的 `total_rounds_played` 语义一致 |
| 跨段事件污染（前一回合事件出现在下一回合开头） | `trim_before == 0` 时整段裁剪分支被跳过，导致 `round_freeze_ends` 之前的事件未被剔除 | [merge.rs:164-191](file://crates/cs2df/src/merge.rs#L164-L191) | 检查第二段首个 `round_freeze_ends.tick` 是否确实为 0（首帧冻结）；必要时扩大裁剪范围或修复上游分片切点 |
| 合计统计时长偏大 | `timings` 未在每份子表中单独清零，导致同一 key 被多次累加 | [merge.rs:208-216](file://crates/cs2df/src/merge.rs#L208-L216) | 确认每份输入 `timings` 的 key 粒度足够细；必要时在解析阶段聚合 |

关于 `GAP_SECONDS` 的具体影响：假设某段最后一个 Grenade 的 destroy_tick 距离该段末尾不足 8 秒，那么 `running` 只会前进到 `max_tick + 8*tr`，若该 Grenade 的实际销毁时刻超过该值，下一段的时间线会被压缩覆盖。这是"边界回合丢失"最常见的原因。

关于 `tickrate` 回退：`running = max_tick(part) + tr * GAP_SECONDS` 中 `tr` 取的是当前分的 `tickrate`，因此**混合 tickrate** 的分片集在偏移计算上本身就不严格等价。生产环境建议统一采集 tickrate，或在解析阶段对 tickrate 做一致性校验。

关于 `round_of` 语义反转：`round_starts` 与 `round_freeze_ends` 的 `total_rounds_played` 代表"本轮开始前已完成的局数"，若误用 `is_end=true` 会少算 1 号，导致本应在该段出现的冻结帧被裁剪掉（因为 `round_of(...) > prev_max` 不再成立）。排查时可打印 `r.total_rounds_played` 与 `prev_max` 的对比。

关于 `trim_before == 0`：当第二段恰好以冻结期开头时，`filter(|r| r.tick > 0).min()` 结果为 `None`，`unwrap_or(0)` 让 `trim_before` 成为 0，裁剪分支不生效。这意味着第二段的 `deaths`/`hurts`/`fires` 等可能残留第一段末尾的帧。建议在导出后对输出做"同回合内不存在重复事件行"的断言。

**Section sources**
- [merge.rs:8](file://crates/cs2df/src/merge.rs#L8)
- [merge.rs:12-18](file://crates/cs2df/src/merge.rs#L12-L18)
- [merge.rs:142-150](file://crates/cs2df/src/merge.rs#L142-L150)
- [merge.rs:156-191](file://crates/cs2df/src/merge.rs#L156-L191)

## 结论

`crates/cs2df/src/merge.rs` 以四个小而明确的机制解决了 HLTV/GOTV 分片录制的核心难题：

1. **`max_tick` + `shift_part`** 构建全局统一的绝对 tick 时间轴；
2. **`GAP_SECONDS = 8`** 提供安全的段间缓冲，避免 Grenade 等长尾事件穿越边界；
3. **`round_of` + `retain` + `trim_before`** 通过"回合序号比对 + 冻结帧前置裁剪"双重手段消除重复回合与跨段事件污染；
4. **`timings` 按 key 累加 + `round_f64(..., 3)`** 在合并时保持统计量的数值稳定性。

配合 `parse_and_merge` 提供的公共接口，上层 `package.rs` 只需关心"把多个 .dem 合成一个 `RawDemo`"，无需感知分片细节。贡献者在修改此文件时应重点验证：tick 零偏移保护（`shift_tick`）、`tickrate == 0` 的回退路径、`round_of` 的 `is_end` 语义，以及 `trim_before == 0` 的边界情形。