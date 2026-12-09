# export 子命令详解（第 4.3 节）

<cite>
**本文引用的文件**
- [main.rs](file://crates/cs2df/src/main.rs)
- [package.rs](file://crates/cs2df/src/package.rs)
- [parse.rs](file://crates/cs2df/src/parse.rs)
- [parse_demo.rs](file://crates/demoparser/src/parse_demo.rs)
- [batch.rs](file://crates/cs2df/src/batch.rs)
- [Cargo.toml](file://crates/cs2df/Cargo.toml)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构定位](#项目结构定位)
3. [参数清单与类型](#参数清单与类型)
4. [默认输出路径推导逻辑](#默认输出路径推导逻辑)
5. [进度回调模型](#进度回调模型)
6. [时间测量与成功输出语义](#时间测量与成功输出语义)
7. [错误处理分支](#错误处理分支)
8. [下游调用链与数据流向](#下游调用链与数据流向)
9. [关键设计分析](#关键设计分析)
10. [CLI 示例与典型输出](#cli-示例与典型输出)
11. [常见问题排查](#常见问题排查)
12. [结论](#结论)

## 简介

`export` 是 `cs2df` 的演示导出主流程入口，负责接收 `.dem` 或 GOTV 分段文件，并生成符合 cs2-demo-format v3 规范的 ZIP 包。该命令支持单个演示、多段合并、研究模式以及可调节的重玩流采样率、决斗窗口和压缩级别。其执行过程包括输入校验、输出路径推导、进度回调绑定、解析与打包、统计汇总，以及统一的错误码返回。

本文聚焦 `export` 子命令的参数、默认值、进度阶段、时间测量、错误分支、输出语义与底层模块调用链，适合希望理解单一演示或 GOTV 多段导出全过程的技术读者。

## 项目结构定位

`export` 命令位于 `cs2df` 二进制入口中，通过命令行参数解析为 `Commands::Export` 分支，再调用 `package` 层的导出函数；`package` 层再调用 `parse` 层解析 Demo、构造数据结构，并由下游 `rounds`、`events`、`streams` 构建 JSON 内容，最终由 `zip` 写入 ZIP 包。

```mermaid
flowchart TD
    Main["命令行 main.rs"] --> Package["package.rs 导出封装"]
    Package --> ParseLayer["parse.rs Demo 解析封装"]
    ParseLayer --> Demoparser["demoparser lib.rs / parse_demo.rs"]
    ParseLayer --> Rounds["rounds.rs 回合数据"]
    ParseLayer --> Events["events.rs 比赛事件"]
    ParseLayer --> Streams["streams.rs 重玩与交火流"]
    Package --> Zip["ZIP 写入器"]
```

**图表来源**
- [main.rs:1-200](file://crates/cs2df/src/main.rs#L1-L200)
- [package.rs:1-200](file://crates/cs2df/src/package.rs#L1-L200)
- [parse.rs:1-200](file://crates/cs2df/src/parse.rs#L1-L200)
- [parse_demo.rs:1-200](file://crates/demoparser/src/parse_demo.rs#L1-L200)

**本节来源**
- [main.rs:1-200](file://crates/cs2df/src/main.rs#L1-L200)
- [package.rs:1-200](file://crates/cs2df/src/package.rs#L1-L200)

## 参数清单与类型

`export` 命令的参数定义在 `Cli::Export` 结构体中，使用 clap 派生字段，类型与默认值如下：

| 参数 | 短写 | 类型 | 默认值 | 影响范围 |
|---|---|---|---:|---|
| `output` | `-o` | `Option<PathBuf>` | 自动推导 | 决定最终 ZIP 保存位置 |
| `research` | 无 | `bool` | `false` | 开启 duels.json 全刻度交火窗口 |
| `sample-rate` | 无 | `i64` | `8` | 控制 replay 流采样率，最小值为 1 |
| `window-before` | 无 | `i64` | `2000` | 决斗锚点前的窗口毫秒数 |
| `window-after` | 无 | `i64` | `1000` | 决斗锚点后的窗口毫秒数 |
| `compress-level` | 无 | `u32` | `3` | ZIP DEFLATE 压缩级别，取值范围 0–9 |
| `quiet` | `-q` | `bool` | `false` | 关闭进度打印 |

参数进入 `main` 后，被包装为 `ExportOptions` 结构体，其中 `window_before`、`window_after` 分别映射为 `window_before_ms`、`window_after_ms`。`ExportOptions` 还包含 `research`、`sample_rate`、`compress_level`。

```mermaid
classDiagram
    class ExportOptions {
        +bool research
        +i64 sample_rate
        +i64 window_before_ms
        +i64 window_after_ms
        +u32 compress_level
    }

    class Cli_Export {
        +Vec~PathBuf~ demo
        +Option~PathBuf~ output
        +bool research
        +i64 sample_rate
        +i64 window_before
        +i64 window_after
        +u32 compress_level
        +bool quiet
    }

    Cli_Export --> ExportOptions : "转换为"
```

**图表来源**
- [main.rs:25-90](file://crates/cs2df/src/main.rs#L25-L90)
- [package.rs:70-95](file://crates/cs2df/src/package.rs#L70-L95)

`sample-rate` 默认 8 Hz 表示每秒抽取 8 个重玩样本；`window-before` 与 `window-after` 共同构成每个决斗锚点的滑动窗口；`compress-level` 影响最终 ZIP 体积与 CPU 消耗；`research` 决定是否额外生成 duels 数据；`quiet` 仅关闭进度行，不影响结果。

**本节来源**
- [main.rs:25-90](file://crates/cs2df/src/main.rs#L25-L90)
- [package.rs:70-95](file://crates/cs2df/src/package.rs#L70-L95)

## 默认输出路径推导逻辑

当用户未指定 `-o` 时，程序按以下规则推导输出路径：

1. 取 `demo[0]` 作为首个输入文件。
2. 取出其文件名主干 `file_stem()`。
3. 对主干调用 `strip_part_suffix`，去除末尾的 `-pN` 段后缀。
4. 将得到的主干追加 `.zip`，并以 `first.with_file_name(...)` 写入与第一个 Demo 相同目录。
5. 若 Demo 文件没有合法文件名主干，则回退为 `export.zip`。

`strip_part_suffix` 的实现方式是：从右向左查找 `-p`，随后判断剩余字符是否全为 ASCII 数字，若是则返回去掉后缀的主干与段号；否则返回原字符串与 `None`。这使得 `de_dust2-p1.dem` 会映射到 `de_dust2.zip`，而普通 `match.dem` 保持原名并加 `.zip`。

```mermaid
flowchart TD
    Start(["获取 demo[0]"]) --> Stem["提取 file_stem()"]
    Stem --> Strip["strip_part_suffix 去除 -pN"]
    Strip --> Append[".zip 追加"]
    Append --> WithFileName["with_file_name 放入同目录"]
    WithFileName --> Out(["得出默认 out.zip"])
```

**图表来源**
- [main.rs:130-160](file://crates/cs2df/src/main.rs#L130-L160)
- [batch.rs:20-40](file://crates/cs2df/src/batch.rs#L20-L40)

**本节来源**
- [main.rs:130-160](file://crates/cs2df/src/main.rs#L130-L160)
- [batch.rs:20-40](file://crates/cs2df/src/batch.rs#L20-L40)

## 进度回调模型

`export` 命令定义了一个内部闭包作为进度回调，签名为 `(stage: &str, frac: f32)`。该闭包接收：

- `stage`：当前工作阶段名称。
- `frac`：归一化百分比，取值范围为 `0.0` 到接近 `1.0`。

`main` 中的输出格式为：

```
  [{:5.1}%] {stage}
```

即先打印总宽度 5、保留 1 位小数、带百分号的数值，然后拼接阶段名。例如 `20.0%` 会显示为 ` 20.0%`，随后紧跟 `build replay` 之类的阶段文本。

在 `package.rs` 中，实际解析阶段回调会被乘上 `0.9`，为后续“打包”阶段留出空间；打包完成后还会单独调用一次 `build package` 阶段并传入 `0.92`。因此总进度始终小于 1.0，避免把 100% 留给尚未发生的后续步骤。

当用户使用 `-q` 时，传入 `None`，整个进度回调都不会被调用。

```mermaid
flowchart TD
    MainCb["main 中的 progress_cb"] --> Print["打印 [xx.x%] stage"]
    PkgCb["package 缩放回调"] --> Scale["乘以 0.9"]
    Scale --> MainCb
    BuildPkg["打包阶段"] --> CallPkg["调用 build package 0.92"]
    CallPkg --> MainCb
```

**图表来源**
- [main.rs:140-170](file://crates/cs2df/src/main.rs#L140-L170)
- [package.rs:170-200](file://crates/cs2df/src/package.rs#L170-L200)

**本节来源**
- [main.rs:140-170](file://crates/cs2df/src/main.rs#L140-L170)
- [package.rs:170-200](file://crates/cs2df/src/package.rs#L170-L200)

## 时间测量与成功输出语义

`export` 命令在进入具体导出逻辑前调用 `Instant::now()` 记录开始时间 `t0`。导出成功后计算：

```
dt = t0.elapsed().as_secs_f64()
```

随后输出如下形式的统计行：

```
wrote {} ({:.2} MB) in {dt:.1}s
```

各部分语义如下：

| 位置 | 含义 |
|---|---|
| 第一个 `{}` | 输出 ZIP 路径，由 `out.display()` 提供 |
| `(.2) MB` | 将 `bytes` 除以 `1e6` 后保留 2 位小数 |
| `{dt:.1}s` | 从记录起点到成功输出的秒数，保留 1 位小数 |

关键点在于：这里的 `bytes` 来自 `export_demo_merged_to_file` 返回元组的第一个元素，它是最终压缩 ZIP 的字节数，而不是原始 Demo 总大小。因此 “MB” 字段反映的是压缩结果体积。

```mermaid
sequenceDiagram
    participant CLI as "main.rs"
    participant Pkg as "package.rs"
    participant Parse as "parse.rs"
    participant Parser as "demoparser"
    participant Zip as "zip 写入器"

    CLI->>CLI: 记录 t0 = Instant::now()
    CLI->>Pkg: 调用 export_demo_merged_to_file
    Pkg->>Parse: 构造 ParseOptions 并解析 Demo
    Parse->>Parser: 调用 demoparser 解析
    Parser-->>Parse: 返回解析结果
    Parse-->>Pkg: 返回 RawDemo
    Pkg->>Zip: 写入打包数据
    Zip-->>Pkg: 完成写入
    Pkg-->>CLI: 返回 bytes 与元信息
    CLI->>CLI: 计算 dt = t0.elapsed().as_secs_f64()
    CLI-->>CLI: 打印 wrote {} (MB) in .1s
```

**图表来源**
- [main.rs:130-185](file://crates/cs2df/src/main.rs#L130-L185)
- [package.rs:140-200](file://crates/cs2df/src/package.rs#L140-L200)

**本节来源**
- [main.rs:130-185](file://crates/cs2df/src/main.rs#L130-L185)
- [package.rs:140-200](file://crates/cs2df/src/package.rs#L140-L200)

## 错误处理分支

`export` 命令在真正调用底层导出函数前，已进行三类前置校验；任何失败都会立即退出并打印错误。

| 条件 | 行为 |
|---|---|
| `demo[i]` 不存在 | 打印 `ERROR: demo not found: <路径>`，退出码为 1 |
| `sample_rate < 1` | 打印 `ERROR: --sample-rate must be >= 1`，退出码为 1 |
| `compress_level > 9` | 打印 `ERROR: --compress-level must be between 0 and 9`，退出码为 1 |
| `export_demo_merged_to_file` 返回 `Err` | 打印 `ERROR: {e:#}`，退出码为 1 |

除 `main` 中的快速失败外，`package.rs` 仍保留一条基于 `anyhow::ensure` 的运行时校验，用于保障 `sample_rate >= 1`。这意味着命令行层面提前报错可以避免进入较慢的文件哈希与解析流程，但运行时再次校验可作为边界防御。

此外，单 Demo 和多段 Demo 的 Demo 引用不同：单 Demo 直接解析，多 Demo 走 `parse_and_merge`。后者会在无法读取文件或哈希失败时向上抛出错误，并最终导致 `Err` 分支输出错误消息。

```mermaid
flowchart TD
    Start(["进入 Export 分支"]) --> Exists{"Demo 是否存在"}
    Exists -->|"否"| Fail1["打印 demo not found<br/>退出码 1"]
    Exists -->|"是"| RateCheck{"sample_rate >= 1"}
    RateCheck -->|"否"| Fail2["打印 sample-rate 下限错误<br/>退出码 1"]
    RateCheck -->|"是"| LevelCheck{"compress_level <= 9"}
    LevelCheck -->|"否"| Fail3["打印 compress-level 超限<br/>退出码 1"]
    LevelCheck -->|"是"| CallExport["调用 export_demo_merged_to_file"]
    CallExport --> Ok["输出 wrote 统计"]
    CallExport --> Err["打印 ERROR: e<br/>退出码 1"]
```

**图表来源**
- [main.rs:100-185](file://crates/cs2df/src/main.rs#L100-L185)
- [package.rs:140-170](file://crates/cs2df/src/package.rs#L140-L170)

**本节来源**
- [main.rs:100-185](file://crates/cs2df/src/main.rs#L100-L185)
- [package.rs:140-170](file://crates/cs2df/src/package.rs#L140-L170)

## 下游调用链与数据流向

`export` 命令的数据流经过四级封装：

1. `main.rs` 将命令行参数转换为 `ExportOptions` 与 `ProgressFn`。
2. `package.rs` 的 `export_demo_merged_to_file` 创建目标目录、委派内部实现，并通过临时文件持久化为 ZIP。
3. `package.rs` 构造 `ParseOptions`，调用 `parse_demo` 或 `parse_and_merge`。
4. `parse.rs` 将高层选项传入 demoparser，并最终交由 `rounds.rs`、`events.rs`、`streams.rs` 聚合为 v3 JSON。

```mermaid
flowchart TD
    Options["ExportOptions"] --> ExportFile["export_demo_merged_to_file"]
    ExportFile --> TargetDir["确定出包目录"]
    ExportFile --> Hash["计算 Demo SHA256"]
    ExportFile --> ParseOps["构造 ParseOptions"]
    ParseOps --> SingleDemo{"是否为单 Demo"}
    SingleDemo -->|"是"| ParseSingle["parse_demo"]
    SingleDemo -->|"否"| Merge["parse_and_merge"]
    ParseSingle --> RoundEventsStreams["rounds / events / streams"]
    Merge --> RoundEventsStreams
    RoundEventsStreams --> PackageStream["build_package_streaming"]
    PackageStream --> ZipWrite["ZIP 写入"]
    ZipWrite --> ReturnBytes["返回压缩字节数与 MatchMeta"]
```

**图表来源**
- [package.rs:120-200](file://crates/cs2df/src/package.rs#L120-L200)
- [parse.rs:60-120](file://crates/cs2df/src/parse.rs#L60-L120)

### export_options 到 ParseOptions 的传递

`ExportOptions` 中的 `research`、`sample_rate`、`window_before_ms`、`window_after_ms` 被复制到 `ParseOptions`，而 `compress_level` 留在 `package` 层用于 ZIP 写入配置。这意味着：

- `sample_rate` 控制 demoparser 抽取的时间点密度。
- `research` 决定是否采集额外研究数据。
- `window_before_ms` 与 `window_after_ms` 只影响窗口相关流，如 `duels` 锚点前后扩展。
- `compress_level` 不改变解析流程，只影响 ZIP 输出阶段的压缩强度。

**本节来源**
- [main.rs:140-165](file://crates/cs2df/src/main.rs#L140-L165)
- [package.rs:120-200](file://crates/cs2df/src/package.rs#L120-L200)
- [parse.rs:60-120](file://crates/cs2df/src/parse.rs#L60-L120)

### 解析器的角色

`parse_demo` 并非直接对外暴露完整解析接口，而是作为更高层适配器的包装：它把 `ParseOptions` 翻译为 parser 的输入，选择 `run_parser` 或 `run_parser_ex`，并把结果转为 `RawDemo`。demoparser 自身负责 first pass 与 second pass，以及多线程划分、玩家属性列过滤、事件清理等细节。

对于单线程或多线程模式的选择，demoparser 根据期望的属性列表和内部检查决定。这一选择会影响性能表现，但不改变 `export` 的外部语义。

**本节来源**
- [parse.rs:1-200](file://crates/cs2df/src/parse.rs#L1-L200)
- [parse_demo.rs:1-200](file://crates/demoparser/src/parse_demo.rs#L1-L200)

## 关键设计分析

### sample_rate 如何影响重玩采样

`sample_rate` 属于高频参数。将它置于顶层 `ExportOptions` 并传入 demoparser，意味着重玩流不再以原始 tick 为单位存储所有状态，而是按固定频率抽样。

- `8 Hz` 是一个保守默认值，兼顾文件大小与回放连续性。
- 调高会增大内存与磁盘开销，同时提高状态重建精度。
- 小于 1 的非法值会在命令行和运行时两处被拒绝。

### window_before 与 window_after 如何定义决斗窗口

这两个参数组合形成围绕某个决斗锚点的对称或非对称区间：

- `window-before` 是锚点之前的相对跨度，默认 2000 ms。
- `window-after` 是锚点之后的相对跨度，默认 1000 ms。

它们主要用于 `duels` 相关流的裁剪与上下文扩展，而不影响普通回合与击杀等基本统计。增大窗口会增加交火流行数与 zip 体积，但在需要细粒度分析 duel 前摇和后摇的场景更有价值。

### compress_level 如何平衡体积与 CPU

`compress-level` 的范围是 0 到 9，默认 3：

- 0 表示最弱压缩或近似不压缩，速度最快但 ZIP 最大。
- 9 表示最强压缩，CPU 最高但通常更小。
- 3 是速度与体积之间较中庸的工程默认值。

该参数不会改变解析与统计数据，只作用于 `zip::write::SimpleFileOptions` 所在的输出阶段。因此在调试时可暂时设为较低值以获得更快实验循环。

**本节来源**
- [main.rs:60-90](file://crates/cs2df/src/main.rs#L60-L90)
- [package.rs:70-95](file://crates/cs2df/src/package.rs#L70-L95)
- [parse.rs:60-100](file://crates/cs2df/src/parse.rs#L60-L100)

## CLI 示例与典型输出

以下是常见使用形式及对应语义。命令名统一为 `cs2df export`。

| 场景 | 命令形态 |
|---|---|
| 导出单 Demo | `cs2df export match.dem` |
| 自定义输出路径 | `cs2df export match.dem -o out.zip` |
| 导出多段 GOTV | `cs2df export part-1.dem part-2.dem -o match.zip` |
| 开启研究模式 | `cs2df export match.dem --research` |
| 修改采样率 | `cs2df export match.dem --sample-rate 16` |
| 自定义决斗窗口 | `cs2df export match.dem --window-before 3000 --window-after 1500` |
| 调整压缩级别 | `cs2df export match.dem --compress-level 6` |
| 关闭进度 | `cs2df export match.dem -q` |

### 单演示输出

默认情况下，输入 `match.dem` 会生成 `match.zip`。成功行形如：

```
wrote out.zip (12.34 MB) in 2.1s
```

### 多段合并输出

当输入大于一个 Demo 时，命令会先打印合并提示，然后继续导出：

```
合并 2 段 → match.zip
```

随后按进度模型重复打印百分比阶段行。最后仍然输出一行成功统计。

### 典型进度行

进度行的百分号由 `frac * 100.0` 生成，因此 0.4 会显示为 `40.0%`，`{:5.1}` 保证冒号和数字部分整体占据至少 5 个字符。

### 参数错误输出

| 输入 | 标准错误输出 | 退出码 |
|---|---|---:|
| 文件不存在 | `ERROR: demo not found: <路径>` | 1 |
| `--sample-rate 0` | `ERROR: --sample-rate must be >= 1` | 1 |
| `--compress-level 10` | `ERROR: --compress-level must be between 0 and 9` | 1 |

**本节来源**
- [main.rs:100-190](file://crates/cs2df/src/main.rs#L100-L190)
- [package.rs:120-200](file://crates/cs2df/src/package.rs#L120-L200)

## 常见问题排查

| 现象 | 可能原因 | 排查方式 |
|---|---|---|
| 立即报 `demo not found` | 路径不正确或 Demo 已被删除 | 确认 `demo` 参数是真实存在的 `.dem` 文件 |
| 输出路径不是预期文件名 | 文件名含 `-pN` 但未被正确识别，或未传 `-o` | 使用 `--output` 显式指定路径 |
| 导出很慢 | `--sample-rate` 过高或 `--compress-level` 偏高 | 先将采样率改回默认 8，压缩级别改回默认 3 |
| 输出很小但解析失败 | 可能是零字节或损坏 Demo | 检查 `export` 返回的 `ERROR` 详细堆栈 |
| 合并后文件名与第一段不一致 | 默认输出路径基于第一段主干 | 显式使用 `-o`，或确保各段文件名共享同一主干 |
| 不需要控制台输出 | 使用了正常导出但仍看到 `[x.x%]` | 添加 `-q` 禁用进度 |

**本节来源**
- [main.rs:100-190](file://crates/cs2df/src/main.rs#L100-L190)
- [package.rs:140-200](file://crates/cs2df/src/package.rs#L140-L200)

## 结论

`export` 子命令以简洁的 CLI 形态封装了完整的 cs2-demo-format v3 导出流程。它的核心价值体现在三处：

1. **默认路径友好**：通过对首文件主名调用 `strip_part_suffix`，GOTV 多段可以自然得到去 `-pN` 后缀的 ZIP 名称。
2. **可解释的输出**：`wrote {} ({:.2} MB) in {dt:.1}s` 同时表达体积与耗时，便于评估采样率与压缩级别的综合影响。
3. **分层清晰**：CLI 只做参数校验、路径推导与计时；`package` 负责资源管理、Demo 哈希、选项传递与打包；`parse` 负责 demoparser 适配；`rounds`、`events`、`streams` 负责 v3 JSON 内容组装。

对使用者而言，最重要的可调点是 `--sample-rate`、`--window-before`、`--window-after`、`--compress-level`、`--research` 和 `-o`。其中前三者主要影响输出内容的粒度和 ZIP 体积，后者影响解压成本，`-o` 决定落盘位置，而 `-research` 决定是否需要额外交火窗口数据。