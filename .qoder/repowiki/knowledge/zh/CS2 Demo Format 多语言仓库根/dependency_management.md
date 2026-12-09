## 概述

本仓库是 CS2 demo 导出格式的多语言实现，采用**双包管理器 + Rust workspace** 的组合：TypeScript/Node 生态由 pnpm 统一编排，Rust crate 由 Cargo workspace 统一管理，同时以 `Cargo.lock` 与 `pnpm-lock.yaml` 两份锁文件保证可重现构建。

## 包管理器与版本锁定

- **Node / TypeScript 层**：根 `package.json` 使用 `packageManager: "pnpm@12.25.1"`（带精确补丁），配合 `pnpm-lock.yaml` 作为唯一权威；`devEngines.node = ">=24.0.0`、`engines.node = ">=24.0.0"` 声明运行时要求。
- **Python 层**：依赖维护文档指定 Python 最低版本为 3.14，使用 `uv lock --upgrade` / `uv sync --locked`，并强制通过 `--no-config --default-index https://pypi.org/simple` 绕过本机镜像，确保锁文件不记录本地源。此约定由 `docs/dependency-maintenance.md` 明确描述。
- **Rust 层**：`Cargo.toml` 声明 `[workspace] members = [crates/csgoproto, crates/demoparser, crates/cs2df]`，resolver 为 `2`；全局 `rust-toolchain.toml` 固定 channel `1.100.1` 并启用 `rustfmt`、`clippy`。

## 关键配置文件

- 根 `package.json`：顶层 package、依赖声明（`jszip`）、`devDependencies`（zod、typescript、tsx、prettier、biome、@changesets/cli、@types/node）以及 `peerDependencies.zod >=4.6.6 <5`。
- 根 `pnpm-workspace.yaml`：`trustPolicy.no-downgrade`、`blockExoticSubdeps`、`verifyDepsBeforeRun error`、`minimumReleaseAge 1440`、`allowBuilds.esbuild true`。
- 根 `Cargo.toml`：workspace 成员、release profile 的 `debug=false` / `lto="thin"`，以及针对 `parser` crate 的 `overflow-checks = false`。
- 子 crate：`crates/cs2df/Cargo.toml`（CLI，依赖 parser、clap、serde、rayon、zip 等）、`crates/demoparser/Cargo.toml`（解析库，依赖 prost、phf、bytes、rayon 等，并通过 `path` 引用内部 csgoproto）、`crates/csgoproto/Cargo.toml`（prost 生成的消息绑定）。
- `.github/dependabot.yml`：仅对 `github-actions` ecosystem 开启每周更新，用于保持 Actions SHA pin 有效；未配置 npm/Rust 自动升级。
- `renovate.json`：通过 `extends: ["github>Starfie1d1272/.github"]` 继承组织级 Renovate 配置，集中管理所有包的升级策略。
- `docs/dependency-maintenance.md`：沉淀了依赖安装的冻结行为、锁文件结构（pnpm 12 包含 bootstrap 与 project 两个 YAML document）、Zod 原生 schema 生成等约束。

## 工作区与版本同步

- pnpm workspace 采用 root-first 单仓库模式（无显式 `workspaces:` 字段，pnpm 默认识别 root package）；脚本通过 `pnpm check:versions`（`scripts/check-versions.ts`）校验跨模块版本一致性。Version 5.0.2 在 `package.json` 与 `crates/cs2df` 中保持一致，`crates/demoparser` 为 0.42.2、`csgoproto` 为 0.1.5。
- Changesets：`.changeset/` 目录含 `README.md` 与 `config.json`，配合 `@changesets/cli` 进行发布前变更跟踪；类型检查与测试通过 `typecheck`、`test:parser`、`validate:fixtures`、`gen:schema` 等 pnpm scripts 覆盖。

## 依赖约束与安全策略

- pnpm 端通过 `trustPolicy.no-downgrade` 防止降级、`blockExoticSubdeps` 阻断异常来源的子依赖、`verifyDepsBeforeRun error` 在安装后再次校验依赖完整性。
- Node 侧使用 `@biomejs/biome` 替代 ESLint 做 lint，Prettier 负责格式化，`tsconfig.json` 与 `ruff.toml`（Ruff 用于 Python/其他脚本）分别约束各自语言。
- 发布范围由 `package.json` 的 `files` 数组控制，只分发 `schemas/`、`parser/`、`spec/`、`docs/`、`README*`、`CHANGELOG.md`。

## 依赖更新流程（摘自 docs/dependency-maintenance.md）

- 日常安装：`pnpm install --frozen-lockfile`，锁文件与声明不一致直接失败，禁止静默重装。
- 有意升级：修改 `package.json` 后执行 `pnpm install --no-frozen-lockfile`，由 pnpm 生成并提交完整 `pnpm-lock.yaml`，再跑类型检查/测试/构建；升级包管理器本身的一次锁文件格式转换需要一并提交。
- 稳定性验证：保存锁文件 SHA-256，连续执行冻结安装与 `pnpm exec`/`pnpm run`，确认哈希不变。
- Zod schema 生成：`pnpm gen:schema` 调用 Zod 4 的 `z.toJSONSchema` 产出 `spec/*.schema.json`，需一起提交。
