# ZIP 校验与 Schema 注入（validate.rs）

<cite>
**本文档引用的文件**   
- [validate.rs](file://crates/cs2df/src/validate.rs)
- [manifest.schema.json](file://spec/manifest.schema.json)
- [replay.schema.json](file://spec/replay.schema.json)
- [shots.schema.json](file://spec/shots.schema.json)
- [duels.schema.json](file://spec/duels.schema.json)
- [kills.schema.json](file://spec/kills.schema.json)
- [gen-json-schema.ts](file://scripts/gen-json-schema.ts)
- [port_tests.rs](file://crates/cs2df/tests/port_tests.rs)
- [Cargo.toml](file://crates/cs2df/Cargo.toml)
- [README.md](file://README.md)
- [README.zh-CN.md](file://README.zh-CN.md)
</cite>

## 目录

1. [文档目标与读者定位](#文档目标与读者定位)
2. [模块职责总览](#模块职责总览)
3. [Schema 嵌入机制](#schema-嵌入机制)
4. [加载策略与优先级](#加载策略与优先级)
5. [键清单与 schemaVersion 白名单](#键清单与-schemaversion-白名单)
6. [ZIP 主校验流程](#zip-主校验流程)
7. [严格模式与错误报告](#严格模式与错误报告)
8. [delta 解码辅助](#delta-解码辅助)
9. [列定义白名单](#列定义白名单)
10. [跨文件 QA 校验边界](#跨文件-qa-校验边界)
11. [命令行用法示例](#命令行用法示例)
12. [常见报错场景](#常见报错场景)
13. [故障排查建议](#故障排查建议)
14. [依赖关系分析](#依赖关系分析)

## 文档目标与读者定位

`crates/cs2df/src/validate.rs` 是 `cs2df` 工具的 ZIP 包契约层。它的核心任务不是解析游戏回放或计算比赛统计，而是回答一个更基础的问题：**“给定这个由外部系统生成的 v3 ZIP 包，它是否遵守 cs2-demo-format 的数据合同。”**

对于集成开发者而言，该模块提供三条关键能力：

| 能力 | 用途 | 主要函数 |
|---|---|---|
| 内置 Schema 验证 | 对官方 draft-7 JSON Schema 做编译期绑定和运行时校验 | `embedded_schema_str`、`load_validators` |
| 自定义 Schema 注入 | 允许外部系统提供 `*.schema.json` 替换默认约束 | `load_validators(spec_dir)` |
| ZIP 端到端校验 | 从 manifest 到每个数据文件的行级、字段级、跨文件一致性检查 | `validate_zip`、`validate_dir_fixture` |

该文件本身是 Rust 库的一部分，被 `main.rs` 作为 CLI 校验子命令入口调用。它通过 `jsonschema::draft7` 把规范声明直接变成校验器对象；对于高频列式流，则使用轻量化的常量列白名单与增量解码算法，避免重复构造复杂 JSON Schema。

**本节不直接分析具体源码行，因此不附“章节来源”。**

## 模块职责总览

```mermaid
flowchart TD
    Start(["cs2df validate 调用"]) --> Load["加载验证器集合"]
    Load --> Mode{"是否传入 spec 目录？"}
    Mode -->|"是"| External["扫描外部 *.schema.json<br/>构建 jsonschema::draft7"]
    Mode -->|"否"| Embedded["读取内嵌 spec/*.schema.json"]
    External --> ZipOpen["打开 ZIP 并收集全部文件名"]
    Embedded --> ZipOpen
    ZipOpen --> CheckManifest["检查 manifest.json"]
    CheckManifest --> ReadManifest["读取并解析 manifest"]
    ReadManifest --> ValidateManifest["按 manifest schema 校验"]
    ValidateManifest --> VersionCheck["校验 schemaVersion 枚举"]
    VersionCheck --> FilesWhite["校验 files 必填键与未知键"]
    FilesWhite --> StreamFiles["读取已声明 JSON 文件"]
    StreamFiles --> SchemaValidate["逐个按对应 schema 校验"]
    SchemaValidate --> PackageQA["package_qa 跨文件一致性检查"]
    PackageQA --> Finish["输出 errors / warnings"]
    Finish --> Strict{"strict 模式？"}
    Strict -->|"是"| AsErrors["warnings 转为 errors"]
    Strict -->|"否"| KeepWarns["保留 warnings"]
    AsErrors --> Done(["返回 bool 结果"])
    KeepWarns --> Done
```

**图表来源**

- [validate.rs:1-21](file://crates/cs2df/src/validate.rs#L1-L21)
- [validate.rs:62-117](file://crates/cs2df/src/validate.rs#L62-L117)
- [validate.rs:119-221](file://crates/cs2df/src/validate.rs#L119-L221)

整体处理顺序可以概括为：

1. 先建立一组 JSON Schema 验证器。
2. 再从 ZIP 中收集所有条目名。
3. 校验 manifest 是否存在、能否解析、是否符合 schema。
4. 校验 manifest 的 `schemaVersion` 是否在 `cs2-demo-format/3.0` 与 `cs2-demo-format/3.1` 之中。
5. 校验 `files` 映射中的必需键是否缺失。
6. 拒绝不在 `REQUIRED_KEYS ∪ OPTIONAL_KEYS` 的未知键。
7. 判断每个声明文件名是否存在于 ZIP。
8. 逐一读取并校验 JSON 内容。
9. 将各文件值写入 `data_by_key`，再统一执行 `package_qa`。
10. 最后根据 strict 标志决定是否把警告升级为失败条件。

**章节来源**

- [validate.rs:62-117](file://crates/cs2df/src/validate.rs#L62-L117)
- [validate.rs:119-221](file://crates/cs2df/src/validate.rs#L119-L221)
- [validate.rs:201-221](file://crates/cs2df/src/validate.rs#L201-L221)

## Schema 嵌入机制

### 嵌入函数

`embedded_schema_str` 是一个纯静态查找表。它的输入是一个表示 ZIP 内 JSON 文件名 key 的字符串切片，例如 `manifest`、`replay`、`shots`；返回值是 `Option<&'static str>`，即一个生命周期指向编译期常量字面量的可选字符串。

该函数通过 `include_str!` 在 Rust 编译阶段把 `spec` 目录下的 JSON Schema 文本读入二进制。这意味着即使最终程序分发到没有 `spec/` 目录的环境，只要二进制已被正确编译，校验仍然可以工作。

| key | 对应的 spec 文件 | 语义 |
|---|---|---|
| `manifest` | `manifest.schema.json` | 包元数据、导出器信息、tickrate、mapName、files 映射 |
| `match` | `match.schema.json` | 双方队伍比分与选手身份引用 |
| `players` | `players.schema.json` | 固定玩家目录，`steamId64` 只出现在此文件 |
| `rounds` | `rounds.schema.json` | 正式回合时间线 |
| `playerStats` | `playerStats.schema.json` | 每人整场统计 |
| `playerEconomies` | `playerEconomies.schema.json` | 每回合经济快照 |
| `kills` | `kills.schema.json` | 击杀事件 |
| `damages` | `damages.schema.json` | 伤害事件 |
| `blinds` | `blinds.schema.json` | 闪光弹影响 |
| `bombs` | `bombs.schema.json` | C4 爆点与拆弹事件 |
| `grenades` | `grenades.schema.json` | 投掷物轨迹与生效 |
| `clutches` | `clutches.schema.json` | 残局判定 |
| `shots` | `shots.schema.json` | 开枪列式流 |
| `replay` | `replay.schema.json` | 8 Hz 逐帧状态流 |
| `duels` | `duels.schema.json` | 全 tick 交火窗口 |
| `weapons` | `weapons.schema.json` | 武器字典 |

当 key 不在上述表中时，函数返回 `None`。这种设计把“哪些键可以被校验”限制在已知范围内，防止消费端把任意字符串当作 schema 名称注入进 validator 映射。

### Schema 的源头与生成

值得注意的事实是：`spec/*.schema.json` 并非手工维护，而是由 TypeScript 源 schema 生成。[gen-json-schema.ts](file://scripts/gen-json-schema.ts) 读取 `schemas/index.ts` 中的 Zod schema，并通过 `z.toJSONSchema(schema, { target: 'draft-7', io: 'input' })` 输出 draft-7 格式。随后 `spec/<key>.schema.json` 会被提交到仓库，从而供 Python、Go、Rust 等非 TypeScript 工具直接使用。

因此，`validate.rs` 中的 `include_str!("../../../spec/*.schema.json")` 实际上是对 TypeScript 规范的一次编译期快照。如果希望修改 JSON Schema 行为，应该更新 `schemas/index.ts` 并重新运行生成脚本，而不是直接猜测手写 spec 文件的结构。

**章节来源**

- [validate.rs:46-69](file://crates/cs2df/src/validate.rs#L46-L69)
- [gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)

## 加载策略与优先级

`load_validators` 是唯一决定“这次校验使用哪份契约”的入口。它接收一个 `Option<&Path>`，返回一个从 key 到 `jsonschema::Validator` 的哈希表。

### 两条互斥路径

**路径一：显式指定 spec 目录。**

当调用方传入 `--spec <dir>` 时，函数会对目录执行 `std::fs::read_dir`，然后：

1. 取出条目路径。
2. 取文件名字符串。
3. 用 `.strip_suffix(".schema.json")` 去掉扩展名，得到 key。
4. 把整个文件内容解析为 `serde_json::Value`。
5. 调用 `jsonschema::draft7::new(&val)`。
6. 若构造失败，则产生异常消息 `"{key}: invalid schema — {e}"`。
7. 成功时以 key 作为哈希键保存验证器。

这条路径的语义是：**目录中任何符合 `*.schema.json` 命名约定且能通过 draft-7 解析的文件都会进入校验体系**。如果某个 key 同时需要多个 schema（目前 Rust 侧按 key 一对一注册），它会以最后一次扫描顺序为准覆盖已有项；但当前调用方式中，外部目录只用于替换或补充单个 schema。

**路径二：回退到内置 schema。**

未传入 spec 目录时，函数会遍历 `[\"manifest\"] + REQUIRED_KEYS + OPTIONAL_KEYS`。其中 `REQUIRED_KEYS` 共 11 个键，`OPTIONAL_KEYS` 共 4 个键，再加上 `manifest` 构成完整 set。对每个 key：

1. 调用 `embedded_schema_str`。
2. 解析为 `serde_json::Value`。
3. 构造 `jsonschema::draft7::new`。
4. 若失败，同样抛出 `"{key}: invalid schema — {e}"`。
5. 成功后插入 `validators`。

这一分支保证了二进制在不依赖磁盘文件系统的情况下也能对 v3 包完成严格校验。

### 版本兼容性含义

由于内部 schema 由 TypeScript Zod 规范生成，而 `manifest.schema.json` 的 `files.required` 恰好是除 `shots`、`replay`、`duels`、`weapons` 外的 11 个键，这与 `validate.rs` 的 `REQUIRED_KEYS` 保持一致。对外部系统集成者来说，这是一个重要契约信号：

- 如果自行生成 spec，应保持 `files.required` 与这里的关键字集合兼容。
- 如果只想覆盖某个字段类型或数值范围，可提供同名 `*.schema.json`。
- 如果想新增一个包内文件类型，必须在 Rust 源码同时添加 key 映射、schema 嵌入键与 schema 列表。

```mermaid
flowchart TD
    Entry["load_validators(spec_dir)"] --> HasDir{"spec_dir 是否为 Some？"}
    HasDir -->|"Some"| Scan["read_dir(spec_dir)"]
    Scan --> Loop["逐条取出 .schema.json"]
    Loop --> Strip["strip_suffix('.schema.json') → key"]
    Strip --> Parse["serde_json::from_str 文件内容"]
    Parse --> New["jsonschema::draft7::new(value)"]
    New --> OkOrErr{"是否构造成功？"}
    OkOrErr -->|"否"| ErrMsg["'{key}: invalid schema — {e}'"]
    OkOrErr -->|"是"| Insert["validators.insert(key)"]
    Insert --> More{"还有条目吗？"}
    More -->|"是"| Loop
    More -->|"否"| ReturnOk["返回 HashMap"]
    HasDir -->|"None"| Builtin["遍历 manifest + REQUIRED_KEYS + OPTIONAL_KEYS"]
    Builtin --> Embedded["embedded_schema_str(key)"]
    Embedded --> HasText{"是否找到静态 schema？"}
    HasText -->|"否"| Skip["跳过该 key"]
    HasText -->|"是"| ParseBuiltin["serde_json::from_str"]
    ParseBuiltin --> NewBuiltin["jsonschema::draft7::new"]
    NewBuiltin --> InsertBuiltin["validators.insert"]
    InsertBuiltin --> NextKey["下一个 key"]
    Skip --> NextKey
    NextKey --> AllDone["遍历结束"]
    AllDone --> ReturnOk
```

**图表来源**

- [validate.rs:71-117](file://crates/cs2df/src/validate.rs#L71-L117)

**章节来源**

- [validate.rs:71-117](file://crates/cs2df/src/validate.rs#L71-L117)
- [validate.rs:27-45](file://crates/cs2df/src/validate.rs#L27-L45)

## 键清单与 schemaVersion 白名单

### REQUIRED_KEYS

`REQUIRED_KEYS` 定义了 v3 包中被认为不可省略的 11 个文件 key：

| 键 | 所属数据类别 | 缺失时的错误位置 |
|---|---|---|
| `blinds` | 闪光影响事件 | `manifest.files` 校验阶段 |
| `bombs` | 爆点与拆弹事件 | `manifest.files` 校验阶段 |
| `clutches` | 残局结果 | `manifest.files` 校验阶段 |
| `damages` | 伤害事件 | `manifest.files` 校验阶段 |
| `grenades` | 投掷物 | `manifest.files` 校验阶段 |
| `kills` | 击杀事件 | `manifest.files` 校验阶段 |
| `match` | 队伍比分 | `manifest.files` 校验阶段 |
| `playerEconomies` | 每回合经济快照 | `manifest.files` 校验阶段 |
| `playerStats` | 每人整场统计 | `manifest.files` 校验阶段 |
| `players` | 玩家目录 | `manifest.files` 校验阶段 |
| `rounds` | 回合时间线 | `manifest.files` 校验阶段 |

这些键会在 `validate_zip` 中对 `manifest.files` 做存在性检查；也会在 `validate_dir_fixture` 中检查磁盘文件是否存在。二者逻辑一致，只是数据来源一个是 ZIP 字节流，一个是本地目录。

### OPTIONAL_KEYS

`OPTIONAL_KEYS` 包含 4 个可省略文件 key：

| 键 | 典型用途 | 缺少时的处理方式 |
|---|---|---|
| `duels` | research profile 下的全 tick 交火窗口 | 若文件缺失则记录警告 |
| `replay` | 8 Hz 统一状态流 | 若文件缺失则记录警告 |
| `shots` | 开火焰行式列数据 | 若文件缺失则记录警告 |
| `weapons` | 武器索引与命名映射 | 若文件缺失则记录警告 |

这里的“可选项”有两层含义：

1. **manifest 级别**：可以不声明。
2. **文件存在性级别**：如果声明了但 ZIP 中没有对应文件名，则按可选项报 warning，而不是 error。

### schemaVersion 白名单

除了 JSON Schema 外，`validate_zip` 还额外对 manifest 中的 `schemaVersion` 字符串做一次强匹配。只接受两个值：

- `cs2-demo-format/3.0`
- `cs2-demo-format/3.1`

如果 `schemaVersion` 不存在、不是字符串，或是其它值，则产生类似 `manifest.json: unsupported schemaVersion '{value}'` 的错误。JSON Schema 自身也通过 `enum` 做了相同约束；两者形成双层防护：前者负责快速失败和 CLI 友好提示，后者负责结构化字段约束。

需要注意，当前代码没有因为 schemaVersion 非法而立即中止，而是继续执行后续校验。因此一条合法的 ZIP 可以同时出现 schemaVersion 异常和 manifest JSON Schema 异常，消费者应优先关注 `unsupported schemaVersion`，再向下排查字段约束错误。

```mermaid
stateDiagram-v2
    [*] --> InspectManifest : "读取 manifest"
    InspectManifest --> HasSchemaVersion : "提取 schemaVersion"
    HasSchemaVersion --> KnownVersion : "值为 3.0 或 3.1"
    HasSchemaVersion --> UnknownVersion : "为空或非预期字符串"
    KnownVersion --> ContinueValidation : "继续校验 files"
    UnknownVersion --> ReportError : "报告不支持的版本"
    ReportError --> ContinueValidation
    ContinueValidation --> FilesValidated : "完成 files 白名单检查"
    FilesValidated --> [*]
```

**图表来源**

- [validate.rs:119-221](file://crates/cs2df/src/validate.rs#L119-L221)
- [manifest.schema.json:1-27](file://spec/manifest.schema.json#L1-L27)

**章节来源**

- [validate.rs:27-45](file://crates/cs2df/src/validate.rs#L27-L45)
- [validate.rs:119-221](file://crates/cs2df/src/validate.rs#L119-L221)

## ZIP 主校验流程

`validate_zip` 是面向 ZIP 包的顶层验证函数，其参数为 ZIP 路径、可选 spec 目录和 strict 标志。

### 第一步：日志与验证器初始化

函数首先从 ZIP 路径提取显示名称，否则回退到 `display()` 结果。随后调用 `load_validators` 取得校验器集合，并初始化三个累加容器：

| 容器 | 用途 |
|---|---|
| `errors` | 始终导致校验失败的诊断消息 |
| `warnings` | 非致命问题，strict 模式下可能被升级 |
| `data_by_key` | 缓存每个已校验数据的 `serde_json::Value` |

`data_by_key` 的存在非常重要：虽然 JSON Schema 能校验每个文件自身，但它无法知道 `players` 有 5 人而 `kills` 引用了第 10 人。这部分横向关系由 `package_qa` 检查。

### 第二步：打开 ZIP 并扫描文件名

函数用标准 `File::open` 打开归档，再用 `ZipArchive::new` 创建读取代理。接着遍历 `archive.len()`，对每个下标尝试 `by_index(i)`，把成功取出的文件名放入 `HashSet<String>`。

使用 `HashSet` 的原因是 ZIP 体积可能很大，而后续检查是多次成员查询。集合存储的是 ZIP 内真实文件名，例如 `manifest.json`、`players.json`。

### 第三步：manifest 必须存在

若 ZIP 不含 `manifest.json`，则直接追加错误 `manifest.json: missing from ZIP` 并结束。此时不会继续尝试解析其他文件，避免大量无意义 I/O。

### 第四步：读取 manifest 并校验结构

`read_json_from_zip` 负责：

1. 通过 `archive.by_name` 取条目。
2. 若失败，记录 `"{filename}: failed to open in ZIP — {e}"`。
3. 用 `read_to_string` 读取 UTF-8 内容；失败时记录 `"{filename}: UTF-8 read error — {e}"`。
4. 用 `serde_json::from_str::<Value>` 解析 JSON；失败时记录 `"{filename}: JSON parse error — {e}"`。
5. 成功时返回 `Some(Value)`。

拿到 manifest 后，`validate_schema("manifest", &manifest, ...)` 使用对应 schema 做字段约束。之后才进行 `schemaVersion` 白名单检查、`files` 白名单检查和文件存在性检查。

### 第五步：files 映射校验

`validate_zip` 首先要求 `files` 是 JSON object，再通过 `as_object()` 获取键值迭代。

对每个 required key，如果 `files` 中不存在该键，则记录：

`manifest.files: missing required key '{key}'`

这是“包不完整”的错误，不应降级为警告。

随后对所有 `files` 键做白名单检查。任何既不在 `REQUIRED_KEYS` 也不在 `OPTIONAL_KEYS` 的键都会被拒绝，错误形如：

`manifest.files: unknown key '{key}'`

这能有效拦截拼写错误或旧版本遗留字段，使集成开发者在早期就发现问题。

### 第六步：声明文件名与 ZIP 内容的一致性

对每个 `(key, val)` 进行如下处理：

1. 如果 `val` 不是字符串，跳过该项。
2. 否则把值当作 ZIP 内部文件名，检查其是否出现在 `zip_names`。
3. 如果不存在：
   - 若 key 在 `REQUIRED_KEYS` → 记 error。
   - 若 key 在 `OPTIONAL_KEYS` → 记 warning。
4. 如果存在，则通过 `read_json_from_zip` 读取内容，再通过 `validate_schema(key, value, ...)` 校验。
5. 如果 JSON 读取或解析失败，循环会继续，但该 key 不会加入 `data_by_key`。

### 第七步：累计计数与 package_qa

对每个读取成功的 JSON，函数会根据值是否为数组判断单位：长度为 1 时使用 `row`，否则使用 `rows`。随后把值写入 `data_by_key`，并在最后插入 `manifest`。

`data_by_key` 构建完成后，调用 `package_qa`。这一步不做 JSON Schema 校验，而是基于已加载数据执行契约规则。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant VZ as "validate_zip"
    participant LVal as "load_validators"
    participant FS as "文件系统或 ZIP"
    participant Val as "jsonschema::Validator"
    participant PQA as "package_qa"

    Caller->>VZ: 调用 validate_zip(zip_path, spec_dir, strict)
    VZ->>LVal: load_validators(spec_dir)
    LVal->>FS: 读取 *.schema.json 或使用 include_str
    FS-->>LVal: schema JSON 文本
    LVal->>LVal: jsonschema::draft7::new
    LVal-->>VZ: validators
    VZ->>FS: File::open(zip_path)
    FS-->>VZ: ZipArchive
    VZ->>FS: by_index 遍历所有条目
    FS-->>VZ: zip_names 集合
    VZ->>FS: by_name(manifest.json)
    FS-->>VZ: manifest 字节
    VZ->>VZ: serde_json 解析 manifest
    VZ->>Val: validate_schema("manifest", ...)
    Val-->>VZ: 字段约束结果
    VZ->>VZ: 检查 schemaVersion
    VZ->>VZ: 检查 REQUIRED_KEYS 与 OPTIONAL_KEYS
    VZ->>FS: 对每个声明文件读取并解析
    VZ->>Val: validate_schema(key, data)
    Val-->>VZ: 行级错误
    VZ->>PQA: 传入 data_by_key
    PQA-->>VZ: 跨文件不一致错误
    VZ-->>Caller: Result<bool>
```

**图表来源**

- [validate.rs:119-221](file://crates/cs2df/src/validate.rs#L119-L221)
- [validate.rs:300-450](file://crates/cs2df/src/validate.rs#L300-L450)

**章节来源**

- [validate.rs:119-221](file://crates/cs2df/src/validate.rs#L119-L221)
- [validate.rs:201-221](file://crates/cs2df/src/validate.rs#L201-L221)
- [validate.rs:300-356](file://crates/cs2df/src/validate.rs#L300-L356)

## 严格模式与错误报告

### 正常模式

正常模式下，`errors` 与 `warnings` 分开累积。最终由 `finish` 汇总输出，并把警告仅作为提示打印，不会让结果变为失败。这种模式适合：

- CI 中容忍可选数据缺失。
- 历史包迁移期间识别潜在差异。
- 首次导入第三方包时进行温和扫描。

### 严格模式

启用 `--strict` 后，警告会被升级为失败条件。其语义是：

| 警告 | 严格模式后的含义 |
|---|---|
| 声明了可选文件但 ZIP 中缺失 | 视为包不完整 |
| 可选 JSON Schema 字段不符合预期 | 视为违反契约 |
| 外部 schema 中存在但未使用的校验差异 | 视为集成配置不精确 |

对期望稳定契约的消费端来说，严格模式更安全；对历史包或测试 fixture 来说，它会提前暴露过去被忽略的不一致性。

### 错误级别对照

| 错误消息模式 | 等级 | 是否 strict 前就会失败 |
|---|---|---|
| `manifest.json: missing from ZIP` | error | 是 |
| `manifest.json: unsupported schemaVersion '{v}'` | error | 是 |
| `manifest.files: missing required key '{key}'` | error | 是 |
| `manifest.files: unknown key '{key}'` | error | 是 |
| `{filename}: declared for required key '{key}' but missing from ZIP` | error | 是 |
| `{filename}: failed to open in ZIP` | error | 是 |
| `{filename}: UTF-8 read error` | error | 是 |
| `{filename}: JSON parse error` | error | 是 |
| `{key}: [{path}] {error}` | error | 是 |
| `{key}: no JSON Schema found` | error | 是 |
| `{key}: additional schema error(s) truncated` | error | 是 |
| 可选 key 文件缺失 | warning | 否，除非 strict |
| roundNumber 连续性与 tick 顺序 | error | 是 |
| match score 与 round winner 数量不符 | error | 是 |

`validate_schema` 还有一个容量保护机制：同一 schema 的前 20 个错误会完整打印，第 21 个错误之后只会追加 `{key}: additional schema error(s) truncated`。这样可以避免对大型 replay 或 duels 数据产生刷屏式输出，但对集成调试来说，意味着需要缩小范围后再复现具体字段。

**章节来源**

- [validate.rs:300-356](file://crates/cs2df/src/validate.rs#L300-L356)
- [validate.rs:358-422](file://crates/cs2df/src/validate.rs#L358-L422)

## delta 解码辅助

`decode_delta(values: &[i64]) -> Vec<i64>` 是一个长度 O(n)、空间 O(n) 的线性前缀和算法。

### 算法语义

对于输入 `[d0, d1, d2, ...]`，它维护一个累加器 `acc`：

| 步骤 | 输入元素 | acc 更新 | 输出元素 |
|---|---|---|---|
| 0 | d0 | acc += d0 | d0 |
| 1 | d1 | acc += d1 | d0 + d1 |
| 2 | d2 | acc += d2 | d0 + d1 + d2 |
| n | dn | acc += dn | 前缀累计值 |

换句话说，该函数把“相对增量编码”还原为“绝对采样值”。

### 为什么要用差分编码

cs2-demo-format 的列式流以整数为主。位置、角度、血量、护甲、金钱、装备价值等字段在相邻采样之间变化往往很小。用差分值存储可以减少：

- JSON 数字的字符数；
- 压缩器的工作量；
- 消费端的解压成本。

对 cs2-demo-format 而言，这不是纯粹的性能优化，而是契约的一部分。README 明确说明合法包应当满足“delta 数组用前缀和解码”。因此消费端不能直接假设 `replay.json` 中的坐标就是世界坐标，必须先做前缀和恢复。

### 与其他组件的关系

在测试中，`decode_delta` 从 `cs2df::validate` 模块引入，并与打包、事件、回合模型配合使用。这说明它既是实现细节，也是被外部测试访问的稳定公共 API。

```mermaid
flowchart TD
    In["values = [d0, d1, d2, ...]"] --> Init["acc = 0"]
    Init --> Loop{"还有元素吗？"}
    Loop -->|"是"| Add["acc += values[i]"]
    Add --> Push["out.push(acc)"]
    Push --> Next["i += 1"]
    Next --> Loop
    Loop -->|"否"| Out["返回 out"]
```

**图表来源**

- [validate.rs:119-130](file://crates/cs2df/src/validate.rs#L119-L130)

**章节来源**

- [validate.rs:119-130](file://crates/cs2df/src/validate.rs#L119-L130)
- [port_tests.rs:1-15](file://crates/cs2df/tests/port_tests.rs#L1-L15)

## 列定义白名单

除了 JSON Schema，该模块还维护若干列白名单常量。它们主要用于描述列式流的字段结构和可选边界，便于上层校验器、导出器和消费端共享同一套字段约定。

### REPLAY_COLS

| 列 | 含义 | 是否必存 |
|---|---|---|
| `x` | x 坐标 | 是 |
| `y` | y 坐标 | 是 |
| `z` | z 坐标 | 是 |
| `yaw` | 水平视角 | 是 |
| `pitch` | 垂直视角 | 是 |
| `hp` | 生命值 | 是 |
| `armor` | 护甲值 | 是 |
| `money` | 持有现金 | 是 |
| `equipValue` | 装备价值 | 是 |
| `weapon` | 当前武器索引 | 是 |
| `place` | 区域索引 | 是 |
| `flash` | 闪光计时 | 是 |
| `flags` | 位标志 | 是 |

`REPLAY_OPTIONAL_FRAME_COLS` 进一步增加 `grenades` 与 `ammo`。这两个字段属于可选的逐帧增强信息，`replay.schema.json` 中也对 `grenades` 给了默认空数组，并对投掷物名称做了枚举约束。

### DUEL_COLS

| 列 | 含义 |
|---|---|
| `x` | x 坐标 |
| `y` | y 坐标 |
| `z` | z 坐标 |
| `yaw` | 水平视角 |
| `pitch` | 垂直视角 |
| `hp` | 生命值 |
| `flash` | 闪光计时 |

### DUEL_OPTIONAL_COLS

| 列 | 含义 |
|---|---|
| `flags` | 位标志 |

duel window 是 research export 提供的数据结构，因此相比 replay stream，它更偏研究性质。`duels.schema.json` 要求 `meta` 包含 tickrate、sampleRate、coordScale、angleScale 以及窗口前后时长，并要求 `windows[].anchors[]` 至少有一个 anchor。

### SHOT_COLS

| 列 | 含义 |
|---|---|
| `tick` | 开枪 tick |
| `weapon` | 武器索引 |
| `x` | 起始 x |
| `y` | 起始 y |
| `z` | 起始 z |
| `vx` | 速度向量 x |
| `vy` | 速度向量 y |
| `vz` | 速度向量 z |
| `yaw` | 起始 yaw |
| `pitch` | 起始 pitch |

### SHOT_OPTIONAL_COLS

| 列 | 含义 |
|---|---|
| `accuracyPenalty` | 准确度惩罚 |
| `recoilIdx` | 后坐力索引 |
| `ammo` | 弹药状态 |
| `flags` | 位标志 |

### 这些常量的作用与边界

白名单的作用不是代替 JSON Schema，而是在不需要完整 JSON Schema 的位置提供更轻量的结构约束。它的主要边界包括：

1. **列名来自常量**，因此可以通过一处修改同步多段逻辑。
2. **必需列与可选列分离**，避免把研究数据误判为核心契约。
3. **实际数值范围、长度对齐、delta 前缀和仍由 Schema、QA 或消费端保证**，白名单只表达“应该有哪些列”。
4. **JSON Schema 是契约的最终仲裁者**。例如 `shots.schema.json` 要求 `tracks` 中的 `roundNumber`、`playerIndex`、`tick`、`weapon`、`x`、`y`、`z`、`vx`、`vy`、`vz`、`yaw`、`pitch` 均存在，而 `accuracyPenalty`、`recoilIdx`、`ammo`、`flags` 位于可选侧。

```mermaid
flowchart LR
    SubgraphReplay["replay.json"] --> ReplCols["REPLAY_COLS：位置、视角、HP、护甲、金钱、装备值、武器、区域、闪光、标志"]
    SubgraphReplay --> OptFrame["REPLAY_OPTIONAL_FRAME_COLS：grenades、ammo"]
    SubgroupDuel["duels.json"] --> DuelCols["DUEL_COLS：位置、视角、HP、闪光"]
    SubgroupDuel --> DuelOpt["DUEL_OPTIONAL_COLS：flags"]
    SubgroupShot["shots.json"] --> ShotCols["SHOT_COLS：tick、武器、位置、速度、视角"]
    SubgroupShot --> ShotOpt["SHOT_OPTIONAL_COLS：accuracyPenalty、recoilIdx、ammo、flags"]
```

**图表来源**

- [validate.rs:36-60](file://crates/cs2df/src/validate.rs#L36-L60)
- [replay.schema.json:1-200](file://spec/replay.schema.json#L1-L200)
- [duels.schema.json:1-225](file://spec/duels.schema.json#L1-L225)
- [shots.schema.json:1-183](file://spec/shots.schema.json#L1-L183)

**章节来源**

- [validate.rs:36-60](file://crates/cs2df/src/validate.rs#L36-L60)
- [replay.schema.json:1-200](file://spec/replay.schema.json#L1-L200)
- [duels.schema.json:1-225](file://spec/duels.schema.json#L1-L225)
- [shots.schema.json:1-183](file://spec/shots.schema.json#L1-L183)

## 跨文件 QA 校验边界

`package_qa` 读取 `data_by_key` 中各个 key 的数组视图，并逐项转换：

| key | 转换方式 |
|---|---|
| `players` | 作为 array of objects |
| `rounds` | 作为 array of objects |
| `playerStats` | 作为 array of objects |
| `playerEconomies` | 作为 array of objects |
| `kills` | 作为 array of objects |
| `damages` | 作为 array of objects |
| `blinds` | 作为 array of objects |
| `bombs` | 作为 array of objects |
| `grenades` | 作为 array of objects |
| `clutches` | 作为 array of objects |
| `weapons` | 作为 array of objects |
| `shots` | 取 object |
| `replay` | 取 object |
| `duels` | 取 object |
| `match` | 取 object |

### 主要检查规则

1. **回合编号连续性**。从 `rounds.json` 提取 `roundNumber`，排序后断言其正好是从 1 开始的连续序列，不允许跳号或重复。
2. **阵营不同**。同一回合的 `teamASide` 与 `teamBSide` 必须不同。
3. **tick 顺序**。每个回合的 `startTick < freezeEndTick <= endTick`。
4. **比分与胜者计数**。若 `match.json` 中存在团队比分，则队 A 得分必须等于以 `winnerTeamKey == "teamA"` 计数的回合数，队 B 同理。
5. **胜负侧一致性**。若回合指定 `winnerTeamKey`，则 `winnerSide` 应与获胜队的侧别一致。

这些规则是 JSON Schema 难以表达的“跨表业务约束”，因此在 `validate_zip` 末尾单独调用。对集成开发者而言，它是比单文件 schema 错误更有价值的排错起点。

```mermaid
flowchart TD
    QStart["package_qa(data_by_key)"] --> Extract["把各 key 转换为数组视图"]
    Extract --> PlayerCount["统计 players 数量"]
    PlayerCount --> RoundNumbers["抽取 rounds.roundNumber 并排序"]
    RoundNumbers --> Continuous{"是否从 1 开始连续？"}
    Continuous -->|"否"| ERound["报出 roundNumber 不连续"]
    Continuous -->|"是"| TickCheck["逐回合检查 teamSide 与 tick 顺序"]
    TickCheck --> ScoreCheck["match 比分是否与 round 胜者计数一致"]
    ScoreCheck --> SideCheck["winnerSide 是否等于获胜队 side"]
    SideCheck --> End(["追加至 errors"])
    ERound --> End
```

**图表来源**

- [validate.rs:358-450](file://crates/cs2df/src/validate.rs#L358-L450)

**章节来源**

- [validate.rs:358-450](file://crates/cs2df/src/validate.rs#L358-L450)

## 命令行用法示例

参考仓库 README 的校验入口，典型用法是以 `cs2df validate` 配合 ZIP 路径和 strict 模式。

### 基本校验

```bash
cs2df validate match.zip --strict
```

这会对 `match.zip` 执行：

- 内置 v3 schema 校验；
- manifest 存在性检查；
- schemaVersion 白名单检查；
- files 必填键检查；
- 未知 files key 检查；
- 声明文件是否存在；
- 每个文件的 JSON Schema 校验；
- 跨文件 QA。

### 使用自定义规格

```bash
cs2df validate match.zip --strict --spec ./custom-specs
```

该命令的意图是：

1. 不再使用二进制内嵌 schema。
2. 从 `./custom-specs` 扫描所有 `*.schema.json`。
3. 把每个 `<name>.schema.json` 的 `<name>` 作为 schema key 注册。
4. 对匹配到的 key 执行外部 JSON Schema 校验。

这对以下场景尤其有用：

- 公司内部在 v3 基础上扩展字段。
- 上游导出器尚未升级到最新 schema。
- 只想暂时放宽某字段类型再进行迁移。
- 在 CI 中针对特定版本固定 schema 约束。

### 自定义规格的推荐目录结构

```text
custom-specs/
├── manifest.schema.json
├── match.schema.json
├── players.schema.json
├── rounds.schema.json
└── playerStats.schema.json
```

由于 `load_validators` 按文件名字符串去尾 `.schema.json`，因此文件名必须与 ZIP 内的 key 完全一致。文件名拼写错误会导致该 schema 不会被注册；而 `validate_schema` 找不到对应 validator 时会打印 `"{key}: no JSON Schema found"`。

### 输出解读

无论成功与否，`validate_zip` 都会打印：

| 符号 | 含义 |
|---|---|
| `✗` | 错误，非严格模式也会失败 |
| `⚠` | 警告，非严格模式不会失败 |
| `✓ {filename} ({n} rows)` | 文件成功读取并校验 |
| `rows: players=..., rounds=..., kills=..., damages=...` | 行规模摘要 |

若遇到 `additional schema error(s) truncated`，说明某个 schema 的错误超过 20 条，应先修复最大错误集的字段，再重新校验。

**章节来源**

- [README.md:133-152](file://README.md#L133-L152)
- [README.zh-CN.md:120-137](file://README.zh-CN.md#L120-L137)
- [validate.rs:71-117](file://crates/cs2df/src/validate.rs#L71-L117)
- [validate.rs:300-356](file://crates/cs2df/src/validate.rs#L300-L356)

## 常见报错场景

### manifest.json 缺失

**现象：** `manifest.json: missing from ZIP`。

**原因：** ZIP 顶层没有 `manifest.json` 条目。

**处理建议：**

- 确认外部导出器确实生成了 manifest。
- 如果是旧版 ZIP，先迁移到 v3 layout。
- 如果 ZIP 来自非官方系统，请先补上 manifest。

### JSON 解析失败

**现象：** `"{filename}: JSON parse error — {message}"`。

**原因：** 文件中存在无效 JSON 语法、控制字符、尾部逗号或非法浮点。

**处理建议：**

- 先用 `jq` 或语言原生 JSON 解析器定位具体行列。
- 检查是否有 NaN、Infinity 或 `-Infinity`；README 明确禁止裸浮点异常值。
- 若是 UTF-8 编解码失败，则走 `{filename}: UTF-8 read error` 路径。

### manifest 中声明了未知文件键

**现象：** `manifest.files: unknown key '{key}'`。

**原因：** `files` 映射包含既不属于 `REQUIRED_KEYS` 也不属于 `OPTIONAL_KEYS` 的字段名。

**处理建议：**

- 核对是否使用过时键名。
- 若确实是新增文件，需在 Rust 源码中同时扩展：
  - `optional keys`；
  - `embedded_schema_str`；
  - `load_validators` 内置 key 集合；
  - 相应 spec schema。

### schemaVersion 不被支持

**现象：** `manifest.json: unsupported schemaVersion '{value}'`。

**原因：** `schemaVersion` 不是 `cs2-demo-format/3.0` 也不是 `cs2-demo-format/3.1`。

**处理建议：**

- 新版导出版本应为 `3.1`。
- 旧版导出版本可为 `3.0`。
- 不要填写自由字符串；TS 消费端只对 `3.x` 做前向兼容。

### 必填文件缺失

**现象：** `manifest.files: missing required key '{key}'` 或 `"{filename}: declared for required key '{key}' but missing from ZIP"`。

**原因：** manifest 中没有 `files.{key}`，或声明了但没有同名 ZIP 条目。

**处理建议：**

- 确保必填文件全部导出。
- 若 ZIP 由外部系统组装，检查其 `files` 映射与物理条目是否一致。
- 可选文件缺失在非严格模式下只报警告。

### JSON Schema 字段错误

**现象：** `{key}: [{instance_path}] {error}`。

**原因：** 数据不符合 `spec/{key}.schema.json` 约束。

**处理建议：**

- `instance_path` 通常给出 JSON Pointer，可直接定位具体字段。
- 错误超过 20 条会被截断；优先修复最外层或根级约束。
- 若怀疑 schema 过严，请对比 `schemas/index.ts` 与 `gen-json-schema.ts` 的输出。

### 跨文件不一致

**现象：** `rounds.json: roundNumber must be continuous from 1 with no gaps/duplicates` 或 `match.json: score must equal round winners ({a}:{b})`。

**原因：** 单文件能通过 JSON Schema，但多文件语义不一致。

**处理建议：**

- 这类错误通常在 `package_qa` 中报告。
- 检查 `winnerTeamKey` 与实际比分计数是否一致。
- 检查 `roundNumber` 是否从 1 开始、是否重复。
- 检查回合 tick 区间是否符合 `start < freezeEnd <= end`。

**章节来源**

- [validate.rs:119-221](file://crates/cs2df/src/validate.rs#L119-L221)
- [validate.rs:300-450](file://crates/cs2df/src/validate.rs#L300-L450)
- [README.md:186-206](file://README.md#L186-L206)
- [manifest.schema.json:1-179](file://spec/manifest.schema.json#L1-L179)

## 故障排查建议

### 第一步：先区分三类错误

| 错误类别 | 典型消息 | 优先动作 |
|---|---|---|
| 包布局错误 | `missing from ZIP`、`missing required key`、`unknown key` | 修正 ZIP 清单或导出器 |
| 契约类型错误 | `no JSON Schema found`、字段类型不匹配 | 对照 spec schema 修正字段 |
| 语义不一致错误 | `roundNumber must be continuous`、`score must equal round winners` | 检查多文件推导关系 |

### 第二步：确认 schema 来源

如果遇到 unexpected 类型错误，首先要确认自己用的是哪份 schema：

- 未传 `--spec`：使用编译进二进制的 `spec/*.schema.json`。
- 传入 `--spec ./custom-specs`：使用该目录下所有 `*.schema.json`。
- 若外部 schema 与二进制内嵌 schema 冲突，以 `load_validators` 的插入顺序和 key 唯一性为准。

### 第三步：逐步缩小范围

建议在 CI 或本地采用分步诊断：

1. 先不用 strict，看 warning 和 error 分离情况。
2. 只查 manifest 是否合法。
3. 再逐个注释 `files` 中的大文件，确认是哪一个触发 schema 错误。
4. 对 replay、shots、duels 这类列式数据，先看 meta 和字典是否齐全，再看轨道数组长度是否一致。
5. 最后启用 strict 确认可选字段是否符合预期。

### 第四步：修复 delta 数据前先确认 schema

不要把 `decode_delta` 作为第一个调试手段。Delta 解码只在 JSON 结构正确的情况下有意义。如果列名或数组结构不符合 schema，解码前的下游解析也会失败。

### 第五步：对比官方 fixture

`fixtures/v3-mid` 是仓库提交的真实 v3 research fixture，适合作为最小对照样例。若自己的 ZIP 结构与其接近，可以先运行 `pnpm validate:fixtures`，观察官方数据的输出形态，再与异常 ZIP 比较差异。

### 第六步：注意依赖与版本号

该模块通过 Cargo 依赖 `jsonschema`、`anyhow`、`serde_json`、`zip` 和 `flate2`。若升级 `jsonschema`，应注意：

- draft-7 的行为是否变化；
- `iter_errors` 返回的消息格式是否变化；
- 错误计数截断阈值是否被上游调整。

**章节来源**

- [validate.rs:300-450](file://crates/cs2df/src/validate.rs#L300-L450)
- [Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [README.md:186-206](file://README.md#L186-L206)

## 依赖关系分析

`validate.rs` 不直接依赖 demoparser 的核心解析逻辑，而是把重点放在 ZIP 契约层。它使用标准库的 `HashSet`、`HashMap` 和 `Path`，并通过 `serde_json` 与 `jsonschema::draft7` 完成 JSON 契约校验。

### 模块间依赖方向

```mermaid
graph TB
    Main["main.rs"] --> Lib["lib.rs"]
    Lib --> Validate["validate.rs"]
    Lib --> Streams["streams.rs"]
    Streams --> Validate
    Lib --> Events["events.rs"]
    Lib --> Rounds["rounds.rs"]
    Validate --> JsonSchema["jsonschema::draft7"]
    Validate --> Zip["zip::ZipArchive"]
    Validate --> SerdeJson["serde_json"]
    Validate --> SpecSchema["spec/*.schema.json"]
    SpecGen["gen-json-schema.ts"] --> SpecSchema
    TsSchemas["schemas/index.ts"] --> SpecGen
```

**图表来源**

- [validate.rs:1-10](file://crates/cs2df/src/validate.rs#L1-L10)
- [gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [Cargo.toml:12-26](file://crates/cs2df/Cargo.toml#L12-L26)

### 关键点

1. **schema 来源双向**：TypeScript Zod schema 是权威规范，`spec/*.schema.json` 是其产物，`include_str!` 则是产物在二进制中的嵌入形式。
2. **校验器与数据解耦**：`validators` 由 `load_validators` 单独构建，`validate_zip` 只做流程编排和数据收集。
3. **列式流不走重型 JSON Schema**：replay、shot、duel 等高频数据同时受到 schema 和白名单约束，从而兼顾可读性和运行效率。
4. **严格模式是调用方决策**：错误与警告始终分开累积，是否升级取决于 CLI 层传入的 `strict` 标志。

**章节来源**

- [validate.rs:1-21](file://crates/cs2df/src/validate.rs#L1-L21)
- [Cargo.toml:12-26](file://crates/cs2df/Cargo.toml#L12-L26)
- [gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)