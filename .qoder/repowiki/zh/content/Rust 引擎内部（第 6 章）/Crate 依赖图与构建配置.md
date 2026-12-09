# Crate 依赖图与构建配置

<cite>
**本文档引用的文件**
- [Cargo.toml](file://Cargo.toml)
- [Cargo.lock](file://Cargo.lock)
- [rust-toolchain.toml](file://rust-toolchain.toml)
- [crates/cs2df/Cargo.toml](file://crates/cs2df/Cargo.toml)
- [crates/cs2df/src/main.rs](file://crates/cs2df/src/main.rs)
- [crates/cs2df/src/lib.rs](file://crates/cs2df/src/lib.rs)
- [crates/demoparser/Cargo.toml](file://crates/demoparser/Cargo.toml)
- [crates/demoparser/src/lib.rs](file://crates/demoparser/src/lib.rs)
- [crates/csgoproto/Cargo.toml](file://crates/csgoproto/Cargo.toml)
- [crates/csgoproto/src/protobuf.rs](file://crates/csgoproto/src/protobuf.rs)
- [scripts/check-versions.ts](file://scripts/check-versions.ts)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [版本同步机制（第 7 章）](#版本同步机制第-7-章)
8. [性能相关 Profile](#性能相关-profile)
9. [命令行入口与 clap derive](#命令行入口与-clap-derive)
10. [编译命令示例](#编译命令示例)
11. [故障排查指南](#故障排查指南)
12. [结论](#结论)

## 简介

本仓库是一个面向 Counter-Strike 2 比赛回放（`.dem`）的 Rust + TypeScript 混合工程。Rust 侧采用 Cargo workspace 组织三个 crate：`cs2df`（CLI 可执行程序）、`parser`（内部解析库，对外发布为 `parser` crate）、`csgoproto`（Protobuf 数据模型库）。TypeScript 侧通过 `scripts/check-versions.ts` 校验版本号一致性。

本文档聚焦于 **Cargo workspace、crate 元数据字段语义、内部 crate 引用方式、外部依赖用途清单、profile 优化项以及 `check-versions.ts` 的版本校验流程**，帮助本地开发者正确编译 cs2df / demoparser / csgoproto 三个 crate。

## 项目结构

顶层 `Cargo.toml` 声明了 workspace 与 resolver、成员包列表，并在其中直接定义了 profile 覆盖。三个 crate 均位于 `crates/` 目录下，每个 crate 自含一个独立的 `Cargo.toml`。

```mermaid
graph TB
    WS["Cargo workspace<br/>resolver = 2"]
    CPROTO["csgoproto v0.1.5<br/>[lib] crate-type = lib"]
    PARSER["parser v0.42.2<br/>默认 [lib]"]
    CS2DF["cs2df v5.0.2<br/>[[bin]] cs2df"]

    WS --> CPROTO
    WS --> PARSER
    WS --> CS2DF

    PARSER --> CPROTO
    CS2DF --> PARSER
```

**图示来源**
- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)
- [crates/csgoproto/Cargo.toml:1-15](file://crates/csgoproto/Cargo.toml#L1-L15)
- [crates/demoparser/Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)

workspace 中 `members` 的顺序为 `crates/csgoproto` → `crates/demoparser` → `crates/cs2df`。Cargo 会按该顺序初始化 workspace graph，因此 `csgoproto` 最先被解析，`parser` 次之，`cs2df` 最后。间接依赖关系为：`cs2df` 依赖 `parser`，`parser` 依赖 `csgoproto`。

**章节来源**
- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)

## 核心组件

| crate | `name` | `version` | `edition` | `license` | 暴露类型 |
| --- | --- | --- | --- | --- | --- |
| `csgoproto` | `csgoproto` | `0.1.5` | `2021` | `MIT` | `[lib] crate-type = ["lib"]` |
| `parser` | `parser` | `0.42.2` | `2021` | `MIT` | 默认 `[lib]` |
| `cs2df` | `cs2df` | `5.0.2` | `2021` | `MIT` | `[[bin]] name = "cs2df"` |

- `name`：包在 registry 与工作空间中的唯一标识；`parser` crate 对外发布的名称即为 `parser`。
- `version`：语义化版本号，参与发布与 `scripts/check-versions.ts` 的一致性校验。
- `edition`：Rust edition 2021，统一使用现代语法与特性。
- `license`：三者均为 `MIT`。

`parser` crate 未显式写 `[lib]` 段，因此沿用 Cargo 的约定：`src/lib.rs` 作为库入口，`pub mod first_pass` / `second_pass` / `parse_demo` / `maps` 等子模块对外可见；`entity_handle` 以私有 `mod` 声明。  
`csgoproto` 显式声明 `crate-type = ["lib"]`，强制只产出静态库（不产生命周期分析等二进制制品），便于其他 crate 通过 `path =` 依赖引用。

**章节来源**
- [crates/csgoproto/Cargo.toml:1-15](file://crates/csgoproto/Cargo.toml#L1-L15)
- [crates/demoparser/Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/demoparser/src/lib.rs:1-5](file://crates/demoparser/src/lib.rs#L1-L5)
- [crates/cs2df/src/lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)

## 架构总览

下图展示了三个 crate 之间的依赖方向：`cs2df` 是最上层二进制目标，向下调用 `parser` 的导出与验证逻辑；`parser` 再复用 `csgoproto` 中由 prost 生成的 Protobuf 消息类型。

```mermaid
graph LR
    subgraph "二进制"
        BIN["cs2df/bin\nmain.rs"]
    end

    subgraph "库层"
        LIB["cs2df/lib.rs\nbatch / package / validate / parse ..."]
        PAR["parser/lib.rs\nfirst_pass / second_pass / parse_demo"]
        PROTO["csgoproto/lib.rs\nprotobuf.rs maps.rs"]
    end

    CLAP["clap(derive)"]
    JSON["serde / serde_json / jsonschema"]
    IO["memmap2 / zip / flate2"]
    PARSE["rayon / ahash / hex / sha2 / chrono"]

    BIN --> LIB
    BIN --> CLAP
    LIB --> JSON
    LIB --> IO
    LIB --> PARSE
    LIB --> PAR
    PAR --> PROTO
```

**图示来源**
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/demoparser/Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)
- [crates/csgoproto/Cargo.toml:1-15](file://crates/csgoproto/Cargo.toml#L1-L15)

## 详细组件分析

### cs2df crate（CLI 二进制）

`cs2df/Cargo.toml` 同时声明了包元数据与 `[[bin]]` 目标：

- `name = "cs2df"`：工作空间内的包名。
- `version = "5.0.2"`：发布版本，被 `check-versions.ts` 读取。
- `edition = "2021"`。
- `license = "MIT"`。
- `[[bin]] name = "cs2df"; path = "src/main.rs"`：把 `src/main.rs` 编译为名为 `cs2df` 的可执行文件，输出到 `target/release/cs2df`。

`src/main.rs` 以 `#[derive(Parser)]` 定义 `Cli` 结构体，并使用 `#[command(name = "cs2df", version, about = "...")]` 生成 CLI 帮助；`Commands` 枚举通过 `Subcommand` 派生出 `Export` / `ExportBatch` / `Validate` 子命令。`main()` 函数调用 `Cli::parse()` 后进入匹配分支。

`src/lib.rs` 则通过 `pub mod batch; pub mod enums; pub mod events; pub mod merge; pub mod package; pub mod parse; pub mod rounds; pub mod streams; pub mod validate;` 将业务模块对外暴露。

**章节来源**
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/cs2df/src/main.rs:1-40](file://crates/cs2df/src/main.rs#L1-L40)
- [crates/cs2df/src/lib.rs:1-9](file://crates/cs2df/src/lib.rs#L1-L9)

### parser crate（内部解析库）

`parser` crate 是解析核心，`name = "parser"`、`version = "0.42.2"`。它没有 `[[bin]]` 段，因此只产出库制品。其公开 API 集中在 `src/lib.rs` 的 `pub mod` 列表中，具体实现分布在 `first_pass/` 与 `second_pass/` 两个阶段。

外部依赖包括 prost（Protobuf 编解码）、snap（压缩）、ahash（哈希表）、regex / phf / itertools / lazy_static（模式匹配与常量集合）、bit_reverse（位翻转）、memmap2（mmap I/O）、serde（序列化）、libc（系统调用）、rayon（并行）、proc-macro2（宏操作）、rand、bytes 以及自身依赖的 `csgoproto`。

**章节来源**
- [crates/demoparser/Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)
- [crates/demoparser/src/lib.rs:1-5](file://crates/demoparser/src/lib.rs#L1-L5)

### csgoproto crate（Protobuf 模型库）

`csgoproto` crate 声明 `name = "csgoproto"`、`version = "0.1.5"`、`authors = ["Laiho"]`、`edition = "2021"`、`license = "MIT"`，并通过 `[lib] crate-type = ["lib"]` 显式限定产物为库。依赖 prost、phf（带 macros）、strum（带 derive）、winnow（带 simd）用于解析和生成 Protobuf 消息结构。

`src/protobuf.rs` 由 `prost-build` 生成，注释第一行即 `// This file is @generated by prost-build.`，其中包含大量 `#[derive(Clone, PartialEq, ::prost::Message)]` 的结构体与 `#[prost(...)]` 字段注解，供上层在 `first_pass` / `second_pass` 中反序列化网络消息。

**章节来源**
- [crates/csgoproto/Cargo.toml:1-15](file://crates/csgoproto/Cargo.toml#L1-L15)
- [crates/csgoproto/src/protobuf.rs:1-40](file://crates/csgoproto/src/protobuf.rs#L1-L40)

## 依赖关系分析

### 直接依赖与传递关系

```mermaid
graph TD
    CS2DF["cs2df"]
    PARSER["parser"]
    CPROTO["csgoproto"]

    CS2DF -->|"path ../demoparser"| PARSER
    CS2DF --> clap
    CS2DF --> serde
    CS2DF --> serde_json
    CS2DF --> memmap2
    CS2DF --> rayon
    CS2DF --> sha2
    CS2DF --> hex
    CS2DF --> chrono
    CS2DF --> zip
    CS2DF --> flate2
    CS2DF --> jsonschema
    CS2DF --> anyhow
    CS2DF --> ahash
    CS2DF --> tempfile

    PARSER -->|"path ../csgoproto"| CPROTO
    PARSER --> prost
    PARSER --> snap
    PARSER --> regex
    PARSER --> phf
    PARSER --> itertools
    PARSER --> lazy_static
    PARSER --> bit_reverse
    PARSER --> memmap2
    PARSER --> libc
    PARSER --> rayon
    PARSER --> proc-macro2
    PARSER --> rand
    PARSER --> bytes

    CPROTO --> prost
    CPROTO --> phf
    CPROTO --> strum
    CPROTO --> winnow
```

**图示来源**
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/demoparser/Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)
- [crates/csgoproto/Cargo.toml:1-15](file://crates/csgoproto/Cargo.toml#L1-L15)

### 内部 crate 引用方式

- `cs2df` 通过 `parser = { path = "../demoparser" }` 引用 `parser`。
- `parser` 通过 `csgoproto = { path = "../csgoproto" }` 引用 `csgoproto`。

`path =` 形式的依赖表示使用本地路径而非 crates.io 版本，workspace 内解析时会走 worktree，不参与远程版本解析。

### 外部依赖用途清单

| 依赖 | 用途简述 |
| --- | --- |
| `clap`（带 `derive`） | 定义 `Cli` / `Commands` 参数与子命令 |
| `serde`（带 `derive`） | JSON 序列/反序列化派生 |
| `serde_json` | JSON 编解码 |
| `jsonschema` | 校验 v3 ZIP 包输出是否符合 schema |
| `anyhow` | 统一错误传播 |
| `memmap2` | 零拷贝 m map 大回放文件 |
| `zip` | ZIP 归档打包 |
| `flate2` | DEFLATE 压缩实现 |
| `rayon` | 多线程并行处理（批导出、解析阶段） |
| `sha2` / `hex` | 摘要与十六进制编码 |
| `chrono` | 时间戳与日期格式化 |
| `tempfile` | 临时文件处理 |
| `ahash` | 高性能哈希表 |
| `prost` | Protobuf 消息定义与编解码 |
| `snap` | 快速压缩/解压 |
| `regex` / `phf` | 正则匹配与编译期哈希映射 |
| `itertools` | 迭代器组合工具 |
| `lazy_static` | 延迟全局初始化 |
| `bit_reverse` | 位序反转（网络协议字节序） |
| `memmap2` | 内存映射 I/O |
| `libc` | 底层系统接口 |
| `rayon` | 并行计算 |
| `proc-macro2` | 派生宏操作 |
| `rand` | 随机数 |
| `bytes` | 零拷贝字节缓冲 |
| `strum`（带 `derive`） | enum 字符串转换 |
| `winnow`（带 `simd`） | 高性能词法/语法解析 |

**章节来源**
- [crates/cs2df/Cargo.toml:9-26](file://crates/cs2df/Cargo.toml#L9-L26)
- [crates/demoparser/Cargo.toml:8-25](file://crates/demoparser/Cargo.toml#L8-L25)
- [crates/csgoproto/Cargo.toml:11-15](file://crates/csgoproto/Cargo.toml#L11-L15)

## 版本同步机制（第 7 章）

`scripts/check-versions.ts` 负责校验三个位置的版本号是否一致：

1. `package.json` 的 `version` 字段。
2. `crates/cs2df/Cargo.toml` 的 `version` 字段（通过正则 `^version\s*=\s*"([^"]+)"` 匹配，要求位于文件首行附近）。
3. `schemas/index.ts` 中的头部注释 `Canonical Zod Schemas (vX.Y.Z)`。

脚本依次读取三份文件并解析出版本号，若任一处与 `package.json` 不一致，则打印每行的 `==` 或 `!=` 标记并以非零退出码结束；全部一致时输出 `All release versions match: <version>`。

```mermaid
flowchart TD
    Start(["pnpm check:versions"]) --> ReadPkg["读取 package.json.version"]
    ReadPkg --> PkgOk{"存在?"}
    PkgOk -->|否| ErrPkg["抛出 missing version"]
    PkgOk -->|是| ReadCargo["读取 crates/cs2df/Cargo.toml"]
    ReadCargo --> MatchVer["正则匹配 version 字段"]
    MatchVer --> CargoOk{"匹配成功?"}
    CargoOk -->|否| ErrCargo["抛出 missing version"]
    CargoOk -->|是| ReadSchemas["读取 schemas/index.ts"]
    ReadSchemas --> MatchSchema["匹配 'vX.Y.Z' 头"]
    MatchSchema --> SchemaOk{"匹配成功?"}
    SchemaOk -->|否| ErrSchema["抛出 missing header version"]
    SchemaOk -->|是| Compare["比较三处版本号是否等于 package.json"]
    Compare --> Mismatch{"存在差异?"}
    Mismatch -->|是| PrintDiff["打印每行 == / != 差异"]
    PrintDiff --> ExitFail["process.exit(1)"]
    Mismatch -->|否| PrintOK["输出 All release versions match"]
    ErrPkg --> End
    ErrCargo --> End
    ErrSchema --> End
    ExitFail --> End
    PrintOK --> End(["完成"])
```

**图示来源**
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)

**章节来源**
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)

## 性能相关 Profile

顶层 `Cargo.toml` 中的 profile 覆盖项：

- `[profile.dev.package.parser] overflow-checks = false`：仅在 `dev` 构建下对 `parser` crate 关闭整型溢出检查。这针对解析 hot path，可在调试构建中减少无符号整型的边界检查开销，提高解析速度。该规则仅作用于 `parser` crate，不会波及 `csgoproto` 与 `cs2df`。
- `[profile.release] debug = false`：release 构建不包含 debug symbol，减小二进制体积并避免泄露信息。
- `[profile.release] lto = "thin"`：启用薄 LTO（链接时优化），跨 crate 进行单函数级内联与死代码消除。

`thin` LTO 与 `full` 的区别在于：`thin` 使用 LLVM IR 级别的简化优化，编译时长远低于 `full`，但能显著缩小二进制体积并提升运行期性能；`debug = false` 进一步去除调试信息。二者共同作用时，release 二进制的体积更小、加载更快，适合在生产环境中分发 cs2df。

**章节来源**
- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)

## 命令行入口与 clap derive

`cs2df` 的二进制入口由 `[[bin]] name = "cs2df" path = "src/main.rs"` 指定。`src/main.rs` 中：

- `#[derive(Parser)]` 应用于 `struct Cli`，使 `cli-parser`/`clap` 自动生成参数解析逻辑。
- `#[command(name = "cs2df", version, about = "cs2-demo-format v3 exporter & validator")]`：`name` 指定命令名，`version` 自动从 `Cargo.toml` 的 `package.version` 注入版本号（与 `check-versions.ts` 的 `Cargo.toml` 位置相呼应），`about` 显示简短说明。
- `Commands` 枚举使用 `#[derive(Subcommand)]`，派生出 `Export`、`ExportBatch`、`Validate` 三个子命令；各子命令字段通过 `#[arg(...)]` 标注，例如 `--output`、`--sample-rate`、`--workers`、`--strict`、`--compress-level`。
- `fn main() -> ExitCode`：调用 `Cli::parse()` 后进入 `match cli.command`，根据子命令执行业务分支；非法输入（如 demo 不存在、`--sample-rate < 1`、`--compress-level > 9`）会以 `ExitCode::from(1)` 退出。

```mermaid
sequenceDiagram
    participant User as "终端用户"
    participant Main as "main.rs"
    participant Clap as "clap derive"
    participant Lib as "cs2df lib.rs"
    participant Parser as "parser crate"
    participant Proto as "csgoproto"

    User->>Main: cargo run -- cs2df export demo.dem
    Main->>Clap: Cli::parse()
    Clap-->>Main: Cli { command: Commands::Export }
    Main->>Lib: export_demo_merged_to_file(...)
    Lib->>Parser: 解析 demo 帧/实体
    Parser->>Proto: 使用 Protobuf 消息类型
    Parser-->>Lib: 解析结果
    Lib-->>Main: Ok((bytes, _))
    Main-->>User: 写入 .zip 并打印耗时
```

**图示来源**
- [crates/cs2df/Cargo.toml:8-11](file://crates/cs2df/Cargo.toml#L8-L11)
- [crates/cs2df/src/main.rs:1-40](file://crates/cs2df/src/main.rs#L1-L40)

**章节来源**
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/cs2df/src/main.rs:1-40](file://crates/cs2df/src/main.rs#L1-L40)

## 编译命令示例

以下为常用构建命令：

- 构建 Release 版本的 cs2df 二进制：

```bash
cargo build --release -p cs2df
```

该命令只构建 `cs2df` 及其依赖，workspace 的 `resolver = "2"` 使依赖图在新版解析器下构建，`-[profile.release]` 中的 `debug = false` 与 `lto = "thin"` 生效，最终产物位于 `target/release/cs2df`。

- 测试 parser crate：

```bash
cargo test -p parser
```

由于 `parser` crate 未声明 `[[bin]]`，该命令只会编译其库目标与测试用例，不会触发二进制构建。

- 仅构建 parser：

```bash
cargo build -p parser
```

- 仅构建 csgoproto：

```bash
cargo build -p csgoproto
```

- 全量构建 workspace：

```bash
cargo build --release
```

`Cargo.lock` 由 Cargo 自动生成，记录三方依赖的确切版本与 checksum，保证复现性。

**章节来源**
- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [crates/demoparser/Cargo.toml:1-25](file://crates/demoparser/Cargo.toml#L1-L25)

## 故障排查指南

- **版本不一致导致 `pnpm check:versions` 失败**：确保 `package.json`、`crates/cs2df/Cargo.toml`、`schemas/index.ts` 三处版本号相同，且 `Cargo.toml` 的 `version` 位于文件开头附近（脚本用 `^version` 锚定首行附近的匹配）。
- **cargo build 找不到 `parser` / `csgoproto`**：确认工作区根 `Cargo.toml` 的 `members` 列表中包含对应路径；内部 crate 必须通过 `path =` 引用，不能写成 crates.io 名称形式。
- **Release 构建过慢**：`lto = "thin"` 已比 `full` 快得多；如开发时不需要，可临时注释掉该行以缩短编译时间。
- **调试构建解析偏慢**：`[profile.dev.package.parser] overflow-checks = false` 已在 dev 下关闭 `parser` 的溢出检查；若需恢复检查，移除该行即可。
- **clap 版本字段为空**：`#[command(version)]` 会读取 `package.version`；若 `Cargo.toml` 缺少 `version`，会导致 `cargo build` 报错。
- **csgoproto 无法作为库被引用**：该 crate 已声明 `crate-type = ["lib"]`，若报错请确认未误删 `[lib]` 段。

**章节来源**
- [Cargo.toml:1-15](file://Cargo.toml#L1-L15)
- [crates/csgoproto/Cargo.toml:1-15](file://crates/csgoproto/Cargo.toml#L1-L15)
- [crates/cs2df/Cargo.toml:1-26](file://crates/cs2df/Cargo.toml#L1-L26)
- [scripts/check-versions.ts:1-49](file://scripts/check-versions.ts#L1-L49)

## 结论

本 workspace 以 `resolver = "2"` 统一构建解析器，三个 crate 通过 `path =` 形成清晰的单向依赖链 `cs2df → parser → csgoproto`。所有 crate 统一使用 `edition = 2021` 与 `MIT` 许可。发布前通过 `scripts/check-versions.ts` 校验 `package.json`、`crates/cs2df/Cargo.toml`、`schemas/index.ts` 三处版本号一致。性能方面，`dev` 下关闭 `parser` 的整型溢出检查，release 下关闭 debug 符号并启用 thin LTO，有效平衡编译时长与二进制体积。配合 `clap` derive 的 CLI 入口，开发者只需 `cargo build --release -p cs2df` 即可获得可用的 `cs2df` 命令行工具。