# 游戏事件契约：kills / damages / blinds / bombs / grenades / clutches

<cite>
**本文档引用的文件**
- [events.rs](file://crates/cs2df/src/events.rs)
- [enums.rs](file://crates/cs2df/src/enums.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [trade-ordering-fix.md](file://docs/trade-ordering-fix.md)
- [kills.schema.json](file://spec/kills.schema.json)
- [damages.schema.json](file://spec/damages.schema.json)
- [blinds.schema.json](file://spec/blinds.schema.json)
- [bombs.schema.json](file://spec/bombs.schema.json)
- [grenades.schema.json](file://spec/grenades.schema.json)
- [clutches.schema.json](file://spec/clutches.schema.json)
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

本章节定义 `cs2-demo-format`（简称 DF）中 `events` 组的六份输出文件的数据契约，覆盖 `kills`、`damages`、`blinds`、`bombs`、`grenades`、`clutches`。所有事件都以 `players.json` 中的行号（即 `playerIndex` / `victimIndex` / `attackerIndex` / `killerIndex`）引用玩家，而非直接嵌入 SteamID。每个事件的行号必须指向有效的玩家条目，且必须落在该回合（round）的有效时间窗口内——这是与 `rounds.json` 的强耦合点。

事件由 `crates/cs2df/src/events.rs` 中的 `build_*` 系列函数从原始中间记录（`*RawRow`）构造而成，最终通过 schema（`spec/*.schema.json`）向下游消费者暴露。本章逐文件说明字段名、类型、是否必填、枚举值与业务约束，并解释关键算法逻辑（补枪标记、伤害累加、投掷物轨迹匹配、残局判定等）。

## 项目结构

事件处理代码集中在单一文件 `events.rs` 中，采用「原始行 + 持久化行」的双结构模式：每个事件有 `*RawRow`（从 demoparser 传入的中间表示）和对应的 `*Row`（序列化到 JSON 的输出模型）。辅助类型（队伍键、侧别、投掷物类型、炸弹事件类型、经济类型）位于 `enums.rs`，回合边界与窗口映射位于 `rounds.rs`。

```mermaid
graph TB
    subgraph "输入层"
        Deaths["DeathRawRow<br/>击杀原始事件"]
        Hurts["HurtRawRow<br/>受伤原始事件"]
        Blinds["BlindRawRow<br/>致盲原始事件"]
        Bombs["BombRawEvent<br/>炸弹原始事件"]
        Throws["GrenadeThrowRaw"]
        Dets["GrenadeDetonationRaw"]
        Exps["GrenadeExpireRaw"]
        Inferno["InfernoFireRaw"]
        Players["PlayerDirectory"]
        Rounds["RoundModel"]
    end

    subgraph "事件构建层 events.rs"
        BK["build_kills"]
        BD["build_damages"]
        BLB["build_blinds"]
        BB["build_bombs"]
        BG["build_grenades"]
        BC["build_clutches"]
        AT["annotate_trades"]
    end

    subgraph "输出层 spec/*.schema.json"
        SK["kills.schema.json"]
        SD["damages.schema.json"]
        SB["blinds.schema.json"]
        SBo["bombs.schema.json"]
        SG["grenades.schema.json"]
        SC["clutches.schema.json"]
    end

    Deaths --> BK
    Hurts --> BD
    Blinds --> BLB
    Bombs --> BB
    Throws --> BG
    Dets --> BG
    Exps --> BG
    Inferno --> BG
    Players --> BK
    Players --> BD
    Players --> BLB
    Players --> BB
    Players --> BG
    Players --> BC
    Rounds --> BK
    Rounds --> BD
    Rounds --> BLB
    Rounds --> BB
    Rounds --> BG
    BK --> SK
    BD --> SD
    BLB --> SB
    BB --> SBo
    BG --> SG
    BC --> SC
    BK --> AT
```

**图示来源**
- [events.rs:262-410](file://crates/cs2df/src/events.rs#L262-L410)
- [events.rs:407-560](file://crates/cs2df/src/events.rs#L407-L560)
- [events.rs:559-1030](file://crates/cs2df/src/events.rs#L559-L1030)
- [events.rs:1106-1192](file://crates/cs2df/src/events.rs#L1106-L1192)

**本节来源**
- [events.rs:1-2063](file://crates/cs2df/src/events.rs#L1-L2063)
- [rounds.rs:1-200](file://crates/cs2df/src/rounds.rs#L1-L200)

## 核心组件

`events.rs` 导出以下构建函数，它们是六个事件文件的唯一入口：

| 构建函数 | 输入 | 输出 | 职责摘要 |
|---|---|---|---|
| `build_kills` | 死亡原始行 + 玩家目录 + 回合模型 + tickrate | `KillRow[]` | 过滤有效回合/武器，填充位置，随后调用 `annotate_trades` 标注补枪 |
| `annotate_trades` | `&mut [KillRow]` + 玩家目录 + 窗口 tick | void | 按 `(round_number, tick)` 稳定排序后扫描，标记 `trade_kill` 与 `trade_death` |
| `build_damages` | 受伤原始行 + 玩家目录 + 回合模型 | `DamageRow[]` | 按 tick 排序累计每回合每受害者的剩余生命，计算有效伤害 |
| `build_blinds` | 致盲原始行 + 玩家目录 + 回合模型 + flash_lookup | `BlindRow[]` | 校验双方均在回合内，归一化持续时间并保留闪电图 id |
| `build_bombs` | 炸弹原始事件 + 玩家目录 + 回合模型 | `BombRow[]` | 维护 `round_site` 表，过滤冻结结束后的事件，补全站点 |
| `build_grenades` | 投掷/引爆/过期/火场多组数据 + 玩家目录 + 回合模型 | `GrenadeRow[]` | 匹配 throw→detonate→expire 链条，附加 fire_points |
| `build_clutches` | `KillRow[]` + `RoundRow[]` + 玩家目录 | `ClutchRow[]` | 遍历同回合击杀序列，检测「己方只剩 1 人且对方 ≥ 1 人」的局面 |

所有构建函数的共同前置条件：

- 使用 `round_model.round_for_event(tick, total_rounds_played)` 或 `round_model.round_for_tick(tick)` 确定所属回合；
- 使用 `round_model.window_for_round(n)` 与 `round_model.event_end_tick(n)` 判断 `tick` 是否处于冻结结束与回合事件末尾之间；
- 通过 `players.idx(...)` 将 SteamID 转为行号，失败则丢弃该条记录；
- 对队列/阵营成员进行 `side_map.contains_key(&(n, team))` 检查，确保双方都在当前回合中出现过。

**本节来源**
- [events.rs:262-410](file://crates/cs2df/src/events.rs#L262-L410)
- [events.rs:407-560](file://crates/cs2df/src/events.rs#L407-L560)
- [events.rs:559-1030](file://crates/cs2df/src/events.rs#L559-L1030)
- [events.rs:1106-1192](file://crates/cs2df/src/events.rs#L1106-L1192)
- [rounds.rs:1-200](file://crates/cs2df/src/rounds.rs#L1-L200)

## 架构总览

下图展示了 `build_*` 系列函数内部的核心时序流程，重点体现与 `rounds.json` 边界的耦合：

```mermaid
flowchart TD
    Start(["进入 build_kills"]) --> FilterRound["filter by round_for_event()"]
    FilterRound --> FilterPlayer["players.idx(user_steamid)"]
    FilterPlayer --> FilterWeapon{"weapon 为空?"}
    FilterWeapon -->|是| Drop["丢弃该条"]
    FilterWeapon -->|否| BuildRow["组装 KillRow 初始值<br/>headshot/thrusmoke/noscope/penetrated"]
    BuildRow --> SortAnnotate["sort_by_key((round_number, tick))"]
    SortAnnotate --> Scan{"是否为敌方击杀?"}
    Scan -->|否| Next["下一条"]
    Scan -->|是| BackScan["向前扫描同一回合内 trade_window 范围"]
    BackScan --> Match{"找到合法敌方击杀<br/>且 killer 与自身同队?"}
    Match -->|是| Mark["设置 trade_kill = true<br/>trade_death = true"]
    Match -->|否| Next
    Mark --> Next
    Next --> End(["返回结果"])
```

**图示来源**
- [events.rs:310-410](file://crates/cs2df/src/events.rs#L310-L410)

**本节来源**
- [events.rs:310-410](file://crates/cs2df/src/events.rs#L310-L410)

## 详细组件分析

### kills —— 击杀事件

`kill.json` 由 `build_kills` 生成，描述一次完整的击杀记录。

#### 字段定义

| 字段名 | 类型 | 必填 | 取值范围 / 说明 |
|---|---|---|---|
| `roundNumber` | integer | 是 | 回合编号，最小 1 |
| `tick` | integer | 是 | 事件 tick，最小 1 |
| `killerIndex` | integer \| null | 是 | 击杀者行号，可为空（自杀） |
| `victimIndex` | integer | 是 | 受害者行号 |
| `assisterIndex` | integer \| null | 是 | 助攻者行号，可为空 |
| `flashAssisterIndex` | integer \| null | 是 | 闪光助攻行号，仅当 `assistedflash` 为真时才可能非空 |
| `weapon` | string | 是 | 武器名，最小长度 1 |
| `killerActiveWeapon` | string \| null | 是 | 击杀者当时主武器名，空串会跳过记录 |
| `victimActiveWeapon` | string \| null | 是 | 受击者当时主武器名 |
| `headshot` | boolean | 是 | 爆头标志 |
| `flashAssist` | boolean | 是 | 仅在 `assistedflash` 且 `assisterIndex` 非空时为真 |
| `tradeKill` | boolean | 是 | 补枪击杀标志（派生） |
| `tradeDeath` | boolean | 是 | 被补枪的死亡标志（派生） |
| `throughSmoke` | boolean | 是 | 穿烟标志 |
| `noScope` | boolean | 是 | 无镜射击标志 |
| `penetratedObjects` | integer | 是 | 穿透物体数，最小 0 |
| `killerPosition` | object \| null | 是 | 击杀者位置 `{x,y,z}` 整数坐标 |
| `victimPosition` | object | 是 | 受击者位置 `{x,y,z}` 整数坐标，必需 |
| `killerBlinded` | boolean | 否 | 击杀者是否被致盲 |

#### 业务约束与示例

- **行号语义**：所有 index 字段均为 `players.json` 的行下标，不是实体 ID。若 `valid_sid64` 不通过（不在 `10^14 .. 10^16` 区间），对应 index 记为 `None`。
- **武器过滤**：`weapon` 为空字符串时整条记录丢弃，因此输出中不会出现空武器击杀。
- **位置归零**：`Pos3::from_opts_nullable` 对非有限浮点数替换为 0；`from_opts` 对所有三个分量求值，即使全部不可用也会返回一个零向量。
- **补枪窗口**：`trade_window = 6 * tickrate.max(1)` tick。`annotate_trades` 先按 `(round_number, tick)` 稳定排序，再从当前击杀处向前扫描；`delta >= 0` 要求补偿击杀不能早于当前击杀发生，且必须是「敌方击杀」，其 `killer_index` 恰好等于当前记录的 `victim_index`，同时当前击杀者与该次死者同队。相同 tick 保留源序，不会凭空恢复 sub-tick 顺序。

补枪标记的历史修复见 `docs/trade-ordering-fix.md`：旧实现假设 tick 单调递增，未限制同一回合、非负时间差及敌我关系，导致跨回合或负差值的自杀/队杀被错误关联。修复后，`sc2-r3-m1-m1-de_ancient.zip` 这类原数组中第 12 回合 tick101299 的自杀与第 2 回合 tick18017 的敌方击杀不再错误关联（旧逻辑以负差值 -83282 关联），回合/队伍检查独立保证这些事件无法成为补枪。

现有 ZIP 的复核显示：科隆 202 个 ZIP、28685 条击杀事件中，修复改变 26 图的补枪标记——33 条 `tradeKill` 与 35 条 `tradeDeath` 布尔值变化，两个原始标记总数均从 6157 变为 6124；下游已排除非敌方击杀，故下游原补枪计数 6137 与原始 flag 总数 6157 不同。修复只影响未来导出，不改写已有 ZIP。

```mermaid
sequenceDiagram
    participant DK as "build_kills"
    participant AD as "annotate_trades"
    participant PD as "PlayerDirectory"
    participant RM as "RoundModel"

    DK->>RM: active_event_round_number(tick, total_rounds_played)
    RM-->>DK: n?
    DK->>PD: idx(user_steamid) / team_of_index(victim_idx)
    PD-->>DK: victim_idx / team
    DK->>DK: 组装 KillRow（headshot/thrusmoke/noscope）
    DK->>AD: sort_by_key((round_number, tick))
    AD->>AD: 清空 trade_kill / trade_death
    loop 每条敌方击杀
      AD->>PD: team_of_index(killer_idx)
      PD-->>AD: TeamKey
      AD->>AD: 向前扫描 window 内最近合法敌方击杀
      AD->>AD: 设置 trade_kill = true / trade_death = true
    end
```

**图示来源**
- [events.rs:310-410](file://crates/cs2df/src/events.rs#L310-L410)

**本节来源**
- [events.rs:262-410](file://crates/cs2df/src/events.rs#L262-L410)
- [kills.schema.json:1-182](file://spec/kills.schema.json#L1-L182)
- [trade-ordering-fix.md:1-49](file://docs/trade-ordering-fix.md#L1-L49)

### damages —— 伤害事件

`damages.json` 由 `build_damages` 生成，描述一次命中造成的健康/护甲损伤。

#### 字段定义

| 字段名 | 类型 | 必填 | 取值范围 / 说明 |
|---|---|---|---|
| `roundNumber` | integer | 是 | 回合编号，最小 1 |
| `tick` | integer | 是 | 事件 tick，最小 1 |
| `attackerIndex` | integer \| null | 是 | 伤害者行号，可为空 |
| `victimIndex` | integer | 是 | 受害者行号 |
| `weapon` | string | 是 | 武器名，最小长度 1 |
| `hitgroup` | string | 是 | 命中部位，枚举见下表 |
| `healthDamage` | integer | 是 | 实际扣除生命值，最小 0 |
| `healthDamageRaw` | integer | 是 | 原始伤害量，最小 0 |
| `armorDamage` | integer | 是 | 护甲伤害量，最小 0 |
| `victimHealthBefore` | integer | 是 | 受击前生命值，范围 0..100 |
| `victimArmorAfter` | integer | 是 | 受击后护甲值，范围 0..100 |
| `attackerPosition` | object \| null | 是 | 伤害者位置 |
| `victimPosition` | object | 是 | 受击者位置 |

#### 部位枚举

`hitgroup` 由 `normalize_hitgroup` 归一化，允许以下取值：

| hitgroup | 含义 |
|---|---|
| `head` | 头部 |
| `chest` | 胸部 |
| `stomach` | 腹部 |
| `left_arm` | 左臂（兼容 `leftarm`、`left arm`、`left_arm`） |
| `right_arm` | 右臂（兼容 `rightarm`、`right arm`、`right_arm`） |
| `left_leg` | 左腿（兼容 `leftleg`、`left leg`、`left_leg`） |
| `right_leg` | 右腿（兼容 `rightleg`、`right leg`、`right_leg`） |
| `gear` | 装备 |
| `neck` | 颈部 |
| `generic` | 其他 / 默认 |

#### 业务约束

- **按 tick 排序**：伤害在输出前按 `tick` 升序排列，保证同一受害者同一回合的伤害累积顺序正确。
- **伤害裁剪**：`health_damage = raw_dmg.max(0).min(health_before)`，即单次伤害不超过受击前剩余生命值。
- **健康递减状态机**：`remaining_health[(n, vic_idx)]` 在首次访问时初始化为 100，每次伤害后写入 `health_before - health_dmg`，因此后续同回合伤害会被截断到剩余值。这构成「补枪」语义的基础事实来源。
- **护甲钳制**：`victim_armor_after = armor.min(100)`。
- **位置容错**：`attackPosition` 可为空，`victimPosition` 永不为空。

```mermaid
flowchart TD
    Start(["build_damages 循环"]) --> SortTick["按 tick 升序排序 hurt 原始行"]
    SortTick --> RoundCheck{"round_for_event 有效?"}
    RoundCheck -->|否| Skip["跳过"]
    RoundCheck -->|是| PlayerCheck{"players.idx(user_steamid) 有效?"}
    PlayerCheck -->|否| Skip
    PlayerCheck -->|是| WeaponCheck{"weapon 为空?"}
    WeaponCheck -->|是| Skip
    WeaponCheck -->|否| HealthLoad["读取 remaining_health[n, vic_idx]<br/>未命中则置 100"]
    HealthLoad --> Clip["health_damage = min(raw, health_before)<br/>max(0)"]
    Clip --> Update["写入新的剩余生命值"]
    Update --> Push["推入 DamageRow"]
    Push --> Next["下一个"]
    Skip --> Next
    Next --> End(["结束"])
```

**图示来源**
- [events.rs:407-560](file://crates/cs2df/src/events.rs#L407-L560)

**本节来源**
- [events.rs:407-560](file://crates/cs2df/src/events.rs#L407-L560)
- [damages.schema.json:1-155](file://spec/damages.schema.json#L1-L155)

### blinds —— 致盲事件

`blinds.json` 由 `build_blinds` 生成，记录闪光弹对玩家的致盲影响。

#### 字段定义

| 字段名 | 类型 | 必填 | 取值范围 / 说明 |
|---|---|---|---|
| `roundNumber` | integer | 是 | 回合编号，最小 1 |
| `tick` | integer | 是 | 事件 tick，最小 1 |
| `flashId` | string \| null | 是 | 闪电图 id，来自 `flash_lookup[(round, tick)]` |
| `flasherIndex` | integer | 是 | 致盲者行号 |
| `flashedIndex` | integer | 是 | 被致盲者行号 |
| `durationSeconds` | number | 是 | 持续时间秒数，范围 0..6 |

#### 业务约束

- **双方角色校验**：`flasher_team` 与 `flashed_team` 都必须出现在 `round_model.side_map` 中，即双方都在该回合出现过，否则跳过。
- **持续时间归一化**：`blind_duration` 必须为有限数才会被接受；否则取 `0.0`；其次被上限裁剪到 `6.0` 秒；最后经 `round_f64(dur, 3)` 四舍五入到 3 位小数。
- **位姿精度**：所有浮点运算使用 `round_ties_even`（银行家舍入），保证可重复。

**本节来源**
- [events.rs:498-560](file://crates/cs2df/src/events.rs#L498-L560)
- [blinds.schema.json:1-49](file://spec/blinds.schema.json#L1-L49)

### bombs —— 炸弹事件

`bombs.json` 由 `build_bombs` 生成，描述 C4 放置、拆除、爆炸及掉落拾取过程。

#### 字段定义

| 字段名 | 类型 | 必填 | 取值范围 / 说明 |
|---|---|---|---|
| `roundNumber` | integer | 是 | 回合编号，最小 1 |
| `tick` | integer | 是 | 事件 tick，最小 1 |
| `type` | string | 是 | 炸弹事件类型，见下表 |
| `site` | string \| null | 是 | 目标点位，`a` / `b` / 空 |
| `actorIndex` | integer \| null | 是 | 参与者行号，可为空 |
| `position` | object | 是 | 事件位置 `{x,y,z}` 整数坐标 |

#### 事件类型枚举

| type | 含义 |
|---|---|
| `plant_begin` | 开始埋设 |
| `plant_abort` | 取消埋设 |
| `planted` | 成功埋设（触发站点记录） |
| `defuse_begin` | 开始拆包 |
| `defuse_abort` | 取消拆包 |
| `defused` | 成功拆包 |
| `exploded` | 爆炸 |
| `dropped` | 掉落 |
| `picked_up` | 拾起 |

其中 `bombSiteFromPlace` 将地点字符串转换为 `a` 或 `b`，其余归一为 `None`。对于回合相关站点事件（`plant_abort`、`planted`、`defuse_begin`、`defuse_abort`、`defused`、`exploded`），若现场无法解析出站点，会回溯 `round_site` 表——该表在遍历所有 `Planted` 事件时建立，因此**必须存在至少一次成功的埋设**才能使后续事件携带站点信息。

#### 业务约束

- **时间窗口**：仅保留 `tick >= freeze_end_tick && tick <= event_end` 的记录；冻结阶段与回合结束后的事件被丢弃。
- **输出排序**：结果按 `(round_number, tick)` 升序排序。
- **位置填充**：位置由 `Pos3::from_opts` 强制生成，即使三者都不可用也产出零向量。

注意：字段 `plantTime` 与 `defuseTime` 并未作为输出字段存在；它们应理解为「两次相关事件之间的 tick 差」（例如 `defuse_begin` 与 `defused` 的 tick 差），由下游计算得出。同理，`survived` 语义体现在 `clutches.won` 与 `clutches.survived` 中。

**本节来源**
- [events.rs:559-640](file://crates/cs2df/src/events.rs#L559-L640)
- [bombs.schema.json:1-94](file://spec/bombs.schema.json#L1-L94)
- [enums.rs:96-120](file://crates/cs2df/src/enums.rs#L96-L120)

### grenades —— 投掷物事件

`grenades.json` 由 `build_grenades` 生成，将投掷、引爆、过期与火焰帧四段原始数据合并为一条完整记录。

#### 字段定义

| 字段名 | 类型 | 必填 | 取值范围 / 说明 |
|---|---|---|---|
| `roundNumber` | integer | 是 | 回合编号，最小 1 |
| `grenadeId` | string \| null | 是 | 投掷物 id（`entity_id-tick` 形式） |
| `throwTick` | integer | 是 | 投掷 tick，最小 1 |
| `effectTick` | integer | 是 | 效果生效 tick，最小 1 |
| `destroyTick` | integer \| null | 是 | 销毁 tick，可为空 |
| `grenade` | string | 是 | 投掷物类型枚举 |
| `throwerIndex` | integer | 是 | 投掷者行号 |
| `throwPosition` | object | 是 | 投掷位置 `{x,y,z}` |
| `effectPosition` | object | 是 | 效果位置 `{x,y,z}` |
| `firePoints` | array \| 不存在 | 否 | 火焰点列表（仅 molotov/incendiary 时附加） |

#### 投掷物类型枚举

| grenade | 含义 |
|---|---|
| `flashbang` | 闪光弹 |
| `smoke` | 烟雾弹 |
| `molotov` | 燃烧瓶 |
| `incendiary` |  incendiary 手雷 |
| `hegrenade` | 高爆手雷 |
| `decoy` | 诱饵手雷 |

#### 匹配逻辑

1. **throw→detonate 配对**：对每次引爆事件，在 `throws` 列表中筛选同回合、同类型、`tick <= effect_tick` 的记录，并按 `tick` 取最大（最近的一次投掷）。若 `user_steamid` 为空，回退使用该投掷行的 `steamid`。
2. **位置回退**：若未能匹配到投掷记录，则以引爆点的 `(x,y,z)` 作为投掷位置与投掷 tick。
3. **有效期裁剪**：`destroy_tick < effect_tick` 或超出 `event_end` 时置空。
4. **Molotov 烧毁时刻**：在无显式 `destroy_tick` 时，向后查找同回合最近的 `inferno_expire`，取其 tick 作为 `destroy_tick`；选择依据是二维欧氏距离平方最小（同回合）。
5. **Smoke 生命周期**：通过 `smoke_expires` 的 `entity_id` 分组匹配，取 `>= effect_tick` 的最小 expire tick 作为 `destroy_tick`。
6. **火焰点附加（firePoints）**：两阶段匹配——优先基于 `entity_id` 直接相等，`dt = start_tick - effect_tick` 绝对差 ≤ 96；回退阶段使用火焰质心与投掷位置的空间距离（≤ 512 单位）与时间差联合打分，同样要求 dt ≤ 96。

```mermaid
flowchart TD
    TStart(["build_grenades"]) --> LoadThrows["加载 GrenadeThrowRaw<br/>构造 ThrowItem<br/>按 tick 排序"]
    LoadThrows --> LoopDets{"遍历 GrenadeDetonationRaw"}
    LoopDets --> CheckRound{"round_for_event 有效?"}
    CheckRound -->|否| Next1["下一条"]
    CheckRound -->|是| WindowCheck{"冻结后且在 event_end 内?"}
    WindowCheck -->|否| Next1
    WindowCheck -->|是| MatchThrow["在 throws 中找最近同类型同回合"]
    MatchThrow --> PosFallback{"有匹配?"}
    PosFallback -->|有| UseMatch["取投掷位置 / destroy_tick"]
    PosFallback -->|无| UseDetPos["用引爆位置作回退"]
    UseMatch --> Sanitize["sanitize destroy_tick"]
    UseDetPos --> Sanitize
    Sanitize --> Push["推入 GrenadeRow"]
    Push --> MolotovFix["Molotov: 向后查最近 inferno_expire 补 destroy_tick"]
    MolotovFix --> SmokeLife["Smoke: 按 entity_id 查 expire tick 补 destroy_tick"]
    SmokeLife --> FireAttach["附著 firePoints:<br/>A.entity_id 直配 -> B.时空质心回退"]
    FireAttach --> ClearEid["清空 entity_id"]
    ClearEid --> Next1
    Next1 --> End(["结束"])
```

**图示来源**
- [events.rs:639-1030](file://crates/cs2df/src/events.rs#L639-L1030)

**本节来源**
- [events.rs:639-1030](file://crates/cs2df/src/events.rs#L639-L1030)
- [grenades.schema.json:1-151](file://spec/grenades.schema.json#L1-L151)
- [enums.rs:44-94](file://crates/cs2df/src/enums.rs#L44-L94)

### clutches —— 残局局面

`clutches.json` 由 `build_clutches` 生成，依据同一回合内的击杀序列推导残局局面。

#### 字段定义

| 字段名 | 类型 | 必填 | 取值范围 / 说明 |
|---|---|---|---|
| `roundNumber` | integer | 是 | 回合编号，最小 1 |
| `tick` | tick | 是 | 触发该局面的 tick |
| `clutcherIndex` | integer | 是 | 残局幸存者行号 |
| `opponentCount` | integer | 是 | 对手存活人数，范围 1..5 |
| `won` | boolean | 是 | 本回合该队是否最终获胜 |
| `survived` | boolean | 是 | 该残局者在回合结束时是否存活 |
| `killCount` | integer | 是 | 此后击杀数，范围 0..5 |

#### 判定算法

1. 按 `round_number` 索引 `KillRow`；对每回合按 `tick` 升序过滤 `tick <= rnd.end_tick` 的有效击杀。
2. 维护集合 `dead`，随遍历逐步加入 `victim_index`。
3. 对每轮（TeamA 与 TeamB 各一次）检查：己方存活人数恰好为 1 且对方存活人数非空 → 检测到残局。
4. 通过 `clutch_detected` 集合保证同一玩家在同一回合内只产生一条残局记录。
5. `killCount` 统计该玩家在此事件之后的敌方击杀数，并裁剪到最大值 5。
6. `opponent_count` 取自检测时刻对方存活人数。
7. `survived` 基于整个回合的死集 `round_dead` 判定。

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Detect : "遍历回合击杀"
    Detect --> AliveCheck : "更新 dead 集合"
    AliveCheck --> OneVsN{"己方=1 且 对手≥1 ?"}
    OneVsN --> No : "否"
    OneVsN --> Record : "是"
    Record --> Dedup : "clutch_detected 去重"
    Dedup --> CountKills : "统计此后敌方击杀"
    CountKills --> Push : "写 ClutchRow"
    Push --> Idle
    No --> Idle
```

**图示来源**
- [events.rs:1106-1192](file://crates/cs2df/src/events.rs#L1106-L1192)

**本节来源**
- [events.rs:1106-1192](file://crates/cs2df/src/events.rs#L1106-L1192)
- [clutches.schema.json:1-50](file://spec/clutches.schema.json#L1-L50)

## 依赖关系分析

各事件之间的相互依赖如下：

- `kills` 是所有事件中最底层的事实源之一；`clutches` 直接消费 `KillRow[]`。
- `damages` 与 `kills` 共享同一套玩家/回合基础结构，但二者独立构建，没有直接数据依赖。
- `grenades` 与 `bombs` 各自独立，前者消费投掷/引爆/过期/火焰数据，后者消费炸弹事件。
- `blinds` 依赖外部传入的 `flash_lookup` 哈希表（由上层负责填充）。
- 所有事件共享 `PlayerDirectory` 与 `RoundModel` 两个基础设施。

```mermaid
graph LR
    Raw["demoparser 原始行"] --> Events["events.rs build_*"]
    Events --> Kills["kills.json"]
    Events --> Damages["damages.json"]
    Events --> Blinds["blinds.json"]
    Events --> Bombs["bombs.json"]
    Events --> Grenades["grenades.json"]
    Kills --> Clutches["clutches.json"]
    Events --> Clutches
```

**图示来源**
- [events.rs:310-410](file://crates/cs2df/src/events.rs#L310-L410)
- [events.rs:1106-1192](file://crates/cs2df/src/events.rs#L1106-L1192)

**本节来源**
- [events.rs:1-2063](file://crates/cs2df/src/events.rs#L1-L2063)

## 性能考量

- **时间复杂度**：`annotate_trades` 最坏情况为 O(N²)（内向扫描）；`build_grenades` 中对每次引爆做线性搜索匹配投掷，整体亦接近 O(N²)。两者均可接受，因为一次 demo 的击杀与投掷规模有限。
- **内存占用**：`remaining_health` 在 `build_damages` 中以 `(round, victim)` 为键存储，峰值不超过单回合玩家数量。
- **数值稳定性**：所有浮点输出经 `round_f64` 与 `round_ties_even` 处理，避免不一致性。
- **排序代价**：多次 `sort_by_key` 作用于小规模切片，开销可控。

[本节为通用指导，不直接分析具体源文件]

## 故障排查指南

以下是常见一致性问题的定位思路：

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 补枪标记异常（自杀/队杀被判为 trade） | 旧实现未限制 `delta >= 0` 与回合/队伍约束 | 确认使用 `annotate_trades`；核对 `docs/trade-ordering-fix.md` 中 `s2-r3-m1-m1-de_ancient.zip` 案例 |
| 炸弹事件无 `site` | 该回合从未出现 `Planted` 事件，或 `Planted` 发生在冻结结束后被过滤 | 检查同回合是否有 `planted` 事件 |
| 伤害超过 100 或被错误截断 | `healthDamageRaw` 原始值本身可能超量程；`healthDamage` 会被裁剪到 `health_before` | 同时对比 `healthDamage` 与 `healthDamageRaw` |
| Grenade 缺少 `destroyTick` | 无法匹配到对应 expire 事件（如 smoke 过期丢失） | 检查 `smoke_expires` 是否含该 `entity_id` |
| Clutch 缺失 | 未满足「己方 1 人 vs 对手 ≥ 1 人」的瞬时局面 | 检查 `team_a_players` / `team_b_players` 是否在 side_map 中 |
| 同一 tick 多条记录顺序不确定 | `sort_by_key` 对相同 key 保持源序 | 不要假设 sub-tick 顺序可恢复；下游需自行幂等处理 |

**本节来源**
- [events.rs:310-410](file://crates/cs2df/src/events.rs#L310-L410)
- [events.rs:407-560](file://crates/cs2df/src/events.rs#L407-L560)
- [events.rs:559-1030](file://crates/cs2df/src/events.rs#L559-L1030)
- [trade-ordering-fix.md:1-49](file://docs/trade-ordering-fix.md#L1-L49)

## 结论

六个事件文件均以 `players.json` 的行号作为玩家标识，并以 `rounds.json` 中的 `start_tick` / `freeze_end_tick` / `end_tick` 构成时间窗口约束，从而确保每一条记录都落在正确的回合上下文内。`build_*` 系列函数各司其职：`build_kills` 负责事实抽取与补枪标注、`build_damages` 负责伤害累加、`build_blinds` 负责致盲强度归一、`build_bombs` 负责站点回填、`build_grenades` 负责多段投掷链拼接、`build_clutches` 负责残局局面推导。上游的补枪顺序修复已在事件构建层完成，不对已有 ZIP 做改写；下游可以基于这些原始事实重新派生任何依赖指标。

**本节为总结性内容，不直接分析具体源文件**