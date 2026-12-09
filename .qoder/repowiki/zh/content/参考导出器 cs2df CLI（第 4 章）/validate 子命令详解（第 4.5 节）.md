# validate 子命令详解（第 4.5 节）

<cite>
**本文引用的文件**   
- [main.rs](file://crates/cs2df/src/main.rs)
- [validate.rs](file://crates/cs2df/src/validate.rs)
- [manifest.schema.json](file://spec/manifest.schema.json)
- [replay.schema.json](file://spec/replay.schema.json)
- [duels.schema.json](file://spec/duels.schema.json)
- [shots.schema.json](file://spec/shots.schema.json)
- [README.md](file://README.md)
- [validate-fixtures.ts](file://scripts/validate-fixtures.ts)
</cite>

## 目录

1. [定位与入口](#定位与入口)
2. [CLI 参数定义](#cli-参数定义)
3. [Schema 加载策略](#schema-加载策略)
4. [常量定义：必需键、可选键与列约束](#常量定义必需键可选键与列约束)
5. [ZIP 级检查步骤清单](#zip-级检查步骤清单)
6. [增量列解码与数据准备](#增量列解码与数据准备)
7. [JSON Schema 逐项校验](#json-schema-逐项校验)
8. [输出结果与退出码](#输出结果与退出码)
9. [CLI 使用示例](#cli-使用示例)
10. [常见失败原因与排查](#常见失败原因与排查)
11. [--spec 跨项目 QA 用法](#--spec-跨项目-qa-用法)

## 定位与入口

`validate` 是 `cs2df` CLI 的第三个子命令，位于导出器仓库 `cs2df` crate 中。它的职责不是导出 demo，而是把已经由 exporter 写出的 v3 ZIP 当作待检对象，用同一套 JSON Schema 和代码内契约做“能不能被其他实现消费”的前置检查。

命令行层面的唯一相关定义在 `main.rs` 中：`Commands::Validate` 携带一个必选路径 `zip`、一个可选的外部 spec 目录 `--spec`，以及一个用于把 warning 升级为 error 的 `--strict` 标志；`main()` 通过 `clap` 解析后交给 `cs2df::validate::validate_zip` 执行真正的校验流程。

**本节来源**
- [main.rs:127-152](file://crates/cs2df/src/main.rs#L127-L152)
- [main.rs:154-175](file://crates/cs2df/src/main.rs#L154-L175)
- [README.md:150-170](file://README.md#L150-L170)

## CLI 参数定义

| 参数 | 类型 | 必填 | 默认值 | 含义 |
|---|---|---|---|---|
| `zip` | `PathBuf` | 是 | 无 | 要验证的 v3 ZIP 包路径，也是进度消息和错误消息中的显示名来源 |
| `--spec` | `Option<PathBuf>` | 否 | 未指定时使用内嵌 schema | 指向本地 spec 目录。若传入，则不再使用打包时编译进二进制内的 schema |
| `--strict` | `bool` | 否 | `false` | 为 `true` 时 `finish` 会把 `warnings` 也计入退出码失败条件 |

需要特别注意的是，`zip` 在 `clap` 中是位置参数而非短长选项；`--spec` 与 `--strict` 都是显式长参数。该子命令没有自己的 `help` 文案修饰，描述来自 `Commands::Validate` 的结构体注解和全局 `--version`/`--about`。

**本节来源**
- [main.rs:127-152](file://crates/cs2df/src/main.rs#L127-L152)

## Schema 加载策略

所有 schema 都通过 `load_validators(spec_dir)` 一次加载完毕，返回 `HashMap<String, jsonschema::Validator>`，其中 key 与 ZIP 文件约定 key 一致，例如 `manifest`、`match`、`replay`。

| 传入方式 | 行为 | 典型用途 |
|---|---|---|
| `spec_dir = Some(...)` | 遍历该目录，逐个读取名为 `*.schema.json` 的文件，去掉后缀得到 validator key，再用 `jsonschema::draft7::new(&val)` 构造 Draft-7 validator | 对齐另一个项目的 spec 目录，进行跨仓库一致性验证 |
| `spec_dir = None` | 从 `embedded_schema_str` 按 key 匹配编译期注入的字符串，key 集合为 `manifest` 加上 `REQUIRED_KEYS` 与 `OPTIONAL_KEYS` 的并集 | 生产构建、CI 中对官方 `spec/` 的默认验证 |

两种分支的共同点是：schema 文本先反序列化为 `serde_json::Value`，再通过 Draft-7 构造 validator；转换失败会带上 `{key}: invalid schema — {e}` 的错误上下文。这意味着即使 ZIP 内容正确，错误的 spec 目录也会让校验提前失败。

```mermaid
flowchart TD
    Start(["load_validators(spec_dir)"]) --> HasDir{"是否传入 spec 目录？"}
    HasDir -->|是| Iterate["遍历目录 entry"]
    Iterate --> IsSchema{"文件名以 .schema.json 结尾？"}
    IsSchema -->|否| NextEntry["跳过"]
    IsSchema -->|是| Read["读入文本并反序列化 Value"]
    Read --> Build["draft7::new 构造 validator"]
    Build --> Insert["validators.insert(key, validator)"]
    Insert --> NextEntry
    NextEntry --> More{"还有 entry？"}
    More -->|是| Iterate
    More -->|否| ReturnMap["返回 validators"]
    HasDir -->|否| Keys["组合 manifest + REQUIRED_KEYS + OPTIONAL_KEYS"]
    Keys --> Lookup["embedded_schema_str(key) 取编译期文本"]
    Lookup --> Found{"找到 schema 文本？"}
    Found -->|否| SkipKey["跳过该 key"]
    Found -->|是| Parse["反序列化为 Value"]
    Parse --> Build
    SkipKey --> End(["结束"])
    ReturnMap --> End
```

**图来源**
- [validate.rs:36-95](file://crates/cs2df/src/validate.rs#L36-L95)
- [validate.rs:47-70](file://crates/cs2df/src/validate.rs#L47-L70)

**本节来源**
- [validate.rs:36-95](file://crates/cs2df/src/validate.rs#L36-L95)

## 常量定义：必需键、可选键与列约束

### 文件级契约键

`REQUIRED_KEYS` 表示 v3 ZIP 必须声明且存在对应文件的 11 个键；`OPTIONAL_KEYS` 表示可以出现在 `manifest.files` 中但允许缺失的 4 个键。两者共同决定：

1. `manifest.json` 校验后的业务层必填判断。
2. `manifest.files` 中出现未知 key 时的 error 报告。
3. 未显式出现在 ZIP 中时的 error/warning 等级判定。

| 类别 | 键 |
|---|---|
| 必需 | `blinds`、`bombs`、`clutches`、`damages`、`grenades`、`kills`、`match`、`playerEconomies`、`playerStats`、`players`、`rounds` |
| 可选 | `duels`、`replay`、`shots`、`weapons` |

注意 `manifest` 本身不在 `REQUIRED_KEYS` 中，它由 `manifest.schema.json` 的顶层 `required` 强制，并在校验前由 ZIP 是否存在 `manifest.json` 保证。而 `REPLAY_COLS`、`DUEL_COLS`、`SHOT_COLS` 等只用于列维度约束，不参与文件级契约。

### 列维度常量

| 常量 | 基列 | 可选列 | 说明 |
|---|---|---|---|
| `REPLAY_COLS` | `x`、`y`、`z`、`yaw`、`pitch`、`hp`、`armor`、`money`、`equipValue`、`weapon`、`place`、`flash` | `flags` | `flags` 被归类为“每帧可选额外字段”；`grenades`、`ammo` 由独立的 `REPLAY_OPTIONAL_FRAME_COLS` 描述 |
| `DUEL_COLS` | `x`、`y`、`z`、`yaw`、`pitch`、`hp`、`flash` | `flags` | duels 的 7 基列对应 combat window 中每玩家的状态向量 |
| `SHOT_COLS` | `tick`、`weapon`、`x`、`y`、`z`、`vx`、`vy`、`vz`、`yaw`、`pitch` | `accuracyPenalty`、`recoilIdx`、`ammo`、`flags` | shots 轨迹包含 10 个主物理/武器列，再附加最多 4 个可选列 |

列常量配合 JSON Schema 中对应字段的整数上下界约束，对 delta 编码列给出最直接的合法性边界。delta 解码本身的算法非常直白，见下一节。

**本节来源**
- [validate.rs:11-35](file://crates/cs2df/src/validate.rs#L11-L35)
- [manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)
- [replay.schema.json:1-50](file://spec/replay.schema.json#L1-L50)
- [duels.schema.json:1-70](file://spec/duels.schema.json#L1-L70)
- [shots.schema.json:1-45](file://spec/shots.schema.json#L1-L45)

## ZIP 级检查步骤清单

`validate_zip(zip_path, spec_dir, strict)` 是按固定顺序执行的流水线。一旦遇到 `manifest.json` 缺失就立即 `return Ok(finish(...))`；其余错误尽量累积到 `errors` 或 `warnings` 后再统一收尾。

```mermaid
flowchart TD
    S(["validate_zip(zip_path, spec_dir, strict)"]) --> Log["打印当前验证的 ZIP 文件名"]
    Log --> Load["load_validators(spec_dir)"]
    Load --> Open["打开 ZIP 并收集全部条目名"]
    Open --> ManifestExists{"ZIP 内含 manifest.json？"}
    ManifestExists -->|否| PushMissing["写入 error：manifest.json missing from ZIP"]
    ManifestMissing --> Finish(["finish(&errors, &warnings, strict)"])
    ManifestExists -->|是| ReadM["read_json_from_zip 读取 manifest.json"]
    ReadM --> MOK{"读取成功？"}
    MOK -->|否| Finish
    MOK -->|是| SchemaCheck["validate_schema(\"manifest\", ...)"]
    SchemaCheck --> VersionCheck["schemaVersion 必须是 cs2-demo-format/3.0 或 3.1"]
    VersionCheck --> ReqKeys["遍历 REQUIRED_KEYS 检查 manifest.files 必填 key"]
    ReqKeys --> UnknownKeys["检查 files 中是否存在未被 REQUIRED/OPTIONAL 收录的 key"]
    UnknownKeys --> FileExistence["逐 key 检查声明文件名是否在 ZIP 内"]
    FileExistence --> SchemaFiles["对每个已存在的文件执行 validate_schema"]
    SchemaFiles --> DeltaDecode["必要时调用 decode_delta 还原 i64 差分数组"]
    DeltaDecode --> Finish
    PushMissing --> Finish
    Finish --> Exit{"是否有 error？"}
    Exit -->|是| Code["退出码 1"]
    Exit -->|否| OK["退出码 0"]
```

**图来源**
- [validate.rs:97-175](file://crates/cs2df/src/validate.rs#L97-L175)

### 第一步：`manifest.json` 存在性检查

ZIP 打开成功后，先把 `archive.by_index` 能返回的全部名称放入 `HashSet<String>`。如果 `"manifest.json"` 不在其中，直接追加 `manifest.json: missing from ZIP` 并立即结束，不进行后续任何检查。这是零成本的最早失败点，避免打开可能完全不合规的归档继续工作。

### 第二步：manifest 字段 JSON Schema 校验

manifest 必须先被反序列化才能取 `files` 对象，因此先调用 `read_json_from_zip`；随后立即调用 `validate_schema("manifest", &manifest, &validators, &mut errors)`，把 schema 错误写入 `errors`。schema 本身由 Draft-7 描述，要求顶层必须包含 `schemaVersion`、`exporter`、`parser`、`demo`、`mapName`、`tickrate`、`exportedAt`、`files`，并对各嵌套对象的 `required`、`additionalProperties`、数值上下界、正则等逐一校验。

### 第三步：`schemaVersion` 白名单检查

`schemaVersion` 由 JSON 字段提取为字符串，缺少时为 `""`。目前仅接受两个精确值：

- `cs2-demo-format/3.0`
- `cs2-demo-format/3.1`

只要不匹配就记录形如 `manifest.json: unsupported schemaVersion '{value}'` 的 error。这个检查和 `manifest.schema.json` 中的枚举不同：schema 枚举同样只列出这两个值，但代码层做了重复保护，确保即便外部 schema 扩展了更多取值也不会被本校验器接受。

### 第四步：`manifest.files` 必填 key 与未知 key

从 `manifest.get("files")` 拿到的 object 中：

- 对 `REQUIRED_KEYS` 每个 key 检查是否存在于 `files` 中，缺失则记录 `manifest.files: missing required key '{key}'`。
- 再反向遍历 `files` 的所有键：既不在 `REQUIRED_KEYS` 也不在 `OPTIONAL_KEYS` 的键会被视为非法，记录 `manifest.files: unknown key '{key}'`。

这一步保证了 ZIP 只能引用契约已知的文件命名空间，新增产物必须显式加入 `OPTIONAL_KEYS`，否则会破坏向后兼容。

### 第五步：声明文件名是否落在 ZIP 内

对 `files` 的每个 `(key, value)` 对：

1. 若 `value` 不是字符串，直接跳过，不做存在性检查。
2. 取出文件名后用 `zip_names` 查找：
   - 若 `key ∈ REQUIRED_KEYS` → error：`{filename}: declared for required key '{key}' but missing from ZIP`。
   - 若 `key ∈ OPTIONAL_KEYS` → warning：`{filename}: declared optional key '{key}' but file is missing`。
   - 两者之外的 key 在当前分支下不会进入该判定路径，因为未知 key 已在第四步标记为 error，但若仍有残留，仍存在逻辑上未覆盖的情况。
3. 文件存在时才继续进入 Schema 校验阶段。

### 第六步：JSON Schema 逐项校验

对每个仍在 ZIP 内的文件，按 `key` 取对应 validator 并调用 `validate_schema(key, value, ...)`。这一步承担大部分结构性与类型性约束，包括：

- 根对象类型是否为对象。
- `meta.sampleRate`、`tickrate`、各类坐标/角度数组元素整型范围。
- 事件行必需的 `roundNumber`、`attackerIndex`、`victimIndex` 等。
- `tracks[].required` 中列的完整性。
- `additionalProperties` 禁止的额外字段。

Schema 校验错误不会中断流水，它会持续累加到 `errors`，以便用户一次性看到 ZIP 里的全部问题。

### 第七步：增量列解码

对于 replay、duels、shots 等柱状列，消费者预期原始值为绝对量，而生产者使用差分数组存储。验证流程提供 `decode_delta(values: &[i64]) -> Vec<i64>`，以 O(n) 时间完成归一化：

```text
acc = 0
out = []
for v in values:
    acc += v
    out.push(acc)
```

由于它是纯函数且没有异常分支，正常输入不会产生 error；但它为下游解码提供了稳定基准，使“增量列非法”这类问题的定位可以在解码端与 schema 端分别呈现。

**本节来源**
- [validate.rs:97-175](file://crates/cs2df/src/validate.rs#L97-L175)
- [validate.rs:36-46](file://crates/cs2df/src/validate.rs#L36-L46)
- [manifest.schema.json:100-179](file://spec/manifest.schema.json#L100-L179)

## 增量列解码与数据准备

`decode_delta` 的职责非常单一：把前缀累加形式的 delta 序列转换为绝对值序列。

| 输入特性 | 复杂度 | 空间行为 |
|---|---|---|
| n 个 i64 元素 | 时间 O(n) | 预分配容量为 n 的 `Vec<i64>`，无扩容分支 |
| 任意合法 signed delta | 数值上不溢出 Rust i64 前提下的线性求和 | 除输入外只有 `acc` 标量 |

它在验证阶段的意义不是“修复损坏”，而是给下游提供一个确定性还原函数，便于把 schema 层的列长度、类型、范围检查与实际解码结果对齐。对于 replay 与 duels 的玩家状态流，以及 shots 的 `tick`、`weapon`、坐标、速度、视角列，这一解码语义与 schema 中各列的类型约束共同构成完整的一致性边界。

**本节来源**
- [validate.rs:97-105](file://crates/cs2df/src/validate.rs#L97-L105)

## JSON Schema 逐项校验

逐项校验由 `validate_schema(file_key, value, validators, errors)` 驱动，其内部逻辑基于 `validators` map 是否包含对应 key 以及 JSON Schema 的 `validator.validate(value)`。这里的关键约束来自三类 schema 文件：

| schema | 关键约束 | 验证影响 |
|---|---|---|
| `spec/manifest.schema.json` | 顶层 `required` 8 项、`files.required` 11 项、`additionalProperties: false`、`schemaVersion` 双枚举 | 控制 manifest 结构、文件注册表与协议版本 |
| `spec/replay.schema.json` | `meta` 四项必填、玩家状态数组列、可选 `flags`、可选 `grenades`/`ammo` 帧级字段 | 判定 13 基列与可选列是否齐全、数值范围是否越界 |
| `spec/duels.schema.json` | `meta` 六项必填、`windows` 数组、`anchors.kind` 枚举、`playerIndex`+坐标+视角列必填、可选 `flags` | 判定 7 基列与可选 `flags` |
| `spec/shots.schema.json` | `meta.coordScale`/`angleScale` 必填、`tracks[]` 至少 12 个主列必填、可选 `accuracyPenalty`/`recoilIdx`/`ammo`/`flags` | 判定 10 基列及 4 个可选列 |

值得注意的是，replay 和 duels schema 中的玩家状态列与代码中 `REPLAY_COLS`、`DUEL_COLS` 的基列集合互相印证；而 `grenades`、`ammo` 在 replay schema 中以 `default: []` 的形式出现，说明它们是“若无则补空数组”的可省略帧列。这与验证代码中把 `flags` 视作 `REPLAY_OPTIONAL_FRAME_COLS` 的一部分、同时允许其它可选帧列的设计方向一致。

**本节来源**
- [validate.rs:36-46](file://crates/cs2df/src/validate.rs#L36-L46)
- [replay.schema.json:1-50](file://spec/replay.schema.json#L1-L50)
- [duels.schema.json:1-70](file://spec/duels.schema.json#L1-L70)
- [shots.schema.json:1-45](file://spec/shots.schema.json#L1-L45)
- [manifest.schema.json:1-35](file://spec/manifest.schema.json#L1-L35)

## 输出结果与退出码

`validate_zip` 的最终返回值是 `Result<bool>`：`Ok(true)` 表示没有 error，`Ok(false)` 表示存在 error。真正对外暴露的是 `finish(&errors, &warnings, strict)` 的计算结果：

| `strict` | `errors > 0` | `warnings > 0` | 退出码 |
|---|---|---|---|
| `false` | 是 | 任意 | 非零 |
| `false` | 否 | 是 | 零（warning 不导致失败） |
| `true` | 是 | 任意 | 非零 |
| `true` | 否 | 是 | 非零 |

也就是说，在没有启用 `--strict` 的前提下，只有 `errors` 列表非空才会失败；开启之后，任何 warning 都会变成 CI 级别的失败信号。这个设计让日常快速巡检可以容忍可选信息缺失，而正式发布前的严格模式则不允许任何告警逃逸。

校验过程中两类信息通过不同通道记录：

- `errors`：致命问题，如 manifest 缺失、`schemaVersion` 不支持、`manifest.files` 必填 key 缺失、`manifest.files` 中存在未知 key、必需声明文件不存在、schema 验证失败。
- `warnings`：非致命问题，主要是可选声明文件在 ZIP 中不存在。

`main()` 中 `validate_zip` 返回 `Ok(false)` 时会向标准错误输出详细信息并返回退出码 1；成功时返回系统默认的 `ExitCode::SUCCESS`。

**本节来源**
- [validate.rs:135-175](file://crates/cs2df/src/validate.rs#L135-L175)
- [main.rs:154-175](file://crates/cs2df/src/main.rs#L154-L175)

## CLI 使用示例

### 基础验证

```bash
cs2df validate match.zip
```

这会使用内嵌 schema，打印 `Validating: match.zip`，扫描 manifest、schema version、files 映射、声明文件存在性与 JSON Schema，最后根据 `errors` 列表决定是否退出失败。

### 严格模式

```bash
cs2df validate match.zip --strict
```

此时即使 ZIP 本身满足所有 error 条件，只要有一个 warning，也会返回失败退出码。适合放在合并前检查或发布检查中。

### 使用外部 spec 目录

```bash
cs2df validate match.zip --spec ./specs/proj-a
```

`./specs/proj-a` 下的每个 `*.schema.json` 都会被独立加载为 Draft-7 validator，key 取自文件名去掉 `.schema.json` 后的部分。

### README 中展示的验证语句

```bash
cs2df validate match.zip --strict
```

**本节来源**
- [main.rs:127-152](file://crates/cs2df/src/main.rs#L127-L152)
- [README.md:150-170](file://README.md#L150-L170)

## 常见失败原因与排查

| 现象 / 提示 | 根本原因 | 处理方式 |
|---|---|---|
| `manifest.json: missing from ZIP` | ZIP 顶部不存在 `manifest.json` | 检查 exporter 是否漏写根清单；确认 ZIP 压缩包是否正确保存层级 |
| `manifest.json: unsupported schemaVersion '{value}'` | 版本号不在 `cs2-demo-format/3.0`、`cs2-demo-format/3.1` 白名单中 | 调整 producer 输出或消费方接受的 schema version；不要随意放宽校验层 |
| `manifest.files: missing required key '{key}'` | `manifest.json.files` 未声明某必需文件键 | 补齐 exporter 中的文件输出与该键映射 |
| `manifest.files: unknown key '{key}'` | `manifest.json.files` 出现了合约外的字段名 | 修正拼写，或将新键加入 `OPTIONAL_KEYS` |
| `{filename}: declared for required key '{key}' but missing from ZIP` | 必需文件在 manifest 中声明但不在 ZIP 内 | 核对 exporter 实际写入的 ZIP 文件名与 manifest 中 `files.{key}` 的值 |
| `{filename}: declared optional key '{key}' but file is missing` | 可选文件未生成但 manifest 仍声明 | 要么让 exporter 真正写出该文件，要么从 manifest 中移除该声明 |
| `'{key}': invalid schema — ...` | `--spec` 传入目录下某个 `*.schema.json` 不是合法 Draft-7 schema | 检查 schema JSON 语法、`$schema` 引用和 `draft7::new` 可接受的约束 |
| Schema 层报出 `type/object`、`minimum`、`maximum`、`required`、`additionalProperties` 等错误 | 具体 JSON 文件或列数组不符合 spec | 对照 `spec/*.schema.json` 中对应 key 的 properties 与 required 列表逐项核对 |
| delta 列还原后的数值不合理 | schema 校验可能已通过，但 delta 序列本身损坏 | 先用 `decode_delta` 复原再检查长度一致性与列间对齐 |
| 本地有 schema 但结果不一致 | 忘记传 `--spec`，仍使用内嵌 schema | 添加 `--spec ./path-to-spec` 使本地 spec 生效 |

需要注意的是，`manifest.files` 中的未知 key 与“声明文件不在 ZIP 中”是两个独立的错误阶段：前者发生在 keys 集合比较，后者发生在文件名集合检查。所以同一个可疑文件可能同时触发两条不同原因的错误。

**本节来源**
- [validate.rs:135-175](file://crates/cs2df/src/validate.rs#L135-L175)
- [manifest.schema.json:100-179](file://spec/manifest.schema.json#L100-L179)

## --spec 跨项目 QA 用法

默认行为是从 crate 资源中嵌入 `spec/*.schema.json`，这有利于保持单个发行物自包含。`--spec` 则允许外部进程把另一份 schema 树注入进来，从而把 ZIP 验证与某个具体项目的规范保持一致。

典型的跨项目 QA 场景如下：

```text
project-a/spec/match.schema.json
project-a/spec/players.schema.json
...
bin/cs2df validate ../conformant-package.zip --spec ./project-a/spec
```

在这个模式下：

1. `load_validators(Some(&spec_dir))` 会读取 `project-a/spec/` 下全部 `*.schema.json`。
2. 文件名去掉 `.schema.json` 后成为 validator key。
3. `validate_zip` 只对 `manifest` 以及由 `REQUIRED_KEYS` + `OPTIONAL_KEYS` 派生的 key 寻找 validator；未出现的 key 不会报错，只是不参与 schema 校验。
4. `VALIDATION_REQUIRED_KEYS` 与 `VALIDATION_OPTIONAL_KEYS` 仍来自二进制，因此 ZIP 的 manifest 文件级契约不会因为外部 schema 而变化——变化的只是各文件内部结构的校验规则。

这一点非常重要：`--spec` 改变的是“文件内容如何被理解为数据结构”，而不是“哪些文件属于契约”。所以它可以安全地用来在不同上游之间比对同一 ZIP 是否被双方 schema 都能接受，而不必修改二进制源码。

`scripts/validate-fixtures.ts` 展示了另一种同目标的实现方式：TypeScript 侧同样维护自己的 `REQUIRED_KEYS`，并通过对每个 fixture 目录逐个运行 manifest 校验、文件存在性检查、Zod schema safeParse、NaN/Infinity 检测以及 package-level QA。它与 Rust `validate` 子命令的差异在于语言与工具链，而在检查粒度上，Rust 路径更依赖 JSON Schema 的数值范围、枚举、数组最小项数等结构化表达；TS 侧则更偏向运行时断言与自定义 QA 函数。两者互补，不应被视为重复。

**本节来源**
- [validate.rs:36-95](file://crates/cs2df/src/validate.rs#L36-L95)
- [validate.rs:135-175](file://crates/cs2df/src/validate.rs#L135-L175)
- [validate-fixtures.ts:17-40](file://scripts/validate-fixtures.ts#L17-L40)
- [validate-fixtures.ts:53-140](file://scripts/validate-fixtures.ts#L53-L140)

## 总结

`validate` 子命令的核心价值是把“能否作为 cs2-demo-format v3 数据交换载体”这个问题从猜测变成可重复断言。它遵循一条明确的路径：加载 schema、确认 manifest、校验 schemaVersion、校验 manifest.files 契约、确认声明文件是否存在、逐项跑 JSON Schema，并在必要时提供标准化的 `decode_delta` 还原函数。最终通过 `errors`/`warnings` 与 `--strict` 的组合给出机器可读的退出码。

对于使用者而言，最有用的三条实践是：

1. 日常检查用默认参数即可，`errors` 必须为零才被认为通过。
2. 发布或 CI 场景使用 `--strict`，使警告也进入失败判定。
3. 需要与另一个项目共享 schema 时，用 `--spec` 注入该项目的 `spec/` 目录，而不是复制或替换内置 schema。