# 属性控制器 PropController 与自定义属性 ID 命名空间

<cite>
**本文档引用的文件**
- [prop_controller.rs](file://crates/demoparser/src/first_pass/prop_controller.rs)
- [sendtables.rs](file://crates/demoparser/src/first_pass/sendtables.rs)
- [parser_settings.rs](file://crates/demoparser/src/second_pass/parser_settings.rs)
- [maps.rs](file://crates/demoparser/src/maps.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介
本文档面向 CS2 Demo 解析器（demoparser crate）中“属性控制器”这一核心子系统，系统性梳理 `PropController`、`PropInfo`、`WantedPropStateInfo` 等数据结构，以及一套全局唯一的自定义属性 ID 命名空间。文档目标包括：
- 完整列出全部常量与其所属命名空间段、取值范围；
- 解释每个字段的语义与生命周期；
- 说明属性注册流程（从 sendtables 反序列化到最终写入 `prop_infos`）；
- 给出 ID 冲突规避策略与新增属性的最小改动清单。

## 项目结构
该子系统主要位于 demoparser crate 的两个 crate 源文件中：
- 第一遍解析阶段（`first_pass`）：
  - `prop_controller.rs`：定义所有属性 ID 常量、`PropController`、`PropInfo`、`WantedPropStateInfo`，以及 ID 分配、属性发现与匹配逻辑；
  - `sendtables.rs`：反序列化 CS2 `CsvcMsgFlattenedSerializer`，在遍历类表时调用 PropController 的匹配方法并构造 Serializer。
- 第二遍解析阶段（`second_pass`）：
  - `parser_settings.rs`：保存 `SpecialIDs`（特殊属性 ID 缓存），并在需要速度计算时为 `PropController::new` 传入标志位；同时持有解析器状态，引用 `PropController`。

```mermaid
graph TB
    subgraph "first_pass"
        SC["sendtables.rs<br/>parse_sendtable / create_fields"]
        PC["prop_controller.rs<br/>PropController / PropInfo / WantedPropStateInfo"]
        MP["maps.rs<br/>BUTTONMAP / CUSTOM_PLAYER_PROP_IDS / TYPEHM"]
    end
    subgraph "second_pass"
        PS["parser_settings.rs<br/>SecondPassParser / SpecialIDs"]
    end
    SC --> PC
    SC --> MP
    PC --> MP
    PC --> PS
```

**图表来源**
- [sendtables.rs:1-100](file://crates/demoparser/src/first_pass/sendtables.rs#L1-L100)
- [prop_controller.rs:1-120](file://crates/demoparser/src/first_pass/prop_controller.rs#L1-L120)
- [parser_settings.rs:1-120](file://crates/demoparser/src/second_pass/parser_settings.rs#L1-L120)

**章节来源**
- [sendtables.rs:60-120](file://crates/demoparser/src/first_pass/sendtables.rs#L60-L120)
- [prop_controller.rs:1-120](file://crates/demoparser/src/first_pass/prop_controller.rs#L1-L120)

## 核心组件
### 1) 属性 ID 命名空间总览
属性 ID 采用无符号 32 位整数（`u32`）表示，整体按“命名空间段 + 增量偏移”的方式划分，保证不同类别的属性不会相互冲突。下表汇总了当前定义的全部常量及其含义与区间。

| 命名空间段 | 基址/常量 | 取值范围 / 备注 |
|---|---|---|
| 普通属性基址 | `NORMAL_PROP_BASEID = 1000` | 首个普通自定义属性的起始 ID |
| 按钮属性基址 | `BUTTONS_BASEID = 100000` | 玩家按键（LEFT/FORWARD/...）的连续 ID 起点 |
| 玩家实体派生属性 | `INVENTORY_ID = 100000000` 起 | 从 100000000 开始的连续段：IS_ALIVE_ID(1)、GAME_TIME_ID(2)、ENTITY_ID_ID(3)、VELOCITY_X/Y/Z(4-6)、VELOCITY_ID(7)、USERID_ID(8)、AGENT_SKIN_ID(9)、WEAPON_NAME_ID(10)、PITCH_ID(12)、YAW_ID(111)、TICK_ID(13)、STEAMID_ID(14)、NAME_ID(15)、PLAYER_X/Y/Z(16-18)、WEAPON_STICKERS_ID(19) |
| 武器/皮肤/手套 | `WEAPON_SKIN_ID = 10000000` | 武器皮肤 ID；PAINT_SEED=1、FLOAT=2；`GLOVE_PAINT_*_ID` 为 20000000~20000003；`WEAPON_SKIN_NAME = 420420420`；`WEAPON_ORIGINGAL_OWNER_ID = 6942000` |
| 物品购买 | `ITEM_PURCHASE_COUNT = 200000000` | DEF_IDX=300000000、COST=400000000、HANDLE=500000000、NEW_DEF_IDX=600000000 |
| 用户指令（usercmd） | `USERCMD_VIEWANGLE_X..Z = 100000022..24` | FORWARDMOVE=25、IMPULSE=26、MOUSE_DX=27、MOUSE_DY=28、BUTTONSTATE_1..3=29..31、CONSUMED_SERVER_ANGLE_CHANGES=32、LEFTMOVE=33、WEAPON_SELECT=34、SUBTICK_*_DELTA=35..39、ATTACK_START_HISTORY_INDEX_1..3=40..42、BUTTONS_HELD/PRESSED/RELEASED=43..45 |
| 用户指令历史数组 | `USERCMD_INPUT_HISTORY_BASEID = 100001000` | 连续 X/Y/Z/RENDER_TICK_COUNT/FRACTION/PLAYER_TICK_COUNT/FRACTION_OFFSET(0..6) |
| 用户指令子 tick 移动数组 | `USERCMD_SUBTICK_MOVES_BASEID = 100001001` | 各子 tick 位移项的连续 ID 起点 |
| 手雷/投掷物 | `GRENADE_TYPE_ID = 100100022` | GRENADE_X/Y/Z(23..25)、INVENTORY_AS_IDS_ID(20)、AS_BITMASK(26)、WEAPON_ENTITY_NAME_ID(27)、STAMINA_ID(28)；`IS_AIRBORNE_ID = 100100021`；`INVENTORY_AS_IDS_BITMASK = 100100026`；`GRENADE_AMMO_ID = 1111111`、`FLASHBANG_AMMO_ID = 2222222` |
| 其他常量 | `MY_WEAPONS_OFFSET = 500000` | 持枪列表占位 ID |
| 向量扁平化上限 | `FLATTENED_VEC_MAX_LEN = 100000` | 单次最大元素数限制 |

此外，`PLAYER_ENTITY_HANDLE_MISSING = INVALID_ENTITY_ID`、`SPECTATOR_TEAM_NUM = 1` 是解析辅助常量，不属于属性 ID 命名空间。

**章节来源**
- [prop_controller.rs:14-96](file://crates/demoparser/src/first_pass/prop_controller.rs#L14-L96)

### 2) PropController 结构体字段语义
`PropController` 是第一遍扫描阶段构造的对象，贯穿整个解析管线（sendtables → 收集数据 → 输出）。其字段含义如下：

| 字段 | 类型 | 语义 |
|---|---|---|
| `id` | `u32` | 下一个未分配的普通自定义属性 ID，初始为 `NORMAL_PROP_BASEID` |
| `wanted_player_props` | `Vec<String>` | 用户请求的玩家侧属性名集合 |
| `wanted_prop_ids` | `Vec<u32>` | 保留预留（暂未使用，已清空） |
| `prop_infos` | `Vec<PropInfo>` | 已确认的所需属性信息列表，是后续编码/解码的关键输入 |
| `name_to_id` | `AHashMap<String, u32>` | 属性路径名 → 唯一 ID 的映射，去重同名武器/投掷物属性 |
| `id_to_name` | `AHashMap<u32, String>` | 反向映射，用于调试与导出 |
| `special_ids` | `SpecialIDs` | 各类“特殊属性”（如速度、生命态、队伍编号等）的实际 prop_id 缓存 |
| `real_name_to_og_name` | `AHashMap<String, String>` | 运行时名字到原始名字的替换映射（如 agent_skin → agent_skin） |
| `name_to_special_id` | `AHashMap<String, u32>` | 名称到特殊 ID 的映射（暂空，可复用） |
| `wanted_other_props` | `Vec<String>` | 非玩家侧所需属性名集合（如 game_time 在非玩家场景） |
| `event_with_velocity` | `bool` | 是否开启了事件级速度计算 |
| `needs_velocity` | `bool` | 是否需要解析 X/Y/Z 位置以推导速度 |
| `wanted_prop_states` | `AHashMap<String, Variant>` | 属性名 → 期望状态的映射（供状态过滤使用） |
| `wanted_prop_state_infos` | `Vec<WantedPropStateInfo>` | 需要按状态匹配的属性信息列表 |
| `parse_projectiles` | `bool` | 是否解析投掷物/手雷 |
| `parse_weapons` | `bool` | 是否解析地上武器 |
| `vector_props_as_lists` | `bool` | 是否把数组/向量类型的属性保持为完整 List |

**章节来源**
- [prop_controller.rs:100-150](file://crates/demoparser/src/first_pass/prop_controller.rs#L100-L150)
- [parser_settings.rs:293-320](file://crates/demoparser/src/second_pass/parser_settings.rs#L293-L320)

### 3) PropInfo 与 WantedPropStateInfo 数据模型
- `PropInfo`：描述一个被解析并输出的属性。包含 `id`、`prop_type`（`PropType` 枚举）、`prop_name`（内部路径名）、`prop_friendly_name`（对上层暴露的名称）、`is_player_prop`（是否玩家侧属性）。
- `WantedPropStateInfo`：在 `PropInfo` 基础上附加一个 `wanted_prop_state`（`Variant`），用于“只在该状态下才产出该属性”的场景。
- `PropCollectionType`：`Player/Rules/Team`，用于区分实体集合类型。

```mermaid
classDiagram
    class PropController {
        +u32 id
        +Vec~String~ wanted_player_props
        +Vec~u32~ wanted_prop_ids
        +Vec~PropInfo~ prop_infos
        +AHashMap~String,u32~ name_to_id
        +AHashMap~u32,String~ id_to_name
        +SpecialIDs special_ids
        +AHashMap~String,String~ real_name_to_og_name
        +AHashMap~String,u32~ name_to_special_id
        +Vec~String~ wanted_other_props
        +bool event_with_velocity
        +bool needs_velocity
        +AHashMap~String,Variant~ wanted_prop_states
        +Vec~WantedPropStateInfo~ wanted_prop_state_infos
        +bool parse_projectiles
        +bool parse_weapons
        +bool vector_props_as_lists
        +new(...)
        +set_custom_propinfos()
        +find_prop_name_paths(ser)
        +handle_prop(full_name, f, flag)
        +set_special_ids(name, flag, id)
    }
    class PropInfo {
        +u32 id
        +PropType prop_type
        +String prop_name
        +String prop_friendly_name
        +bool is_player_prop
    }
    class WantedPropStateInfo {
        +PropInfo base
        +Variant wanted_prop_state
    }
    PropController --> PropInfo : "维护 vec"
    PropController --> WantedPropStateInfo : "维护 vec"
    WantedPropStateInfo --> PropInfo : "包含"
```

**图表来源**
- [prop_controller.rs:100-160](file://crates/demoparser/src/first_pass/prop_controller.rs#L100-L160)
- [prop_controller.rs:560-620](file://crates/demoparser/src/first_pass/prop_controller.rs#L560-L620)

**章节来源**
- [prop_controller.rs:148-160](file://crates/demoparser/src/first_pass/prop_controller.rs#L148-L160)

## 架构总览
属性 ID 的生成与注册贯穿两个阶段：
1. **第一遍（first_pass）**：`FirstPassParser::parse_sendtable` 先根据需求决定是否强制注入 `X/Y/Z` 三个临时属性；随后创建 `PropController::new`，并在 `create_fields` 中遇到“玩家/武器/手雷/规则”等关键词的 Serializer 时调用 `find_prop_name_paths` 遍历字段树，逐字段分配 ID 并写入 `prop_infos`；最后统一调用 `set_custom_propinfos` 补全按键映射、回退路径与通用属性（tick、steamid、name、武器坐标等）。
2. **第二遍（second_pass）**：`SecondPassParser` 持有 `&'a PropController`，在其 `needed_mode` 下依据 `prop_infos` 中的 `id` 做按需解码（减少 I/O 压力）。

```mermaid
sequenceDiagram
    participant FP as "FirstPassParser"
    participant ST as "sendtables.rs"
    participant PC as "PropController"
    participant MAP as "maps.rs"
    participant SP as "parser_settings.rs"

    FP->>SP: 读取 needed_velocity / parse_xxx 标志
    FP->>ST: parse_sendtable()
    ST->>PC: PropController::new(wanted_player_props, ...)
    ST->>ST: create_fields(serializer_msg, qf_mapper, pc)
    ST->>PC: find_prop_name_paths(&mut ser)
    PC->>PC: traverse_fields → handle_prop → set_id
    PC->>MAP: 查找 TYPEHM/CUSTOM_PLAYER_PROP_IDS/BUTTONMAP
    PC-->>ST: 填充 prop_infos / name_to_id / id_to_name
    ST->>PC: set_custom_propinfos()
    ST-->>FP: 返回 serializers, qf_mapper, prop_controller
```

**图表来源**
- [sendtables.rs:80-140](file://crates/demoparser/src/first_pass/sendtables.rs#L80-L140)
- [prop_controller.rs:150-210](file://crates/demoparser/src/first_pass/prop_controller.rs#L150-L210)
- [prop_controller.rs:539-620](file://crates/demoparser/src/first_pass/prop_controller.rs#L539-L620)

## 详细组件分析

### 初始化流程：PropController::new
`new` 承担职责：设置初始 `id = NORMAL_PROP_BASEID`、复制传入的需求集合、计算 `event_with_velocity`（当存在事件请求且需要速度时置真）、传递 `needs_velocity` 及投影相关标志。该对象之后被 `sendtables` 持有并在遍历过程中持续增长 `id`。

**章节来源**
- [prop_controller.rs:150-200](file://crates/demoparser/src/first_pass/prop_controller.rs#L150-L200)

### 属性映射补全：set_custom_propinfos
`set_custom_propinfos` 在遍历完成后被调用，负责补齐四类内容：
1. **按键映射**：遍历 `BUTTONMAP` 键名，若用户在 `wanted_player_props` 中声明则生成 `PropType::Button` 的 `PropInfo`，并按 `BUTTONS_BASEID` 自增分配 ID。
2. **CS 旧版 stamina 回退路径**：尝试从 `CCSPlayerPawn.CCSPlayer_MovementServices.m_flStamina` 取回原属性 ID，若不存在再退化为 `CCSPlayerPawn.m_flStamina`；结果缓存在 `special_ids.stamina`。
3. **外部自定义属性**：遍历 `CUSTOM_PLAYER_PROP_IDS`，对命中的条目追加 `PropInfo`，并通过 `TYPEHM` 确定其 `PropType`。
4. **通用属性补发**：若请求 `game_time`、`glove_paint_*` 等，则直接生成固定 ID 的 `PropInfo`；若启用了投掷物/武器解析，则注册 `grenade_type`/`entity_id`/`x/y/z`/`weapon` 等；最后无条件追加 `tick`（`TICK_ID`）、`steamid`（`STEAMID_ID`）、`name`（`NAME_ID`）。

```mermaid
flowchart TD
    Start(["调用 set_custom_propinfos"]) --> Buttons["遍历 BUTTONMAP<br/>为按键生成 PropInfo"]
    Buttons --> Stamina{"stamina 路径存在?"}
    Stamina -->|"movement service"| MS["取自 CCSPlayerPawn.CCSPlayer_MovementServices.m_flStamina"]
    Stamina -->|"否则"| Fallback["回退至 CCSPlayerPawn.m_flStamina"]
    MS --> Custom["遍历 CUSTOM_PLAYER_PROP_IDS<br/>按 TYPEHM 映射类型"]
    Fallback --> Custom
    Custom --> GameTime{"请求 game_time / glove_* ?"}
    GameTime -->|"是"| AddCommon["追加固定 ID 的 PropInfo"]
    GameTime -->|"否"| Proj{"parse_projectiles ?"}
    AddCommon --> Proj
    Proj -->|"是"| Grenades["注册 grenade_type/entity_id/x/y/z"]
    Proj -->|"否"| Weapons{"parse_weapons ?"}
    Grenades --> Weapons
    Weapons -->|"是"| WeaponProps["注册 entity_id/weapon/x/y/z"]
    Weapons -->|"否"| Tick["追加 tick / steamid / name"]
    WeaponProps --> Tick
    Tick --> End(["完成"])
```

**图表来源**
- [prop_controller.rs:200-380](file://crates/demoparser/src/first_pass/prop_controller.rs#L200-L380)

**章节来源**
- [prop_controller.rs:200-380](file://crates/demoparser/src/first_pass/prop_controller.rs#L200-L380)

### 名称路径匹配：find_prop_name_paths
`find_prop_name_paths` 接收 `Serializer`（即某个类的字段树根节点）。入口先调用 `is_grenade_or_weapon(&ser.name)` 判定当前类是否为武器/投掷物类，然后以类名为初始前缀进入 `traverse_fields`。遍历函数深度优先访问 `Field` 的四种形态：
- `Value`：构造完整点分路径，调用 `handle_prop`；
- `Serializer` / `Pointer`：递归进入；
- `Array` / `Vector`：携带数组/向量的索引与字节标记（`vec_depth`、`vec_bytes`）进行展开。

在 `handle_prop` 中会：
- 记录 `full_name`；
- 对武器/投掷物去掉类名前缀（`strip_class_prefix`）得到 `prop_name`；
- 通过 `set_id` 分配或复用 ID（同名不同武器共用同一 ID，如 `m_iClip1` 在各枪械间复用）；
- 首次出现时通过 `insert_propinfo` 写入 `PropInfo`；
- 用 `match full_name` 覆盖特殊字段 `prop_id`（如 `m_hMyWeapons` → `MY_WEAPONS_OFFSET`，弹药→`GRENADE_AMMO_ID`，Econ 属性→`WEAPON_SKIN_ID`/`GLOVE_PAINT_ID`，购买相关→六条 `ITEM_PURCHASE_*`）；
- 每次处理完执行 `self.id += 1`，实现“增量分配避免重复”。

```mermaid
flowchart TD
    A(["find_prop_name_paths(ser)"]) --> B{"is_grenade_or_weapon ?"}
    B --> C["traverse_fields(fields, name, depth, flag)"]
    C --> D{"field type ?"}
    D -->|"Value"| E["handle_prop(full_name, f, flag)"]
    D -->|"Serializer/Pointer"| C
    D -->|"Array/Vector"| G["标记 vec_depth/vec_bytes 后展开"]
    E --> H{"prop_name 已在 name_to_id ?"}
    H -->|"已存在"| I["复用已有 id，更新 special_ids"]
    H -->|"不存在"| J["写入 name_to_id/id_to_name<br/>分配新 id，写入 insert_propinfo"]
    I --> K["覆盖特殊 prop_id"]
    J --> K
    K --> L["self.id += 1"]
```

**图表来源**
- [prop_controller.rs:380-520](file://crates/demoparser/src/first_pass/prop_controller.rs#L380-L520)
- [prop_controller.rs:620-681](file://crates/demoparser/src/first_pass/prop_controller.rs#L620-L681)

**章节来源**
- [prop_controller.rs:380-520](file://crates/demoparser/src/first_pass/prop_controller.rs#L380-L520)
- [prop_controller.rs:620-681](file://crates/demoparser/src/first_pass/prop_controller.rs#L620-L681)

### 特殊 ID 注册：set_special_ids
`set_special_ids` 在 `set_id` 内同步被调用，作用是在已知某属性 ID 的同时，把该 ID 写入 `SpecialIDs` 中对应字段，例如投掷物坐标（`m_vec_x/y/z`）、武器前所有者（`m_hPrevOwner`）、队伍号（`CCSGameRulesProxy.CCSGameRules.*`）、玩家眼睛朝向（`m_angEyeAngles`）、购买区标志（`m_bInBuyZone`）、空中标志（`m_hGroundEntity`）等。它同时区分“武器/投掷物”分支与“其他实体”分支，因此同一套 ID 可以同时服务于多个下游模块。

**章节来源**
- [prop_controller.rs:520-560](file://crates/demoparser/src/first_pass/prop_controller.rs#L520-L560)

### ID 冲突规避策略
1. **命名空间段互斥**：每一大类属性占用一段不相交的数值区间，例如玩家实体属性从 100000000 起、武器皮肤从 10000000 起、手雷从 100100020 起、用户指令从 100000022 起等。新增属性必须选择尚未使用的区间。
2. **同名校验 + 增量分配**：`set_id` 中以 `prop_name`（去类名前缀后的纯属性名）作为键查询 `name_to_id`，命中则复用；未命中时才写入双向映射并分配 `self.id`，随后 `self.id += 1`。这既避免了跨武器类重复命名导致的 ID 爆炸，也保证了 `prop_id` 的唯一性。
3. **覆盖式特殊字段处理**：对于 `m_hMyWeapons`、`m_iAmmo` 以及购买相关的六个表达式，`handle_prop` 会在常规分配之后统一 `f.prop_id = <特定常量>`，随后把 `collect_vec` 清零，避免数组覆盖行为污染这些字段。

```mermaid
flowchart TD
    Req["请求 new 属性名"] --> NS["选择新区间基址"]
    NS --> Check{"区间是否与现有重合?"}
    Check -->|"是"| Conflict["报错或退回重新规划"]
    Check -->|"否"| Alloc["在区间内按序递增分配"]
    Alloc --> Dedup["set_id 做 name_to_id 查重"]
    Dedup --> Assign["写入 name_to_id / id_to_name"]
    Assign --> Done["完成"]
```

[此图为概念图，不直接映射具体代码结构]

**章节来源**
- [prop_controller.rs:14-96](file://crates/demoparser/src/first_pass/prop_controller.rs#L14-L96)
- [prop_controller.rs:400-520](file://crates/demoparser/src/first_pass/prop_controller.rs#L400-L520)

## 依赖关系分析
- `prop_controller.rs` 导入：
  - `crate::first_pass::sendtables::{Field, Serializer, ValueField}`
  - `crate::maps::{BUTTONMAP, CUSTOM_PLAYER_PROP_IDS, TYPEHM}`
  - `crate::second_pass::collect_data::PropType`
  - `crate::second_pass::parser_settings::SpecialIDs`
  - `crate::second_pass::variants::Variant`
  - `ahash::AHashMap`
- `sendtables.rs` 导入 `prop_controller` 中的大量常量（`PROP_CONTROLLER::*`）并调用 `PropController` 的方法。
- `parser_settings.rs` 通过 `SecondPassParser::prop_controller` 引用 `PropController`。

```mermaid
graph LR
    PC["prop_controller.rs"] --> MP["maps.rs"]
    PC --> PTP["second_pass/collect_data::PropType"]
    PC --> SID["second_pass/parser_settings::SpecialIDs"]
    PC --> VAR["second_pass/variants::Variant"]
    ST["sendtables.rs"] --> PC
    ST --> MP
    PSP["second_pass/parser_settings.rs"] --> PC
```

**图表来源**
- [prop_controller.rs:1-10](file://crates/demoparser/src/first_pass/prop_controller.rs#L1-L10)
- [sendtables.rs:1-25](file://crates/demoparser/src/first_pass/sendtables.rs#L1-L25)
- [parser_settings.rs:1-20](file://crates/demoparser/src/second_pass/parser_settings.rs#L1-L20)

**章节来源**
- [prop_controller.rs:1-10](file://crates/demoparser/src/first_pass/prop_controller.rs#L1-L10)
- [sendtables.rs:1-25](file://crates/demoparser/src/first_pass/sendtables.rs#L1-L25)

## 性能考量
- **增量分配与哈希查找**：`name_to_id` 基于 `ahash::AHashMap`，使常见武器属性的 ID 复用为 O(1)。而 `self.id` 单调递增保证了无需额外去重。
- **向量扁平化限制**：`FLATTENED_VEC_MAX_LEN` 防止过大的单向量导致内存峰值；同时只有 `wanted_player_props` / `wanted_other_props` 命中的数组向量才会被开启 `collect_vec`，从而避免无关数据的存储开销。
- **按需速度的代价**：`needs_velocity` 会为每个玩家实体强制注入 `X/Y/Z` 三个属性，并影响 `event_with_velocity` 的计算。第二遍的 `VelocitySample` 仅保留最近两帧样本，避免在大规模 demo 中产生巨大的内存占用。

[本节提供一般性指导，不直接分析具体代码行]

## 故障排查指南
- **某属性始终未出现在输出中**
  - 检查是否在 `CUSTOM_PLAYER_PROP_IDS` 中注册了对应名称；
  - 检查 `wanted_player_props` / `wanted_other_props` 是否真正包含该名称；
  - 核对 `prop_infos` 中是否存在该 `id`（可借助 `id_to_name`）。
- **多把枪属性 ID 冲突**
  - 正常现象：武器同类属性共享 ID（`m_iClip1`），这是 `set_id` 的去重设计；如需区分，应在上游按武器名过滤。
- **速度为 NaN / 不变化**
  - 确认 `needs_velocity` 为真，并且 `event_with_velocity` 正确打开；第二遍需保持相邻 tick 数据有效。
- **stamina 读不到**
  - 走的是两条路径：优先 `CCSPlayerPawn.CCSPlayer_MovementServices.m_flStamina`，失败则回退 `CCSPlayerPawn.m_flStamina`；若两者都不存在于当前 demo 版本，`special_ids.stamina` 将为 `None`。

**章节来源**
- [prop_controller.rs:200-230](file://crates/demoparser/src/first_pass/prop_controller.rs#L200-L230)
- [prop_controller.rs:400-520](file://crates/demoparser/src/first_pass/prop_controller.rs#L400-L520)

## 结论
`PropController` 是整个解析管线中“把二进制流中的字段名转为稳定 ID”的枢纽：它在第一遍扫描阶段依据用户声明的属性集与 sendtables 字段树，逐步构建 `prop_infos`，并为每类属性划定独立的 ID 命名空间段；同时配合 `SpecialIDs` 缓存关键派生属性（速度、队伍、队伍回合计数等）的 ID，以便第二遍高效解码。遵循命名空间分段互斥与同名复用两大原则，可以安全地扩展新的自定义属性。

## 附录

### 完整的 ID 命名空间表格（汇总）

| 类别 | 常量名 | 值 | 含义 |
|---|---|---|---|
| 基址 | `NORMAL_PROP_BASEID` | 1000 | 普通自定义属性基址 |
| 玩家 | `INVENTORY_ID` | 100000000 | 库存 ID 起始 |
| 玩家 | `IS_ALIVE_ID` | 100000001 | 存活状态 |
| 玩家 | `GAME_TIME_ID` | 100000002 | 局内时间 |
| 玩家 | `ENTITY_ID_ID` | 100000003 | 实体 ID |
| 玩家 | `VELOCITY_X/Y/Z_ID` | 100000004..006 | 速度分量 |
| 玩家 | `VELOCITY_ID` | 100000007 | 合成速度 |
| 玩家 | `USERID_ID` | 100000008 | 用户 ID |
| 玩家 | `AGENT_SKIN_ID` | 100000009 | 特工皮肤 |
| 玩家 | `WEAPON_NAME_ID` | 100000010 | 当前武器名 |
| 玩家 | `PITCH_ID` | 100000012 | 俯仰角 |
| 玩家 | `YAW_ID` | 100000111 | 偏航角 |
| 玩家 | `TICK_ID` | 100000013 | 刻 |
| 玩家 | `STEAMID_ID` | 100000014 | Steam ID |
| 玩家 | `NAME_ID` | 100000015 | 玩家名 |
| 玩家 | `PLAYER_X/Y/Z_ID` | 100000016..018 | 玩家坐标 |
| 玩家 | `WEAPON_STICKERS_ID` | 100000019 | 武器贴纸 |
| 武器/皮肤 | `WEAPON_SKIN_ID` | 10000000 | 武器皮肤 ID |
| 武器/皮肤 | `WEAPON_PAINT_SEED` | 10000001 | 颜料种子 |
| 武器/皮肤 | `WEAPON_FLOAT` | 10000002 | 磨损 |
| 武器/皮肤 | `WEAPON_SKIN_NAME` | 420420420 | 皮肤名 |
| 武器/皮肤 | `WEAPON_ORIGINGAL_OWNER_ID` | 6942000 | 原始所有者 |
| 手雷 | `GRENADE_TYPE_ID` | 100100022 | 投掷物类型 |
| 手雷 | `GRENADE_X/Y/Z` | 100100023..025 | 投掷物坐标 |
| 手雷 | `INVENTORY_AS_IDS_ID` | 100100020 | 库存（ID 形式） |
| 手雷 | `INVENTORY_AS_IDS_BITMASK` | 100100026 | 掩码 |
| 手雷 | `GRENADE_AMMO_ID` | 1111111 | 投掷物弹药 |
| 手雷 | `FLASHBANG_AMMO_ID` | 2222222 | 闪光弹弹药 |
| 手雷 | `IS_AIRBORNE_ID` | 100100021 | 在空中 |
| 手雷 | `WEAPON_ENTITY_NAME_ID` | 100100027 | 地面武器名 |
| 手雷 | `STAMINA_ID` | 100100028 | 耐力 |
| 用户指令 | `USERCMD_VIEWANGLE_X..Z` | 100000022..024 | 视角角度 |
| 用户指令 | `USERCMD_FORWARDMOVE` | 100000025 | 前移 |
| 用户指令 | `USERCMD_IMPULSE` | 100000026 | 脉冲 |
| 用户指令 | `USERCMD_MOUSE_DX/DY` | 100000027..028 | 鼠标偏移 |
| 用户指令 | `USERCMD_BUTTONSTATE_1..3` | 100000029..031 | 按钮状态 |
| 用户指令 | `USERCMD_CONSUMED_SERVER_ANGLE_CHANGES` | 100000032 | 服务端角度差 |
| 用户指令 | `USERCMD_LEFTMOVE` | 100000033 | 左移 |
| 用户指令 | `USERCMD_WEAPON_SELECT` | 100000034 | 武器切换 |
| 用户指令 | `USERCMD_SUBTICK_*` | 100000035..039 | 子 tick 数据 |
| 用户指令 | `USERCMD_ATTACK_START_HISTORY_INDEX_*` | 100000040..042 | 开火历史 |
| 用户指令 | `USERCMD_BUTTONS_HELD/PRESSED/RELEASED` | 100000043..045 | 按钮事件 |
| 用户指令 | `USERCMD_INPUT_HISTORY_BASEID` | 100001000 | 输入历史数组基址 |
| 用户指令 | `USERCMD_SUBTICK_MOVES_BASEID` | 100001001 | 子 tick 移动数组基址 |
| 用户指令偏移 | `INPUT_HISTORY_X..OFFSET` | 0..6 | 输入历史各字段偏移 |
| 购买 | `ITEM_PURCHASE_COUNT` | 200000000 | 购买次数 |
| 购买 | `ITEM_PURCHASE_DEF_IDX` | 300000000 | 定义索引 |
| 购买 | `ITEM_PURCHASE_COST` | 400000000 | 价格 |
| 购买 | `ITEM_PURCHASE_HANDLE` | 500000000 | 物品句柄 |
| 购买 | `ITEM_PURCHASE_NEW_DEF_IDX` | 600000000 | 新定义索引 |
| 其他 | `BUTTONS_BASEID` | 100000 | 玩家按键基址 |
| 其他 | `FLATTENED_VEC_MAX_LEN` | 100000 | 向量扁平化上限 |
| 其他 | `MY_WEAPONS_OFFSET` | 500000 | 持枪列表占位 |

**章节来源**
- [prop_controller.rs:14-96](file://crates/demoparser/src/first_pass/prop_controller.rs#L14-L96)
- [maps.rs:201-260](file://crates/demoparser/src/maps.rs#L201-L260)

### 新增自定义属性的最小改动清单
1. 在 `prop_controller.rs` 顶部新增 ID 常量，放入合适的命名空间段（注意不要与其他段重叠）。
2. 若该属性属于“玩家属性”，在 `maps.rs` 的 `CUSTOM_PLAYER_PROP_IDS` 中登记名称 → ID 映射；同时根据需要登记 `TYPEHM` 中的 `PropType`（如 `Player`、`Custom`、`Button` 等）。
3. 若该属性有专用解析路径或需在 `set_custom_propinfos` 中补发 `PropInfo`，则在对应分支追加一条 `prop_infos.push(...)` 语句。
4. 若该属性需要参与特殊计算（如速度、队伍编号），在 `set_special_ids` 的相应分支中加入路径到 ID 的映射。
5. 确保上层 `wanted_player_props` / `wanted_other_props` 中包含该属性名称，并在需要的地方将 `parse_projectiles` / `parse_weapons` 等标志正确传入。
6. 若为数组/向量类型，注意 `collect_vec` 与 `vector_props_as_lists` 的配合，避免误开启导致内存膨胀。

**章节来源**
- [prop_controller.rs:14-96](file://crates/demoparser/src/first_pass/prop_controller.rs#L14-L96)
- [prop_controller.rs:200-560](file://crates/demoparser/src/first_pass/prop_controller.rs#L200-L560)
- [maps.rs:201-350](file://crates/demoparser/src/maps.rs#L201-L350)