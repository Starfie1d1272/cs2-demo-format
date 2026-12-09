# 列式流契约：shots / replay / duels

<cite>
**本文档引用的文件**   
- [schemas/index.ts](file://schemas/index.ts)
- [parser/index.ts](file://parser/index.ts)
- [spec/shots.schema.json](file://spec/shots.schema.json)
- [spec/replay.schema.json](file://spec/replay.schema.json)
- [spec/duels.schema.json](file://spec/duels.schema.json)
</cite>

## 目录

1. [引言](#引言)
2. [紧凑整数与差分数组契约总览](#紧凑整数与差分数组契约总览)
3. [Shots 流：每发射击的列式快照](#shots-流每发射击的列式快照)
4. [Replay 流：按轮次的帧序列玩家轨道](#replay-流按轮次的帧序列玩家轨道)
5. [Duels 流：围绕伤害事件的战斗窗口](#duels-流围绕伤害事件的战斗窗口)
6. [解码流程与 --research 触发关系](#解码流程与--research-触发关系)
7. [消费者注意事项与常见问题排查](#消费者注意事项与常见问题排查)
8. [结论](#结论)

## 引言

`cs2-demo-format` 的高频数据以三个 JSON 列式流文件表达：**shots**、**replay** 和 **duels**。它们共享同一组基础约定：

- 所有空间坐标均以“游戏单位”存储；原始浮点坐标在导出时被量化并乘以 `meta.coordScale`。
- 所有视角角度均以“整型度 × meta.angleScale”存储，默认 `angleScale = 10` 表示分辨率是 0.1°。
- 高频流中的数值数组尽量只使用整型，避免 JSON 浮点带来的体积开销与解析歧义。
- 时间轴由 `tick`（服务器 tick）驱动，不是固定秒数。

对于位置、角度以及金钱等随时间单调递增（或缓慢变化）的量，导出的每个数组都采用**差分编码**：第一个元素是绝对值，后续元素是相邻两帧之差。JSON Schema 只声明这些字段是“整型数组”，无法表达首元素含义与累积语义，因此消费者必须通过解码函数还原出原始物理量。这一责任边界是本章的核心要点。

**章节来源**
- [schemas/index.ts:1-40](file://schemas/index.ts#L1-L40)
- [schemas/index.ts:640-726](file://schemas/index.ts#L640-L726)

## 紧凑整数与差分数组契约总览

### delta 编码规则

定义于 schema 模块中的统一解码辅助是理解全部三个流的入口：

| 要素 | 规则 |
|---|---|
| 存储形式 | 只存放 `int32` 范围内的 JS 安全整数。 |
| 首元素 | `stored[0] = v[0]`，即第一帧的绝对值。 |
| 其余元素 | `stored[i] = v[i] − v[i−1]`，即与前一个状态的差值。 |
| 还原方式 | 对数组做运行前缀和；第 `i` 个输出等于 `stored[0] + stored[1] + … + stored[i]`。 |
| 适用列 | 位置三轴、视角角、部分经济类列。 |
| 不适用列 | velocity、hp、armor、money（见下文各流说明）、flags 等瞬时量。 |

```mermaid
flowchart LR
    Start["输入 delta 整数数组"] --> Init["初始化累加器为零"]
    Init --> Loop{"是否还有未处理元素"}
    Loop -->|是| Accum["累加器加上当前 delta 值"]
    Accum --> Write["写入累计结果到输出位置"]
    Write --> Next["移动到下一个索引"]
    Next --> Loop
    Loop -->|否| End["输出与输入等长的原始绝对值数组"]
```

该转换的时间复杂度为线性 O(n)，空间复杂度除输出数组外为常数。由于三个流的所有位置/角度列都依赖相同规则，调用方通常只需一次实现，再按列批量应用。

**章节来源**
- [schemas/index.ts:30-40](file://schemas/index.ts#L30-L40)
- [schemas/index.ts:706-718](file://schemas/index.ts#L706-L718)

### 为什么 JSON Schema 无法完全表达这些列

`spec/shots.schema.json`、`spec/replay.schema.json` 和 `spec/duels.schema.json` 只能描述：

- 字段是否存在；
- 是否为数组；
- 数组元素是否为整数；
- 数值上界通常被表达为一个非常宽的安全整数区间；
- 某些字典引用列为 `-1` 起界的整型数组。

schema 不能表达以下关键信息：

1. “第一个元素是绝对值，其余是差值”；
2. “该数组代表位置还是角度”；
3. “角度需要除以 meta.angleScale”；
4. “位置需要乘以 meta.coordScale”；
5. “长度相同的 parallel array 必须保持对齐”。

因此，正确的消费模型是：**用 JSON Schema 只做结构校验，再用 `decodeDelta` 与 meta 元数据做语义还原。**

**章节来源**
- [spec/shots.schema.json:1-183](file://spec/shots.schema.json#L1-L183)
- [spec/replay.schema.json:1-323](file://spec/replay.schema.json#L1-L323)
- [spec/duels.schema.json:1-225](file://spec/duels.schema.json#L1-L225)
- [schemas/index.ts:690-726](file://schemas/index.ts#L690-L726)

## Shots 流：每发射击的列式快照

### 整体结构

`shots.json` 是一个武器开火列式流：`tracks` 中每一行代表同一个玩家在同一个回合内的一串射击事件，所有平行列的长度严格一致。它不包含逐 tick 的全局回放，而是“每次开火的观测记录”。

`tracks` 中的并列列构成 shot track，可理解为一张二维表：行是子弹/开火样本，列是特征。

### 列定义表

| 列名 | 类型 | 是否必填 | 存储语义 | 是否需要 delta | 说明 |
|---|---|---|---|---|---|
| `roundNumber` | 正整型 | 必填 | 所属回合编号 | 否 | 从 1 开始，用于把 shots 和 rounds/kills/damages 关联。 |
| `playerIndex` | 非负整型 | 必填 | 玩家数组下标 | 否 | 引用 `players.json` 的行。 |
| `tick` | 整型数组 | 必填 | 开火发生的服务器 tick | 是 | 首个元素是绝对开火 tick，后续元素为 tick 增量。 |
| `weapon` | 字典整型数组 | 必填 | `weaponDict` 中的武器下标 | 否 | `-1` 表示没有或未知武器。 |
| `x` | 整型数组 | 必填 | 射击者位置 X | 是 | 游戏单位。 |
| `y` | 整型数组 | 必填 | 射击者位置 Y | 是 | 游戏单位。 |
| `z` | 整型数组 | 必填 | 射击者位置 Z | 是 | 游戏单位。 |
| `vx` | 整型数组 | 必填 | 子弹初速度 X | 否 | 游戏单位/秒。 |
| `vy` | 整型数组 | 必填 | 子弹初速度 Y | 否 | 游戏单位/秒。 |
| `vz` | 整型数组 | 必填 | 子弹初速度 Z | 否 | 游戏单位/秒。 |
| `yaw` | 整型数组 | 必填 | 水平视角 | 是 | 单位为 `度 × angleScale`。 |
| `pitch` | 整型数组 | 必填 | 垂直视角 | 是 | 单位为 `度 × angleScale`。 |
| `accuracyPenalty` | 可选整型数组 | 选填 | 精度惩罚 | 否 | 3.1+，无 delta。 |
| `recoilIdx` | 可选整型数组 | 选填 | 后坐力索引 | 否 | 3.1+，无 delta。 |
| `ammo` | 可选整型数组 | 选填 | 弹匣剩余弹药 | 否 | 3.1+，无 delta。 |
| `flags` | 可选整型数组 | 选填 | 射击姿态位图 | 否 | 3.1+，无 delta。 |

Velocity 没有被设计为 delta 的原因很直接：连续两次开火之间的速度不具备可解释的时间连续性。不同子弹之间可能间隔几帧甚至更久，用相邻样本做差分反而会产生误导；真正的子弹运动轨迹不在本流中，而是在其他系统或外部仿真里重建。

### 位置与角度的实际还原顺序

```mermaid
sequenceDiagram
    participant Consumer as "消费者"
    participant Decoder as "decodeDelta"
    participant Track as "ShotTrack"
    participant Meta as "shots.meta"

    Consumer->>Decoder: 传入 x/y/z 差分数组
    Decoder-->>Consumer: 返回原始位置列
    Consumer->>Decoder: 传入 yaw/pitch 差分数组
    Decoder-->>Consumer: 返回原始角度列
    Consumer->>Meta: 读取 coordScale / angleScale
    Meta-->>Consumer: 给出缩放倍数
    Consumer->>Track: 将坐标乘以 coordScale
    Consumer->>Track: 将角度除以 angleScale
    Track-->>Consumer: 得到带物理单位的开火样本
```

该流程的关键在于：**delta 解码发生在 scale 换算之前**。先还原出“已按存储格式缩放过的整型值”，再由消费者显式应用 `coordScale` 与 `angleScale`。这种分离使 schema 不需要假设具体缩放值。

### 示例数组片段说明

下面以符号化方式描述一个最小可用的 shot track，而不是直接写出二进制内容：

- `tick = [t₁, t₂ − t₁, t₃ − t₂]` 还原为 `[t₁, t₂, t₃]`。
- `x = [x₀, Δx₁, Δx₂]` 还原为 `[x₀, x₀ + Δx₁, x₀ + Δx₁ + Δx₂]`。
- `yaw = [a₀, Δa₁, Δa₂]` 还原后需除以 `angleScale` 才能变成十进制度数。
- `vx`、`vy`、`vz` 直接使用，不做差分还原。

### 与 hitPosition、isHeadshot、hitEntity 的关系

需要明确：`shots.json` 本身是**开火采样流**，它的 track 只描述射手的位置、速度和视角，不保证包含命中结果。命中相关信息通常来自 `kills.json`、`damages.json` 以及对应的 bullet trace 计算；`hitEntity` 这类实体级命中目标属于更高维的聚合语义，不应假定它在每行 shot 中都以同种列形式稳定出现。

若某个上游导出确实把命中信息作为附加列提供，则其可用性应被视为**生产者扩展行为**，不能通过标准 schema 强制保证。消费者应按“不存在时降级”的方式处理。

**章节来源**
- [schemas/index.ts:388-450](file://schemas/index.ts#L388-L450)
- [schemas/index.ts:452-480](file://schemas/index.ts#L452-L480)
- [spec/shots.schema.json:1-183](file://spec/shots.schema.json#L1-L183)
- [parser/index.ts:1-44](file://parser/index.ts#L1-L44)

## Replay 流：按轮次的帧序列玩家轨道

### 分层结构

`replay.json` 是包内的统一玩家状态流。它从外层 `meta`，到中层的 `weaponDict` 与 `placeDict`，再到 `rounds`，最后在每轮中为每个玩家维护一组长度一致的 parallel array。

```mermaid
graph TB
    Root["replay.json"] --> Meta["meta<br/>sampleRate / tickrate / coordScale / angleScale"]
    Root --> WeaponDict["weaponDict"]
    Root --> PlaceDict["placeDict"]
    Root --> Rounds["rounds[]"]
    Rounds --> RoundObj["一轮回放"]
    RoundObj --> StartTick["startTick"]
    RoundObj --> TickStep["tickStep"]
    RoundObj --> FrameCount["frameCount"]
    RoundObj --> Players["players[] ReplayPlayerTrack"]
    Player["ReplayPlayerTrack"] --> PosCols["x y z"]
    Player --> AngleCols["yaw pitch"]
    Player --> StateCols["hp armor money weapon place flash flags grenades ammo"]
```

### ReplayPlayerTrack 的列定义

| 列名 | 类型 | 是否必填 | 存储语义 | 是否需要 delta |
|---|---|---|---|---|
| `playerIndex` | 非负整型 | 必填 | 引用 `players.json` | 否 |
| `x` | 整型数组 | 必填 | 位置 X | 是 |
| `y` | 整型数组 | 必填 | 位置 Y | 是 |
| `z` | 整型数组 | 必填 | 位置 Z | 是 |
| `yaw` | 整型数组 | 必填 | 水平视角 | 是 |
| `pitch` | 整型数组 | 必填 | 垂直视角 | 是 |
| `hp` | 整型数组 | 必填 | 生命值，0–100 | 否 |
| `armor` | 整型数组 | 必填 | 护甲，0–100 | 否 |
| `money` | 整型数组 | 必填 | 现金余额 | 是 |
| `equipValue` | 整型数组 | 必填 | 当前装备价值 | 是 |
| `weapon` | 整型数组 | 必填 | `weaponDict` 下标 | 否 |
| `place` | 整型数组 | 必填 | `placeDict` 下标 | 否 |
| `flash` | 整型数组 | 必填 | 闪光剩余时间（十分之一秒） | 否 |
| `flags` | 整型数组 | 必填 | 生存/持包/穿防具/开镜/行走/空中/蹲伏/装弹位图 | 否 |
| `grenades` | 字符串二维数组 | 可选 | 每帧手持手雷 | 否 |
| `ammo` | 整型数组 | 可选 | 3.1+ 弹匣剩余弹药 | 否 |

其中 `flags` 的二进制语义与 schema 中暴露的常量一致，例如存活标志、持有炸弹、持有拆包器、持有头盔、开镜、走路、空中、蹲伏和正在装弹等状态均可以用位掩码组合判断。

### sampleRate 如何决定帧密度

`replay.meta.sampleRate` 是复现流的每秒帧数。schema 把它声明为正整型。默认复现场景通常是每秒 8 帧，也就是说每隔若干个 tick 才记录一帧。

帧号与 tick 的关系由 `round.startTick` 和 `round.tickStep` 共同决定：第 `i` 帧对应 `startTick + i * tickStep`。若 `tickStep = 1`，则每 tick 都有样本；若 `tickStep` 更大，则是降采样后的稀疏视图。

`--research` 研究画像导出之所以会改变这个采样密度，是因为研究画像需要比常规分析更高的时间分辨率。当导出配置开启全 tick 研究模式时，`replay.meta.sampleRate` 通常接近 demo 的 `tickrate`，从而让每 tick 的位置和角度都能进入流中，使后续反应时间计算具备足够细节。

```mermaid
flowchart TD
    DemoTickrate["demo tickrate"] --> ResearchProfile["研究画像导出选项"]
    ResearchProfile --> ChooseSampleRate["选择 sampleRate"]
    ChooseSampleRate --> Low["低采样率：适合热区与经济曲线"]
    ChooseSampleRate --> High["高采样率：接近 tickrate"]
    High --> Dense["frameCount 更大、tickStep 更小"]
    Low --> Sparse["frameCount 更小、tickStep 更大"]
    Dense --> ResearchAnalysis["适合毫秒级时序特征提取"]
    Sparse --> Analytics["适合统计与分析"]
```

### 与 --research 的关系

`replay.json` 虽然也可服务于一般分析，但真正承担“研究画像”职责的是另外两个角色：

1. `replay.meta.sampleRate` 决定了时间轴密度；
2. `duels.json` 以锚点为中心提供完整时间网格上的战斗快照。

也就是说，`--research` 并不是只在 `replay.json` 中改了一个字段，而是同时提升了时间采样密度，并在必要情况下生成 `duels.json`。消费者不应仅凭存在性判断研究画像质量；应当比较 `meta.sampleRate`、`meta.tickrate` 与 `round.tickStep`。

**章节来源**
- [schemas/index.ts:481-640](file://schemas/index.ts#L481-L640)
- [spec/replay.schema.json:1-323](file://spec/replay.schema.json#L1-L323)

## Duels 流：围绕伤害事件的战斗窗口

### 窗口形成规则

`duels.json` 的目标是回答一个问题：在玩家发生击杀或受到伤害时，他们前后各多少时间内处于什么状态？

窗口的构建分为三步：

1. **生成锚点。** 每场伤害或击杀都会产生一个 anchor，包含 `kind`、发生 `tick`、攻击者下标和受害者下标。
2. **按毫秒展开。** 对每个 anchor，构造以它为心的时间区间，即 `[anchor.tick − windowBeforeMs, anchor.tick + windowAfterMs]`。这些毫秒需要转换为 tick 范围。
3. **合并重叠区间。** 同一回合内互相覆盖的区间会合并成一个 `windows` 条目，使得同一场交火的起止更加集中。

因此，`duels.windows[].startTick` 和 `duels.windows[].endTick`（后者可由 `startTick + frameCount * tickStep − 1` 推断）并不只是单发击杀时刻，而是一段合并后的战斗时间段。

```mermaid
flowchart TD
    Kill["击杀或伤害事件"] --> Anchor["生成锚点"]
    Anchor --> Expand["以 windowBeforeMs / windowAfterMs 展开毫秒区间"]
    Expand --> Convert["把毫秒转换为 tick 区间"]
    Convert --> Group["按 roundNumber 分组"]
    Group --> Overlap{"同一回合内是否有重叠"}
    Overlap -->|是| Merge["合并成一段窗口"]
    Overlap -->|否| KeepSingle["保留单段窗口"]
    Merge --> Collect["收集所有存活玩家"]
    KeepSingle --> Collect
    Collect --> Window["输出 DuelWindow"]
```

### DuelWindow 与 DuelPlayerTrack 的列定义

| 列名 | 所在对象 | 类型 | 是否必填 | 存储语义 | 是否需要 delta |
|---|---|---|---|---|---|
| `roundNumber` | DuelWindow | 正整型 | 必填 | 回合编号 | 否 |
| `startTick` | DuelWindow | 正整型 | 必填 | 窗口起始 tick | 否 |
| `tickStep` | DuelWindow | 正整型 | 必填 | 该窗口内相邻帧的 tick 步长 | 否 |
| `frameCount` | DuelWindow | 非负整型 | 必填 | 该窗口包含的帧数 | 否 |
| `anchors` | DuelWindow | 锚点数组 | 必填且至少一个 | 锚定该窗口的伤害或击杀事件 | 否 |
| `players` | DuelWindow | 玩家轨道数组 | 必填 | 窗口内相关玩家 | 否 |
| `playerIndex` | DuelPlayerTrack | 非负整型 | 必填 | 引用 `players.json` | 否 |
| `x` | DuelPlayerTrack | 整型数组 | 必填 | 位置 X | 是 |
| `y` | DuelPlayerTrack | 整型数组 | 必填 | 位置 Y | 是 |
| `z` | DuelPlayerTrack | 整型数组 | 必填 | 位置 Z | 是 |
| `yaw` | DuelPlayerTrack | 整型数组 | 必填 | 水平视角 | 是 |
| `pitch` | DuelPlayerTrack | 整型数组 | 必填 | 垂直视角 | 是 |
| `hp` | DuelPlayerTrack | 整型数组 | 必填 | 生命值，0–100 | 否 |
| `flash` | DuelPlayerTrack | 整型数组 | 必填 | 闪光剩余时间（十分之一秒） | 否 |
| `flags` | DuelPlayerTrack | 可选整型数组 | 选填 | 战斗姿态位图 | 否 |

注意 `DuelPlayerTrack` 相比 `ReplayPlayerTrack` 更窄：它侧重位置和视觉状态，不再重复包含 `armor`、`money`、`equipValue`、`weapon`、`place`、`grenades` 等经济或道具信息。这不是遗漏，而是针对“反应时间与对决轨迹”目标的精简优化。

### 起止 tick 的计算方式

`duels.windows[].startTick` 由合并后的最早锚点区间起点决定；`frameCount` 与 `tickStep` 共同决定结束侧。若一个窗口的 `tickStep = 1`，则它近似全 tick 密度；若大于 1，则属于降采样视图，但仍在同一回合的合并战斗区间内。

```mermaid
stateDiagram-v2
    [*] --> 锚点生成
    锚点生成 --> 毫秒展开
    毫秒展开 --> 转成 tick 区间
    转成 tick 区间 --> 同回合合并
    同回合合并 --> 收集窗口内存活玩家
    收集窗口内存活玩家 --> 窗口就绪
    窗口就绪 --> [*]
```

### 与 --research 的触发关系

`duels.json` 在 manifest 中被标记为可选，并特别注释说明它是**全 tick 战斗窗口流，面向反应时间研究**。这意味着：

- 普通导出可以不产出该文件；
- `--research` 选项会要求导出器生成锚点与窗口；
- 消费者应以 `manifest.files.duels` 的存在性与有效性作为可用信号。

此外，窗口还受 `meta.windowBeforeMs` 与 `meta.windowAfterMs` 控制，这两个字段定义了锚点事件向前的观察范围和向后延续的研究范围。

**章节来源**
- [schemas/index.ts:612-700](file://schemas/index.ts#L612-L700)
- [spec/duels.schema.json:1-225](file://spec/duels.schema.json#L1-L225)

## 解码流程与 --research 触发关系

### 三个流的共同解码路径

```mermaid
flowchart LR
    Zip["ZIP 包"] --> Manifest["manifest.json"]
    Manifest --> KeySchema["SCHEMAS_BY_KEY"]
    KeySchema --> ShotsPath["shots.json"]
    KeySchema --> ReplayPath["replay.json"]
    KeySchema --> DuelsPath["duels.json"]
    ShotsPath --> DeltaDecode["decodeDelta 还原位置与角度"]
    ReplayPath --> DeltaDecode
    DuelsPath --> DeltaDecode
    DeltaDecode --> Scale["应用 coordScale / angleScale"]
    Scale --> Physics["可消费的物理单位数据"]
```

上述流程由参考解析器承担：它先用 Zod schema 校验结构，再允许消费端按需调用 `decodeDelta`。解析器内部还保留了播放回放玩家轨迹的解码接口类型，用于把 tick、x、y、z、yaw、pitch、hp、flash 还原成单帧对象。

### 与 --research 的整体配合

```mermaid
flowchart TD
    Demo["CS2 demo"] --> Exporter["演示导出器"]
    Exporter --> Basic["基础必需文件"]
    Exporter --> ResearchMode["--research 研究模式"]
    ResearchMode --> HighSample["提高 replay meta.sampleRate"]
    ResearchMode --> CreateDuels["生成 duels.json"]
    ResearchMode --> MoreAnchors["扩大 windowBeforeMs / windowAfterMs"]
    HighSample --> DetailedTimeline["高时间分辨率轨迹"]
    CreateDuels --> ReactionAnalysis["反应时间分析与决斗对比"]
```

消费者不应只检查 `duels.json` 是否存在，还应检查三项一致性：

1. `meta.sampleRate` 是否明显高于低采样回放；
2. `windowBeforeMs` 与 `windowAfterMs` 是否足以覆盖需要的刺激前后区间；
3. `tickStep` 是否足够小，使得首射延迟测量不受采样间隔主导。

### 三种流各自的“必须显式还原”的点

| 流 | 必须调用的 decodeDelta 列 | 必须额外应用 |
|---|---|---|
| `shots` | `tick`、`x`、`y`、`z`、`yaw`、`pitch` | `coordScale`、`angleScale` |
| `replay` | 每个玩家的 `x`、`y`、`z`、`yaw`、`pitch`、`money`、`equipValue` | `coordScale`、`angleScale`、`startTick`、`tickStep` |
| `duels` | 每个窗口中玩家的 `x`、`y`、`z`、`yaw`、`pitch` | `coordScale`、`angleScale`、窗口 `startTick`、`tickStep` |

这三个流都遵循同一条约束：**JSON Schema 只负责“形状合法”，不负责“数值含义”**。因此 schema 中没有 `absoluteCoordinate`、`physicalAngle`、`decodedMoney` 这类最终类型；最终语义必须由消费代码还原。

**章节来源**
- [parser/index.ts:1-44](file://parser/index.ts#L1-L44)
- [parser/index.ts:46-100](file://parser/index.ts#L46-L100)
- [schemas/index.ts:690-726](file://schemas/index.ts#L690-L726)
- [spec/replay.schema.json:1-60](file://spec/replay.schema.json#L1-L60)
- [spec/duels.schema.json:1-60](file://spec/duels.schema.json#L1-L60)

## 消费者注意事项与常见问题排查

### 必须遵守的规则

- 不要直接把 `x`、`y`、`z`、`yaw`、`pitch` 当作物理量；先 `decodeDelta`，再乘 `coordScale`、除以 `angleScale`。
- 不要对 `vx`、`vy`、`vz` 做差分还原；它们是开火瞬间的速度估计，不是位置差分。
- 不要假设 `duels` 与 `replay` 的帧索引可以直接跨文件对齐；必须先各自通过 `startTick` 与 `tickStep` 转为 tick。
- 不要在 `duels` 中查找 `armor`、`money`、`equipValue`；那些列属于 `replay` 的更完整玩家快照。
- 不要把 `hitPosition`、`isHeadshot`、`hitEntity` 当作 `shots.json` 的标准化必填列；命中语义主要位于 `kills.json`、`damages.json` 或其他下游产物。

### 常见错误及原因

| 现象 | 可能原因 | 修复方向 |
|---|---|---|
| 位置呈阶梯状偏移 | 对 delta 数组做了减法而非前缀和 | 改为从第一个元素开始的累加还原。 |
| 角度异常大或负得离谱 | 没有除以 `angleScale` | 还原后再除以 `meta.angleScale`。 |
| 地图内距离看起来像小数厘米 | 忽略了 `coordScale` | 还原后再乘以 `meta.coordScale`。 |
| 帧号与 kill tick 对不上 | 用 frameIndex 直接比较 | 先乘以 `tickStep` 再加 `startTick`。 |
| `duels` 缺失却预期有研究数据 | 导出未启用研究模式 | 使用 `--research` 重新导出，并检查 `manifest.files.duels`。 |
| 窗口太短，看不到死亡后果 | `windowAfterMs` 太小 | 调整研究导出配置或自行拼接多个窗口。 |
| 窗口过多，单个交火被拆分 | 相邻伤害过于分散 | 确认同一回合的 anchor 是否被正确合并。 |
| `flags` 位判断错误 | 按位判断写法不正确 | 使用对应 FLAG_* 常量并按 bit 判断。 |

### 推荐消费模板

一个稳健的消费者应该先拿到 `meta`，再对所有 delta 列执行批量解码，最后统一应用缩放。推荐的顺序是：

1. 读取 `meta.coordScale` 与 `meta.angleScale`。
2. 读取 `startTick` 与 `tickStep`。
3. 对位置与角度列执行 `decodeDelta`。
4. 把价格类 delta 列也还原为余额。
5. 计算最终 tick：`tick(startTick, frameCount, tickStep)`。
6. 将位置乘以 `coordScale`，将角度除以 `angleScale`。
7. 再把 shots、replay、duels 与 rounds/kills/damages 对齐。

**章节来源**
- [schemas/index.ts:388-480](file://schemas/index.ts#L388-L480)
- [schemas/index.ts:481-700](file://schemas/index.ts#L481-L700)
- [parser/index.ts:1-100](file://parser/index.ts#L1-L100)
- [spec/shots.schema.json:120-175](file://spec/shots.schema.json#L120-L175)
- [spec/replay.schema.json:60-120](file://spec/replay.schema.json#L60-L120)
- [spec/duels.schema.json:60-130](file://spec/duels.schema.json#L60-L130)

## 结论

三个高吞吐流文件共享同一个“紧凑整数 + delta 编码”契约，但它不能被 JSON Schema 完全表达。理解这一点可以避免大量隐蔽 bug：

- `shots.json` 把开火时间、玩家位置、速度和视角存为列式数组，其中位置与角度是 delta，速度是每发射击的独立估计；
- `replay.json` 把玩家的生命值、护甲、金钱、武器、位置与视角组织为按轮的平行帧序列，`sampleRate` 与 `tickStep` 决定时间密度；
- `duels.json` 以 kill 或 damage 为锚点生成毫秒窗口，并把窗口内存活玩家的状态压缩成紧凑帧。

最终的可消费数据并不存在于 JSON 本身，而存在于**JSON + schema 校验 + `decodeDelta` + meta 缩放**的组合契约中。消费者只要严格遵循这条契约，就可以在不引入运行时 float 膨胀的前提下，从高吞吐导出中获得精确的空间、时间和状态信息。