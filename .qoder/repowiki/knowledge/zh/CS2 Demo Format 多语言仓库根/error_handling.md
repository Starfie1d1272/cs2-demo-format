## 1. 整体方法

仓库采用**分层、双语言**的错误处理方式：

- Rust 侧（`crates/demoparser` + `crates/cs2df`）：使用标准库 `Result<T, E>` + 自研 enum 错误类型 `DemoParserError`，通过 `?` 运算符逐层向上冒泡，不在 I/O / 解析边界进行特殊中间层包装。
- TypeScript 侧（`scripts/*.ts` + `schemas/`）：基于 **Zod** 对 v3 ZIP 包内的 JSON 文件做 schema 校验；脚本内部用 try/catch 汇总 QA 级别错误并输出计数。
- CLI 工具以 `std::process::ExitCode` 表达退出码（成功=0、失败=1），配合 `eprintln!("ERROR: ...")` 打印原因。

## 2. 关键文件与包

| 位置 | 作用 |
| --- | --- |
| `crates/demoparser/src/first_pass/read_bits.rs` | 定义枚举 `DemoParserError` 及其 `Display`/`Error` 实现 |
| `crates/demoparser/src/parse_demo.rs` | 顶层 `Parser::parse_demo` 返回 `Result<DemoOutput, DemoParserError>`，串联 first_pass / second_pass |
| `crates/cs2df/src/main.rs` | CLI 入口，`Commands` + `main() -> ExitCode`，统一 `Err(e) => eprintln!("ERROR: {e:#}")`
| `crates/cs2df/src/package.rs`、`cs2df/src/parse.rs`、`batch.rs`、`streams.rs` | 导出流程中传播 `DemoParserError` / 其他 `io::Result`、`ZipError` 等
| `crates/cs2df/src/validate.rs` | 调用 zod-schema 生成物做校验，返回结构化结果
| `scripts/validate-fixtures.ts` | 基于 Zod `z.object({...})` + `.safeParse()` 做字段校验，统计 `qaErrors` 计数并 `console.error` 报告 |
| `scripts/check-versions.ts`、`scripts/test-parser.ts`、`scripts/diff-v3-zip.ts` | 构建期脚本用 `throw new Error(...)` + `.catch(err)` 结束进程 |

## 3. 架构约定

### 3.1 统一的 `DemoParserError` 分类

`DemoParserError`（`read_bits.rs`）是一个扁平 enum，按语义分组列举所有解析异常点，覆盖：

- I/O：`FileNotFound(String)`、`OutOfBytesError`、`FailedByteRead(String)`、`DecompressionFailure(String)`、`VoiceDataWriteError(String)`
- 格式损坏：`MalformedMessage`、`UnknownDemoCmd(i32)`、`MalformedVoicePacket`、`VectorResizeFailure`、`ImpossibleCmd`
- 协议表缺失：`StringTableNotFound`、`NoSendTableMessage`、`EventListFallbackNotFound(String)`、`GameEventListNotSet`
- 实体 / 属性映射：`ClassNotFound`、`EntityNotFound`、`UnknownPropName(String)`、`PropTypeNotFound(String)`、`UnknownPawnPrefix(String)`、`UnknownEntityHandle(String)`、`ClsIdOutOfBounds`
- 游戏事件 / 数据：`GameEventUnknownId(String)`、`UnknownGameEventVariant(String)`、`GameEventListNotSet`、`UserIdNotFound`、`NoEvents`
- 路径操作与命令：`UnknownPathOP`、`IllegalPathOp`、`ClssMapperNotFoundFirstPass`、`FieldNoDecoder`

该 enum 实现了 `std::error::Error` 和 `fmt::Display`，但 `Display` 直接 `write!(f, "{:?}")` —— **不添加人类可读前缀**，格式化依赖上游（如 `main.rs` 的 `{e:#}`）来提供详细上下文。

### 3.2 无 `panic!` 的数据面策略

在 `crates/demoparser/src` 下搜索 `panic!` 为零。解析过程中遇到的异常一律转为 `DemoParserError`，例如：

- `Bitreader::refill_tail`：越界时以零填充缓存而非 panic
- `read_varint`：到达切片末尾返回 `Err(OutOfBytesError)`
- `read_n_bytes_mut`：读取请求超出剩余位宽返回 `Err(FailedByteRead(msg))`
- `second_pass_multi_threaded`：收集每个分片的 `Result`，遇到 `Err(e)` 立即 `return Err(e)` 中断聚合

### 3.3 `unwrap` / `expect` 的分布

`unwrap()` 只出现在「业务逻辑断言」场景（数组非空、向量有元素），例如 `cs2df/src/streams.rs`、`parse.rs`、`merge.rs` 中对 `last()`、`pop()` 的调用。**没有将 `panic` 作为可恢复错误的常规手段**。CLI 入口也不存在 `unwrap`，参数校验全部走显式分支加 `ExitCode::from(1)`。

### 3.4 CLI 退出码约定

`main.rs` 的 `main() -> ExitCode` 模式：

- 缺少 demo 文件 → `eprintln!("ERROR: demo not found: ...")` + `ExitCode::from(1)`
- `--sample-rate < 1`、`--compress-level > 9`、不是目录等参数违例同理
- 正常成功返回 `ExitCode::SUCCESS`
- 任何导出 `Err(e)` → `eprintln!("ERROR: {e:#}")` + `ExitCode::from(1)`

批量导出 `ExportBatch` 通过 `fail_fast` 选项控制是否遇到首个失败即中止。

### 3.5 TS 侧 Zod 校验

`scripts/validate-fixtures.ts` 以 `z.object({...})` 定义契约，使用 `.safeParse()` 捕获错误并用 `reportZodError(filename, issues)` 统一报告；同时累计自定义 QA 检查（轮次连续、玩家索引范围、帧列长度一致性等），最后汇总 `qaErrors` 数量并在顶部 `try/catch` 中通过 `console.error` 输出。版本检查脚本 `check-versions.ts` 则直接用 `throw new Error(...)` 让 CI 失败。

## 4. 观察到的约束（描述性）

1. **Rust 数据面禁止 panic**：demoparser 源码不含 `panic!`，解析异常全部通过 `DemoParserError` 表达（依据 `crates/demoparser/src` 全文搜索结果）。
2. **Demoparser 对外 API 返回 `Result<T, DemoParserError>`**：`parse_demo`、各 parser 的 `start()`、`create_output()` 均如此，调用方必须匹配或冒泡（依据 `parse_demo.rs`、`parser_settings.rs` 等方法签名）。
3. **CLI 始终通过 `ExitCode` + `eprintln!` 暴露错误**：无返回码忽略分支（依据 `main.rs` 的每一个 subcommand 分支）。
4. **TS 构建脚本统一用 `new Error(...)` 并以 `.catch` 收尾**：`test-parser.ts`、`diff-v3-zip.ts` 的 `main().catch((err) => {...})` 模式（依据对应文件末尾）。
5. **Schema 校验走 Zod safe-parse + 计数汇总**：`validate-fixtures.ts` 不靠抛错中断，而是累加 `qaErrors`（依据第 48–129 行）。
6. **`DemoParserError::Display` 不做美化**：仅透 `Debug` 显示，详情由调用方追加（依据 `read_bits.rs` 的 `impl fmt::Display`）。
7. **no_std 友好程度有限**：使用了 `std` 的全部 `Error`/`Debug`/`fmt`，并未实现 `core::error::Error`。