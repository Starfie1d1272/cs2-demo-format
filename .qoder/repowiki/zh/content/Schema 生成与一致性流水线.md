# Schema 生成与一致性流水线

<cite>
**本文档引用的文件**
- [package.json](file://package.json)
- [tsconfig.json](file://tsconfig.json)
- [schemas/index.ts](file://schemas/index.ts)
- [scripts/gen-json-schema.ts](file://scripts/gen-json-schema.ts)
- [scripts/check-versions.ts](file://scripts/check-versions.ts)
- [scripts/validate-fixtures.ts](file://scripts/validate-fixtures.ts)
- [.changeset/README.md](file://.changeset/README.md)
- [.changeset/config.json](file://.changeset/config.json)
- [.github/workflows/ci.yml](file://.github/workflows/ci.yml)
- [.github/workflows/publish-npm.yml](file://.github/workflows/publish-npm.yml)
- [.github/workflows/release.yml](file://.github/workflows/release.yml)
- [.github/dependabot.yml](file://.github/dependabot.yml)
- [renovate.json](file://renovate.json)
- [Cargo.toml](file://Cargo.toml)
- [crates/cs2df/Cargo.toml](file://crates/cs2df/Cargo.toml)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构概览](#项目结构概览)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：执行命令速查](#附录执行命令速查)

## 简介

cs2-demo-format 项目的契约（contract）由 TypeScript/Zod 定义，并通过一条"生成—校验—发布"的自动化流水线保证跨语言、跨版本的一致性。本文件聚焦以下三条关键主线：

- **Schema 生成管线**：以 `schemas/index.ts` 为唯一权威（Single Source of Truth），经 `z.toJSONSchema(target: 'draft-7')` 批量输出 `spec/*.schema.json`，供 Python JSON Schema / Pydantic 等非 TS 工具消费。
- **三处版本同步机制**：`check-versions.ts` 强制对齐 `package.json`、`crates/cs2df/Cargo.toml`、`schemas/index.ts` 三个位置发布的版本号，并在 CI 中断失败。
- **静态检查与类型流水线**：`typecheck`（TypeScript）、`format/format:check`（Prettier）、`lint`（Biome）三者构成 PR 必过门禁。
- **Changesets 与发布流程**：变更集驱动版本号升级，配合 GitHub Actions 在打 tag 时构建多平台二进制并发布到 npm/GitHub Release。

需要特别理解的两个版本概念：

| 概念 | 含义 | 所在位置 | 说明 |
| --- | --- | --- | --- |
| SemVer 包版本 | npm / Cargo crate 的版本号 | `package.json` → `version`；`crates/cs2df/Cargo.toml` → `version` | 决定发布产物与依赖边界 |
| ZIP 契约版本 | CS2 demo ZIP 数据结构的兼容语义 | `schemas/index.ts` 的头部注释与 `manifest.schema` → `schemaVersion` | 形如 `cs2-demo-format/3.0` 或 `3.1`，用于运行时断言输入格式是否受支持 |

两者相互独立：SemVer 是"我们发出去的包叫什么"，ZIP contract version 是"这个包里装的 .json 长什么样"。CI 通过 `check:versions` 约束前者三者一致，通过 schema 中的 `schemaVersion` 枚举约束后者。

## 项目结构概览

与本流水线直接相关的目录/文件如下：

```mermaid
graph TB
    subgraph "源码与契约"
        Schemas["schemas/index.ts<br/>单一权威 Zod Schema"]
        Parser["parser/index.ts<br/>TS 读取接口"]
        Scripts["scripts/*.ts<br/>Schema 生成、版本检查、fixtures 校验"]
    end

    subgraph "产出物"
        Spec["spec/*.schema.json<br/>JSON Schema draft-7"]
        Fixtures["fixtures/<name>/manifest.json + 各文件<br/>供 validate:fixtures 校验"]
    end

    subgraph "配置"
        PkgJson["package.json<br/>scripts、版本号"]
        TsCfg["tsconfig.json<br/>strict + include"]
        CargoPkg["crates/cs2df/Cargo.toml<br/>crate version"]
        Changeset[".changeset/*<br/>变更集配置"]
    end

    subgraph "CI"
        Ciyml[".github/workflows/ci.yml"]
        PublishNpm[".github/workflows/publish-npm.yml"]
        ReleaseYml[".github/workflows/release.yml"]
        Dependabot[".github/dependabot.yml"]
    end

    Schemas --> Spec
    Schemas --> Parser
    Schemas --> Fixtures
    PkgJson --> Scripts
    PkgJson --> Schemas
    CargoPkg --> Scripts
    Changeset --> PkgJson
    Ciyml --> PkgJson
    Ciyml --> Scripts
    Ciyml --> Schemas
    PublishNpm --> PkgJson
    ReleaseYml --> CargoPkg
    Dependabot --> Ciyml
```

**图表来源**
- [package.json:1-67](file://package.json#L1-L67)
- [schemas/index.ts:1-10](file://schemas/index.ts#L1-L10)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)
- [.github/workflows/ci.yml:1-162](file://.github/workflows/ci.yml#L1-L162)
- [.changeset/config.json:1-11](file://.changeset/config.json#L1-L11)

**章节来源**
- [package.json:1-67](file://package.json#L1-L67)
- [schemas/index.ts:1-10](file://schemas/index.ts#L1-L10)
- [.github/workflows/ci.yml:1-162](file://.github/workflows/ci.yml#L1-L162)

## 核心组件

本节逐一分析流水线中的每个脚本与配置文件。

### 1. 权威 Schema 源：`schemas/index.ts`

该文件同时承担三个职责：

1. 使用 Zod 精确定义每个 `.json` 文件的字段、枚举、可选性、delta 编码与整数语义。
2. 暴露导出集合 `SCHEMAS_BY_KEY`（以及已废弃别名 `FILE_SCHEMAS`），让生成器按 key 遍历。
3. 在文件头注释中声明当前 **SemVer 版本**（例如 `"v5.0.2"`）和 **ZIP 契约版本**（`cs2-demo-format/3.1`）。

其中 `manifestSchema` 单独导出并放在 entries 首位，因此生成的 schema 顺序为 `manifest` → 其余各 key。

**章节来源**
- [schemas/index.ts:1-10](file://schemas/index.ts#L1-L10)
- [schemas/index.ts:117-190](file://schemas/index.ts#L117-L190)
- [schemas/index.ts:684-703](file://schemas/index.ts#L684-L703)

### 2. Schema 生成脚本：`scripts/gen-json-schema.ts`

该脚本从权威 schema 生成语言无关的 JSON Schema 文件。处理流程如下：

- 读取 `schemas/index.js` 导出的 `manifestSchema` 与 `SCHEMAS_BY_KEY`。
- 拼接出 `[['manifest', manifestSchema], ...Object.entries(SCHEMAS_BY_KEY)]` 的键值列表。
- 对每一项调用 `z.toJSONSchema(schema, { target: 'draft-7', io: 'input' })`。
  - `target: 'draft-7'` 表示生成 JSON Schema Draft‑7，保证 Python `jsonschema`、Pydantic 等生态都能识别。
  - `io: 'input'` 表示仅针对**输入路径**生成 schema——因为 wire contract 会在 Zod 填充默认值之前校验输入，所以不能把输出侧的 `default` 暴露出来。
- 将结果写入 `spec/<key>.schema.json`，文件名即 key。
- 每次写入都会追加一个换行符，便于 diff 可读。

**为什么不能手工修改 `spec/`？**

因为 `spec/*.schema.json` 是由 `gen-json-schema.ts` 从 `schemas/index.ts` 计算得出的**派生产物（Derived Artifact）**。一旦手动编辑，就会与权威源产生分歧：上游开发者只改 schema，下游消费者却读到旧的、未包含新字段的 schema，导致静默的向后不兼容。更严重的是，CI 中的 `git diff --exit-code` 会因 spec 未重新生成而立即中断提交。正确的做法永远是"改 schema → 跑 `pnpm gen:schema` → 提交两个位置的改动"。

**章节来源**
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)

### 3. 版本一致性检查：`scripts/check-versions.ts`

该脚本负责三处版本字符串的对齐校验，属于 CI 的关键门禁。其逻辑分三段读入、两段断言：

1. **读取 `package.json` 的 `version`**（解析 JSON），若缺失则抛错 `package.json: missing version`。
2. **正则匹配 `crates/cs2df/Cargo.toml`** 中首行的 `version = "..."`，未匹配则抛错 `crates/cs2df/Cargo.toml: missing version`。
3. **正则匹配 `schemas/index.ts`** 中的 `Canonical Zod Schemas (vX.Y.Z)` 模式，未匹配则抛错 `schemas/index.ts: missing header version (vX.Y.Z)`。

随后构建 `versions` 字典 `{ name: version }`，筛选出与 `package.json` 不一致的条目。只要存在任一不匹配，就逐行列出对比，并以 exit code `1` 退出，从而打断 CI。全部一致时打印统一版本信息。

需要注意的是，这个脚本目前**不会**自动更新任何文件，它只做校验；实际提交流必须人工或借助 Changesets 完成同步。

**章节来源**
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)
- [package.json:1-67](file://package.json#L1-L67)
- [crates/cs2df/Cargo.toml:1-5](file://crates/cs2df/Cargo.toml#L1-L5)

### 4. 固定数据验证：`scripts/validate-fixtures.ts`

该脚本遍历 `fixtures/` 下每个 demo 目录，做两件事：

- **按 v3 schema 严格校验**：解析 `manifest.json`，用 `SCHEMA_VERSION_RE` (`^cs2-demo-format/3\.\d+$`) 判定是否为 v3 系列——非 v3 视为 legacy 直接跳过；然后逐个读取 manifest 声明的文件并调用对应 schema 的 `safeParse`。若文件中出现 `NaN` / `-?Infinity`，直接报告错误（防止非法 JSON 数值破坏下游）。
- **包级 QA 规则**：在运行前校验 `players`、`rounds`、`playerStats`、`playerEconomies`、`kills`、`damages`、`blinds`、`bombs`、`grenades`、`clutches` 等 key 的存在性与连通性（如 roundNumber 必须从 1 连续递增、`teamASide` ≠ `teamBSide` 等）。

校验完成后汇总错误数并 `process.exit(1)` 当 errors > 0。它在 CI 中与 `gen:schema` 一起确保"schema 与 fixture 真实数据始终兼容"。

**章节来源**
- [scripts/validate-fixtures.ts:1-200](file://scripts/validate-fixtures.ts#L1-L200)

### 5. 静态检查配置

#### 5.1 TypeScript 类型检查

`package.json` 中 `typecheck` 执行 `tsc --noEmit`，配合 `tsconfig.json` 的 `strict: true`、`noEmit: true`、`moduleResolution: NodeNext` 以及 `include` 白名单（`schemas/**/*.ts`、`parser/**/*.ts`、`scripts/**/*.ts`）。这意味着所有 schema 与脚本都参与类型推导，新增的 schema key 如果未在 `SCHEMAS_BY_KEY` 中登记，会立刻被类型系统捕获。

#### 5.2 格式化（Prettier）

`format` 与 `format:check` 分别对 `{parser,schemas,scripts}/**/*.{ts,js,mjs,cjs}` 执行写回与只读校验，忽略其他文件类型。`.prettierrc.json` 与 `.prettierignore` 控制细节。

#### 5.3 代码质量（Biome）

`lint` 执行 `biome lint parser schemas scripts --diagnostic-level=error`，只在报错级别才返回非零，确保 lint 问题能被 CI 拦截。

**章节来源**
- [package.json:1-67](file://package.json#L1-L67)
- [tsconfig.json:1-11](file://tsconfig.json#L1-L11)

### 6. Changesets 与发布流程

#### 6.1 配置要点

`.changeset/README.md` 是 `@changesets/cli` 自动生成的欢迎页，指向官方文档；`.changeset/config.json` 的核心选项包括：

| 配置项 | 值 | 作用 |
| --- | --- | --- |
| `changelog` | `@changesets/cli/changelog` | 生成 CHANGELOG 使用的适配器 |
| `commit` | `false` | **不自动生成 commit**，由工作流自行决定 commit 策略 |
| `baseBranch` | `main` | 基于 main 分支判断变更 |
| `updateInternalDependencies` | `patch` | 升级内部依赖时默认使用 patch |
| `access` | `public` | npm 包公开可见 |
| `fixed` / `linked` | `[]` | 无固定组或 linked group |
| `ignore` | `[]` | 不过滤任意包 |

由于 `commit` 为 `false`，工作流需要在合并变更集后主动触发一次版本 bump。

#### 6.2 提交流程

典型步骤：

1. 在工作分支上执行 `changeset add`，为本次变更描述影响范围与类型（major/minor/patch）。
2. 提交 `.changeset/xxx-.md` 与源码改动。
3. CI 的 path-filter 根据是否改动 TS/Rust 相关路径决定是否运行相应 job。
4. 合并到 main 后，按需要触发 release 工作流或直接打 tag 触发发布流程。

**章节来源**
- [.changeset/README.md:1-8](file://.changeset/README.md#L1-L8)
- [.changeset/config.json:1-11](file://.changeset/config.json#L1-L11)

## 架构总览

下面的序列图展示一次典型的 Pull Request 提交后，CI 如何串联 schema 生成与版本校验。

```mermaid
sequenceDiagram
    participant Dev as "开发者"
    participant GH as "GitHub"
    participant CI as "ci.yml"
    participant Pnpm as "pnpm 脚本"
    participant FS as "文件系统 spec/"

    Dev->>GH: 推送分支 / 发起 PR
    GH->>CI: 触发 CI（paths filter）
    alt 仅改动 Rust
        CI->>CI: rust job（fmt/clippy/test + build matrix）
    else 改动 TS / schema / spec / fixtures
        CI->>Pnpm: pnpm format:check
        CI->>Pnpm: pnpm lint
        CI->>Pnpm: pnpm check:versions
        Note over Pnpm: 比对 package.json / Cargo.toml<br/>与 schemas/index.ts 头部版本
        CI->>Pnpm: pnpm gen:schema
        Pnpm->>FS: 写入 spec/*.schema.json
        CI->>CI: git diff --exit-code（spec 未重生成则失败）
        CI->>Pnpm: pnpm typecheck
        CI->>Pnpm: pnpm validate:fixtures
        CI->>Pnpm: pnpm test:parser
    end
    CI-->>GH: 状态上报（成功/失败）
```

**图表来源**
- [.github/workflows/ci.yml:1-162](file://.github/workflows/ci.yml#L1-L162)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)

## 详细组件分析

### 组件 A：Schema 生成与消费链

```mermaid
flowchart TD
    Start(["开始"]) --> ReadSchemas["读取 schemas/index.ts<br/>manifestSchema + SCHEMAS_BY_KEY"]
    ReadSchemas --> BuildEntries["拼接 entries<br/>['manifest', manifestSchema] + Object.entries(SCHEMAS_BY_KEY)"]
    BuildEntries --> Loop{"逐项处理"}
    Loop -->|有| ToJsonSchema["z.toJSONSchema(schema, {<br/>target:'draft-7', io:'input'})"]
    ToJsonSchema --> WriteFile["写入 spec/&lt;key&gt;.schema.json<br/>JSON.stringify + 换行"]
    WriteFile --> ConsoleLog["控制台输出 wrote ./spec/&lt;key&gt;.schema.json"]
    ConsoleLog --> Loop
    Loop -->|无| Summary["打印 Generated N JSON Schema files in spec/"]
    Summary --> End(["结束"])
```

**图表来源**
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)

关键点拆解：

- `target: 'draft-7'` 是为了对接非 JS 生态（Python `jsonschema`、Rust `jsonschema` crate、Pydantic 等）。
- `io: 'input'` 排除了 output 路径上的 `default` 值，使 wire 契约的校验入口保持稳定，避免消费者被迫关心内部默认值。
- `mkdirSync(specDir, { recursive: true })` 保证 `spec/` 目录不存在时可自创建；但 `git diff --exit-code` 会检测到新增文件，因此这类"首次生成"仍需纳入提交。

**章节来源**
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [schemas/index.ts:1-10](file://schemas/index.ts#L1-L10)

### 组件 B：三处版本同步检查

```mermaid
flowchart TD
    Start(["开始"]) --> ReadPkg["解析 package.json → pkgVersion"]
    ReadPkg --> CheckPkg{"pkgVersion 是否存在?"}
    CheckPkg -->|否| ErrPkg["throw Error('package.json: missing version')"]
    CheckPkg -->|是| ReadCargo["read crates/cs2df/Cargo.toml"]
    ReadCargo --> MatchCargo["正则匹配 ^version\\s*=\\s*\"...\"$"]
    MatchCargo --> CheckCargo{"cargoVersion 是否匹配?"}
    CheckCargo -->|否| ErrCargo["throw Error(...missing version)"]
    CheckCargo -->|是| ReadSchemas["read schemas/index.ts"]
    ReadSchemas --> MatchHeader["正则匹配 Canonical Zod Schemas \\(v...\\)"]
    MatchHeader --> CheckHeader{"schemasVersion 是否匹配?"}
    CheckHeader -->|否| ErrHeader["throw Error(...missing header version)"]
    CheckHeader -->|是| BuildDict["构建 versions 字典<br/>与 pkgVersion 比对"]
    BuildDict --> HasMismatch{"是否有不匹配?"}
    HasMismatch -->|是| PrintMismatch["console.error 逐条列出<br/>== / != marker"] --> Exit1["process.exit(1)"]
    HasMismatch -->|否| Success["console.log All release versions match"]
    Exit1 --> End(["结束"])
    Success --> End
```

**图表来源**
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)

与 SemVer vs ZIP contract version 的关系：

- `check:versions` 比较的是 **SemVer 包版本**（`package.json.version` ↔ `crates/cs2df/Cargo.toml.version` ↔ `schemas/index.ts` 头部注释中的 `vX.Y.Z`）。
- ZIP contract version 不参与此比较，它由 schema 内部的 `manifestSchema.schemaVersion` 枚举限定为 `['cs2-demo-format/3.0', 'cs2-demo-format/3.1']`，由 `validate:fixtures` 与运行时解析器共同消费。两者解耦设计意味着：可以在保持 SemVer 不变的前提下扩展 `3.x` 子版本的契约语义（例如新增 optional 字段），前提是保持 schema 兼容性（backward-compatible）。

**章节来源**
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)
- [package.json:1-67](file://package.json#L1-L67)
- [crates/cs2df/Cargo.toml:1-5](file://crates/cs2df/Cargo.toml#L1-L5)
- [schemas/index.ts:117-190](file://schemas/index.ts#L117-L190)

### 组件 C：CI 集成点

CI 的工作流分为三个主要 Job：

1. **`changes`（path filter）**：基于 `dorny/paths-filter` 判断本次变更涉及 `ts` 还是 `rust` 相关路径，后续 Job 通过 `needs.changes.outputs.* == 'true'` 条件化执行，避免不必要的运行。
2. **`contract-typescript`**：完整 TS 契约管道——`pnpm install` → `pnpm format:check` → `pnpm lint` → `pnpm check:versions` → `pnpm gen:schema` → `git diff --exit-code` → `pnpm typecheck` → `pnpm validate:fixtures` → `pnpm test:parser`。
   - 其中的 `git diff --exit-code` 是关键门禁：如果开发者修改了 schema 但未重新生成 `spec/*.schema.json`，提交会被拒绝。
3. **`rust` / `rust-build-matrix`**：`cargo fmt`、`cargo clippy -D warnings`、`cargo test --workspace`，并针对 `aarch64-apple-darwin`、`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu` 三方矩阵编译并进行 smoke test。
4. **`publish-npm`**：仅在 `push` tag `v*.*.*` 或 `workflow_dispatch` 触发，顺序为 `install` → `format:check` → `lint` → `check:versions` → `typecheck` → `validate:fixtures` → `npm publish`。
5. **`release`**：对 tag `v*` 在三平台构建二进制，用 `--version` 与 `validate --strict` 进行冒烟测试，打包为 tar.gz / zip，生成 `SHA256SUMS.txt` 并发布到 GitHub Release。

此外，`dependabot.yml` 负责每周更新 GitHub Actions 的 SHA 引用；`renovate.json` 继承 `github>Starfie1d1272/.github` 组织配置，统一管理第三方包升级。

```mermaid
graph LR
    PR["Pull Request / Push to main"] --> PathFilter["paths-filter"]
    PathFilter --> TSJob["contract-typescript"]
    PathFilter --> RustJob["rust & rust-build-matrix"]
    Tag["v*.*.* push"] --> NpmJob["publish-npm"]
    Tag --> RelJob["release"]

    TSJob --> FmtCheck["format:check"]
    TSJob --> Lint["lint"]
    TSJob --> VerCheck["check:versions"]
    TSJob --> GenSchema["gen:schema"]
    TSJob --> TypeCheck["typecheck"]
    TSJob --> ValidateFixtures["validate:fixtures"]

    NpmJob --> Publish["npm publish"]
    RelJob --> Build["多平台 cargo build --release"]
```

**图表来源**
- [.github/workflows/ci.yml:1-162](file://.github/workflows/ci.yml#L1-L162)
- [.github/workflows/publish-npm.yml:1-52](file://.github/workflows/publish-npm.yml#L1-L52)
- [.github/workflows/release.yml:1-91](file://.github/workflows/release.yml#L1-L91)
- [.github/dependabot.yml:1-8](file://.github/dependabot.yml#L1-L8)
- [renovate.json:1-4](file://renovate.json#L1-L4)

**章节来源**
- [.github/workflows/ci.yml:1-162](file://.github/workflows/ci.yml#L1-L162)
- [.github/workflows/publish-npm.yml:1-52](file://.github/workflows/publish-npm.yml#L1-L52)
- [.github/workflows/release.yml:1-91](file://.github/workflows/release.yml#L1-L91)
- [.github/dependabot.yml:1-8](file://.github/dependabot.yml#L1-L8)
- [renovate.json:1-4](file://renovate.json#L1-L4)

### 组件 D：Schema 类关系图

`schemas/index.ts` 导出了若干原子 schema 与复合 schema，它们之间存在组合复用关系。

```mermaid
classDiagram
    class Manifest {
        +string schemaVersion
        +object exporter
        +object parser
        +object demo
        +string mapName
        +number tickrate
        +string exportedAt
        +object files
    }

    class TeamSummary {
        +enum teamKey
        +nullableString name
        +nonNegInt score
    }

    class Match {
        +string mapName
        +positiveInt tickrate
        +number durationSeconds
        +nullableString serverName
        +string source
        +TeamSummary teamA
        +TeamSummary teamB
    }

    class Vec3 {
        +number x
        +number y
        +number z
    }

    Manifest --> TeamSummary : "files 内含多个文件"
    Match --> TeamSummary : "引用"
    Manifest ..> Vec3 : "部分坐标字段"
```

**图表来源**
- [schemas/index.ts:117-190](file://schemas/index.ts#L117-L190)
- [schemas/index.ts:190-260](file://schemas/index.ts#L190-L260)

这些 schema 最终被聚合进 `SCHEMAS_BY_KEY`，成为生成器与校验器的通用入口。

**章节来源**
- [schemas/index.ts:117-190](file://schemas/index.ts#L117-L190)
- [schemas/index.ts:684-703](file://schemas/index.ts#L684-L703)

## 依赖关系分析

本流水线涉及的依赖可分为三层：**契约定义层**（Zod）、**类型系统层**（TypeScript）、**生产发行层**（Cargo / npm / changesets）。

```mermaid
graph TD
    SubGraph["契约层"]
    Zod["zod（^4.6.7）"]
    Schemas["schemas/index.ts"]

    SubGraph --> Zod
    SubGraph --> Schemas

    SubGraph2["类型与检查层"]
    Tsc["typescript（^7.0.2）"]
    Pre["@types/node"]
    Prettier["prettier（^3.10.1）"]
    Biome["@biomejs/biome（^2.6.9）"]
    TsxCli["tsx（^4.23.15）"]
    TsCfg["tsconfig.json"]

    SubGraph2 --> Tsc
    SubGraph2 --> Prettier
    SubSub2 --> Biome
    SubGraph2 --> TsxCli
    SubGraph2 --> TsCfg

    SubGraph3["版本与发行层"]
    Changesets["@changesets/cli（^3.1.0）"]
    NodeJs["node >=24.0.0"]
    CargoWorkspace["Cargo workspace"]

    SubGraph3 --> Changesets
    SubGraph3 --> NodeJs
    SubGraph3 --> CargoWorkspace

    Schemas --> SubGraph2
    Schemas --> SubGraph3
```

[注：上图展示的是概念性的依赖分组，不逐一对应具体 import 语句]

关键耦合点：

- `zod` 被 `schemas/index.ts`、`scripts/gen-json-schema.ts`、`scripts/validate-fixtures.ts` 共同依赖，且作为 peerDependency（`>=4.6.6 <5`）暴露给上层使用者。
- `tsx` 被所有 `scripts/*.ts` 用作运行时（CI 中 `tsx scripts/xxx.ts`），因此 `package.json` 的 `scripts` 定义与其强绑定。
- `pnpm` 作为包管理器与锁文件（`pnpm-lock.yaml`）在 CI 中以 `pnpm install --frozen-lockfile` 校验，避免依赖漂移。

**章节来源**
- [package.json:1-67](file://package.json#L1-L67)
- [tsconfig.json:1-11](file://tsconfig.json#L1-L11)
- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)

## 性能考量

- **Schema 生成开销极低**：`gen-json-schema.ts` 只做一次 `z.toJSONSchema` 调用 per key，且对象规模很小（约十几个 key），耗时通常在毫秒级，不会对 PR 延迟造成可感知影响。
- **校验阶段成本分布**：`validate:fixtures` 会逐文件 `safeParse`，若 fixture 数量增长需关注 I/O 放大问题，此时可将大 fixture 拆分或使用 `--filter`（如有）限制。
- **CI 并发与取消**：`ci.yml` 设置了 `concurrency.group = ci-${{ github.ref }}` 且 `cancel-in-progress` 在 PR 场景生效，重复提交会自动取消上一次运行，降低排队时间。
- **Path filter 缩小作用域**：通过 `paths-filter` 区分 `ts` 与 `rust` 变更，可减少不必要的全量运行。

## 故障排查指南

下表汇总常见失败场景及其诊断方法：

| 失败现象 | 可能原因 | 诊断命令 | 修复方式 |
| --- | --- | --- | --- |
| `check:versions` 报 Version mismatch | `package.json`、`crates/cs2df/Cargo.toml`、`schemas/index.ts` 头部版本号不一致 | `pnpm check:versions`（本地复现） | 统一三处版本号 |
| `gen:schema` 后 CI 卡在 `generated schema is in sync` | 修改了 schema 但未重新生成 `spec/*.schema.json` | `pnpm gen:schema && git diff --exit-code` | 提交重新生成的 spec |
| `typecheck` 报错 | `schemas/index.ts` 中新增字段未提供类型/或未加入 `SCHEMAS_BY_KEY` | `pnpm typecheck` | 补充导出与注册 |
| `format:check` 失败 | 源码未按 Prettier 规则格式化 | `pnpm format`（写回） | 运行 `pnpm format` 并提交 |
| `lint` 失败 | Biome 规则触发 | `pnpm lint` | 遵循 Biome 提示修正 |
| `validate:fixtures` 失败 | fixture 数据不符合 schema 或 QA 规则（如 roundNumber 不连续） | `pnpm validate:fixtures` | 修复 fixture 数据或确认 schema 语义变更需联动调整 |
| CI 完全无运行 | path filter 未命中任何 ts/rust 规则 | 检查 `changes` job 的 outputs | 在 `ci.yml` 的 filters 中添加受影响路径 |
| dependabot 告警 Actions SHA 过期 | Action 引用仍为旧 SHA | 查看 Dependabot PR | 合并 Dependabot 提交的 SHA 更新 |

**重点诊断链路：schema 未重新生成**

```mermaid
flowchart TD
    ChangeSchema["修改 schemas/index.ts"] --> RunGen["执行 pnpm gen:schema"]
    RunGen --> Diff["git diff --exit-code"]
    Diff --> HasDiff{"spec 有差异?"}
    HasDiff -->|是| Fail["CI 失败 on generated schema is in sync"]
    HasDiff -->|否| Proceed["继续 typecheck / validate:fixtures"]
    Fail --> Fix["提交 spec 重生成结果"]
    Fix --> Proceed
```

**章节来源**
- [.github/workflows/ci.yml:66-90](file://.github/workflows/ci.yml#L66-L90)
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)
- [scripts/validate-fixtures.ts:1-200](file://scripts/validate-fixtures.ts#L1-L200)

## 结论

cs2-demo-format 通过"**一个权威 Schema 源 + 三个版本位强制对齐 + 三道静态检查 + 双轨发布**"的流水线，实现了对 CS2 demo ZIP 契约的稳定演进能力：

- `schemas/index.ts` 是唯一权威；`spec/*.schema.json` 仅为派生产物，禁止手工编辑。
- `check-versions.ts` 以 fail-fast 的方式防止三元版本漂移，避免"包升级而契约语义未对齐"的危险情况。
- `typecheck` / `format:check` / `lint` 共同构成 PR 门禁，将风格与类型错误阻断在合并之前。
- Changesets 提供变更意图的持久化记录，配合 GitHub Actions 在 tag 时完成多平台构建与发布。

建议维护者遵循"**改 schema → 跑 `pnpm gen:schema` → 统一三处版本 → 提交**"这一最小工作流，以保持流水线持续通畅。

## 附录：执行命令速查

| 用途 | 命令 |
| --- | --- |
| 生成 JSON Schema | `pnpm gen:schema` |
| 检查版本一致性 | `pnpm check:versions` |
| TypeScript 类型检查 | `pnpm typecheck` |
| Prettier 格式化 | `pnpm format` |
| Prettier 只读校验 | `pnpm format:check` |
| Biome 代码检查 | `pnpm lint` |
| 校验 fixtures | `pnpm validate:fixtures` |
| 解析器测试 | `pnpm test:parser` |
| 创建变更集 | `npx changeset add` |
| 本地安装依赖（带锁定） | `pnpm install --frozen-lockfile` |

**章节来源**
- [package.json:20-32](file://package.json#L20-L32)
- [scripts/gen-json-schema.ts:1-37](file://scripts/gen-json-schema.ts#L1-L37)
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)