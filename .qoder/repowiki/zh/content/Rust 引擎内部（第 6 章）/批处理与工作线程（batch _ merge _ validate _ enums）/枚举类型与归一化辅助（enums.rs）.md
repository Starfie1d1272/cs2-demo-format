# 枚举类型与归一化辅助（enums.rs）

<cite>
**本文档引用的文件**
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [events.rs](file://crates/cs2df/src/events.rs)
- [parse.rs](file://crates/cs2df/src/parse.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [streams.rs](file://crates/cs2df/src/streams.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构中的定位](#项目结构中的定位)
3. [核心枚举类型](#核心枚举类型)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：TypeScript 映射契约](#附录typescript-映射契约)

## 简介

`crates/cs2df/src/enums.rs` 是 CS2 Demo Format（cs2df）Rust 引擎层中一个极小但职责高度内聚的模块。它的核心角色是充当「业务枚举 ↔ 序列化解构」的双向桥接层：一方面，它把来自游戏底层 demo 解析器的原始字符串、数值和实体类名，归一化成下游稳定的 Rust/Ron/JSON 领域枚举；另一方面，这些枚举通过 `#[serde(...)]` 属性以固定且稳定的字面量（如 `"teamA"`、`"t"`、`"ct"`、`"pistol"`、`"plant_begin"` 等）序列化输出，从而成为 Rust 后端与 TypeScript 前端之间的契约边界。

该模块对外暴露的公共接口可概括为三类：

- **纯枚举类型**：`TeamKey`、`Side`、`GrenadeType`、`EconomyType`、`BombEventKind`。
- **归一化函数**：`normalize_hitgroup`、`normalize_round_end_reason`、`normalize_weapon_name`、`bomb_site_from_place`。
- **分类/工具函数**：`classify_inventory`、`is_pistol_item`、`is_primary_item`（内部）、`weapon_display_to_canonical`（内部）。

这些接口被 `events.rs`、`parse.rs`、`rounds.rs`、`streams.rs` 等多个消费模块直接调用，覆盖击杀、伤害、炸弹、投掷物、经济、回合胜负等业务链路。

## 项目结构中的定位

```mermaid
graph TB
    subgraph "cs2df 引擎层"
        PARSE["parse.rs<br/>demo 原始解析"]
        EVENTS["events.rs<br/>行记录组装 / 统计推断"]
        ROUNDS["rounds.rs<br/>回合模型 / Side 推导"]
        STREAMS["streams.rs<br/>流式聚合"]
        ENUMS["enums.rs<br/>枚举 + 归一化"]
    end
    subgraph "外部契约"
        TS_SCHEMA["schemas/index.ts<br/>Zod 字面量契约"]
    end
    PARSE --> ENUMS
    EVENTS --> ENUMS
    ROUNDS --> ENUMS
    STREAMS --> ENUMS
    PARSE --> EVENTS
    ROUNDS --> EVENTS
    EVENTS --> TS_SCHEMA
```

**图示来源**
- [enums.rs:1-160](file://crates/cs2df/src/enums.rs#L1-L160)
- [events.rs:1-20](file://crates/cs2df/src/events.rs#L1-L20)
- [parse.rs:520-730](file://crates/cs2df/src/parse.rs#L520-L730)
- [rounds.rs:1-80](file://crates/cs2df/src/rounds.rs#L1-L80)

本模块不引入任何第三方 crate，仅依赖 `serde::Serialize`，因此没有运行时开销之外的副作用，适合作为整个引擎的"纯函数型翻译表"。

## 核心枚举类型

### TeamKey：队伍键

`TeamKey` 表示逻辑队伍标识，取值 `TeamA` / `TeamB`，经 `#[serde(rename = ...)]` 后在 JSON 中输出为 `"teamA"` / `"teamB"`。它是所有跨队伍比较（胜负判定、阵营翻转、经济投票）的统一键。

- `opposite()` 返回另一支队伍：`TeamA → TeamB`，`TeamB → TeamA`。
- 派生自 `Copy`、`PartialEq`、`Eq`、`PartialOrd`、`Ord`、`Hash`，使其可直接作为 `HashMap` 键或用于排序比较。

**本节来源**
- [enums.rs:1-25](file://crates/cs2df/src/enums.rs#L1-L25)

### Side：战术侧

`Side` 表示 T / CT 战术侧，序列化输出为 `"t"` / `"ct"`。它与 `TeamKey` 的区别在于语义维度不同：`TeamKey` 是持久化的队伍 ID，`Side` 是每局可能交换的战术位置。

- `opposite()` 实现 T↔Ct 交换。
- 与 `TeamKey` 配合，可在第 13 局后完成整队阵营翻转推导。

**本节来源**
- [enums.rs:27-50](file://crates/cs2df/src/enums.rs#L27-L50)

### GrenadeType：投掷物类型

`GrenadeType` 是本项目最复杂的入口点，承载六类投掷物：`Flashbang`、`Smoke`、`Molotov`、`Incendiary`、`Hegrenade`、`Decoy`，统一以小写形式序列化。它同时提供四套解析工厂方法，分别对接三种上游数据来源：

| 工厂方法 | 输入来源 | 典型值 | 用途 |
| --- | --- | --- | --- |
| `from_weapon` | 武器名（事件字段，通常带 `weapon_` 前缀） | `smokegrenade` / `flashbang` / `hegrenade` / `molotov` / `incgrenade` / `decoy` | 从 `CSGameEvent` 武器列推断 |
| `from_projectile_class` | 粒子实体类名（sendtable 行） | `CSmokeGrenadeProjectile` / `CFlashbangProjectile` / `CHEGrenadeProjectile` / `CMolotovProjectile` / `CDecoyProjectile` | 投掷物轨迹点/烟雾区提取 |
| `from_inventory_item` | 玩家装备栏物品名（显示名称） | `Smoke Grenade` / `Flashbang` / `High Explosive Grenade` / `Incendiary Grenade` / `Molotov` / `Decoy Grenade` | 装备价值估算与弹药计数 |
| `as_str` | — | 同 serde 字面量 | 调试/日志输出 |

#### 为何同一弹药需要三套输入来源

一次 CS2 对局中，"一颗烟雾弹"会以至少三种形态出现在数据流里：

1. **武器层面**：玩家购买/换出时的事件记录只含 `"smokegrenade"` 这类短名。
2. **物理投影层面**：抛出的烟雾弹作为一个独立的 `CSmokeGrenadeProjectile` 实体出现，携带坐标/时间戳，用于绘制烟雾团路径。
3. **装备栏层面**：玩家的 `inventory` 数组以人类可读显示名 `"Smoke Grenade"` 出现，用于计算经济价值。

三者命名约定完全不同（短名 vs 类名前缀 `C...Projectile` vs 空格分隔的人类名），因此必须用三个互斥的匹配表分别处理，并在 `classify_inventory` 中优先识别 grenades，再按顺序尝试 primary / pistol，避免误判。

```mermaid
flowchart TD
    Start(["接收弹药来源"]) --> Which{"来源类型"}
    Which -->|武器名| W["from_weapon<br/>trim + to_ascii_lowercase"]
    Which -->|Projecticle 类| P["from_projectile_class<br/>精确匹配 class_name.trim()"]
    Which -->|装备栏名| I["from_inventory_item<br/>精确匹配展示名"]
    W --> MatchW{"是否命中六类之一?"}
    P --> MatchP{"是否命中五类 Projectiles?"}
    I --> MatchI{"是否命中六类 Human Names?"}
    MatchW -->|是| Ok["Some(GrenadeType)"]
    MatchW -->|否| None["None"]
    MatchP -->|是| Ok
    MatchP -->|否| None
    MatchI -->|是| Ok
    MatchI -->|否| None
```

**图示来源**
- [enums.rs:52-118](file://crates/cs2df/src/enums.rs#L52-L118)

**本节来源**
- [enums.rs:52-118](file://crates/cs2df/src/enums.rs#L52-L118)

### EconomyType：经济阶段

`EconomyType` 取值 `Pistol` / `Eco` / `Semi` / `Force` / `Full`，序列化输出为小写字符串。它是对玩家在买枪阶段实际投入资金的归类，共五种状态，对应 `ts` 端 `EconomyType` 联合类型的五个字面量：`"pistol"`、`"eco"`、`"semi"`、`"force"`、`"full"`。

该枚举本身不含逻辑，真正的推算逻辑位于 `events.rs` 的 `classify_economy_round` 与 `team_economy_vote`：前者根据队伍在该回合的持有金钱与是否存活推断出初始值，后者基于多轮样本做多数投票得出最终值。

**本节来源**
- [enums.rs:100-108](file://crates/cs2df/src/enums.rs#L100-L108)
- [events.rs:1249-1290](file://crates/cs2df/src/events.rs#L1249-L1290)

### BombEventKind：炸弹事件类别

`BombEventKind` 使用 `#[serde(rename_all = "snake_case")]`，序列化为 `plant_begin`、`plant_abort`、`planted`、`defuse_begin`、`defuse_abort`、`defused`、`exploded`、`dropped`、`picked_up` 九个蛇形名称，与 `schemas/index.ts` 中 Zod 字面量保持严格一致。

它在 `parse.rs` 中由 raw string event name (`"bomb_planted"` 等) 通过显式分支映射到该枚举，随后在 `events.rs` 中被用于统计 `bomb_plant_count` / `bomb_defuse_count` 以及判定站点位置。

**本节来源**
- [enums.rs:110-121](file://crates/cs2df/src/enums.rs#L110-L121)
- [parse.rs:1240-1252](file://crates/cs2df/src/parse.rs#L1240-L1252)

## 架构总览

下面这张图展示了本模块如何被上下游串联起来：

```mermaid
sequenceDiagram
    participant Demo as "demo 解析器"
    participant Parse as "parse.rs"
    participant Enums as "enums.rs"
    participant Events as "events.rs"
    participant Round as "rounds.rs"

    Demo->>Parse: 发送子弹/投掷物/伤害事件
    Parse->>Enums: GrenadeType::from_projectile_class(class_name)
    Enums-->>Parse: Some(gtype) | None
    Parse->>Events: 构建 Projectile / Inferno 行
    Demo->>Round: round_start / round_end 事件
    Round->>Enums: normalize_round_end_reason(raw_str, raw_num)
    Enums-->>Round: 归一化后的 reason 字符串
    Round->>Events: RoundRow(team_a_side, team_b_side, winner_team_key)
    Events->>Enums: classify_inventory / normalize_hitgroup / normalize_weapon_name
    Enums-->>Events: (primary, secondary, count, grenades), hitgroup, weapon canon
```

**图示来源**
- [parse.rs:700-730](file://crates/cs2df/src/parse.rs#L700-L730)
- [rounds.rs:260-280](file://crates/cs2df/src/rounds.rs#L260-L280)
- [events.rs:480-490](file://crates/cs2df/src/events.rs#L480-L490)
- [events.rs:585-625](file://crates/cs2df/src/events.rs#L585-L625)

## 详细组件分析

### TeamKey 与 Side 的阵营翻转语义

`TeamKey::opposite()` 与 `Side::opposite()` 共同构成阵营翻转的原语。它们的使用集中在两处：

- **回合级阵营推导**：`rounds.rs` 在第 13 局前后切换 `Side`，并通过 `(n, team_key)` 键写入 `side_map`。当只有单向信息时，利用 `opposite()` 补全另一队视角（例如已知 TeamA 站在 T，则 TeamB 必站在 Ct）。
- **统计侧推断**：`events.rs` 在汇总统计数据时，依据 `winner_team_key` 反推 `winner_side`，并把 `team_a_side.opposite()` 用于 TeamB 侧。

`RoundRow.teamASide` / `teamBSide` 即存放每队的战术侧；`KillRow`、`DamageRow` 不直接持有 `Side`，而是通过攻击者/受击者的索引查 `PlayerDirectory.team_of_index`，再结合 `RoundModel.side_map` 得到阵营，因此阵营翻转天然由 `RoundModel` 驱动，保证一致性。

```mermaid
flowchart TD
    A(["TeamKey.TeamA"]) --> B["TeamKey::opposite()"]
    B --> C(["TeamKey.TeamB"])
    D(["Side.T"]) --> E["Side::opposite()"]
    E --> F(["Side.Ct"])
    G(["Side.Ct"]) --> E
    F --> H(["TeamKey.TeamB 的战术侧"])
    C --> H
    B --> I(["TeamKey.TeamA 的战术侧"])
```

**图示来源**
- [rounds.rs:295-360](file://crates/cs2df/src/rounds.rs#L295-L360)
- [events.rs:1751-1774](file://crates/cs2df/src/events.rs#L1751-L1774)

**本节来源**
- [rounds.rs:195-360](file://crates/cs2df/src/rounds.rs#L195-L360)
- [events.rs:1751-1774](file://crates/cs2df/src/events.rs#L1751-L1774)

### GrenadeType 的实际调用示例（events.rs）

`GrenadeType::from_projectile_class` 的主要调用点位于 `parse.rs` 的投掷物轨迹收集循环中。其调用模式为：

1. 先判断字符串以 `"Projectile"` 结尾（否则跳过，属于普通子弹或其他实体）。
2. 对 `class_name` 调用 `from_projectile_class`，拿到 `Option<GrenadeType>`。
3. **未命中时直接 `continue` 跳过该行**——这是关键陷阱：未知 projectile class 不会报错，也不会填充默认值，只是静默丢弃这一帧轨迹点。
4. 命中后将坐标、tick、entity id、steamid 与 gtype 一起推入 `ProjPoints`。

此外，`streams.rs` 中通过 `GrenadeType::from_inventory_item` 对玩家装备进行归类，用于统计投掷物数量；`rounds.rs` 的 `RoundRow` 构造中同样会用到 `team_a_economy` / `team_b_economy` 的经济枚举。

```mermaid
sequenceDiagram
    participant Parser as "parse.rs 轨迹循环"
    participant G as "GrenadeType::from_projectile_class"
    participant Out as "ProjPoints 累加"

    Parser->>Parser: 检查 column 是否为 Projectile 后缀
    Parser->>G: 传入 class_name
    alt 已知 class (如 CHEGrenadeProjectile)
        G-->>Parser: Some(Hegrenade)
        Parser->>Out: push(坐标,tick,eid,steamid,Hegrenade)
    else 未知 class
        G-->>Parser: None
        Parser->>Parser: continue（跳过该行，不插入任何数据）
    end
```

**图示来源**
- [parse.rs:708-740](file://crates/cs2df/src/parse.rs#L708-L740)

**本节来源**
- [parse.rs:700-750](file://crates/cs2df/src/parse.rs#L700-L750)
- [streams.rs:85-100](file://crates/cs2df/src/streams.rs#L85-L100)

### 归一化函数

#### normalize_hitgroup

`normalize_hitgroup` 接收 `Option<&str>`，将各类变体的命中部位归一化为以下十类之一：`head`、`chest`、`stomach`、`left_arm`、`right_arm`、`left_leg`、`right_leg`、`gear`、`neck`、`generic`。

归一化规则要点：

- 先用 `unwrap_or("")` 兜底空值，再 `trim().to_ascii_lowercase()`。
- `leftarm` / `left arm` / `left_arm` 三拼都映射到 `left_arm`（注意统一为下划线形式）。
- `rightarm` / `right arm` / `right_leg` 对应的右侧臂/腿同理。
- 任意未识别的值全部回退到 `"generic"`，而非 panic 或返回 `None`，因此下游可以安全地当作 `&'static str` 使用。

**本节来源**
- [enums.rs:122-145](file://crates/cs2df/src/enums.rs#L122-L145)

#### normalize_round_end_reason

该函数签名 `normalize_round_end_reason(raw_str: Option<&str>, raw_num: Option<i64>)`，返回值同样是 `&'static str`，其处理优先级如下：

1. **若 `raw_num` 有值**，立即交给 `round_end_reason_from_code` 并返回，不再看文本。这是最高优先级路径。
2. **若 `raw_str` 为空或未给出**，返回 `"time_ran_out"`。
3. **去除首尾空白**；若结果为空串，返回 `"time_ran_out"`。
4. 将文本转为小写，并用下划线替换空格（`replace(' ', "_")`），得到 key。
5. 按文本别名映射：

   | key | 映射结果 |
   | --- | --- |
   | `t_killed` / `t_eliminated` / `ct_win` | `ct_win` |
   | `ct_killed` / `ct_eliminated` / `t_win` | `t_win` |
   | `bomb_exploded` / `target_bombed` | `target_bombed` |
   | `bomb_defused` | `bomb_defused` |
   | `draw` / `round_draw` / `time_ran_out` | `time_ran_out` |
   | 其余 | 尝试 parse 为 i64 走数值分支，失败则降级为 `time_ran_out` |

6. 数值分支 `round_end_reason_from_code` 对 1 → `target_bombed`、7 → `bomb_defused`、8 → `ct_win`、9 → `t_win`、12 → `time_ran_out` 做显式映射，**其余所有数字（包括越界值）统一退回 `time_ran_out`**。

这个设计的关键在于：无论上游 demo 给出何种非法值（未识别文本、非法数字），都不会产生 `None` 或异常，始终有一个有意义的兜底原因。这在统计聚合时尤为重要——下游可以无条件地对 `reason == "time_ran_out"` 做计数。

```mermaid
flowchart TD
    S(["normalize_round_end_reason"]) --> N{"raw_num 有值?"}
    N -->|是| Code["round_end_reason_from_code"]
    N -->|否| R{"raw_str 有值?"}
    R -->|否| TRO["返回 time_ran_out"]
    R -->|是| TRIM["trim 去空白"]
    TRIM --> EMPTY{"结果为空?"}
    EMPTY -->|是| TRO
    EMPTY -->|否| KEY["转小写 + replace(' ','_')"]
    KEY --> MAP{"命中文本别名?"}
    MAP -->|是| RET1["返回别名结果"]
    MAP -->|否| TRYINT{"能 parse 成 i64?"}
    TRYINT -->|是| Code
    TRYINT -->|否| TRO
    Code --> CB{"码在 1/7/8/9/12?"}
    CB -->|是| RET2["返回对应原因"]
    CB -->|否| TRO
```

**图示来源**
- [enums.rs:134-166](file://crates/cs2df/src/enums.rs#L134-L166)

**本节来源**
- [enums.rs:134-166](file://crates/cs2df/src/enums.rs#L134-L166)
- [rounds.rs:264-270](file://crates/cs2df/src/rounds.rs#L264-L270)

#### normalize_weapon_name

`normalize_weapon_name` 负责把各种格式的玩家名（可能带 `weapon_` 前缀、可能为数字 ID、可能为 `nan`/`none`/`null`）归一为标准武器键。流程为：

- 若输入为空、全数字、或 `nan/none/null`，返回 `None`。
- 去掉 `weapon_` 前缀。
- 走 `weapon_display_to_canonical` 查找固定映射表（`glock-18 → "glock"`、`usp-s → "usp_silencer"`、`ak-47 → "ak47"` 等）。
- 未命中则做清洗：`-` 与空格都变成 `_`，并要求**首字符必须是字母、其余全为字母数字或下划线**，否则返回 `None`。

这意味着清洗后的产物要么是一个合法的 snake_case 标识符，要么是 `None`，下游无需再做二次校验。

**本节来源**
- [enums.rs:299-325](file://crates/cs2df/src/enums.rs#L299-L325)

#### bomb_site_from_place

`bomb_site_from_place(place: Option<&str>) -> Option<&'static str>` 把 `bombsitea` / `bombsiteb` 规范化为单字母 `"a"` / `"b"`，其他值（包括空值）均返回 `None`。在 `events.rs` 中，它被用于 `Planted` 事件确定站点，而对非 `Planted` 事件则在统计阶段做分支判断。

**本节来源**
- [enums.rs:327-334](file://crates/cs2df/src/enums.rs#L327-L334)
- [events.rs:585-625](file://crates/cs2df/src/events.rs#L585-L625)

### 子弹类型判定辅助

`is_pistol_item` 与 `is_primary_item` 是两个私有 `matches!` 宏辅助函数，分别列出 10 把手枪与约 24 件主战武器。它们的作用是帮助 `classify_inventory` 从玩家装备清单中区分主武器与副武器，从而为后续经济价值估算提供输入。

| 函数 | 判定目标 | 代表值 | 用途 |
| --- | --- | --- | --- |
| `is_pistol_item` | 手枪/副武器 | `Glock-18`、`USP-S`、`Desert Eagle`、`R8 Revolver` 等 10 把 | 作为 secondary 装备价值来源 |
| `is_primary_item` | 主战武器 | `AK-47`、`M4A4`、`AWP`、`SG 553`、`M249`、`Negev` 等 24 件 | 作为 primary 装备价值来源 |

`classify_inventory(items: &[String]) -> (Option<String>, Option<String>, usize, Vec<GrenadeType>)` 的算法为：

1. 逐项 `trim()`。
2. 若能被 `GrenadeType::from_inventory_item` 识别，追加进 `grenade_types`。
3. 否则，若当前尚无 primary 且满足 `is_primary_item`，记为 primary。
4. 否则，若当前尚无 secondary 且满足 `is_pistol_item`，记为 secondary。
5. 返回 `(primary, secondary, grenade_count, grenade_types)`。

其中 `grepunade_types` 是 `Vec<GrenadeType>`，下游可直接枚举得到弹药类型分布；而 primary/secondary 的名称会被传给 `normalize_weapon_name` 做进一步标准化。

**本节来源**
- [enums.rs:178-252](file://crates/cs2df/src/enums.rs#L178-L252)
- [events.rs:1318-1324](file://crates/cs2df/src/events.rs#L1318-L1324)

## 依赖关系分析

```mermaid
graph LR
    ENUMS["enums.rs"] --> SERDE["serde::Serialize"]
    ENUMS --> EVENTS["events.rs"]
    ENUMS --> PARSE["parse.rs"]
    ENUMS --> ROUNDS["rounds.rs"]
    ENUMS --> STREAMS["streams.rs"]
    EVENTS -. 消费 .-> ROUNDS
    PARSE --> EVENTS
```

**图示来源**
- [enums.rs:1-6](file://crates/cs2df/src/enums.rs#L1-L6)
- [events.rs:1-10](file://crates/cs2df/src/events.rs#L1-L10)
- [parse.rs:20-22](file://crates/cs2df/src/parse.rs#L20-L22)
- [rounds.rs:1-6](file://crates/cs2df/src/rounds.rs#L1-L6)
- [streams.rs:1-6](file://crates/cs2df/src/streams.rs#L1-L6)

### 耦合度说明

- **高内聚低耦合**：`enums.rs` 仅依赖 `serde`，不被任何其他子 crate 反向引用，也不引入 demo 解析细节。
- **被多模块正向依赖**：`events.rs`、`parse.rs`、`rounds.rs`、`streams.rs` 均 `use crate::enums::{...}`，形成星形放射依赖。
- **无循环依赖**：消费方之间虽有相互调用（`events` ↔ `rounds`），但 `enums` 不感知这些调用，因此不会产生环形导入。

## 性能考量

由于 `enums.rs` 几乎全是 `match` 表 + 字符串比较，运行时的成本主要消耗在：

- **字符串操作**：`trim()`、`to_ascii_lowercase()`、`replace(' ', "_")`。这些都是对小常量长度的短字符串，开销可忽略。
- **哈希/相等性**：所有枚举派生了 `Hash`/`Eq`，可直接用作 `HashMap` 键，避免了运行时 `sort_by_key` 之外的额外分配。
- **零分配**：`normalize_hitgroup`、`round_end_reason_from_code`、`bomb_site_from_place` 均返回 `&'static str`，无任何堆分配；只有 `normalize_weapon_name` 在非命中时会做一次 `String` 构造。

优化建议（按当前实现已足够好，仅为演进参考）：

- 可将 `normalize_round_end_reason` 的文本别名表改为 `phf` 静态 map，避免重复编译期 `match`，但对常数条目的收益极低。
- `from_inventory_item` / `from_projectile_class` 的 `match` 已是 O(1)，无需优化。

[本节为通用性能讨论，不直接分析具体文件]

## 故障排查指南

### 常见陷阱一：大小写与空格差异

`normalize_hitgroup` 已显式兼容 `leftarm`、`left arm`、`left_arm` 三种写法并统一输出 `left_arm`。但如果上游新增了如 `LeftArm`（大写 L/A）之类的拼写，**不会被识别**，因为 `to_ascii_lowercase()` 已经做了统一，所以实际问题是拼写本身：例如 `left-arm`、`leftarms` 之类的形近词。排查时应优先打印原始 `hitgroup` 字段，确认是否与上述任一别名完全一致。

**本节来源**
- [enums.rs:122-145](file://crates/cs2df/src/enums.rs#L122-L145)

### 常见陷阱二：未知 projectile class 返回 None 后的分支

在 `parse.rs` 的轨迹收集中，`from_projectile_class` 的未知 case 走的是 `continue`，**静默丢弃该行**，不记录日志也不累计计数。因此如果某版本的 demo 引入了新的 projectile 类名（例如未来新增投掷物），表现为"该投掷物的轨迹点完全消失"，而不是报错。排查时需确认：

1. 该 projectile 的行确实进入了循环（column 非空）。
2. `gt.ends_with("Projectile")` 是否成立。
3. 类名拼写是否严格匹配（包含大小写、`C` 前缀、`Projectile` 后缀）。

**本节来源**
- [parse.rs:708-730](file://crates/cs2df/src/parse.rs#L708-L730)

### 常见陷阱三：normalize_round_end_reason 数值越界降级行为

`round_end_reason_from_code` 对不在 {1, 7, 8, 9, 12} 的任何整数（包括负数、极大值）都会返回 `time_ran_out`。因此在 `rounds.rs` 中，即使 `end.reason_num` 取到异常值，也不会导致 `panic`，而是把该回合统一归入 `time_ran_out` 分支。**这是有意为之的降级保护**，意味着：

- 如果发现大量回合都被计入 `time_ran_out`，应先检查上游 `reason_num` 是否正常。
- 若文本分支走通，则不会落到数值分支（因为 `raw_num` 优先级更高），所以同一个回合不可能既按文本又按数字处理。

**本节来源**
- [enums.rs:147-158](file://crates/cs2df/src/enums.rs#L147-L158)
- [rounds.rs:264-270](file://crates/cs2df/src/rounds.rs#L264-L270)

### 常见陷阱四：`classify_inventory` 只取第一个 primary/secondary

该函数在找到 primary 之后就不再覆盖，`secondary` 同理也只取首次匹配的 pistol。因此当玩家携带多个符合主武器特征的条目时，只有第一个生效。这在正常 CS2 数据下不是问题（玩家最多 5+2），但若上游 demo 格式发生变化，可能造成装备列表统计偏差。

**本节来源**
- [enums.rs:224-252](file://crates/cs2df/src/enums.rs#L224-L252)

## 结论

`enums.rs` 以极简的代码量完成了 cs2df 引擎层最重要的"语言层"工作：把游戏底层散乱、不稳定的原始输入（大小写不一的字符串、带前缀的类名、人类可读的显示名、随意编号的事件代码）收敛为五个稳定枚举与四个确定性归一化函数。它既是 Rust 内部的类型基石，也是与 TypeScript 前端之间的序列化契约出口。

维护本模块时需注意三条纪律：

1. **新增枚举值必须同步修改 TS 侧**：`TeamKey`、`Side`、`GrenadeType`、`EconomyType`、`BombEventKind` 的 serde 字面量必须与 `schemas/index.ts` 中 Zod 字面量保持一致，否则消费者断言失败。
2. **新增归一化分支必须同时考虑 null/空串/未知值的兜底路径**，避免下游出现 `None` 分支遗漏。
3. **三套投掷物来源的命名约定彼此隔离**，新增投掷物需在 `from_weapon`、`from_projectile_class`、`from_inventory_item`、`weapon_display_to_canonical` 四处同步补齐，否则会表现为一半功能可用、一半功能静默失效。

## 附录：TypeScript 映射契约

下表汇总了本模块各枚举的 Rust 定义与 TS 侧字面量的对应关系，供新增枚举值时对照修改。

| Rust 枚举 | 字段/成员 | serde 输出 | TS 字面量 |
| --- | --- | --- | --- |
| `TeamKey` | `TeamA` | `"teamA"` | `"teamA"` |
| `TeamKey` | `TeamB` | `"teamB"` | `"teamB"` |
| `Side` | `T` | `"t"` | `"t"` |
| `Side` | `Ct` | `"ct"` | `"ct"` |
| `GrenadeType` | `Flashbang` | `"flashbang"` | `"flashbang"` |
| `GrenadeType` | `Smoke` | `"smoke"` | `"smoke"` |
| `GrenadeType` | `Molotov` | `"molotov"` | `"molotov"` |
| `GrenadeType` | `Incendiary` | `"incendiary"` | `"incendiary"` |
| `GrenadeType` | `Hegrenade` | `"hegrenade"` | `"hegrenade"` |
| `GrenadeType` | `Decoy` | `"decoy"` | `"decoy"` |
| `EconomyType` | `Pistol` | `"pistol"` | `"pistol"` |
| `EconomyType` | `Eco` | `"eco"` | `"eco"` |
| `EconomyType` | `Semi` | `"semi"` | `"semi"` |
| `EconomyType` | `Force` | `"force"` | `"force"` |
| `EconomyType` | `Full` | `"full"` | `"full"` |
| `BombEventKind` | `PlantBegin` | `"plant_begin"` | `"plant_begin"` |
| `BombEventKind` | `PlantAbort` | `"plant_abort"` | `"plant_abort"` |
| `BombEventKind` | `Planted` | `"planted"` | `"planted"` |
| `BombEventKind` | `DefuseBegin` | `"defuse_begin"` | `"defuse_begin"` |
| `BombEventKind` | `DefuseAbort` | `"defuse_abort"` | `"defuse_abort"` |
| `BombEventKind` | `Defused` | `"defused"` | `"defused"` |
| `BombEventKind` | `Exploded` | `"exploded"` | `"exploded"` |
| `BombEventKind` | `Dropped` | `"dropped"` | `"dropped"` |
| `BombEventKind` | `PickedUp` | `"picked_up"` | `"picked_up"` |

[本节为概念性映射总结，不直接分析具体源文件]