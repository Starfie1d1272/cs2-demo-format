# v3 ZIP 包结构与四分组约定

<cite>
**本文档引用的文件**   
- [package.rs](file://crates/cs2df/src/package.rs)
- [validate.rs](file://crates/cs2df/src/validate.rs)
- [lib.rs](file://crates/cs2df/src/lib.rs)
- [manifest.json](file://fixtures/v3-mid/manifest.json)
- [match.json](file://fixtures/v3-mid/match.json)
- [manifest.schema.json](file://spec/manifest.schema.json)
- [diff-v3-zip.ts](file://scripts/diff-v3-zip.ts)
</cite>

## 目录

1. [概述](#概述)
2. [ZIP 顶层结构](#zip-顶层结构)
3. [四组文件的职责与必要性](#四组文件的职责与必要性)
4. [强制文件与可选扩展](#强制文件与可选扩展)
5. [文件命名、键值映射与压缩策略](#文件命名键值映射与压缩策略)
6. [导出链路中的 ZIP 写入过程](#导出链路中的-zip-写入过程)
7. [基于 manifest 的校验流程](#基于-manifest-的校验流程)
8. [典型展开结构示例](#典型展开结构示例)
9. [常见问题与排查建议](#常见问题与排查建议)

## 概述

`cs2-demo-format` 版本三的导出产物是单个 `match.zip`。该归档不采用文件夹组织，而是由一组并列的 JSON 文档构成。真正决定“这个压缩包是否合法”的核心声明是根级的 `manifest.json`；它通过 `files` 字段把逻辑数据表（如 `kills`）与实际存储文件名（如 `kills.json`）绑定起来。

这种设计的优点是：

- 消费端不需要硬编码文件名集合，只读取一份清单即可枚举数据表。
- 校验器可以区分“必须存在”的数据表和“允许缺失”的辅助表。
- 可选能力（例如回放轨迹、对枪窗口、开火记录或武器字典）不会破坏基础包的兼容性。

本文从顶层视角说明 v3 ZIP 的组成规则，并以仓库中已实现的 Rust 包构建器与校验器为依据，避免对未实现行为进行推测。

**本节不涉及具体源码行引用。**

## ZIP 顶层结构

一个合法的 match.zip 在 ZIP 内部保持扁平布局：所有条目均位于归档根级，没有子目录。其内容可分为三个层次。

| 层次 | 内容 | 作用 |
|---|---|---|
| 元数据层 | `manifest.json` | 声明 schema 版本、导出工具、解析器、地图信息、时钟频率以及全部数据表的文件映射 |
| 核心数据层 | `match.json`、`players.json`、`rounds.json` | 比赛结构、玩家身份与队伍划分、回合生命周期 |
| 事件与聚合层 | `kills.json`、`damages.json`、`blinds.json`、`bombs.json`、`grenades.json`、`clutches.json`、`player-stats.json`、`player-economies.json` | 比赛事件记录及跨回合聚合结果 |
| 流式与可选扩展层 | `shots.json`、`replay.json`、`duels.json`、`weapons.json` | 高频采样数据及可选扩展 |

`manifest.json` 本身既是最强的契约声明，又是整个包的入口。其他 JSON 文件不应互相包含相对路径引用；跨表关联应使用玩家索引、回合编号、事件标识等可重建的轻量键。

```mermaid
graph TB
    Manifest["manifest.json<br/>schemaVersion 与 files 映射"]
    Match["match.json<br/>比赛基本信息"]
    Players["players.json<br/>玩家与队伍成员"]
    Rounds["rounds.json<br/>回合生命周期"]
    Stats["player-stats.json<br/>玩家统计聚合"]
    Economy["player-economies.json<br/>经济状态序列"]
    Kills["kills.json<br/>击杀事件"]
    Damages["damages.json<br/>伤害事件"]
    Blinds["blinds.json<br/>闪光致盲"]
    Bombs["bombs.json<br/>炸弹爆炸"]
    Grenades["grenades.json<br/>投掷物轨迹"]
    Clutches["clutches.json<br/>残局判定"]
    Shots["shots.json<br/>开火采样"]
    Replay["replay.json<br/>位置与装备回溯"]
    Duels["duels.json<br/>对枪窗口"]
    Weapons["weapons.json<br/>武器命名映射"]

    Manifest --> Match
    Manifest --> Players
    Manifest --> Rounds
    Manifest --> Stats
    Manifest --> Economy
    Manifest --> Kills
    Manifest --> Damages
    Manifest --> Blinds
    Manifest --> Bombs
    Manifest --> Grenades
    Manifest --> Clutches
    Manifest --> Shots
    Manifest --> Replay
    Manifest --> Duels
    Manifest --> Weapons

    Match --> Rounds
    Players --> Rounds
    Rounds --> Kills
    Rounds --> Damages
    Rounds --> Blinds
    Rounds --> Bombs
    Rounds --> Grenades
    Rounds --> Clutches
    Players --> Stats
    Rounds --> Economy
    Players --> Shots
    Players --> Replay
    Players --> Duels
    Weapons --> Shots
    Weapons --> Replay
```

**图示来源** 
- [manifest.schema.json:120-179](file://spec/manifest.schema.json#L120-L179)
- [validate.rs:16-21](file://crates/cs2df/src/validate.rs#L16-L21)
- [validate.rs:23-24](file://crates/cs2df/src/validate.rs#L23-L24)

**章节来源**
- [manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)

## 四组文件的职责与必要性

虽然仓库并未把这四组写在同一个常量列表里，但 `manifest.schema.json` 的 `files.required` 与 `validate.rs` 中的必填键集合共同构成了稳定的分组语义。将文件按用途归类有助于理解“哪些能省、哪些不能省”。

### identity 组：身份与时间轴基础

identity 组提供整场比赛可被还原的基础坐标。它们是后续所有事件的解析前提。

| 文件 | 逻辑键 | 责任 |
|---|---|---|
| `manifest.json` | 清单根 | 唯一权威的文件清单和 schema 版本 |
| `match.json` | `match` | 地图、时钟频率、时长、双方队伍名称与比分 |
| `players.json` | `players` | 玩家 SID、显示名、队伍标签与玩家索引 |
| `rounds.json` | `rounds` | 每回合编号、起止 tick、冻结结束时间与存活方 |

这四个键中，`match`、`players`、`rounds` 为强制项；`manifest.json` 则不属于 `files` 映射，它是 ZIP 与目录两种读取方式共有的前置契约。

### events 组：比赛事件序列

events 组描述比赛中发生的离散行为。它们以数组形式记录事件行，每条事件通常携带回合号、tick、玩家索引或道具标识等定位字段。

| 文件 | 逻辑键 | 必要性与用途 |
|---|---|---|
| `kills.json` | `kills` | 强制。连接死亡者与攻击者、武器与回合 |
| `damages.json` | `damages` | 强制。伤害数值、护甲削减与交互玩家 |
| `blinds.json` | `blinds` | 强制。闪光弹命中导致的目标暂时失明 |
| `bombs.json` | `bombs` | 强制。拆弹阶段的关键爆炸点事件 |
| `grenades.json` | `grenades` | 强制。高爆、烟雾、燃烧等投掷物的完整轨迹 |
| `clutches.json` | `clutches` | 强制。通过击杀时序推导出的残局结论 |

这六个键均出现在必填列表中，因此标准 v3 包应当同时提供。

### aggregates 组：跨回合聚合结果

aggregates 组不是原始事件，而是根据事件与回合边界重新汇总的结果。优势是下游分析无需重跑完整聚合。

| 文件 | 逻辑键 | 必要性与用途 |
|---|---|---|
| `player-stats.json` | `playerStats` | 强制。按玩家、回合、战术回合、手枪回合等维度统计 |
| `player-economies.json` | `playerEconomies` | 强制。玩家在每个采样点的金钱与经济价值 |

这两张表使“某个玩家在第三手枪回合的经济曲线”这类查询无需重放 demo。

### streams 组：高频采样与可选扩展

streams 组的数据量可能显著大于事件表，因此适合按需生成。导出不产生这些表并不会让包成为非法 v3 包。

| 文件 | 逻辑键 | 必要性与用途 |
|---|---|---|
| `shots.json` | `shots` | 可选。开火样本、方向、后坐力与子弹轨迹字段 |
| `replay.json` | `replay` | 可选。带位置、血量、护甲、金钱与武器的逐帧轨迹 |
| `duels.json` | `duels` | 可选。以攻击者和受害者为中心的对枪时间窗口 |
| `weapons.json` | `weapons` | 可选扩展。将武器数值索引还原为可读名称 |

其中 `weapons.json` 特别值得单独说明：它不是 replay 或 shots 的严格输入，但可被多个高频表作为键名还原的字典使用。校验模块把它纳入 `OPTIONAL_KEYS`，意味着缺失时只会发出警告，不会直接判为失败。

**章节来源**
- [manifest.schema.json:120-179](file://spec/manifest.schema.json#L120-L179)
- [validate.rs:16-21](file://crates/cs2df/src/validate.rs#L16-L21)
- [validate.rs:23-24](file://crates/cs2df/src/validate.rs#L23-L24)

## 强制文件与可选扩展

可以从三个层面理解强制与可选关系：schema 定义层、导入产出层和校验层。

### 强制项

以下项目在合法包中被要求：

- `manifest.json`：ZIP 不存在即直接报错。
- `match.json`：对应逻辑键 `match`。
- `players.json`：对应逻辑键 `players`。
- `rounds.json`：对应逻辑键 `rounds`。
- `player-stats.json`：对应逻辑键 `playerStats`。
- `player-economies.json`：对应逻辑键 `playerEconomies`。
- `kills.json`：对应逻辑键 `kills`。
- `damages.json`：对应逻辑键 `damages`。
- `blinds.json`：对应逻辑键 `blinds`。
- `bombs.json`：对应逻辑键 `bombs`。
- `grenades.json`：对应逻辑键 `grenades`。
- `clutches.json`：对应逻辑键 `clutches`。

`manifest.schema.json` 中 `files` 的 `required` 数组仅包含除 `manifest.json` 之外的上述 11 个逻辑键。

### 可扩展项

以下键属于允许缺失的集合：

- `shots`
- `replay`
- `duels`
- `weapons`

当导出器无法生成对应数据时，可以跳过写入；校验阶段若发现“清单声明了该 key 但 ZIP 缺少对应文件”，会将其转为告警而非错误。

### schemaVersion 约束

版本字段必须是以下两者之一：

- `cs2-demo-format/3.0`
- `cs2-demo-format/3.1`

校验器显式比较这两个字符串，不接受任意 3.x 后缀。

```mermaid
flowchart TD
    Start(["进入 validate_zip"]) --> OpenZip["打开 ZIP 并列举文件"]
    OpenZip --> CheckManifest{"是否存在 manifest.json"}
    CheckManifest -->|"否"| Fail["记录缺失错误并返回"]
    CheckManifest -->|"是"| LoadManifest["读取并验证 manifest 模式"]
    LoadManifest --> ReadFiles["读取 manifest.files 映射"]
    ReadFiles --> RequiredKeys["逐项检查必填逻辑键"]
    RequiredKeys --> UnknownKeys["检查是否存在未知逻辑键"]
    UnknownKeys --> MapCheck["逐一比对清单 key 与 ZIP 内真实文件"]
    MapCheck --> RequiredMissing{"必填 key 对应文件是否缺失"}
    RequiredMissing -->|"是"| RequiredError["记录强制缺失错误"]
    RequiredMissing -->|"否"| OptionalMissing{"可选 key 是否缺失"}
    OptionalMissing -->|"是"| Warning["记录可选缺失告警"]
    OptionalMissing -->|"否"| SchemaValidate["按逻辑 key 匹配 schema 并校验"]
    SchemaValidate --> PackageQa["执行跨表一致性检查"]
    RequiredError --> PackageQa
    Warning --> PackageQa
    PackageQa --> Done(["输出结果"])
```

**图示来源**
- [validate.rs:130-160](file://crates/cs2df/src/validate.rs#L130-L160)
- [validate.rs:160-200](file://crates/cs2df/src/validate.rs#L160-L200)

**章节来源**
- [manifest.schema.json:120-179](file://spec/manifest.schema.json#L120-L179)
- [validate.rs:130-200](file://crates/cs2df/src/validate.rs#L130-L200)

## 文件命名、键值映射与压缩策略

### 逻辑 key 与物理文件名

v3 ZIP 不依赖目录路径进行归类，而是用 `manifest.json` 的 `files` 做逻辑名到物理名的统一映射。逻辑 key 一律采用驼峰风格，例如 `playerStats` 与 `playerEconomies`；而对应的实际文件名又采用不同的连字符命名习惯，例如 `player-stats.json` 与 `player-economies.json`。

| 逻辑键 | ZIP 内文件名 |
|---|---|
| `match` | `match.json` |
| `players` | `players.json` |
| `rounds` | `rounds.json` |
| `playerStats` | `player-stats.json` |
| `playerEconomies` | `player-economies.json` |
| `kills` | `kills.json` |
| `damages` | `damages.json` |
| `blinds` | `blinds.json` |
| `bombs` | `bombs.json` |
| `grenades` | `grenades.json` |
| `clutches` | `clutches.json` |
| `shots` | `shots.json` |
| `replay` | `replay.json` |
| `duels` | `duels.json` |
| `weapons` | `weapons.json` |

注意 `player-stats.json` 和 `player-economies.json` 是唯一一对逻辑 key 与文件名不一致的情况。消费端若直接用逻辑 key 拼接路径，会得到错误的文件名。

### 压缩级别默认策略

导出器使用 ZipWriter 的 Deflate 压缩方法；只有当 `compress_level` 为 0 时才回退到 `Stored` 无压缩模式。默认导出选项把压缩级别设为 3。

压缩选择由上层传入的 `compress_level` 决定：

1. 收到打包请求后，最终参数传给 `build_package_streaming`。
2. 写入 ZIP 前构造压缩方法与 SimpleFileOptions。
3. 若级别大于 0，再写入压缩级别。
4. 每个文件条目复用同一份 options 实例写入。

这意味着普通导出会产生体积更小的 deflate 输出；测试、调试或特殊下游需求才应关闭压缩。

```mermaid
flowchart LR
    Export["export_demo_merged_with_target"] --> Params["确定 sample_rate<br/>window_before_ms<br/>window_after_ms<br/>compress_level"]
    Params --> Build["build_package_streaming"]
    Build --> Options["根据 compress_level 选择 Stored 或 Deflated"]
    Options --> Zip["ZipWriter 串行写入"]
    Zip --> Metadata["先写入 manifest.json"]
    Zip --> Core["写入 match.json、players.json、rounds.json"]
    Zip --> Events["写入事件与聚合表"]
    Zip --> Streams["条件写入 shots、replay、duels"]
    Zip --> Weapons["条件写入 weapons.json"]
    Zip --> Finish["finish 与持久化"]
```

**图示来源**
- [package.rs:40-80](file://crates/cs2df/src/package.rs#L40-L80)
- [package.rs:416-445](file://crates/cs2df/src/package.rs#L416-L445)
- [package.rs:460-489](file://crates/cs2df/src/package.rs#L460-L489)

**章节来源**
- [package.rs:40-80](file://crates/cs2df/src/package.rs#L40-L80)
- [package.rs:416-489](file://crates/cs2df/src/package.rs#L416-L489)
- [manifest.json:1-1](file://fixtures/v3-mid/manifest.json#L1-L1)

## 导出链路中的 ZIP 写入过程

`package.rs` 承担了“demo → 中间模型 → JSON → ZIP”的最终落盘职责。其控制流可拆解为五个阶段。

### 第一阶段：准备 demo 引用与解析参数

函数首先处理 demo hash：单个 demo 直接计算 SHA-256；多个 demo 会把各文件的 hash 合并进同一个 hasher。随后按 sample_rate、research 标志和时间窗口构造解析选项，并调用 demo 解析或 demo 合并。

### 第二阶段：拼装全部中间数据

构建过程依次生成玩家、回合、击杀、投掷物、武器、致盲、伤害、残局、经济、玩家统计、炸弹事件和比赛信息。每一次构建完成后都会向 timing 表记录耗时指标。

这一阶段的关键点是：`shots`、`replay`、`duels`、`weapons` 都来自 optional 类型或空集合判断，因此天然支持部分缺失。

### 第三阶段：建立 files 映射

这是 manifest 内容的主要来源。导出器按固定顺序插入七类基础文件，然后仅在数据非空时追加四项可选文件。由于使用的是有序映射，manifest 内的条目顺序稳定，有利于差分比较。

### 第四阶段：构造 Manifest 元数据

manifest 包含 schema 版本、导出器名称与版本、解析器名称与版本、demo hash 和源文件名、地图名、tickrate、导出时间以及 files 映射。schemaVersion 由 `SCHEMA_VERSION` 常量提供，当前代码中声明为 `cs2-demo-format/3.1`。

### 第五阶段：流式写入 ZIP

ZIP 写入采用临时文件加外部 commit 的模式。外层使用 `BufWriter` 包装 `ZipWriter`，逐个条目写入 JSON 对象，最后调用 finish。成功完成后把 ZIP 字节长度和元信息交给 commit 闭包持久化为目标路径。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Package as "export_demo_merged_with_target"
    participant Builder as "build_package_streaming"
    participant Zip as "ZipWriter"
    participant Commit as "持久化提交"

    Caller->>Package: "传入 demo 路径与导出选项"
    Package->>Package: "计算 demo hash"
    Package->>Package: "构造解析选项"
    Package->>Builder: "开始构建数据包"
    Builder->>Builder: "构建玩家、回合、事件与聚合数据"
    Builder->>Builder: "生成 manifest.files 映射"
    Builder->>Zip: "写入 manifest.json"
    Builder->>Zip: "写入 match.json、players.json、rounds.json"
    Builder->>Zip: "写入事件与聚合表"
    Builder->>Zip: "条件写入 shots、replay、duels"
    Builder->>Zip: "条件写入 weapons.json"
    Builder-->>Package: "返回 ZIP 大小与元信息"
    Package->>Commit: "提交临时 ZIP 为目标文件"
    Commit-->>Caller: "完成输出"
```

**图示来源**
- [package.rs:120-180](file://crates/cs2df/src/package.rs#L120-L180)
- [package.rs:180-410](file://crates/cs2df/src/package.rs#L180-L410)
- [package.rs:416-489](file://crates/cs2df/src/package.rs#L416-L489)

**章节来源**
- [package.rs:120-180](file://crates/cs2df/src/package.rs#L120-L180)
- [package.rs:180-489](file://crates/cs2df/src/package.rs#L180-L489)

## 基于 manifest 的校验流程

`validate.rs` 同时支持 zip 模式与目录 fixture 模式，二者共用同一套 schema 加载与校验逻辑。校验依赖 manifest 的方式主要体现在三个环节。

### 第一环：manifest 存在性及其模式校验

无论哪种模式，都需要 manifest 作为校验起点。zip 模式下，如果归档根缺少 `manifest.json`，会在尝试读取任何数据文件之前直接失败。接着，校验器根据 key 查找内嵌 schema，并对 manifest 执行 JSON Schema 校验。

### 第二环：files 映射完整性校验

这是 manifest 最直接的作用。校验器读取 `files` 映射后：

1. 遍历必填键集合，检查每一个必填逻辑 key 是否存在于映射中。
2. 遍历映射的所有 key，检查是否为 schema 允许的已知键。
3. 对每个 key 对应的字符串文件名，检查 ZIP 中是否真的存在该文件。
4. 必填 key 缺失对应文件记为错误；可选 key 缺失对应文件记为告警。

### 第三环：按逻辑 key 匹配 schema 并读入数据

对于清单中存在的每一项，校验器先用文件名字符串从 ZIP 中读取 JSON，再使用与 `key` 绑定的 schema 再次校验数据结构。成功读取的行会以逻辑 key 作为索引进入后续的跨表 QA 流程。

```mermaid
flowchart TD
    Input(["ZIP 路径"]) --> LoadValidators["加载 manifest 与各数据表 schema"]
    LoadValidators --> ReadArchive["枚举 ZIP 中的所有文件条目"]
    ReadArchive --> ManifestExists{"manifest.json 是否存在"}
    ManifestExists -->|"否"| MissingManifest["报告缺失"]
    ManifestExists -->|"是"| ValidateSchema["校验 manifest.json 自身"]
    ValidateSchema --> ExtractFiles["提取 manifest.files"]
    ExtractFiles --> CheckRequired["校验必填逻辑 key"]
    CheckRequired --> CheckUnknown["校验未知逻辑 key"]
    CheckUnknown --> IterateMap["遍历文件映射"]
    IterateMap --> FileExists{"ZIP 中存在该文件名"}
    FileExists -->|"必填且缺失"| Error["标记缺失错误"]
    FileExists -->|"可选且缺失"| Warn["标记缺失告警"]
    FileExists -->|"存在"| ReadValue["读取 JSON 文本"]
    ReadValue --> ApplySchema["使用该逻辑 key 的 schema 校验"]
    ApplySchema --> Collect["归入 data_by_key"]
    Error --> Collect
    Warn --> Collect
    Collect --> CrossCheck["执行 package_qa 跨表一致性检查"]
```

**图示来源**
- [validate.rs:60-130](file://crates/cs2df/src/validate.rs#L60-L130)
- [validate.rs:130-200](file://crates/cs2df/src/validate.rs#L130-L200)
- [validate.rs:200-270](file://crates/cs2df/src/validate.rs#L200-L270)

### 校验器的关键不变量

| 不变量 | 行为 |
|---|---|
| manifest 缺失 | 不继续读取任何数据文件 |
| schemaVersion 不支持 | 记录错误，但不立即退出 |
| 必填 key 未声明 | 记录错误 |
| 已知 key 未对应文件 | 必填报错误，可选报告警 |
| 多余 key | 记录“未知 key”错误 |
| JSON 解析失败 | 记录错误并跳过该项 |
| schema 违规 | 最多打印 20 条，超出后给出截断提示 |

`package_qa` 还会收集 players、rounds、stats、economy、kill、damage、blind、bomb、grenade、clutch、weapon、shot、replay、duel 与 match 的对象视图，用于进一步进行玩家、回合与实体交叉检查。

**章节来源**
- [validate.rs:1-60](file://crates/cs2df/src/validate.rs#L1-L60)
- [validate.rs:130-270](file://crates/cs2df/src/validate.rs#L130-L270)

## 典型展开结构示例

以下展示的是一个包含完整 identity、events 与 aggregates 组，同时附带大部分 streams 的合法 v3 ZIP 展开形态。该形态与 fixtures 中的清单保持一致，因此可作为实现参照。

```text
match.zip/
├─ manifest.json
├─ match.json
├─ players.json
├─ rounds.json
├─ player-stats.json
├─ player-economies.json
├─ kills.json
├─ damages.json
├─ blinds.json
├─ bombs.json
├─ grenades.json
├─ clutches.json
├─ shots.json
├─ replay.json
├─ duels.json
└─ weapons.json
```

如果省略部分高频或扩展能力，最小合法形态可以是：

```text
match.zip/
├─ manifest.json
├─ match.json
├─ players.json
├─ rounds.json
├─ player-stats.json
├─ player-economies.json
├─ kills.json
├─ damages.json
├─ blinds.json
├─ bombs.json
├─ grenades.json
└─ clutches.json
```

此时 manifest 的 `files` 中不应出现 `shots`、`replay`、`duels`、`weapons`。相反，只要这些键被添加到 `files` 中，就代表导出器承诺提供对应文件，校验器将按承诺进行校验。

diff 脚本也印证了 ZIP 的消费方式：它把 zip 中所有非目录项下的 `.json` 文件加载为一个“文件名 → JSON 内容”的平面映射，而不是通过 manifest 动态解析。这一点在对比不同版本或不同构建管线输出时很有参考价值——如果 diff 工具与消费端预期不一致，可能出现表面一致但字段解析偏移的问题。

**章节来源**
- [manifest.json:1-1](file://fixtures/v3-mid/manifest.json#L1-L1)
- [diff-v3-zip.ts:19-31](file://scripts/diff-v3-zip.ts#L19-L31)

## 常见问题与排查建议

| 现象 | 可能原因 | 建议 |
|---|---|---|
| 校验报告 manifest.json 缺失 | ZIP 被修改过根条目，或归档中没有生成清单 | 不要手动新增或删除清单外的文件 |
| 必填 key 报错但其 JSON 已存在 | `files` 中的 key 与实际文件名不匹配 | 检查 `player-stats.json`、`player-economies.json` 等非直观命名 |
| 可选 key 缺失仅报告警 | 符合 v3 设计 | 如需稳定比较，请在两端同时启用或禁用对应功能 |
| 校验报告未知 key | manifest 中出现了 schema 不允许的新键 | 更新 schema 前先确认下游消费端支持 |
| 文件数比 manifest 少很多 | 默认压缩或 stream 未启用 | 检查 `compress_level` 和 sample_rate；查看导出选项 |
| 差分差异集中在 replay 或 duels | 高频采样与窗口参数发生变化 | 先核对 tickrate、sample_rate、window_before_ms、window_after_ms |
| JSON Schema 报错超过 20 条 | 校验器主动截断，避免日志过长 | 分批修复首条错误后再运行校验 |

导出侧需要特别留意的是：可选流数据只在非空时才加入 files 映射，并且只在非空时才写入 ZIP 条目。如果上游数据确实为空，那么 manifest 中也不应保留对应 key。反之，若人为向 manifest 添加 key 却未写入 ZIP，校验器会根据必填/可选集合给出错误或告警。

**章节来源**
- [validate.rs:130-200](file://crates/cs2df/src/validate.rs#L130-L200)
- [validate.rs:200-300](file://crates/cs2df/src/validate.rs#L200-L300)
- [package.rs:340-410](file://crates/cs2df/src/package.rs#L340-L410)