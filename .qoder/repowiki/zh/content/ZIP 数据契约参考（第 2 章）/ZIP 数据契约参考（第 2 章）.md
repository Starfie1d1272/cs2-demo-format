# ZIP 数据契约参考（第 2 章）

<cite>
**本文档引用的文件**
- [manifest.schema.json](file://spec/manifest.schema.json)
- [match.schema.json](file://spec/match.schema.json)
- [players.schema.json](file://spec/players.schema.json)
- [rounds.schema.json](file://spec/rounds.schema.json)
- [playerStats.schema.json](file://spec/playerStats.schema.json)
- [playerEconomies.schema.json](file://spec/playerEconomies.schema.json)
- [kills.schema.json](file://spec/kills.schema.json)
- [damages.schema.json](file://spec/damages.schema.json)
- [blinds.schema.json](file://spec/blinds.schema.json)
- [bombs.schema.json](file://spec/bombs.schema.json)
- [grenades.schema.json](file://spec/grenades.schema.json)
- [clutches.schema.json](file://spec/clutches.schema.json)
- [shots.schema.json](file://spec/shots.schema.json)
- [replay.schema.json](file://spec/replay.schema.json)
- [duels.schema.json](file://spec/duels.schema.json)
- [weapons.schema.json](file://spec/weapons.schema.json)
- [schemas/index.ts](file://schemas/index.ts)
- [README.md](file://README.md)
</cite>

## 目录

1. [版本策略与兼容性矩阵](#版本策略与兼容性矩阵)
2. [v3 ZIP 包结构与四分组约定](#v3-zip-包结构与四分组约定)
3. [manifest.json 契约](#manifestjson-契约)
4. [match.json 契约](#matchjson-契约)
5. [players.json 契约与 playerIndex 引用范式](#playersjson-契约与-playerindex-引用范式)
6. [rounds.json 契约](#roundsjon-契约)
7. [player-stats.json 派生指标](#player-statjson-派生指标)
8. [player-economies.json 契约](#player-economiesjson-契约)
9. [事件契约](#事件契约)
10. [流契约](#流契约)
11. [武器生命周期与碰撞期遥测](#武器生命周期与碰撞期遥测)
12. [整数流与 delta 编码规范](#整数流与-delta-编码规范)
13. [契约校验与消费者使用方式](#契约校验与消费者使用方式)

## 版本策略与兼容性矩阵

本项目对两个版本号空间做明确分工：

- **软件包 SemVer**（例如 `5.0.2`、`4.0.0`、`3.1.0`）描述实现工具的发布版本，由包元信息和变更日志管理。
- **ZIP 协议 `schemaVersion`** 描述导出的 JSON 数据结构，取值为字符串 `cs2-demo-format/3.0` 或 `cs2-demo-format/3.1`。

类型定义位于核心 Schema 文件头部注释中，并由 manifest schema 显式枚举这两个值；JSON Schema 生成器随后输出到 `spec/manifest.schema.json`。TS 消费者的设计目标是“接受所有 `3.x` 前向兼容的包”，因此解析层在读取包时按语义层而非工具发布版本进行兼容判断。

| ZIP 协议版本 | 语义差异 | 主要新内容 | TS 消费者支持 |
|---|---|---|---|
| `cs2-demo-format/3.0` | 基线 v3 数据模型 | 事件行、回合时间线、玩家索引、列式整数流 | 作为受支持输入 |
| `cs2-demo-format/3.1` | v3 扩展集 | `killerBlinded`、`accuracyPenalty`、`recoilIdx`、`ammo`、`flags`、`grenades`、`firePoints`、`duels.json`、`weapons.json` | 继续作为 `3.x` 消费边界 |

3.1 的关键扩展包括：

- 击杀记录新增 `killerBlinded`，标记击杀瞬间攻击方处于闪光致盲状态。
- 射击轨迹增加 `accuracyPenalty`、`recoilIdx`、`ammo`、`flags` 等纯数值帧。
- 手雷记录新增可空的 `destroyTick` 与可选的 `firePoints` 世界点数组。
- 玩家经济行与回放行的 `grenades` 变为可选字段，旧 v3.0 导出可省略。
- `duels.json` 成为研究配置下的正式产物。
- `weapons.json` 引入地面武器实体生命周期行。

向后兼容性约束如下：

1. 消费者应通过 `schemaVersion` 选择分支逻辑，而不是通过包文件名或工具名称。
2. 3.0 包中的可选扩展字段可以不存在；3.1 包的扩展字段可能不存在于旧消费者中。
3. 生产者应在新增必填字段时升级协议版本，不应让新字段静默缺失。
4. 对于可选扩展字段，消费者应先检查字段存在性再解码。
5. 消费者不得假设 `steamId64` 出现在非 players 文件中，也不得依赖 v2 时代的每行 `teamKey` / `side`。

**本节来源**
- [schemas/index.ts:1-45](file://schemas/index.ts#L1-L45)
- [README.md:140-200](file://README.md#L140-L200)

## v3 ZIP 包结构与四分组约定

一个 v3 ZIP 必须包含 `manifest.json` 及 `files` 对象中声明的文件名。可选流文件仅在 producer 能力或导出配置开启时出现。

```mermaid
flowchart TD
    Root["ZIP 包"] --> Manifest["manifest.json<br/>固定必填"]
    Manifest --> RequiredFiles["必需业务文件"]
    Manifest --> OptionalFiles["可选流文件"]
    RequiredFiles --> MatchIdentity["匹配身份<br/>match.json"]
    RequiredFiles --> Players["玩家字典<br/>players.json"]
    RequiredFiles --> Rounds["回合时间线<br/>rounds.json"]
    RequiredFiles --> PlayerStats["玩家统计数据<br/>player-stats.json"]
    RequiredFiles --> PlayerEconomies["玩家经济快照<br/>player-economies.json"]
    RequiredFiles --> KillEvents["击杀事件<br/>kills.json"]
    RequiredFiles --> DamageEvents["伤害事件<br/>damages.json"]
    RequiredFiles --> BlindEvents["闪光事件<br/>blinds.json"]
    RequiredFiles --> BombEvents["炸弹事件<br/>bombs.json"]
    RequiredFiles --> GrenadeEvents["手雷事件<br/>grenades.json"]
    RequiredFiles --> ClutchEvents["残局事件<br/>clutches.json"]
    OptionalFiles --> Shots["射击列式流<br/>shots.json"]
    OptionalFiles --> Replay["统一状态流<br/>replay.json"]
    OptionalFiles --> Duels["全tick战斗窗口<br/>duels.json"]
    OptionalFiles --> Weapons["武器生命周期<br/>weapons.json"]
```

**图表来源**
- [schemas/index.ts:75-165](file://schemas/index.ts#L75-L165)
- [README.md:27-47](file://README.md#L27-L47)

四组约定的职责划分如下。

| 分组 | 代表文件 | 职责 | 引用方式 |
|---|---|---|---|
| 匹配身份 | `manifest.json`、`match.json`、`players.json`、`rounds.json` | 固定事实：地图、服务器、队伍、玩家、回合区间、开局阵容与经济分类 | 其它文件通过 `playerIndex` 引用该分组 |
| 事件 | `kills.json`、`damages.json`、`blinds.json`、`bombs.json`、`grenades.json`、`clutches.json` | 离散时间点事件 | 全部使用 `*Index` 字段引用玩家 |
| 聚合 | `player-stats.json`、`player-economies.json` | 每玩家整场比赛统计、每回合经济快照 | `playerIndex` 加上 `roundNumber` |
| 流 | `shots.json`、`replay.json`、`duels.json` | 高频率列式整数流 | 由 track / round / window 组织 |

v3 的一个核心设计是：**除 `players.json` 外，所有文件不重复携带 `steamId64`**。`players.json` 的行位置本身就是规范化的玩家标识。同时，队伍和阵营不再以 `teamKey` / `side` 形式重复存储；消费者需要把 `players[playerIndex].teamKey` 与 `rounds[roundNumber].teamASide / teamBSide` 结合推导。

**本节来源**
- [schemas/index.ts:1-45](file://schemas/index.ts#L1-L45)
- [schemas/index.ts:75-165](file://schemas/index.ts#L75-L165)
- [README.md:27-47](file://README.md#L27-L47)

## manifest.json 契约

`manifest.json` 是包入口，用于声明协议版本、生产者和消费者环境、演示文档哈希、地图名、tickrate、导出时间及文件映射。

| 字段 | 类型 | 必填 | 取值说明 |
|---|---|---|---|
| `schemaVersion` | 字符串 | 是 | 仅允许 `cs2-demo-format/3.0` 或 `cs2-demo-format/3.1` |
| `exporter.name` | 字符串 | 是 | 非空工具名称 |
| `exporter.version` | 字符串 | 是 | 非空工具版本 |
| `parser.name` | 字符串 | 是 | 非空解析器名称 |
| `parser.version` | 字符串 | 是 | 非空解析器版本 |
| `demo.hash` | 十六进制字符串或 null | 是 | 可选存在的 64 位小写十六进制校验码 |
| `demo.sourceFileName` | 字符串或 null | 是 | 原始演示文件名，可为 null |
| `mapName` | 字符串 | 是 | 非空地图名称 |
| `tickrate` | 正整数 | 是 | tickrate ≥ 1 |
| `exportedAt` | 字符串 | 是 | 非空导出时间戳 |
| `files.match` | 字符串 | 是 | `match.json` |
| `files.players` | 字符串 | 是 | `players.json` |
| `files.rounds` | 字符串 | 是 | `rounds.json` |
| `files.playerStats` | 字符串 | 是 | `player-stats.json` |
| `files.playerEconomies` | 字符串 | 是 | `player-economies.json` |
| `files.kills` | 字符串 | 是 | `kills.json` |
| `files.damages` | 字符串 | 是 | `damages.json` |
| `files.blinds` | 字符串 | 是 | `blinds.json` |
| `files.bombs` | 字符串 | 是 | `bombs.json` |
| `files.grenades` | 字符串 | 是 | `grenades.json` |
| `files.clutches` | 字符串 | 是 | `clutches.json` |
| `files.shots` | 字符串 | 否 | `shots.json` |
| `files.replay` | 字符串 | 否 | `replay.json` |
| `files.duels` | 字符串 | 否 | `duels.json` |
| `files.weapons` | 字符串 | 否 | `weapons.json`，3.1+ 新增 |

`files` 对象是“文件键 → 文件名”的映射表。必需键共 11 个，其余均为可选流键。TS 类型中这些 key 同时被维护在运行时 `SCHEMAS_BY_KEY` 映射表中，因此 `files` 键集合是验证契约的权威来源。

实际映射示例来自测试夹具目录，路径形如 `fixtures/v3-mid/manifest.json`。其结构为顶层对象，字段含义与上表一致；具体文件名由当前产物的导出过程决定，因此不可将其视为跨包固定常量。

**本节来源**
- [schemas/index.ts:75-165](file://schemas/index.ts#L75-L165)
- [manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)
- [README.md:160-170](file://README.md#L160-L170)

## match.json 契约

`match.json` 表达比赛元信息，不含玩家列表。队伍侧别以 `teamKey` 指向 `teamA` 或 `teamB`，具体队名可空。

| 字段 | 类型 | 必填 | 取值说明 |
|---|---|---|---|
| `mapName` | 字符串 | 是 | 非空地图名称，应与 `manifest.mapName` 语义一致 |
| `tickrate` | 正整数 | 是 | tickrate ≥ 1 |
| `durationSeconds` | 正数 | 是 | 严格大于 0 |
| `serverName` | 字符串或 null | 是 | 服务器名称，可为空 |
| `source` | 字符串 | 是 | 数据来源描述，非空 |
| `teamA.teamKey` | 字符串 | 是 | `teamA` 或 `teamB` |
| `teamA.name` | 字符串或 null | 是 | 队伍名称 |
| `teamA.score` | 非负整数 | 是 | 非负比分 |
| `teamB.teamKey` | 字符串 | 是 | `teamA` 或 `teamB` |
| `teamB.name` | 字符串或 null | 是 | 队伍名称 |
| `teamB.score` | 非负整数 | 是 | 非负比分 |

`TeamSummary` 对象同时服务于 `match.json` 的 `teamA`、`teamB`，以及 `manifest` 中的队伍摘要。

实际映射路径位于 fixtures 的 `match.json`，例如 `fixtures/v3-mid/match.json`；字段名称由 `match.schema.json` 固定。

**本节来源**
- [schemas/index.ts:166-199](file://schemas/index.ts#L166-L199)
- [match.schema.json:1-97](file://spec/match.schema.json#L1-L97)
- [README.md:185-190](file://README.md#L185-L190)

## players.json 契约与 playerIndex 引用范式

`players.json` 是玩家字典的权威源。它被建模为一个对象数组，数组下标即 `playerIndex`。

| 字段 | 类型 | 必填 | 取值说明 |
|---|---|---|---|
| `steamId64` | 字符串 | 是 | 恰好 17 位数字；全局唯一玩家标识 |
| `name` | 字符串 | 是 | 非空显示名 |
| `teamKey` | 字符串 | 是 | `teamA` 或 `teamB` |
| `crosshairCode` | 字符串或 null | 否 | CSGO 准星分享代码；3.1 更可能被填充 |

关键业务约束：

1. 每行对应一名玩家。
2. `playerIndex` 是该数组的下标。
3. 同一 zip 包内其他文件不得重复存放 `steamId64`。
4. 行顺序应当稳定；推荐按 `teamKey` 然后 `steamId64` 排序，但不强制。
5. 任何 `playerIndex` 都应小于 `players.length`。

引用关系可以用以下类图表达。

```mermaid
classDiagram
    class PlayerRow {
        +string steamId64
        +string name
        +string teamKey
        +string crosshairCode
    }

    class RoundRow {
        +number roundNumber
        +number startTick
        +number freezeEndTick
        +number endTick
        +string teamASide
        +string teamBSide
        +number winnerTeamKey
        +string winnerSide
    }

    class KillRow {
        +number roundNumber
        +number tick
        +number killerIndex
        +number victimIndex
        +number assisterIndex
        +number flashAssisterIndex
        +string weapon
    }

    class PlayerEconomyRow {
        +number roundNumber
        +number playerIndex
        +number startMoney
        +string type
    }

    PlayerRow <-- KillRow : "victimIndex / killerIndex"
    PlayerRow <-- PlayerEconomyRow : "playerIndex"
    PlayerRow <.. RoundRow : "side 由 teamKey 与回合 side 共同推导"
```

**图表来源**
- [schemas/index.ts:75-165](file://schemas/index.ts#L75-L165)
- [schemas/index.ts:201-221](file://schemas/index.ts#L201-L221)
- [players.schema.json:1-36](file://spec/players.schema.json#L1-L36)

**本节来源**
- [schemas/index.ts:201-221](file://schemas/index.ts#L201-L221)
- [schemas/index.ts:75-165](file://schemas/index.ts#L75-L165)
- [players.schema.json:1-36](file://spec/players.schema.json#L1-L36)

## rounds.json 契约

`rounds.json` 是回合时间线的权威来源，且保持完整反规范化，便于从行直接推导某回合的阵营归属。

| 字段 | 类型 | 必填 | 取值说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 正式回合号，从 1 开始 |
| `startTick` | 正整数 | 是 | 回合开始 tick |
| `freezeEndTick` | 正整数 | 是 | 冻结期结束 tick |
| `endTick` | 正整数 | 是 | 结果判定 tick |
| `teamASide` | `t` 或 `ct` | 是 | A 队在该回合的阵营 |
| `teamBSide` | `t` 或 `ct` | 是 | B 队在该回合的阵营 |
| `teamAScoreBefore` | 非负整数 | 是 | 本回合开始前 A 队比分 |
| `teamBScoreBefore` | 非负整数 | 是 | 本回合开始前 B 队比分 |
| `teamAEconomy` | `pistol` / `eco` / `semi` / `force` / `full` | 是 | 本回合 A 队经济类型 |
| `teamBEconomy` | `pistol` / `eco` / `semi` / `force` / `full` | 是 | 本回合 B 队经济类型 |
| `winnerTeamKey` | `teamA` 或 `teamB` | 是 | 获胜队伍键 |
| `winnerSide` | `t` 或 `ct` | 是 | 获胜阵营 |
| `endReason` | 见下表 | 是 | 结束原因 |

`endReason` 的有效取值为：

| 取值 | 含义 |
|---|---|
| `t_win` | T 队获胜 |
| `ct_win` | CT 队获胜 |
| `target_bombed` | 目标被炸毁 |
| `bomb_defused` | C4 被拆除 |
| `time_ran_out` | 时间耗尽 |

重要语义说明：

- `roundNumber` 只覆盖正式比赛回合。
- `rounds.endTick` 是结果判定时刻；非最终回合的 replay/shots 窗口通常持续到下一回合的 `startTick` 之前。
- 队伍阵营通过 `teamASide` / `teamBSide` 获取，不得从玩家行复制。
- 购买轮 R2 / R14 的获胜方归类为 `full`，该上下文由 `roundNumber` 和前一轮 `winnerTeamKey` 隐式确定。

**本节来源**
- [schemas/index.ts:222-245](file://schemas/index.ts#L222-L245)
- [schemas/index.ts:10-20](file://schemas/index.ts#L10-L20)
- [rounds.schema.json:1-113](file://spec/rounds.schema.json#L1-L113)

## player-stats.json 派生指标

`player-stats.json` 是一个玩家级整场聚合数组。每条记录的 `playerIndex` 对应 `players.json` 中的一行。

| 字段 | 类型 | 必填 | 业务含义 |
|---|---|---|---|
| `playerIndex` | 非负整数 | 是 | 玩家引用 |
| `rounds` | 非负整数 | 是 | 参与回合数 |
| `kills` | 非负整数 | 是 | 击杀总数 |
| `deaths` | 非负整数 | 是 | 死亡总数 |
| `assists` | 非负整数 | 是 | 助攻总数 |
| `damageHealth` | 非负整数 | 是 | 对生命值造成的有效伤害 |
| `damageArmor` | 非负整数 | 是 | 造成的护甲伤害 |
| `adr` | 非负数 | 是 | 平均每回合伤害 |
| `utilityDamage` | 非负整数 | 是 | 投掷物造成伤害 |
| `averageUtilityDamagePerRound` | 非负数 | 是 | 平均每回合投掷物伤害 |
| `headshotCount` | 非负整数 | 是 | 爆头数 |
| `firstKillCount` | 非负整数 | 是 | 首杀数 |
| `firstDeathCount` | 非负整数 | 是 | 首次死亡数 |
| `tradeKillCount` | 非负整数 | 是 | 换击杀数 |
| `tradeDeathCount` | 非负整数 | 是 | 换死数 |
| `kast` | 0 到 100 的数 | 是 | KAST 百分比 |
| `oneKillCount` | 非负整数 | 是 | 单次击杀 1 人 |
| `twoKillCount` | 非负整数 | 是 | 单次击杀 2 人 |
| `threeKillCount` | 非负整数 | 是 | 单次击杀 3 人 |
| `fourKillCount` | 非负整数 | 是 | 单次击杀 4 人 |
| `fiveKillCount` | 非负整数 | 是 | 单次击杀 5 人 |
| `vsOneCount` | 非负整数 | 是 | 单挑总次数 |
| `vsOneWonCount` | 非负整数 | 是 | 单挑胜 |
| `vsOneLostCount` | 非负整数 | 是 | 单挑败 |
| `vsTwoCount` | 非负整数 | 是 | 二打总次数 |
| `vsTwoWonCount` | 非负整数 | 是 | 二打败数 |
| `vsTwoLostCount` | 非负整数 | 是 | 二打失败 |
| `vsThreeCount` | 非负整数 | 是 | 三打总次数 |
| `vsThreeWonCount` | 非负整数 | 是 | 三打败数 |
| `vsThreeLostCount` | 非负整数 | 是 | 三打失败 |
| `vsFourCount` | 非负整数 | 是 | 四打总次数 |
| `vsFourWonCount` | 非负整数 | 是 | 四打败数 |
| `vsFourLostCount` | 非负整数 | 是 | 四打失败 |
| `vsFiveCount` | 非负整数 | 是 | 五打总次数 |
| `vsFiveWonCount` | 非负整数 | 是 | 五打败数 |
| `vsFiveLostCount` | 非负整数 | 是 | 五打失败 |
| `bombPlantCount` | 非负整数 | 是 | 拆弹点数 |
| `bombDefuseCount` | 非负整数 | 是 | 拆弹点数 |
| `wallbangKillCount` | 非负整数 | 是 | 穿墙击杀数 |
| `noScopeKillCount` | 非负整数 | 是 | 未开镜击杀数 |
| `collateralKillCount` | 非负整数 | 是 | 友伤击杀数 |
| `kastRounds` | 非负整数 | 是 | 参与回合计数 |
| `flashAssistCount` | 非负整数 | 是 | 闪光助攻数 |
| `enemyFlashDurationSeconds` | 非负数 | 是 | 敌人致盲总秒数 |
| `teamFlashDurationSeconds` | 非负数 | 是 | 队友误闪总秒数 |
| `combatDeathCount` | 非负整数 | 是 | 战斗阵亡数 |
| `bombDeathCount` | 非负整数 | 是 | 被炸弹击杀数 |

其中 `adr` 与 `averageUtilityDamagePerRound` 为非负浮点允许值；`kast` 为 0 至 100 的非负数；其余计数字段均为非负整数。这些字段由 `kill`、`damage`、`blind`、`clutch`、`bomb`、`grenade` 等事件推导而来，不应由消费者自行重新计算。

**本节来源**
- [schemas/index.ts:247-310](file://schemas/index.ts#L247-L310)
- [playerStats.schema.json:1-200](file://spec/playerStats.schema.json#L1-L200)

## player-economies.json 契约

该文件提供每回合每名玩家的经济快照。它是队伍整体经济类型的底层基础。

| 字段 | 类型 | 必填 | 取值说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 所属回合号 |
| `playerIndex` | 非负整数 | 是 | 玩家引用 |
| `startMoney` | 非负整数 | 是 | 回合开始时金钱 |
| `moneySpent` | 非负整数 | 是 | 本回合已花费金额 |
| `equipmentValue` | 非负整数 | 是 | 当前装备价值 |
| `type` | 枚举 | 是 | 见经济类型表 |
| `hasArmor` | 布尔 | 是 | 是否拥有护甲 |
| `hasHelmet` | 布尔 | 是 | 是否拥有头盔 |
| `hasDefuseKit` | 布尔 | 是 | 是否携带拆弹器 |
| `primaryWeapon` | 字符串或 null | 是 | 主武器字符串名 |
| `secondaryWeapon` | 字符串或 null | 是 | 副武器字符串名 |
| `grenadeCount` | 非负整数 | 是 | 手雷数量 |
| `grenades` | 手雷类型数组 | 否 | 冻结时刻手雷清单，3.1+ 可选 |

`type` 枚举为：

| 取值 | 含义 |
|---|---|
| `pistol` | 手枪局或明显低资金阶段 |
| `eco` | 经济局 |
| `semi` | 半起 |
| `force` | 强起 |
| `full` | 满起 |

由于 v3 中队伍级经济类型改为基于五个玩家的 majority vote，并配合购买轮规则确定 R2/R14 场景，消费者在缺少玩家样本时应改用 `rounds.json` 中的 `teamAEconomy` / `teamBEconomy` 作为派生来源。

**本节来源**
- [schemas/index.ts:312-338](file://schemas/index.ts#L312-L338)
- [schemas/index.ts:10-20](file://schemas/index.ts#L10-L20)
- [playerEconomies.schema.json:1-100](file://spec/playerEconomies.schema.json#L1-L100)

## 事件契约

事件文件由离散的时间点构成，全部使用 `playerIndex` 或可空的玩家引用字段。

### kills.json

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 回合号 |
| `tick` | 正整数 | 是 | kill 所在 tick |
| `killerIndex` | 非负整数或 null | 是 | 击杀者；可表示未知 |
| `victimIndex` | 非负整数 | 是 | 受害者 |
| `assisterIndex` | 非负整数或 null | 是 | 助攻者；可为空 |
| `flashAssisterIndex` | 非负整数或 null | 是 | 闪光助攻者；可为空 |
| `weapon` | 非空字符串 | 是 | 击杀武器名 |
| `killerActiveWeapon` | 字符串或 null | 是 | 击杀者当前武器，可为空 |
| `victimActiveWeapon` | 字符串或 null | 是 | 受害者当前武器，可为空 |
| `headshot` | 布尔 | 是 | 是否爆头 |
| `flashAssist` | 布尔 | 是 | 是否由闪光贡献助攻 |
| `tradeKill` | 布尔 | 是 | 是否为换击杀 |
| `tradeDeath` | 布尔 | 是 | 是否为换死 |
| `throughSmoke` | 布尔 | 是 | 是否穿过烟雾击杀 |
| `noScope` | 布尔 | 是 | 是否未开镜击杀 |
| `penetratedObjects` | 非负整数 | 是 | 穿透物体数 |
| `killerPosition` | 三维整数向量或 null | 是 | 击杀者位置，可为空 |
| `victimPosition` | 三维整数向量 | 是 | 受害者位置 |
| `killerBlinded` | 布尔 | 否 | 3.1+ 击杀瞬间攻击方被闪光致盲 |

### damages.json

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 回合号 |
| `tick` | 正整数 | 是 | 伤害发生 tick |
| `attackerIndex` | 非负整数或 null | 是 | 攻击者，可为空 |
| `victimIndex` | 非负整数 | 是 | 受害者 |
| `weapon` | 非空字符串 | 是 | 武器名 |
| `hitgroup` | 枚举 | 是 | 命中部位 |
| `healthDamage` | 非负整数 | 是 | 经受害血上限限制后的伤害 |
| `healthDamageRaw` | 非负整数 | 是 | 截断前的原始伤害 |
| `armorDamage` | 非负整数 | 是 | 护甲伤害 |
| `victimHealthBefore` | 0 到 100 的整数 | 是 | 受伤前生命值 |
| `victimArmorAfter` | 0 到 100 的整数 | 是 | 受伤后护甲值 |
| `attackerPosition` | 三维整数向量或 null | 是 | 攻击者位置，可为空 |
| `victimPosition` | 三维整数向量 | 是 | 受害者位置 |

`hitgroup` 的有效取值为 `generic`、`head`、`chest`、`stomach`、`left_arm`、`right_arm`、`left_leg`、`right_leg`、`gear`、`neck`。

### blinds.json

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 回合号 |
| `tick` | 正整数 | 是 | 闪光时间 |
| `flashId` | 字符串或 null | 是 | 闪光实例标识 |
| `flasherIndex` | 非负整数 | 是 | 丢闪者 |
| `flashedIndex` | 非负整数 | 是 | 被闪者 |
| `durationSeconds` | 0 到 6 的非负数 | 是 | 致盲持续时间 |

### bombs.json

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 回合号 |
| `tick` | 正整数 | 是 | 事件 tick |
| `type` | 枚举 | 是 | 炸弹事件 |
| `site` | `a` / `b` 或 null | 是 | 炸弹点位 |
| `actorIndex` | 非负整数或 null | 是 | 行动者 |
| `position` | 三维整数向量 | 是 | 炸弹位置 |

`bombEventTypeSchema` 的有效取值为：`plant_begin`、`plant_abort`、`planted`、`defuse_begin`、`defuse_abort`、`defused`、`exploded`、`dropped`、`picked_up`。

### grenades.json

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 回合号 |
| `grenadeId` | 字符串或 null | 是 | 手雷实例标识 |
| `throwTick` | 正整数 | 是 | 投出 tick |
| `effectTick` | 正整数 | 是 | 生效 tick |
| `destroyTick` | 正整数或 null | 是 | 销毁 tick |
| `grenade` | 枚举 | 是 | 手雷类型 |
| `throwerIndex` | 非负整数 | 是 | 投掷者 |
| `throwPosition` | 三维整数向量 | 是 | 投掷起点 |
| `effectPosition` | 三维整数向量 | 是 | 效果中心 |
| `firePoints` | 三维向量数组 | 否 | molotov/incendiary 燃烧世界点，3.1+ |

`grenadeTypeSchema` 的有效取值为：`flashbang`、`smoke`、`molotov`、`incendiary`、`hegrenade`、`decoy`。

### clutches.json

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 回合号 |
| `tick` | 正整数 | 是 | 残局判定 tick |
| `clutcherIndex` | 非负整数 | 是 | 残局参与者 |
| `opponentCount` | 1 到 5 的整数 | 是 | 对手人数 |
| `won` | 布尔 | 是 | 是否赢得残局 |
| `survived` | 布尔 | 是 | 是否存活到回合结束 |
| `killCount` | 0 到 5 的整数 | 是 | 残局击杀数 |

**本节来源**
- [schemas/index.ts:340-430](file://schemas/index.ts#L340-L430)
- [kills.schema.json:1-182](file://spec/kills.schema.json#L1-L182)
- [damages.schema.json:1-155](file://spec/damages.schema.json#L1-L155)
- [blinds.schema.json:1-49](file://spec/blinds.schema.json#L1-L49)
- [bombs.schema.json:1-94](file://spec/bombs.schema.json#L1-L94)
- [grenades.schema.json:1-151](file://spec/grenades.schema.json#L1-L151)
- [clutches.schema.json:1-50](file://spec/clutches.schema.json#L1-L50)

## 流契约

流文件采用列式数组表示连续时间序列。三者共享坐标缩放、角度缩放与字典索引约定，但采样粒度不同。

### shots.json

`shots.json` 是一场比赛的射击列式流。顶层包含缩放参数、武器字典和若干玩家轨迹。

| 顶层字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `meta.coordScale` | 正整数 | 是 | 每个存贮坐标单位对应的游戏单位数 |
| `meta.angleScale` | 正整数 | 是 | 存储角度 = 度数 × angleScale |
| `weaponDict` | 字符串数组 | 是 | 武器名到整数的词典 |
| `tracks` | 轨迹数组 | 是 | 每位玩家一条轨迹 |

每条 `track` 字段如下。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 所属回合 |
| `playerIndex` | 非负整数 | 是 | 玩家引用 |
| `tick` | 整数数组 | 是 | delta 编码的绝对发射 tick |
| `weapon` | dict-index 数组 | 是 | `weaponDict` 下标，-1 表示无枪 |
| `x` / `y` / `z` | 整数数组 | 是 | delta 编码的身位 |
| `vx` / `vy` / `vz` | 整数数组 | 否 | 每 shot 速度，不差分 |
| `yaw` / `pitch` | 整数数组 | 是 | delta 编码的视角角度 |
| `accuracyPenalty` | 整数数组 | 否 | 精度惩罚 × 1000，3.1+ |
| `recoilIdx` | 整数数组 | 否 | 后坐力索引，3.1+ |
| `ammo` | 整数数组 | 否 | 弹匣剩余弹药，3.1+ |
| `flags` | 整数数组 | 否 | 姿态位标志，3.1+ |

同一 `track` 的所有并行数组长度必须一致，且 `tick`、`x`、`y`、`z`、`yaw`、`pitch` 遵循 delta 编码。

### replay.json

`replay.json` 是 v3 的统一玩家状态流，替代了旧版 `positions-1s.json`。

| 顶层字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `meta.sampleRate` | 正整数 | 是 | 每秒采样帧数 |
| `meta.tickrate` | 正整数 | 是 | 演示 tickrate |
| `meta.coordScale` | 正整数 | 是 | 坐标缩放因子 |
| `meta.angleScale` | 正整数 | 是 | 角度缩放因子 |
| `weaponDict` | 字符串数组 | 是 | 武器名词典 |
| `placeDict` | 字符串数组 | 是 | CS2 报点名称词典 |
| `rounds` | 回合流数组 | 是 | 按回合组织的流 |

每回合流对象：

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 回合号 |
| `startTick` | 正整数 | 是 | 回合起始 tick |
| `tickStep` | 正整数 | 是 | 相邻帧 tick 间隔 |
| `frameCount` | 非负整数 | 是 | 帧数 |
| `players` | 玩家轨道数组 | 是 | 一玩家一轨道 |
| `projectiles` | 抛射物轨道数组 | 是 | 手雷飞行段 |

单个 `ReplayPlayerTrack` 的字段如下：

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `playerIndex` | 非负整数 | 是 | 玩家引用 |
| `x` / `y` / `z` | 整数数组 | 是 | delta 编码的位置，单位为 coordScale |
| `yaw` / `pitch` | 整数数组 | 是 | delta 编码的角度 |
| `hp` | 整数数组 | 是 | 生命值 0–100 |
| `armor` | 整数数组 | 是 | 护甲值 0–100 |
| `money` | 整数数组 | 是 | delta 编码的余额 |
| `equipValue` | 整数数组 | 是 | delta 编码的装备价值 |
| `weapon` | dict-index 数组 | 是 | `-1` 表示无武器 |
| `place` | dict-index 数组 | 是 | `-1` 表示不在任上报点 |
| `flash` | 整数数组 | 是 | 闪光剩余十分之一秒 |
| `flags` | 整数数组 | 否 | 姿态位标志，3.1+ |
| `grenades` | 手雷类型二维数组 | 否 | 每帧手持手雷，3.1+ |
| `ammo` | 整数数组 | 否 | 每帧弹匣剩余弹药，3.1+ |

常用位标志为：

| 常量 | 值 | 含义 |
|---|---|---|
| `FLAG_ALIVE` | 1 | 存活 |
| `FLAG_HAS_BOMB` | 2 | 携带 C4 |
| `FLAG_HAS_DEFUSE_KIT` | 4 | 携带拆弹器 |
| `FLAG_HAS_HELMET` | 8 | 佩戴头盔 |
| `FLAG_IS_SCOPED` | 16 | 开镜 |
| `FLAG_IS_WALKING` | 32 | 行走 |
| `FLAG_IS_AIRBORNE` | 64 | 空中 |
| `FLAG_IS_DUCKING` | 128 | 蹲伏 |
| `FLAG_IS_IN_RELOAD` | 256 | 换弹 |

`ReplayProjectile` 描述单颗手雷的空中飞行路径，时间网格与同回合玩家轨道相同：第 `i` 帧时间为 `startTick + i * tickStep`。

### duels.json

`duels.json` 是为反应时间与决斗分析设计的完整 tick 战斗窗口流。它以 kill/damage anchor 为中心，向前后各扩展指定毫秒，并按回合合并重叠跨度。

| 顶层字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `meta.tickrate` | 正整数 | 是 | 演示 tickrate |
| `meta.sampleRate` | 正整数 | 是 | 采集帧率；全 tick 时通常等于 tickrate |
| `meta.coordScale` | 正整数 | 是 | 坐标缩放 |
| `meta.angleScale` | 正整数 | 是 | 角度缩放 |
| `meta.windowBeforeMs` | 正整数 | 是 | anchor 前视窗毫秒数 |
| `meta.windowAfterMs` | 正整数 | 是 | anchor 后视窗毫秒数 |
| `windows` | 窗口数组 | 是 | 每个窗口的完整状态 |

单个窗口的核心字段：

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 所属回合 |
| `startTick` | 正整数 | 是 | 窗口起点 |
| `tickStep` | 正整数 | 是 | 采样 tick 间隔 |
| `frameCount` | 非负整数 | 是 | 帧数 |
| `anchors` | 锚点数组 | 是 | kill / damage anchor |
| `players` | 玩家轨道数组 | 是 | 窗口内的所有活跃玩家 |

`DuelAnchor` 包含 `kind`、`tick`、`attackerIndex`、`victimIndex`；`kind` 为 `kill` 或 `damage`。`DuelPlayerTrack` 比 replay 更紧凑：它含位置、视角、生命值、闪光时长、可选姿态位，不重复携带 money 与装备词典。

```mermaid
sequenceDiagram
    participant Consumer as "消费者"
    participant Replay as "replay.json"
    participant Duels as "duels.json"
    participant Shots as "shots.json"

    Consumer->>Duels: "读取战斗窗口与锚点"
    Consumer->>Replay: "根据 startTick、tickStep 重建高精度位置"
    Consumer->>Shots: "精确定位开火 tick"
    Consumer->>Consumer: "计算闪光致盲到首发射击延迟"
    Duels-->>Consumer: "窗口内逐帧角色状态"
    Replay-->>Consumer: "8 Hz 玩家状态序列"
    Shots-->>Consumer: "精确发射帧"
```

**图表来源**
- [schemas/index.ts:460-727](file://schemas/index.ts#L460-L727)
- [duels.schema.json:1-200](file://spec/duels.schema.json#L1-L200)
- [replay.schema.json:1-200](file://spec/replay.schema.json#L1-L200)
- [shots.schema.json:1-183](file://spec/shots.schema.json#L1-L183)

**本节来源**
- [schemas/index.ts:432-727](file://schemas/index.ts#L432-L727)
- [shots.schema.json:1-183](file://spec/shots.schema.json#L1-L183)
- [replay.schema.json:1-200](file://spec/replay.schema.json#L1-L200)
- [duels.schema.json:1-200](file://spec/duels.schema.json#L1-L200)

## 武器生命周期与碰撞期遥测

`weapons.json` 是 3.1 新增的可选数据。它以 span 行记录地面武器的所有权与空间跨度，适合研究武器掉落、拾取、持有者的位移与碰撞窗口。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `roundNumber` | 正整数 | 是 | 所属回合 |
| `entityId` | 非负整数 | 是 | 武器实体 id |
| `weapon` | 非空字符串 | 是 | 武器名 |
| `startTick` | 正整数 | 是 | 生命段起点 tick |
| `endTick` | 正整数 | 是 | 生命段终点 tick |
| `previousOwnerIndex` | 非负整数或 null | 是 | 上一持枪者 |
| `startPosition` | 三维整数向量 | 是 | 段落起点位置 |
| `endPosition` | 三维整数向量 | 是 | 段落终点位置 |

该结构不保存子弹或弹道，而是保存“武器实体在地面存在的全部生命周期”。它与以下契约互补：

- `player-economies.json` 中的 `primaryWeapon` / `secondaryWeapon` 给出冻结时刻玩家持枪快照。
- `replay.json` 的 `flags & FLAG_HAS_BOMB` 与 `weapon` 字段给出玩家随时间变化的武器装备。
- `kills.json` 中的 `killerActiveWeapon` / `victimActiveWeapon` 给出击杀瞬间武器。
- `shots.json` 中的 `weapon` 使用 `weaponDict` 索引给出射击时的武器。

`WeaponSpanRow` 与 `DuelWindow`、`ShotTrack` 共享 tick 与玩家引用范式：`entityId` 不是 `playerIndex`，前者用于武器实体，后者用于玩家行。

**本节来源**
- [schemas/index.ts:705-727](file://schemas/index.ts#L705-L727)
- [weapons.schema.json:1-108](file://spec/weapons.schema.json#L1-L108)

## 整数流与 delta 编码规范

高频率流使用整数数组减少体积。通用约定有三条。

第一，**坐标与 tick 使用 delta 编码**，但角速度和射击 velocity 使用原值。

第二，**delta 解码公式**：

- `stored[0] = v[0]`，即首元素为绝对值。
- `stored[i] = stored[i - 1] + stored[i]`，后续元素是前值差量。
- 解码需使用运行累加，不能当作独立数值。

第三，**字典索引用 -1 表示无值**。

| 数组类型 | 编码 | 用途 |
|---|---|---|
| `intArray` | 平铺整型 | per-frame 原值，如 `hk`、`armor`、`ammo` |
| `deltaIntArray` | 前缀和 | `tick`、`x`、`y`、`z`、`yaw`、`pitch`、`money`、`equipValue` |
| `dictIndexArray` | 带 -1 下标 | `weapon`、`place`、`replayProjectile` |

下列字段明确要求 delta 编码：

- `shots` 中的 `tick`、`x`、`y`、`z`、`yaw`、`pitch`。
- `replay` 中的玩家 `x`、`y`、`z`、`yaw`、`pitch`、`money`、`equipValue`。
- `replay` 中 projectile 的 `x`、`y`、`z`。
- `duels` 中 `x`、`y`、`z`、`yaw`、`pitch`。

下列字段明确要求原值：

- `shots` 中的 `vx`、`vy`、`vz`。
- `replay` 中的 `hp`、`armor`、`flash`。
- `duels` 中的 `hp`、`flash`。
- `shots` 中新增的 `accuracyPenalty`、`recoilIdx`、`ammo`、`flags`。

`decodeDelta(deltas)` 是核心解码辅助函数，返回与原长度相同的绝对值数组。调用方必须先完成长度一致性校验，再逐字段解码；否则错位数组会释放错误的历史轨迹。

```mermaid
flowchart TD
    Start(["读取列式整数数组"]) --> ReadFrame["读取第 i 帧增量"]
    ReadFrame --> IsFirst{"i 是否为 0"}
    IsFirst -->|是| Absolute["累积值等于原值"]
    IsFirst -->|否| Delta["累积值加上前帧值"]
    Absolute --> Next["写入绝对帧"]
    Delta --> Next
    Next --> More{"还有帧?"}
    More -->|是| ReadFrame
    More -->|否| Output["输出绝对值数组"]
```

**图表来源**
- [schemas/index.ts:720-727](file://schemas/index.ts#L720-L727)
- [schemas/index.ts:432-460](file://schemas/index.ts#L432-L460)

**本节来源**
- [schemas/index.ts:1-45](file://schemas/index.ts#L1-L45)
- [schemas/index.ts:432-460](file://schemas/index.ts#L432-L460)
- [schemas/index.ts:700-727](file://schemas/index.ts#L700-L727)

## 契约校验与消费者使用方式

TS 消费者的典型流程是：读取 ZIP、解析 `manifest.json`、按 `files` 键加载对应文件、用 `SCHEMAS_BY_KEY` 中的 Zod schema 逐个校验、按需调用 `decodeDelta` 还原高频率流。

推荐顺序为：

1. 校验 `schemaVersion`，确定是否走 3.0 或 3.1 分支。
2. 加载 `manifest.json` 取得 `files` 映射。
3. 加载 `players.json`，建立 `playerIndex → player` 查找表。
4. 加载 `rounds.json`，建立 `roundNumber → side/economy/winner` 查找表。
5. 加载 `match.json` 获得全局比赛元信息。
6. 加载所有必需事件文件。
7. 加载 `player-stats.json` 与 `player-economies.json`。
8. 按需加载 `shots.json`、`replay.json`、`duels.json`、`weapons.json`。
9. 对任何 `deltaIntArray` 字段执行 `decodeDelta`。
10. 校验字段范围，尤其是 `kad` 百分比、生命值与护甲的 0–100 区间、`flash.durationSeconds` 的 0–6 秒区间。

校验失败应被视为契约违约，而不应降级为“近似值”。该项目的 parser 与 validator 对无效 JSON 的常见问题包括 NaN、Infinity、-Infinity、并行数组长度不一致、`playerIndex` 越界、`roundNumber` 超出 `rounds.json` 范围等。

**本节来源**
- [schemas/index.ts:700-727](file://schemas/index.ts#L700-L727)
- [README.md:200-251](file://README.md#L200-L251)