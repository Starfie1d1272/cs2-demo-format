# 数据构建与导出核心（package / rounds / events / streams）

<cite>
**本文档引用的文件**
- [package.rs](file://crates/cs2df/src/package.rs)
- [rounds.rs](file://crates/cs2df/src/rounds.rs)
- [events.rs](file://crates/cs2df/src/events.rs)
- [streams.rs](file://crates/cs2df/src/streams.rs)
- [parse.rs](file://crates/cs2df/src/parse.rs)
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
本章节面向贡献者，系统梳理 cs2-demo-format（cs2df）的“数据构建与导出”核心模块：`package.rs`、`rounds.rs`、`events.rs`、`streams.rs` 以及 `parse.rs`。目标是讲清楚从原始 Demo 到 ZIP 包的全链路：各 build_* 函数如何消费 `RawDemo`、如何产出结构化行集、以及如何被 `build_package_streaming` 编排写入目标 zip。

## 项目结构
cs2df 位于 Rust crate 中，关键源文件分布在 `crates/cs2df/src`。四个构建模块职责清晰：

- `parse.rs`：单测与合并入口，把 demo 解析成中间结构 `RawDemo`，并维护 Huffman 表的一次性缓存。
- `events.rs`：以“事件”为视角构造 kills / damages / blinds / bombs / grenades / clutches / economies / player_stats / match / weapons。
- `rounds.rs`：基于回合起止标记与侧采样重建回合窗口，产出 `RoundRow` 与用于关联 tick→回合的 `RoundModel`。
- `streams.rs`：以时间序列“流”为视角构造 shots / replay / duels / weapons（武器跨度）。
- `package.rs`：装配器：调用上述各 `build_*`，计算哈希，组装 manifest 与 JSON，最后通过临时文件 + commit 闭包持久化 zip。

```mermaid
graph TB
    A["parse.rs<br/>解析 demo → RawDemo"] --> B["events.rs<br/>build_kills/build_damages/..."]
    A --> C["rounds.rs<br/>build_rounds/RoundModel"]
    A --> D["streams.rs<br/>build_shots/build_replay/build_duels"]
    B --> E["package.rs<br/>build_package_streaming"]
    C --> E
    D --> E
    E --> F["ZIP 输出<br/>manifest.json + 各 data.json"]
```

**图表来源**
- [parse.rs:61-90](file://crates/cs2df/src/parse.rs#L61-L90)
- [events.rs:114-180](file://crates/cs2df/src/events.rs#L114-L180)
- [rounds.rs:217-260](file://crates/cs2df/src/rounds.rs#L217-L260)
- [streams.rs:341-500](file://crates/cs2df/src/streams.rs#L341-L500)
- [package.rs:205-240](file://crates/cs2df/src/package.rs#L205-L240)

**本节来源**
- [package.rs:1-489](file://crates/cs2df/src/package.rs#L1-L489)
- [rounds.rs:1-402](file://crates/cs2df/src/rounds.rs#L1-L402)
- [events.rs:1-2063](file://crates/cs2df/src/events.rs#L1-L2063)
- [streams.rs:1-959](file://crates/cs2df/src/streams.rs#L1-L959)
- [parse.rs:1-1860](file://crates/cs2df/src/parse.rs#L1-L1860)

## 核心组件
- **`SCHEMA_VERSION` = `"cs2-demo-format/3.1"`**：写入 manifest 的 schema 版本常量。
- **`EXPORTER_NAME` = `"cs2df"` / `EXPORTER_VERSION`**：导出器名称与编译期 Cargo package 版本号。
- **`PARSER_NAME` = `"demoparser"` / `PARSER_VERSION`**：解析器标识与其固定版本字符串。
- **`ToolVersion { name, version }`**：序列化后字段名为 camelCase。
- **`DemoRef { hash, source_file_name }`**：描述原始 demo 摘要。
- **`Manifest { schema_version, exporter, parser, demo, map_name, tickrate, exported_at, files }`**：zip 根清单；`files` 是 `BTreeMap<String, String>` 映射逻辑名→文件名。
- **`ExportOptions { research, sample_rate, window_before_ms, window_after_ms, compress_level }`**：默认值 sample_rate=8、window_before_ms=2000、window_after_ms=1000、compress_level=3。
- **`MatchMeta { map_name, team_a/b_names & scores, timings_seconds, compress_level }`**：返回给调用方的比赛元信息，含各阶段耗时。
- **`sha256_file(path)`**：1 MiB 缓冲按块读取的流式 SHA-256 计算；多份 demo 时对每份 hex 串再做一次 sha256 拼接再 hex 编码。
- **`export_demo_merged_to_file(dem_paths, out_zip, opts, progress) -> (u64_bytes, MatchMeta)`**：封装出路径直出。
- **`export_demo_merged_with_target(..., commit) -> (u64_bytes, PathBuf, MatchMeta)`**：内部走 `build_package_streaming`，commit 接收 `NamedTempFile` + `&MatchMeta`，先在 `out_dir` 创建临时文件写入 zip，再由 commit 决定是否持久化（示例中 `.persist(out_zip)`）。
- **`build_package_streaming(raw, dem_path, out_dir, demo_hash, ...)`**：核心装配函数——依次调用全部 build_*，填入 timings，生成 manifest/files，用 ZipWriter 写 `manifest.json` + 每个 data JSON，再 flush 并通过 commit 持久化。

**本节来源**
- [package.rs:15-95](file://crates/cs2df/src/package.rs#L15-L95)
- [package.rs:96-204](file://crates/cs2df/src/package.rs#L96-L204)
- [package.rs:205-489](file://crates/cs2df/src/package.rs#L205-L489)

## 架构总览
整体处理流水线如下所示，输入始终是 `parse.rs` 产出的 `RawDemo`，输出是一组 JSON 文档压缩进 zip。

```mermaid
flowchart TD
    Start(["入口 export_demo_merged_with_target"]) --> Hash["sha256_file 计算 demo 哈希"]
    Hash --> Parse{"是否单份 demo?"}
    Parse -->|是| One["parse_demo(...)"]
    Parse -->|否| Merge["parse_and_merge(...)"]
    One --> Package["build_package_streaming"]
    Merge --> Package
    Package --> Players["build_players → PlayerDirectory"]
    Players --> Rounds["build_rounds → RoundModel + RoundRow[]"]
    Rounds --> Events["build_kills/damages/blinds/bombs/grenades/clutches/economies/player_stats/match/weapons"]
    Events --> Streams["build_shots / build_replay / build_duels"]
    Streams --> Assemble["构建 Manifest + BTreeMap(files)"]
    Assemble --> Zip["ZipWriter 逐文件写入"]
    Zip --> Commit["commit(tmp, meta).persist(zip)"]
    Commit --> Done(["返回 (bytes, path, meta)"])
```

**图表来源**
- [package.rs:147-204](file://crates/cs2df/src/package.rs#L147-L204)
- [package.rs:205-345](file://crates/cs2df/src/package.rs#L205-L345)
- [package.rs:346-489](file://crates/cs2df/src/package.rs#L346-L489)

## 详细组件分析

### package.rs：装配器与 ZIP 打包
`build_package_streaming` 是中心调度点，其步骤为：
1. 克隆 `raw.timings`，记录 tickrate / sample_rate。
2. 依次调 `build_players` → `build_rounds` → 全部 `events.build_*` → 全部 `streams.build_*`。
3. 每个阶段后用 `Instant::now()` + `round_f64(elapsed_secs, 3)` 回填 `timings`，键形如 `package.players`、`package.rounds`、`package.events`、`package.shots`、`package.replay`、`package.duels`。
4. 根据产物是否为空/Some 动态决定写入哪些 JSON 文件，并更新 `files` BTreeMap。
5. 组装 `Manifest`（schema_version、exporter/parser 的 ToolVersion、demo.hash/source_file_name、map_name、tickrate、RFC3339 exported_at）。
6. 使用 `NamedTempFile::new_in(target_dir)` 在目标目录下创建临时文件，用 `BufWriter` + `ZipWriter` 顺序写入：manifest.json、match.json、players.json、rounds.json、player-stats.json、player-economies.json、kills.json、damages.json、blinds.json、bombs.json、grenades.json、clutches.json，然后条件写入 shots/replay/duels/weapons。
7. 关闭 writer 获取 zip 字节长度，再把临时文件传给 commit 闭包做最终持久化，并把 `package.writeZip` 耗时回填到 `meta.timings_seconds`。

```mermaid
sequenceDiagram
    participant Caller as "外部调用方"
    participant Pkg as "build_package_streaming"
    participant Ev as "events.build_*"
    participant St as "streams.build_*"
    participant Rnd as "rounds.build_rounds"
    participant Writer as "ZipWriter/NAMED TempFile"

    Caller->>Pkg: 传入 RawDemo / opts / commit
    Pkg->>Ev: build_players / build_*()
    Ev-->>Pkg: 各 Vec<TeamRow>
    Pkg->>Rnd: build_rounds(...)
    Rnd-->>Pkg: RoundRow[] / RoundModel
    Pkg->>St: build_shots / build_replay / build_duels
    St-->>Pkg: 可空的输出结构体
    Pkg->>Writer: start_file("manifest.json") → to_writer(manifest)
    loop 每个 data.json
        Pkg->>Writer: start_file(name) → to_writer(rows)
    end
    Pkg->>Caller: commit(tmp, meta)
```

**图表来源**
- [package.rs:205-489](file://crates/cs2df/src/package.rs#L205-L489)

**本节来源**
- [package.rs:15-204](file://crates/cs2df/src/package.rs#L15-L204)
- [package.rs:205-489](file://crates/cs2df/src/package.rs#L205-L489)

### rounds.rs：回合窗口重建与修复规则
- **`RoundMarkerRow { tick, total_rounds_played, winner, reason_str, reason_num }`**：三类标记（开始/冻结结束/结束）的行类型。
- **`SideSampleRow { tick, total_rounds_played, steamid, team_num }`**：侧采样样本，用于确定该轮 CT/T。
- **`PlayerInfoRow { steamid, name, team_num, crosshair_code }`**。
- **`RoundWindow { round_number, start_tick, freeze_end_tick, end_tick, next_start_tick }`**：每轮的 tick 区间；`next_start_tick` 用于裁剪尾部重叠。
- **`RoundModel`**：由窗口、side_map、by_round、event_end_by_round、sorted_starts、sorted_windows 组成，提供 `window_for_round`、`has_round`、`event_end_tick`、`round_for_tick`、`round_for_event` 等查询接口。其中 `event_end_tick` 会取下一轮开始减一，或在存在 `next_start_tick` 时取二者较小者，保证事件时间不会“跨”到下一轮的冻结阶段。
- **`build_rounds(round_starts, round_freeze_ends, round_ends, round_side_samples, player_info, team_map) -> (Vec<RoundRow>, RoundModel)`**：对每轮求两侧、决定胜者队伍 key、累计比分，仅当 `start_tick > 0 && freeze_end_tick > 0` 时才推入结果；EconomyType 一律置 `Semi`。
- **`resolve_round_attempts(round_starts, round_freeze_ends, round_ends)`**：把三类标记统一排序；为“开始/冻结结束”类型的条目执行回滚（rolled back）策略：遇到新的 start 或冻结结束时，清理掉 number ≥ 当前号的已完成回合及其 starts/freezes，从而实现“回合重启/恢复修复”。
- **`valid_sid64(v)`**：校验 sid 落在合法 SteamID64 范围。

业务规则要点（保留计分时间线的依据）：
- 只有冻结结束之后的结束事件才真正产生计分结果；冻结期内的事件不会加入结果。
- 同一轮内若被后续的 start 回滚，已计入的分数会被移除。
- `sides_for_round` 优先使用 `round_side_samples` 统计多数派；若无采样则退回 `starting_side_by_team` 起始侧 + 常规交换逻辑（前 12 轮、12-24 轮互换、加时块每 3 轮换）。

```mermaid
flowchart TD
    S(["resolve_round_attempts 输入 markers"]) --> Sort["按 (tick, kind) 排序"]
    Sort --> Loop{"逐个 marker"}
    Loop -->|kind=0 开始| Rollback["清空 completed/starts/freezes 中编号>=number 的项<br/>插入 starts[number]=tick; 删除 freezes[number]"]
    Loop -->|kind=1 冻结| InsertFreeze["freezes[number]=tick"]
    Loop -->|kind=2 结束| EndCheck{"tick <= freeze?"}
    EndCheck -->|是| Skip["跳过该条（仍在冻结）"]
    EndCheck -->|否| MakeWindow["构造 RoundWindow 并插入 completed[number]"]
    Rollback --> Loop
    InsertFreeze --> Loop
    Skip --> Loop
    MakeWindow --> Loop
    Loop -->|完成| Out["BTreeMap 按 number 有序 → into_values().collect()"]
```

**图表来源**
- [rounds.rs:1-215](file://crates/cs2df/src/rounds.rs#L1-L215)

**本节来源**
- [rounds.rs:1-402](file://crates/cs2df/src/rounds.rs#L1-L402)

### events.rs：事件型数据构建
该模块承担绝大多数“行集合”的生产，配合 `Pos3` 坐标归一化与 `round_ties_even_i64`、`round_f64` 两枚辅助精度函数。

#### 公共辅助函数
- `round_ties_even_i64(v: f64) -> i64`：对非有限浮点返回 0，否则使用 ties-to-even 舍入。
- `round_f64(v: f64, decimals: u32) -> f64`：同上，但保留指定小数位且对非有限返回 0.0。

#### 玩家与队伍
- `build_players(player_info) -> PlayerDirectory`：去重 sid、过滤非法 sid、过滤 team_num ∉ {2,3}，并按 `team_key`、`steam_id_num` 排序；内部持有 `rows`、`index_by_sid`、`team_by_sid`，并提供 `idx`、`team`、`team_of_index`。
- `TeamMatchInfo` / `MatchRow` / `build_match(header, tickrate, team_a_name_opt, team_b_name_opt, rounds) -> MatchRow`：从 rounds 汇总双方分数，队名优先级为入参 > header 同名键；duration 来自 header 的 `playback_time`。

#### 各类 build_* 签名与返回值
| 函数 | 主要参数 | 返回类型 | 说明 |
| --- | --- | --- | --- |
| `build_kills(deaths, players, round_model, tickrate) -> Vec<KillRow>` | 死亡事件 + 玩家索引 + 回合模型 + tickrate | `KillRow` 列表 | 填充 trade_kill/trade_death 需调用 `annotate_trades`（窗宽 6×tickrate），并计算 flash_assist、through_smoke、penetrated_objects 等 |
| `build_damages(hurts, players, round_model) -> Vec<DamageRow>` | 受伤事件 | `DamageRow` 列表 | 按 tick 排序后跟踪 `remaining_health[(round,victim_idx)]` 以扣血，health_damage = min(raw, health_before) |
| `build_blinds(blinds, players, round_model, flash_lookup) -> Vec<BlindRow>` | 闪光事件 + flash grenade id 查找表 | `BlindRow` 列表 | 依据 `flash_lookup[(round,effect_tick)]` 回填 effect_id |
| `build_bombs(bomb_events, players, round_model) -> Vec<BombRow>` | 炸弹事件 | `BombRow` 列表 | 依据 `BombEventKind` 分类（plant / bomb / defuse 等） |
| `build_grenades(grenade_throws, grenade_detonations, inferno_expires, smoke_expires, inferno_fires, players, round_model) -> Vec<GrenadeRow>` | 投掷/爆炸/过期/火焰事件 | `GrenadeRow` 列表 | 将 throw/detonation/expire/fire 聚合到 grenade entity |
| `build_clutches(kills, rounds, players) -> Vec<ClutchRow>` | 击杀 + 回合 + 玩家 | `ClutchRow` 列表 | 统计残局情况 |
| `build_economies(economy_raw, players, round_model, rounds_mut) -> Vec<EconomyRow>` | 经济原始数据 | `EconomyRow` 列表 | 按回合汇总经济与装备价值 |
| `build_player_stats(bomb_events, players, round_model, rounds, kills, blinds, damages, clutches) -> Vec<PlayerStatRow>` | 多源事件 | `PlayerStatRow` 列表 | 综合各项指标 |
| `build_match(...)` | 见上 | `MatchRow` | 见上 |
| `build_weapons(weapon_spans, players, round_model) -> Vec<WeaponSpanRow>` | 武器跨度 | `WeaponSpanRow` 列表 | 见 `streams` 中的 `WeaponSpanRaw` |

#### 行集合数据结构摘要
- `DeathRawRow`：tick、total_rounds_played、user_steamid、attacker/assister_steamid、weapon、headshot、assistedflash、thrusmoke、noscope、penetrated、命中坐标等。
- `HurtRawRow`：damage 语义的同源列，含 dmg_health/dmg_armor/armor。
- `BlindRawRow`：blind_duration 等。
- `BombRawEvent { kind, tick, total_rounds_played, user_steamid, x/y/z, user_last_place_name }`。
- `GrenadeThrowRaw { grenade_entity_id, grenade, tick, destroy_tick, steamid, x/y/z }`。
- `GrenadeDetonationRaw { tick, total_rounds_played, grenade_type, user_steamid, entity_id, x/y/z }`。
- `GrenadeExpireRaw`：烟雾/燃烧弹过期事件。
- `InfernoFireRaw`：火焰持续区域。
- `WeaponSpanRaw { entity_id, weapon, prev_owner_steamid, start/end_tick, start/end x/y/z }`。
- `EconomyRawRow { tick, steamid, cash_spent_this_round, current_equip_value, start_balance, armor, has_helmet, has_defuser, inventory }`。
- 序列化输出：`KillRow`、`DamageRow`、`BlindRow`、`BombRow`、`GrenadeRow`、`ClutchRow`、`EconomyRow`、`PlayerStatRow`、`MatchRow`、`WeaponSpanRow`。

```mermaid
classDiagram
    class DeathRawRow {
        +i64 tick
        +i64 total_rounds_played
        +Option~u64~ user_steamid
        +Option~u64~ attacker_steamid
        +Option~u64~ assister_steamid
        +Option~String~ weapon
        +bool headshot
        +bool assistedflash
        +bool thrusmoke
        +bool noscope
        +i64 penetrated
        +Option~f64~ attacker_x/y/z
        +Option~f64~ user_x/y/z
    }
    class HurtRawRow {
        +i64 tick
        +i64 total_rounds_played
        +Option~u64~ user_steamid
        +Option~u64~ attacker_steamid
        +Option~String~ weapon
        +Option~String~ hitgroup
        +i64 dmg_health
        +i64 dmg_armor
        +i64 armor
        +Option~f64~ attacker/user_x/y/z
    }
    class WeaponSpanRaw {
        +i64 entity_id
        +String weapon
        +Option~u64~ prev_owner_steamid
        +i64 start_tick
        +i64 end_tick
        +i64 start/end_x/y/z
    }
    class EconomyRawRow {
        +i64 tick
        +Option~u64~ steamid
        +i64 cash_spent_this_round
        +i64 current_equip_value
        +i64 start_balance
        +i64 armor
        +bool has_helmet
        +bool has_defuser
        +Vec~String~ inventory
    }
    DeathRawRow <.. DamageRow : "转换为"
    HurtRawRow <.. DamageRow : "转换为"
    WeaponSpanRaw <.. WeaponSpanRow : "转换为"
```

**图表来源**
- [events.rs:260-330](file://crates/cs2df/src/events.rs#L260-L330)
- [events.rs:425-520](file://crates/cs2df/src/events.rs#L425-L520)
- [events.rs:1020-1040](file://crates/cs2df/src/events.rs#L1020-L1040)
- [events.rs:1190-1202](file://crates/cs2df/src/events.rs#L1190-L1202)

**本节来源**
- [events.rs:1-2063](file://crates/cs2df/src/events.rs#L1-L2063)

### streams.rs：时间序列与列式常量
该模块定义了一系列列式容器与“流式”导出函数。

#### 常量与位标志
- `ANGLE_SCALE = 10`、`COORD_SCALE = 1`、`FLAG_ALIVE = 1`、`FLAG_HAS_BOMB = 2`、`FLAG_HAS_DEFUSE_KIT = 4`、`FLAG_HAS_HELMET = 8`、`FLAG_IS_SCOPED = 16`、`FLAG_IS_WALKING = 32`、`FLAG_IS_AIRBORNE = 64`、`FLAG_IS_DUCKING = 128`、`FLAG_IS_IN_RELOAD = 256`。
- `StringDict { values, idx }`：字符串到整型索引的词典，`index(value)` 自动注册新词。
- `delta_encode(values: &[i64]) -> Vec<i64>`：首元素保留绝对值，其余转为差分。

#### 列式容器
- `ReplayColumns`：包含 ticks、steamids、x/y/z/yaw/pitch、health、armor、flash_duration、balance、current_equip_value、has_defuser、weapon_dict/weapon_codes、place_dict/place_codes、grenades、has_bomb、flags_extra、ammo。提供 `len`、`is_empty`、`push_inventory`、`shift_ticks`、`max_tick`、`extend_from`。
- `DuelColumns`：ticks、steamids、x/y/z/yaw/pitch、health、flash_duration、flags，同样实现 `len/is_empty/shift_ticks/max_tick/extend_from`。

#### 原始行
- `FireRawRow { tick, total_rounds_played, user_steamid, weapon, user_x/y/z, user_yaw/pitch, velocity_x/y/z, accuracy_penalty, recoil_idx, ammo, flags }`。
- `GrenadeTrajectoryRaw { grenade, steamid, start_tick, xs, ys, zs }`。
- 输出模型：`ReplayMeta`、`ReplayProjectile`、`ReplayPlayerTrack`、`ReplayRound`、`ReplayOutput`；`DuelsMeta`、`DuelAnchor`、`DuelPlayerTrack`、`DuelWindowOut`、`DuelsOutput`；`ShotsMeta`、`ShotTrack`、`ShotsOutput`。

#### 导出函数
- `build_replay(cols, grenade_trajectories, players, round_model, tickrate, sample_rate) -> Option<ReplayOutput>`：当 `cols.is_empty()` 时直接返回 None。按 `(tickrate/sample_rate).max(1)` 计算 step 生成 grid，用 `partition_point` 截取出当前轮内的观测，再用 `align_sorted_grid` 对齐，对玩家轨迹做 `ffill_bfill_round`（前补+尾补）、delta 编码，并为每轮附带 `projectiles`（其 x/y/z 经 `delta_encode`）。
- `build_duels(cols, duel_windows, players, round_model, tickrate, kills_list, damages_list, window_before_ms, window_after_ms) -> Option<DuelsOutput>`：先由 kills 和 damages 合成 `anchors_all` 排序，按每个窗口截取事件与 tick 观测，再按玩家聚合成 track；`any_flags` 有值时才保留 flags 字段，为空轨迹则剔除该窗口；无任何窗口则返回 None。
- `build_shots(fires, players, round_model) -> Option<ShotsOutput>`：按 `(round_number, player_index)` 分组，剔除不在有效冻结段/事件结束段之外的射击；输出 shot 轨道，可选包含 accuracy_penalty/recoil_idx/ammo/flags，均为 `delta_encode`。
- **`build_weapons` 的位置说明**：在 `stream.rs` 中并未找到名为 `build_weapons` 的函数名（搜索未匹配）。武器跨度相关的数据类型是 `WeaponSpanRaw`，其构建发生在 parse 阶段并放入 `RawDemo.weapon_spans`，随后被 `events::build_weapons` 消费。

```mermaid
flowchart TD
    SH(["build_shots"]) --> Group["按 (round, player) 分组 Fires"]
    Group --> Valid{"在 freeze_end ≤ tick ≤ event_end ?"}
    Valid -->|否| Drop["丢弃"]
    Valid -->|是| Collect["收集 tick/x/y/z/yaw/pitch/vx vy vz/acc/rec/ammo/flags"]
    Collect --> Encode["delta_encode 可选字段按需包装 Some(...)"]
    Encode --> ShotsOut["ShotsOutput { meta, weapon_dict, tracks }"]

    RL(["build_replay"]) --> Step["step = max(tickrate/sample_rate, 1)"]
    Step --> Grid["由 freeze_end_tick → event_end_tick 生成 grid"]
    Grid --> Align["align_sorted_grid 对齐玩家观测"]
    Align --> Fill["ffill_bfill_round + clamp"]
    Fill --> Project["按 start_tick 归类 GrenadeTrajectoryRaw → ReplayProjectile(delta_encode)"]
    Project --> ReplayOut["ReplayOutput{meta, weapon_dict, place_dict, rounds}"]

    DU(["build_duels"]) --> Anchors["由 kills/damages 合成 DuelAnchor 列表"]
    Anchors --> WinCut["按窗口切分 by_tick 与 anchors"]
    WinCut --> Track["按玩家聚合 → DuelPlayerTrack"]
    Track --> DuelsOut["DuelsOutput{meta, windows}"]
```

**图表来源**
- [streams.rs:341-500](file://crates/cs2df/src/streams.rs#L341-L500)
- [streams.rs:614-824](file://crates/cs2df/src/streams.rs#L614-L824)
- [streams.rs:825-959](file://crates/cs2df/src/streams.rs#L825-L959)

**本节来源**
- [streams.rs:1-959](file://crates/cs2df/src/streams.rs#L1-L959)

### parse.rs：RawDemo 一次性初始化机制
- **`RawDemo` 字段**（核心中间结构）：
  - `timings: BTreeMap<String, f64>`：各阶段耗时（由 `record` 闭包写入）。
  - `header: HashMap<String, String>`：演示头部 KV（含 `map_name`、`playback_time`、`team_name_t`/`team_name_ct` 等）。
  - `tickrate`、`sample_rate`（`max(1, tickrate / step)`）。
  - `match_start_tick`、`team_a_name`、`team_b_name`。
  - 玩家/回合/事件/流数据向量：`player_info`、`round_starts`、`round_freeze_ends`、`round_ends`、`deaths`、`hurts`、`fires`、`blinds`、`bomb_events`、`grenade_detonations`、`inferno_expires`、`smoke_expires`、`grenade_throws`、`grenade_trajectories`、`inferno_fires`、`weapon_spans`、`replay_cols`、`replay_ticks`、`duel_cols`、`duel_windows`、`round_side_samples`、`economy_raw`、`freeze_ticks`。
- **Huffman 单次初始化**：模块级静态 `HUFFMAN_TABLE: OnceLock<Vec<(u8, u8)>>`，`huffman()` 返回 `'static &'static Vec`，仅在首次调用时通过 `create_huffman_lookup_table` 构建一次，后续复用。这使得多次解析共享同一张表，避免重复开销。

**本节来源**
- [parse.rs:33-37](file://crates/cs2df/src/parse.rs#L33-L37)
- [parse.rs:61-90](file://crates/cs2df/src/parse.rs#L61-L90)
- [parse.rs:49-58](file://crates/cs2df/src/parse.rs#L49-L58)

## 依赖关系分析
package.rs 是所有导出流的装配者，它直接 import 了 events、rounds、streams 的三个维度函数。

```mermaid
graph LR
    Pkg["package.rs"] --> Ev["events.rs"]
    Pkg --> Rnd["rounds.rs"]
    Pkg --> St["streams.rs"]
    Pkg --> Par["parse.rs (RawDemo / ProgressFn)"]
    Ev --> Rnd
    St --> Ev
```

**图表来源**
- [package.rs:10-18](file://crates/cs2df/src/package.rs#L10-L18)
- [events.rs:1-20](file://crates/cs2df/src/events.rs#L1-L20)
- [streams.rs:1-10](file://crates/cs2df/src/streams.rs#L1-L10)

**本节来源**
- [package.rs:1-489](file://crates/cs2df/src/package.rs#L1-L489)

## 性能考量
- **I/O 流式哈希**：`sha256_file` 使用 1 MiB 缓冲区循环读取，避免一次性加载整个 demo。
- **临时文件写入**：zip 首先写入 `tempfile::NamedTempFile`（容量 1 MiB 的 BufWriter），完成后才交给 commit 持久化，降低崩溃风险。
- **压缩级别**：`compress_level == 0` 时用 `Stored`（无压缩），否则 `Deflated` + 自定义级别。
- **采样步长**：`ReplayColumns/DuelColumns` 的 step 基于 `(tickrate/sample_rate).max(1)`，控制时间网格粒度；`ReplayOutput` 通过 delta 编码与 string dict 大幅减少冗余字符串。
- **Huffman 全局单例**：`OnceLock` 确保 HUFFMAN 表只构建一次。
- **Trade 窗口**：`annotate_trades` 使用 `6 * tickrate` 作为交易判定窗宽，避免 O(n^2) 过宽搜索。
- **内存增长防护**：`remaining_health` 只在有效 `(round, victim)` 上增长；窗口内空轨迹不进入 output。

[本节为通用指导，不直接分析具体代码行]

## 故障排查指南
- **`--sample-rate must be >= 1`**：`export_demo_merged_with_target` 入口处断言失败，检查传入 `ExportOptions.sample_rate`。
- **demo 文件截断**：`parse.rs` 中若 `mmap.len() < HEADER_ENDS_AT_BYTE` 会 bail。
- **无法持久化**：`commit` 失败（例如 `tmp.persist` 返回 error）会通过 `with_context` 附加文件路径提示。
- **空数据输出缺失**：shots/replay/duels 若是 `None` 则不会写入对应 json 文件；weapons 若非空才写入；请检查上游 `build_*` 的条件判断。
- **哈希为 None**：多 demo 分支任一 `sha256_file` 失败会把 `ok=false`，最终 `hash=None`；此时 `DemoRef.hash` 将为 null。

**本节来源**
- [package.rs:147-204](file://crates/cs2df/src/package.rs#L147-L204)
- [package.rs:346-489](file://crates/cs2df/src/package.rs#L346-L489)
- [parse.rs:1097-1112](file://crates/cs2df/src/parse.rs#L1097-L1112)

## 结论
`package.rs` 通过 `build_package_streaming` 把 `events.rs`、`rounds.rs`、`streams.rs` 串联起来：先由 parse 阶段产出 `RawDemo`，再由三组 build_* 分别生成事件、回合、序列三类数据，最后统一生成 `Manifest` 与所有 JSON 并压入临时 zip，交由 commit 持久化。`parse.rs` 以 `OnceLock` 保证 Huffman 表一次性构造。理解这一链路与各阶段的输入/输出结构，即可安全扩展新的导出字段或新增输出文件。