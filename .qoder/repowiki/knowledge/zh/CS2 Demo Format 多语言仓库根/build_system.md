## 总体方案

本项目采用 **Rust (Cargo) + TypeScript (pnpm)** 双语言栈，顶层通过 `Cargo.toml` `[workspace]` 与 pnpm workspace 统一管理两个子系统：
- **Rust 子模块**位于 `crates/`（`csgoproto`、`demoparser`、`cs2df`），由 Cargo workspace 编排。
- **TypeScript 子模块**位于 `schemas/`、`parser/`、`scripts/`，由 `package.json` 脚本与 pnpm workspace 管理。

## 关键文件与角色

| 文件 | 作用 |
| --- | --- |
| `Cargo.toml` | Rust workspace 定义，resolver=2，成员 `crates/csgoproto`、`crates/demoparser`、`crates/cs2df`；release profile 开启 `lto = "thin"`、`debug = false`；对 `parser` crate 的 dev package 关闭 overflow-checks 以加速测试 |
| `rust-toolchain.toml` | 锁定工具链版本 `1.100.1`，并预装 `rustfmt`、`clippy` 组件 |
| `pnpm-workspace.yaml` | pnpm workspace 配置：启用 `esbuild: true`、`trustPolicy: no-downgrade`、`blockExoticSubdeps: true`、`verifyDepsBeforeRun: error`，约束依赖来源可信且不会被降级 |
| `package.json` | 项目元数据、Node 引擎要求 (`>=24.0.0`，devEngines `node 26.x`)、`devDependencies`（biome、changesets、prettier、tsx、zod、typescript）以及全部 `scripts` |
| `.github/workflows/ci.yml` | PR/Push 到 main 的 CI 流水线（含 dorny/paths-filter 做 TS/Rust 增量触发） |
| `.github/workflows/release.yml` | tag 推送时构建多平台二进制并发布 GitHub Release |
| `.github/workflows/publish-npm.yml` | tag 推送时执行完整校验链并以 `npm publish` 发布 npm 包 |

## 构建约定与流水线

### Rust 侧
- 使用 `cargo build --release -p cs2df` 构建 CLI 二进制 `cs2df`。
- 格式化检查：`cargo fmt -p cs2df --check`。
- Lint：`cargo clippy -p cs2df --all-targets --no-deps -- -D warnings`（warnings 即错误）。
- 测试：`cargo test --workspace` 跑全部 crate。
- 跨平台构建矩阵（仅 push main 分支）：
  - `macos-latest` → `aarch64-apple-darwin`
  - `windows-latest` → `x86_64-pc-windows-msvc` (`.exe`)
  - `ubuntu-22.04` → `x86_64-unknown-linux-gnu`
  每个 target 构建后会执行 smoke test：`./target/<target>/release/cs2df --version` 并用 `fixtures/v3-mid/*.json` 打包为 zip 后运行 `validate ... --strict`。

### TypeScript 侧
- 脚本统一通过 `tsx` 运行：
  - `pnpm typecheck` → `tsc --noEmit`
  - `pnpm check:versions` → `scripts/check-versions.ts`
  - `pnpm gen:schema` → `scripts/gen-json-schema.ts`（生成 `spec/*.schema.json`）
  - `pnpm validate:fixtures` → `scripts/validate-fixtures.ts`
  - `pnpm test:parser` → `scripts/test-parser.ts`
  - `pnpm format` / `pnpm format:check` → prettier
  - `pnpm lint` → `@biomejs/biome lint parser schemas scripts`
- 新增 `gen:schema` 步骤会执行 `git diff --exit-code`，用于保证生成的 JSON Schema 与源码保持同步。CI 中的 `contract-typescript` job 按此顺序依次运行 format→lint→check:versions→gen:schema→typecheck→validate:fixtures→test:parser。

### 依赖与版本治理
- Rust 锁文件 `Cargo.lock` 随仓库提交，工作区构建时使用 `cargo install`/`cargo build` 直接取之。
- pnpm 使用 `pnpm-lock.yaml` + `packageManager: pnpm@12.25.1`，CI 中使用 `pnpm install --frozen-lockfile` 严格冻结依赖。
- Node 版本通过 `.node-version` 文件驱动（`setup-node with node-version-file`）。
- Changesets（`.changeset/`）负责变更日志与版本增量策略；`@changesets/cli` 是 `devDependency`。

### 发布流程
- **NPM 包发布**（`publish-npm.yml`）：匹配 `v*.*.*` tag，完整执行 format→lint→check:versions→typecheck→validate:fixtures，再 `npm publish`。
- **GitHub Release 发布**（`release.yml`）：匹配 `v*` tag，三平台矩阵构建 `cs2df` 二进制，smoke test 通过后按 target 打成 `cs2df-v<VERSION>-<target>.tar.gz`（Unix）或 `.zip`（Windows）作为 artifact 上传；最后收集所有 artifact、生成 `SHA256SUMS.txt` 并通过 `gh release create` 发布 release 并自动生成 notes。

## 约束与规则

1. **工具链锁定**：`rust-toolchain.toml` 指定 `channel = "1.100.1"` 且 CI 中显式传入相同 toolchain，确保编译一致性。（来源：`rust-toolchain.toml`、`ci.yml`、`release.yml`）
2. **依赖锁文件冻结**：`pnpm install --frozen-lockfile` 在 CI 与 publish 流水线中强制使用锁定依赖。（来源：`ci.yml`、`publish-npm.yml`）
3. **Workspace 结构约束**：新 crate 必须在 `Cargo.toml` workspace members 中注册才会被 cargo 命令发现。（来源：`Cargo.toml`）
4. **Schema 生成必须同步**：TS job 在 `gen:schema` 之后以 `git diff --exit-code` 断言，未提交的 schema 会导致流水线失败。（来源：`ci.yml` 的 `contract-typescripts` job）
5. **Lint 即告警即错**：`clippy` 与 `biome` 均以 `-D warnings` 和 `--diagnostic-level=error` 将警告视为失败条件。（来源：`ci.yml`）
6. **跨平台产物命名**：Release 产物的文件名形式固定为 `cs2df-v<VERSION>-<target>.(tar.gz|zip)`，SHA256 摘要放在 `SHA256SUMS.txt`。（来源：`release.yml`）
7. **Node 运行时要求**：`engines.node >= 24.0.0`，devEngines 要求 `node 26.x`，若不足会自动下载对应版本。（来源：`package.json`）
8. **pnpm 信任策略**：`trustPolicy: no-downgrade`、`blockExoticSubdeps: true`、`verifyDepsBeforeRun: error`，禁止意外降级依赖、阻止非标准子依赖来源并在运行前校验依赖。（来源：`pnpm-workspace.yaml`）