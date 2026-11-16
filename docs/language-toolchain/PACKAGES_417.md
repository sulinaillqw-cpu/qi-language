# Qi 依赖版本、锁定与离线安装

Qi CLI 从文件系统目录解析版本化库，生成 `qi.lock` 并把完整的库清单和 Qi 源码安装到工程内的 `.qi/packages/<sha256>`。`check`、`run`、`build`、`test`、LSP 和制品打包共用工程加载入口，因此会验证锁文件、版本约束和实际消费的源码摘要。

## 声明与目录

工程的 `qi.toml` 可以使用以下声明。

```toml
[project]
name = "inspection_rules"

[dependencies]
math = { registry = "../catalog", version = "^1.2" }
helpers = { path = "../helpers", version = ">=0.4, <1.0" }
```

`registry` 指向本地目录，以声明所在包的目录为基准。目录按包名和完整语义版本组织。

```text
catalog/
  math/
    1.2.0/
      qi.toml
      src/lib.qi
    1.4.0/
      qi.toml
      src/lib.qi
```

版本化库的清单声明包名和版本。

```toml
[project]
name = "math"
version = "1.4.0"
```

库入口是 `src/lib.qi`，可以同时包含其他 `src/**/*.qi`。库中的 `src/main.qi` 会产生错误。目录名、`project.name` 和 `project.version` 必须对应。业务源码仍通过依赖 alias 导入。

```text
import math.lib as math
```

需要换名时，声明 `math = { registry = "../catalog", package = "arithmetic", version = "1" }`，目录采用 `arithmetic/1.0.0`，源码通过 `math` 导入。路径依赖也接受可选 `package` 和 `version`。已有的 `{ path = "..." }` 声明支持历史上的 alias 与包名不同的工程。

## 解析与锁定

```powershell
qi deps lock
qi check
qi run
qi deps update
```

首次 `deps lock` 按 semver 约束解析整个依赖图。候选按版本从高到低选择，传递约束冲突时回溯到兼容版本。全图同一个 alias 对应同一个来源和选定版本，来源冲突、循环或无法共同满足的约束会得到错误。支持 caret、tilde、精确版本、范围和逗号组合约束。预发布版本需符合 semver 的显式预发布匹配条件。

生成锁文件后，`deps lock` 核验当前锁定结果。`deps update` 从声明的本地目录重新选择版本。普通编译和运行从锁定快照读取数据，目录后来新增版本或原始库后来被编辑时，已锁定快照继续按自己的内容提供依赖。编辑依赖声明后，用 `deps update` 生成对应的新锁文件。

`qi.lock` 为 JSON 格式，记录 schema、根清单 SHA256，以及各 alias 的包名、版本、来源和包内容 SHA256。包摘要按稳定路径顺序编码每个清单及源码的路径、零字节分隔符、64 位小端字节数和文件 SHA256。安装位置只使用经过校验的 64 位小写十六进制摘要。

普通工程加载会校验根清单、每个包的源码和清单、选定版本、传递约束、循环和可达性。核验后的源码字节直接交给前端，制品来源同时记录 `qi.lock`。修改已安装的源码、添加额外的 `.qi`、改动锁定版本或更换根清单都会产生错误。

已有工程可以直接运行路径依赖。对这类工程执行 `deps lock` 后，其依赖也进入带摘要的快照。把 `qi.lock` 和工程源码一起保存，接收方再安装对应快照。

## 离线传递

在已成功解析的工程中创建新目录形式的离线包。

```powershell
qi deps bundle --out 'D:\delivery\inspection-dependencies'
```

目录内包含 `qi.lock` 和 `packages/<sha256>`。把这个目录与工程的 `qi.toml`、`src` 一起传给接收方。接收方从工程目录执行以下命令。

```powershell
qi deps install --offline --from 'D:\delivery\inspection-dependencies'
qi check
qi run
```

安装从提供的离线包读取全部依赖并校验摘要、根清单和传递版本约束。原始 catalog 和原始路径库可以处于不可用状态。根清单需与包中锁文件对应的原文一致。离线包包含清单和源码，接收方可以查看这些文件。

安装先在临时目录完整写入并核验内容，再把包目录移入缓存。缓存齐备后，通过同目录临时文件替换 `qi.lock`。解析失败、缺文件或摘要错误会保留之前的锁文件。中途失败可能留下完整且尚未引用的缓存包，后续命令可以复用这些内容。`bundle` 在临时目录完成后发布目标目录，目标路径需要是新目录。

## 执行范围与边界

目录 catalog、路径库和离线包覆盖本轮交付。每个清单及源码文件最多 1 MiB，每个依赖包最多 16 MiB，依赖图源码合计最多 64 MiB。依赖图最多 128 个 alias，一个包目录最多检查 128 个版本，解析最多执行 4096 个搜索步骤。源码发现限制为 64 层目录、4096 个目录、4096 个 Qi 文件及每目录 16384 个条目，包内相对源码路径最多 4096 个 UTF-8 字节。

路径库按各自根目录检查源码边界，catalog 候选也检查解析后的路径归属。摘要用于确认锁定内容，接收方依赖自己取得的锁文件和离线包来源。新增网络服务、远程下载、身份签名和公开发行需要各自接入和验收。

验收通过真实 `qi` CLI 覆盖版本选择、传递回溯、不可满足约束、来源冲突、预发布选择、锁定重现、历史路径依赖、离线接收、篡改拒绝及失败后原锁保留。对应测试位于 [dependency_cli.rs](../../crates/qi_cli/tests/dependency_cli.rs)。
