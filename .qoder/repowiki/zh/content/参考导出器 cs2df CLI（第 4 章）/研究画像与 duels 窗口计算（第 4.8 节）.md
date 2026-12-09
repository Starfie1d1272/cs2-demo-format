# 研究画像与 duels 窗口计算（第 4.8 节）

<cite>
**本文引用的文件**   
- [main.rs](file://crates/cs2df/src/main.rs)
- [parse.rs](file://crates/cs2df/src/parse.rs)
- [streams.rs](file://crates/cs2df/src/streams.rs)
- [package.rs](file://crates/cs2df/src/package.rs)
- [merge.rs](file://crates/cs2df/src/merge.rs)
- [duels.schema.json](file://spec/duels.schema.json)
- [Cargo.toml](file://crates/cs2df/Cargo.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

`--research` 是 `cs2-demo-format` 导出流程中的“研究模式”。默认情况下，解析过程主要输出回合级统计数据、击杀伤害表以及可选的普通回放流。开启研究模式后，系统会在同一份 dem 数据上额外完成两件事：

1. 在死亡与受伤事件锚点周围计算毫秒窗口。
2. 对窗口内的每 tick 抽取玩家位置、朝向、生命值、致盲持续时间和状态标志。
3. 将结果封装为 `duels.json`。

`duels.json` 与普通 `replay.json`、`shots.json` 共享相同的整数 delta 列规范，只是窗口由“锚点”定义，而不是由每个回合的自由结束 tick 到事件结束 tick 定义。因此，`duels.json` 更适合用于逐次战斗回溯与战术复盘。

## 项目结构

研究画像能力位于 Rust crate `cs2df` 内部，主要由四个模块协作实现：

| 模块 | 责任 |
|---|---|
| `main.rs` | 解析 CLI 参数，把 `--research`、`--window-before`、`--window-after` 转成 `ExportOptions`。 |
| `parse.rs` | 第七遍解析阶段构建 `DuelColumns`，并基于死亡与受伤事件生成 `duel_windows`。 |
| `streams.rs` | 提供整数 delta 编码、回放列和决斗列结构；`build_replay` 与 `build_duels` 是最终导出入口。 |
| `package.rs` | 组装 ZIP 包；`duels` 为 `Some` 时才写入 `duels.json`。 |
| `merge.rs` | 多段 demo 合并时平移 `duel_cols.ticks` 与窗口坐标。 |
| `spec/duels.schema.json` | 描述 `meta` 与 `windows` 字段的约束。 |

```mermaid
flowchart LR
    Main["main.rs<br/>命令行选项"] --> Package["package.rs<br/>ExportOptions"]
    Package --> Parse["parse.rs<br/>Pass 7 研究解析"]
    Parse --> DuelCols["DuelColumns<br/>按 tick 列存储"]
    Parse --> DuelWindows["duel_windows<br/>锚点毫秒窗口"]
    DuelCols --> Streams["streams.rs<br/>build_duels"]
    DuelWindows --> Streams
    Streams --> Zip["package.rs<br/>ZIP 写入"]
    Streams --> Schema["spec/duels.schema.json"]
```

**图示来源**
- [main.rs:34-78](file://crates/cs2df/src/main.rs#L34-L78)
- [package.rs:60-73](file://crates/cs2df/src/package.rs#L60-L73)
- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)
- [streams.rs:614-783](file://crates/cs2df/src/streams.rs#L614-L783)
- [package.rs:300-489](file://crates/cs2df/src/package.rs#L300-L489)

**章节来源**
- [main.rs:1-200](file://crates/cs2df/src/main.rs#L1-L200)
- [parse.rs:44-88](file://crates/cs2df/src/parse.rs#L44-L88)
- [streams.rs:341-783](file://crates/cs2df/src/streams.rs#L341-L783)
- [package.rs:300-489](file://crates/cs2df/src/package.rs#L300-L489)

## 核心组件

### `ExportOptions` 与研究开关

CLI 命令 `export` 与 `export-batch` 都暴露以下研究相关选项：

| CLI 选项 | 类型 | 默认值 | 含义 |
|---|---|---:|---|
| `--research` | 布尔 | `false` | 是否导出 `duels.json` |
| `--sample-rate` | 秒赫兹 | `8` | 回放采样频率 |
| `--window-before` | 毫秒 | `2000` | 锚点前保留时长 |
| `--window-after` | 毫秒 | `1000` | 锚点后保留时长 |
| `--compress-level` | `u32` | `3` | ZIP DEFLATE 压缩级别 |

`main.rs` 把这些字段填入 `ExportOptions`，再交给 `package::export_demo_merged_to_file`。`package.rs` 中对应的字段命名为 `research`、`window_before_ms`、`window_after_ms`。

`--sample-rate` 不是直接作用于 duels，而是用于回放流；duels 使用全 tick 分辨率。若采样率为 `N` Hz、tickrate 为 `T`，则回放步长为 `max(T / N, 1)`；duels 窗口不使用该步长，而是遍历窗口起止 tick。

**章节来源**
- [main.rs:34-78](file://crates/cs2df/src/main.rs#L34-L78)
- [main.rs:110-165](file://crates/cs2df/src/main.rs#L110-L165)
- [package.rs:60-73](file://crates/cs2df/src/package.rs#L60-L73)
- [package.rs:300-329](file://crates/cs2df/src/package.rs#L300-L329)

### `DuelColumns` 与 `DuelWindowOut`

`DuelColumns` 是研究阶段的中转列式缓冲，包含：

| 字段 | 类型 | 用途 |
|---|---|---|
| `ticks` | `Vec<i64>` | 窗口内 tick |
| `steamids` | `Vec<Option<u64>>` | 玩家 SteamID |
| `x/y/z` | `Vec<Option<f32>>` | 位置坐标 |
| `yaw/pitch` | `Vec<Option<f32>>` | 朝向角度 |
| `health` | `Vec<Option<f32>>` | 生命值 |
| `flash_duration` | `Vec<Option<f32>>` | 致盲持续时间 |
| `flags` | `Vec<Option<i64>>` | 开镜、走路、空中、蹲下、换弹等标志 |

`DuelPlayerTrack` 是 `duels.json` 中单个玩家的持久化记录，其序列化名称与 `spec/duels.schema.json` 中 `players` 项一致：`playerIndex`、`x`、`y`、`z`、`yaw`、`pitch`、`hp`、`flash`，以及可选的 `flags`。

| JSON 字段 | Rust 字段 | 说明 |
|---|---|---|
| `roundNumber` | `DuelWindowOut.round_number` | 所属回合编号 |
| `startTick` | `DuelWindowOut.start_tick` | 窗口起始 tick |
| `tickStep` | `DuelWindowOut.tick_step` | 当前为固定 1 |
| `frameCount` | `DuelWindowOut.frame_count` | 窗内帧数 |
| `anchors` | `DuelWindowOut.anchors` | 死亡与伤害锚点 |
| `players` | `DuelWindowOut.players` | 每位参与玩家的数据 |

外层 `DuelsOutput.meta` 映射到 JSON 的 `meta` 对象，包含 `tickrate`、`sampleRate`、`coordScale`、`angleScale`、`windowBeforeMs`、`windowAfterMs`。其中 `windowBeforeMs` 与 `windowAfterMs` 正是从命令行传入的原始毫秒值，使消费者可以验证窗口大小。

**章节来源**
- [streams.rs:170-213](file://crates/cs2df/src/streams.rs#L170-L213)
- [streams.rs:555-607](file://crates/cs2df/src/streams.rs#L555-L607)
- [duels.schema.json:1-115](file://spec/duels.schema.json#L1-L115)
- [duels.schema.json:196-225](file://spec/duels.schema.json#L196-L225)

## 架构总览

研究导出整体数据流如下：

```mermaid
sequenceDiagram
    participant User as "调用者"
    participant Main as "main.rs"
    participant Package as "package.rs"
    participant Parse as "parse.rs"
    participant Streams as "streams.rs"
    participant Zip as "ZIP 归档"
    
    User->>Main: "传入 --research 与窗口参数"
    Main->>Package: "构造 ExportOptions"
    Package->>Parse: "执行解析流水线"
    Parse->>Parse: "收集死亡与伤害事件"
    Parse->>Parse: "合并毫秒窗口"
    Parse->>Streams: "返回 DuelColumns 与 duel_windows"
    Package->>Streams: "build_duels(cols, windows)"
    Streams->>Streams: "生成 DuelAnchor 与 player tracks"
    Streams-->>Package: "返回 DuelsOutput 或 None"
    Package->>Zip: "仅当 duels 非空时写入 duels.json"
    Zip-->>User: "ZIP 体积与耗时随 duels 变化"
```

**图示来源**
- [main.rs:110-200](file://crates/cs2df/src/main.rs#L110-L200)
- [package.rs:150-165](file://crates/cs2df/src/package.rs#L150-L165)
- [package.rs:300-489](file://crates/cs2df/src/package.rs#L300-L489)
- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)
- [streams.rs:614-783](file://crates/cs2df/src/streams.rs#L614-L783)

## 详细组件分析

### 一、`--research` 如何贯穿 `ExportOptions`

`ExportOptions` 是研究模式在打包阶段的统一载体。它同时被单局导出和多局批处理复用，从而保证两种入口行为一致。

关键路径如下：

1. `main.rs` 读取 `research`、`window_before`、`window_after`。
2. 校验 `--sample-rate >= 1`、`--compress-level ∈ [0, 9]`。
3. 构建 `ExportOptions`，并把 `window_before`、`window_after` 重命名为 `window_before_ms`、`window_after_ms`。
4. 调用 `export_demo_merged_to_file`。
5. `package.rs` 保存这些字段。
6. `package.rs` 在构建 replay 之后调用 `build_duels`。
7. 若 `build_duels` 返回 `Some`，则把 `duels` 加入 ZIP 文件清单，并实际写入 `duels.json`。

如果 `--research` 未开启，`parse.rs` 跳过第七遍研究解析，`raw.duel_cols` 保持默认空值，`build_duels` 因 `cols.is_empty()` 或 `duel_windows.is_empty()` 返回 `None`，ZIP 中不出现 `duels.json`。

```mermaid
flowchart TD
    Cli["main.rs<br/>--research/--window-before/--window-after"] --> Options["ExportOptions<br/>research/window_before_ms/window_after_ms"]
    Options --> Merged["export_demo_merged_to_file"]
    Merged --> ParsePhase["parse.rs Pass 7"]
    ParsePhase --> Check{"research 是否为真？"}
    Check -->|否| NoDuels["duel_cols 为空"]
    Check -->|是| Windows["生成 duel_windows"]
    Windows --> Columns["填充 DuelColumns"]
    Columns --> Build["package.rs build_duels"]
    NoDuels --> Build
    Build --> SomeDuels{"返回非空？"}
    SomeDuels -->|否| Skip["ZIP 不写入 duels.json"]
    SomeDuels -->|是| Write["写入 duels.json"]
```

**图示来源**
- [main.rs:110-200](file://crates/cs2df/src/main.rs#L110-L200)
- [package.rs:150-165](file://crates/cs2df/src/package.rs#L150-L165)
- [package.rs:303-357](file://crates/cs2df/src/package.rs#L303-L357)
- [streams.rs:614-628](file://crates/cs2df/src/streams.rs#L614-L628)
- [parse.rs:1736-1757](file://crates/cs2df/src/parse.rs#L1736-L1757)

### 二、`build_duels` 的输入：生命、闪光与位置事件锚点

`build_duels` 的实际数据输入来自两个来源：

1. **行列数据**：`DuelColumns`。它在 `parse.rs` 第七遍解析时通过低层 `run_parser` 查询 tick 列表得到。
2. **锚点时间**：`duel_windows`。它由 `parse.rs` 中的 `merge_windows` 依据死亡事件、受伤事件与回合边界生成。

注意文档目标提到的“玩家生命/闪光/位置事件锚点触发”需要精确区分：

- 真正决定窗口的锚点是**死亡事件与伤害事件**的 tick。
- 生命值和闪光持续时间并不生成窗口，而是在每个已选 tick 中被读取并写入 `DuelColumns.health`、`DuelColumns.flash_duration`。
- 位置信息是完整 tick 序列上的采样结果，不是锚点条件。
- 状态标志如开镜、走路、空中、蹲下、换弹会被组合进可选 `flags`。

因此，窗口触发模型更准确的说法是：**锚点是伤害类事件，窗口内每一 tick 都被还原为完整的玩家状态快照。**

`build_duels` 会把传入的击杀表与伤害表转换成 `DuelAnchor`，并按 tick 排序后放入 `windows[].anchors`。`kind` 为 `"kill"` 或 `"damage"`，`attacker_index` 可为空，`victim_index` 必填。

**章节来源**
- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)
- [streams.rs:614-665](file://crates/cs2df/src/streams.rs#L614-L665)

### 三、毫秒窗口到 tick 偏移的转换

毫秒到 tick 的换算发生在 `duel_windows` 的构建阶段。`--window-before` 与 `--window-after` 默认分别为 `2000` ms 和 `1000` ms，这两个原始值也会原样写入 `DuelsMeta.windowBeforeMs`、`DuelsMeta.windowAfterMs`，供下游消费端做一致性检查。

对于固定服务器 tickrate `T`：

| 输入 | 单位 | 典型示例 |
|---|---|---|
| tickrate | tick/秒 | 通常为 64 |
| `--window-before` | 毫秒 | 2000 |
| `--window-after` | 毫秒 | 1000 |
| 锚点前范围 | 约 2 tick × window_before_ms / 1000 | 64 Hz 时为 128 tick |
| 锚点后范围 | 约 2 tick × window_after_ms / 1000 | 64 Hz 时为 64 tick |

具体实现细节：

- 锚点集合首先取死亡事件 tick 和伤害事件 tick。
- 使用 `merge_windows` 将这些锚点与回合结束、冻结结束、回合开始等边界组合，得到 `(start, end)` 元组数组。
- 如果 `start > end`，窗口会被丢弃。
- `build_duels` 使用 `grid.extend(start..=end)` 生成完整 tick 网格。
- `DuelWindowOut.tick_step` 反映的是该窗口的采样间隔，当前 duels 使用全 tick 分辨率。

这个设计使窗口长度完全以人类可读的毫秒语义表达，但最终落在离散 tick 索引上，便于以相同方式对回放流和决斗流进行 delta 编码与可视化。

```mermaid
flowchart TD
    Anchor["锚点 tick<br/>死亡与伤害"] --> Merge["merge_windows<br/>结合回合边界"]
    Merge --> Tuples["(start, end)<br/>duel_windows"]
    Tuples --> Build["build_duels 遍历窗口"]
    Build --> Check{"start <= end ?"}
    Check -->|否| Drop["跳过无效窗口"]
    Check -->|是| Grid["生成 start..=end"]
    Grid --> Aligned["按 player + tick 对齐"]
    Aligned --> Encode["delta_encode 输出整数列"]
```

**图示来源**
- [parse.rs:1736-1757](file://crates/cs2df/src/parse.rs#L1736-L1757)
- [streams.rs:665-687](file://crates/cs2df/src/streams.rs#L665-L687)
- [streams.rs:11-18](file://crates/cs2df/src/streams.rs#L11-L18)

**章节来源**
- [parse.rs:1736-1757](file://crates/cs2df/src/parse.rs#L1736-L1757)
- [streams.rs:614-687](file://crates/cs2df/src/streams.rs#L614-L687)
- [streams.rs:555-573](file://crates/cs2df/src/streams.rs#L555-L573)

### 四、`Duels` 数据结构与 `spec/duels.schema.json` 的映射

`DuelsOutput` 是最顶层序列化结构，包含：

- `meta`：导出元数据。
- `windows`：每场决斗窗口数组。

| 顶层字段 | Rust 字段 | JSON 要求 |
|---|---|---|
| `meta` | `DuelsOutput.meta` | 必需对象 |
| `windows` | `DuelsOutput.windows` | 必需数组 |
| `meta.tickrate` | `DuelsMeta.tickrate` | 正整数 |
| `meta.sampleRate` | `DuelsMeta.sample_rate` | 正整数 |
| `meta.coordScale` | `DuelsMeta.coord_scale` | 正整数 |
| `meta.angleScale` | `DuelsMeta.angle_scale` | 正整数 |
| `meta.windowBeforeMs` | `DuelsMeta.window_before_ms` | 正整数 |
| `meta.windowAfterMs` | `DuelsMeta.window_after_ms` | 正整数 |
| `windows[]` | `DuelWindowOut` | 每项必需 |
| `roundNumber` | `round_number` | 至少 1 |
| `startTick` | `start_tick` | 至少 1 |
| `tickStep` | `tick_step` | 至少 1 |
| `frameCount` | `frame_count` | 非负 |
| `anchors` | `anchors` | 至少一个锚点 |
| `players` | `players` | 玩家行数组 |

`DuelAnchor.kind` 必须为 `"kill"` 或 `"damage"`。每个玩家行最少需要位置、朝向、生命值、闪屏数组，`flags` 在存在时序列化为可选字段。所有数值坐标、角度与血量都以 i64 形式存储，这保证了与 `replay.json` 和 `shots.json` 相同的数据密度和整型语义。

```mermaid
erDiagram
  DUELS {
    object meta
    array windows
  }
  META {
    integer tickrate
    integer sampleRate
    integer coordScale
    integer angleScale
    integer windowBeforeMs
    integer windowAfterMs
  }
  WINDOW {
    integer roundNumber
    integer startTick
    integer tickStep
    integer frameCount
    array anchors
    array players
  }
  ANCHOR {
    string kind
    integer tick
    integer attackerIndex
    integer victimIndex
  }
  PLAYER {
    integer playerIndex
    array x
    array y
    array z
    array yaw
    array pitch
    array hp
    array flash
    array flags
  }
  DUELS ||--o{ META : contains
  DUELS ||--o{ WINDOW : contains
  WINDOW ||--o{ ANCHOR : references
  WINDOW ||--o{ PLAYER : has
```

**图示来源**
- [streams.rs:555-607](file://crates/cs2df/src/streams.rs#L555-L607)
- [duels.schema.json:1-115](file://spec/duels.schema.json#L1-L115)
- [duels.schema.json:196-225](file://spec/duels.schema.json#L196-L225)

**章节来源**
- [streams.rs:555-607](file://crates/cs2df/src/streams.rs#L555-L607)
- [duels.schema.json:1-225](file://spec/duels.schema.json#L1-L225)

### 五、`duels.json` 与 `replay.json`、`shots.json` 的数据关系

三类可重复使用的导出文件共享同一套整型压缩策略：

1. 坐标、金钱、装备价值使用 `ffill_bfill_round` 做前后填充，再经 `delta_encode` 转为相对差分。
2. 角度以 `ANGLE_SCALE = 10` 缩放后再做差分。
3. 武器名与地点名分别维护字典，以 `-1` 表示缺失。
4. 数值字段序列化时均为整数，避免浮点扩展带来的体积膨胀。

区别在于：

| 维度 | `replay.json` | `duels.json` |
|---|---|---|
| 窗口来源 | 回合自由结束 tick 至事件结束 tick | 伤害/死亡锚点 ± 窗口毫秒 |
| 采样率 | 由 tickrate 与 `sample_rate` 得出步长 | 使用窗口内每个 tick |
| 附加表 | 含 `weapon_dict`、`place_dict`、`grenades`、ammo 等 | 通常只有玩家 track |
| 锚点 | 不提供攻击方/受害方锚点列表 | 显式输出 kill/damage 锚点 |
| 用途 | 全局比赛回放与可视化 | 单场战斗回溯、战术分析 |

`duels.json` 不需要 weapon/place 字典的原因是：玩家 track 只保留数值属性。若要还原武器或地图区域，消费端应复用 replay 流。

由于三者都使用相同整数差分包格式，消费端的 JavaScript 解析器只需按列类型解码一次，即可在回放、伤害、弹道和决斗窗口之间建立时间对齐。

**章节来源**
- [streams.rs:11-18](file://crates/cs2df/src/streams.rs#L11-L18)
- [streams.rs:21-34](file://crates/cs2df/src/streams.rs#L21-L34)
- [streams.rs:300-358](file://crates/cs2df/src/streams.rs#L300-L358)
- [streams.rs:614-783](file://crates/cs2df/src/streams.rs#L614-L783)

### 六、禁用研究画像时对 ZIP 体积与导出耗时的影响

启用 `--research` 会带来两部分新增开销：

1. **解析阶段开销**：第七遍解析会构造所有死亡与伤害 tick，然后调用 `run_parser` 拉取指定属性的完整 tick 序列。
2. **序列化阶段开销**：`duels.json` 可能包含大量整型数组，尤其在多回合比赛中。

如果关闭 `--research`：

- `duel_cols` 为空，`build_duels` 返回 `None`。
- `package.rs` 不会把 `duels` 写入文件清单，也不会写入 `duels.json`。
- ZIP 输出仅包含基础数据流。
- `match.json` 中的 `timings_seconds` 不再记录 `package.duels` 耗时。
- 批量导出或多段 demo 合并时，`merge.rs` 也不会移动 `duel_cols.ticks` 与 `duel_windows`，减少内存占用。

因此，生产环境中关闭研究画像可以直接降低 CPU、峰值内存和磁盘体积；但代价是失去逐 tick 战斗回放能力。

需要注意的是，当前 CLI 没有“只禁掉 duels 而保留其他高级特性”的细粒度开关。研究模式是一个单一开关：开启后整个第七遍解析和 `duels.json` 导出都会运行。

**章节来源**
- [streams.rs:614-628](file://crates/cs2df/src/streams.rs#L614-L628)
- [package.rs:317-357](file://crates/cs2df/src/package.rs#L317-L357)
- [package.rs:470-485](file://crates/cs2df/src/package.rs#L470-L485)
- [merge.rs:45-127](file://crates/cs2df/src/merge.rs#L45-L127)

### 七、CLI 示例与低样本率的战斗分析用途

推荐的生产示例：

```bash
cs2df export match.p1.dem match.p2.dem --research --sample-rate 4
```

该命令的含义是：

| 部分 | 作用 |
|---|---|
| `match.p1.dem match.p2.dem` | 导入同一场比赛的多段 GOTV dem，自动合并 |
| `--research` | 启用 duels 窗口，导出 `duels.json` |
| `--sample-rate 4` | 回放流以 4 Hz 采样，减小 `replay.json` 大小 |

这里有一个重要区分：**`--sample-rate` 控制回放流的分辨率，不限制 duels 窗口的 tick 密度**。duels 仍按窗口起止 tick 生成全 tick 数据，因此它的空间复杂度更高。

低样本率适合比赛回放的原因在于：

- 全局走位、经济、回合节奏可以用较低 fps 观察。
- 高精度细节由 `duels.json` 提供。
- `duels.json` 的 `meta.sampleRate`、`tickrate`、`windowBeforeMs`、`windowAfterMs` 允许消费端重建视觉回放。

研究模式的典型战斗分析场景包括：

1. 以伤害事件作为锚点定位交火。
2. 查看锚点前 2000 ms 的玩家预瞄、道具准备和经济状态。
3. 查看锚点后 1000 ms 的退却、补枪或残局决策。
4. 对比左右两侧队伍的站位、血量、闪光影响和开镜状态。
5. 将 `duels.json` 与 `kills.json`、`damages.json`、`shots.json` 联合清洗，统计首杀距离、开镜命中率或闪光配合效率。

**章节来源**
- [main.rs:34-78](file://crates/cs2df/src/main.rs#L34-L78)
- [main.rs:110-200](file://crates/cs2df/src/main.rs#L110-L200)
- [streams.rs:555-607](file://crates/cs2df/src/streams.rs#L555-L607)

### 八、为什么研究画像不适合实时流水线生产环境

研究画像本质上是**事后离线分析工具**，而不是在线推理或实时推流组件。主要原因包括：

| 原因 | 影响 |
|---|---|
| 需要完整死亡与伤害事件 | 必须先跑完 dem 的第一遍扫描 |
| 第七遍解析可覆盖全部窗口 tick | 峰值内存与 CPU 显著高于基础导出 |
| `duel_windows` 会展开每场窗口起止区间 | 高伤比赛的 zip 体积可能快速上升 |
| 无增量流式更新接口 | 每次都要重新解析 dem |
| 窗口尺寸由用户设定 | 大型赛事批量导出容易超出资源配额 |
| ZIP 写入在解析完成后一次性提交 | 实时场景无法安全中断或分片 |
| `sample_rate` 只影响回放流 | duels 的高精度导致总数据量仍然很大 |

对于需要实时或近实时的环境，推荐做法是：

1. 先只做基础导出：匹配、玩家、回合、击杀、伤害、炸弹、闪光、投掷物、夹击。
2. 仅在明确需要战斗复盘的目标 demo 上开启 `--research`。
3. 使用队列把研究任务与正常导出任务分离。
4. 根据队伍规模、回合数与预期交火次数，限制 `--window-before` 与 `--window-after`。
5. 用 `validate-zip` 校验 `duels.json` 是否符合 `spec/duels.schema.json`。
6. 如需长期存储，优先保留 `duels.json` 与基础流，不在生产数据库里冗余保存完整 tick 流。

**章节来源**
- [package.rs:300-357](file://crates/cs2df/src/package.rs#L300-L357)
- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)
- [validate.rs:26-67](file://crates/cs2df/src/validate.rs#L26-L67)

## 依赖关系分析

```mermaid
graph TD
    Main["main.rs<br/>CLI"] --> Package["package.rs<br/>ZIP 包装"]
    Package --> StreamMod["streams.rs<br/>delta 编码<br/>build_replay<br/>build_duels"]
    Package --> ParseMod["parse.rs<br/>Dem 解析"]
    ParseMod --> EnumsMod["enums.rs<br/>GrenadeType 等"]
    ParseMod --> EventsMod["events.rs<br/>KillRow / DamageRow"]
    ParseMod --> RoundsMod["rounds.rs<br/>RoundModel"]
    StreamMod --> EventsMod
    StreamMod --> RoundsMod
    Package --> Spec["spec/duels.schema.json"]
    MergeMod["merge.rs"] --> StreamMod
    MergeMod --> ParseMod
```

**图示来源**
- [main.rs:1-40](file://crates/cs2df/src/main.rs#L1-L40)
- [package.rs:1-80](file://crates/cs2df/src/package.rs#L1-L80)
- [streams.rs:1-20](file://crates/cs2df/src/streams.rs#L1-L20)
- [parse.rs:1700-1760](file://crates/cs2df/src/parse.rs#L1700-L1760)

**章节来源**
- [main.rs:1-200](file://crates/cs2df/src/main.rs#L1-L200)
- [package.rs:1-165](file://crates/cs2df/src/package.rs#L1-L165)
- [streams.rs:1-213](file://crates/cs2df/src/streams.rs#L1-L213)
- [parse.rs:1736-1887](file://crates/cs2df/src/parse.rs#L1736-L1887)

## 性能考虑

以下是与 duels 导出相关的通用性能建议：

| 关注点 | 说明 |
|---|---|
| 锚点数量 | 伤害/死亡越多，锚点数量越大，但 `build_duels` 只在窗口内有锚点时才输出该窗口 |
| 窗口长度 | `window_before_ms` 越大，生成的 tick 网格越长 |
| 多段 demo | 合并阶段会迁移 `duel_cols.ticks` 与 `duel_windows`，关闭 research 时可避免这部分开销 |
| 采样率 | 降低 `--sample-rate` 能缩小 `replay.json`，但不会缩小 `duels.json` |
| ZIP 压缩级别 | 高压缩级别可降低体积，但会增加打包时间；默认级别 3 是体积与速度的折中 |
| 批量导出 | 多局 demo 会累加 duels 输出，建议单独评估单场比赛体积 |
| 全 tick 精度 | duels 使用窗口起止闭区间，不能改用回放采样率来缩减文件大小 |

`Cargo.toml` 表明本项目依赖 `serde_json`、`zip`、`flate2` 等库，ZIP 体积主要来自这些序列化输出和压缩算法配置，而不是 duels 特有的数据结构。

**章节来源**
- [package.rs:300-489](file://crates/cs2df/src/package.rs#L300-L489)
- [Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)

## 故障排查指南

| 现象 | 可能原因 | 建议操作 |
|---|---|---|
| ZIP 中没有 `duels.json` | 未传 `--research`，或 `duel_cols`、`duel_windows` 为空 | 确认命令中包含 `--research` |
| `duels.json` 中没有任何窗口 | 锚点 tick 早于结束、`start > end`，或窗口内没有已知玩家 | 调大 `--window-before`，或检查 dem 是否有效 |
| `duels.json` 极大 | 回合数或交火过多，或窗口过长 | 调整窗口毫秒，或在生产中关闭研究模式 |
| 回放流畅但 duels 缺少数据 | `--sample-rate` 太低不影响 duels；可能是 tick 区间内没有对应 SteamID | 检查 `parse.rs` 第七遍解析的请求字段 |
| 批量导出失败 | 某局 demo 产生异常窗口 | 开启批处理的严格失败模式并检查该局 demo |
| schema 校验失败 | `kind` 不是 `kill` 或 `damage`，或缺少必填字段 | 用 `validate-zip` 校验输出 |

**章节来源**
- [package.rs:317-357](file://crates/cs2df/src/package.rs#L317-L357)
- [streams.rs:614-628](file://crates/cs2df/src/streams.rs#L614-L628)
- [streams.rs:665-756](file://crates/cs2df/src/streams.rs#L665-L756)
- [duels.schema.json:1-115](file://spec/duels.schema.json#L1-L115)

## 结论

`--research` 通过 `ExportOptions` 从 CLI 一直传递到解析与打包阶段，并最终进入 `streams.rs` 的 `build_duels`。它把死亡与伤害事件当作锚点，把 `--window-before` 与 `--window-after` 转换为 tick 边界，再把每个 tick 的玩家位置、生命值、闪光与状态打包为 `DuelPlayerTrack`。

`duels.json` 的核心价值不在于替代 `replay.json`，而在于提供围绕交火的紧凑上下文。它与回放流和射击流共享整数 delta 列语义，因此可以被同一套消费端解析器消费；但它不携带武器名与地点字典，也不采用回放流的降采样步长。

在生产系统中，除非明确需要逐 tick 战斗回溯，否则应保持研究模式关闭。对于赛后分析，推荐把低采样率回放与高精度 duels 窗口配合使用：回放负责宏观时序，duels 负责精确交火还原。