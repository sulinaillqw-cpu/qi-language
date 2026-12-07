# Qi 语言构建与测试检查报告

> **后续交付更新（2026-11-12，约 11:44）**：用户选定的四项工作已完成。Qi 新增 **28 个回归测试全部通过**，共享 lyi 实测 **49 个测试全部通过**，Qi 全目标构建通过；新增测试发现并修复一处 Int 越界字面量被错误接受的缺陷。README 已修正，桌面五子棋在进程内指定 DX12 后完成实际交互验证。
>
> **本轮设计登记**：需求301已采纳List V1推荐设计与预检B，完成28条未来源码路径、精确授权/argv/固定预检接口及资源测算。本轮仅文稿和算式核验，源码未改，34项产品验收未执行。详见第34节；第33节保留286历史。

> **最新交付更新**：需求版本 **277 ready**，V3b真实Qi聚合源码→checked VM已接通，新增五种内存指令。共享348项、Qi70项，共 **418项独立测试通过、0失败**；真实源码check与两种run输出5。详见第32节及[V3b结果](docs/config-checker/V3B_RESULT.md)。历史253/266记录保持原时点；本轮无游戏构建或运行，34项产品验收仍未执行。
>
> **阅读说明**：第1–30节保留各轮交付时点，其中“0个测试”“未创建SPEC”“D05待定”“B未实施”“A/C0仅提案”“未建立黄金”“GUI未接入”“C1未采纳”“根exe未替换”“共享只读”“七文件待授权”“受检值仅后续提案”“V2仅候选文稿”“V3仅提案”“原锁未修复”等不代表最新状态。最新交付见第31节及[施工记录](CONSTRUCTION_LOG.md)。旧候选措辞和数量保留原时点，不代替新产品真实验收。

## 1. 检查结论

2026-11-12（Asia/Shanghai），在当前 Windows 开发机上完成检查：**工作区构建通过，示例运行通过，未发现构建失败；测试命令通过，但实际测试用例为 0。**

复现了 README 快速开始中的一处失败：在当前仓库根目录执行 `qi new demo` 会因已有 `demo/` 返回 `QI0003`。这是文档步骤与仓库检出状态不匹配；CLI 按设计拒绝覆盖。

本次仅检查和记录结果，没有修复实现、修改依赖或补写测试。

## 2. 输入基线

- 项目：`F:\qi语言`；分支：`master`；检查前工作区干净。
- 基线提交：`c3ac8b1`（`Document bounded personality host embedding`）。
- 已读取 `README.md`、`CODEX_CONTEXT.txt` 和三个 crate 的 Cargo 清单。
- 根目录不存在 `codexfa.md`、`AGENTS.md`、`.codex-sidecar/codexfa-cache-brief.md`。
- `SPEC.md`、`ARCHITECTURE.md`、`DELIVERY_PLAN.md` 均不存在；其中 `SPEC.md` 被现有说明引用。
- `EXECUTION_BRIEF.en.md` 已在本会话生成，并通过 `codexfa requirements english-check --project 'F:\qi语言' --json`（`ok: true`）。

## 3. 检查范围

| 范围 | 结果 |
| --- | --- |
| `qi_frontend`、`qi_cli`、`qi_gomoku_app` 全工作区、全部目标的 debug 构建 | 通过 |
| 当前工作区现有单元测试、集成测试、文档测试 | 命令通过，实际用例总数 0 |
| `demo/` 的 `qi check` 和 `qi run` | 通过，输出符合 README |
| `gomoku/` 的 `qi check` | 通过，识别到 14 个函数 |
| README 的 `qi new demo` 步骤 | 复现 `QI0003`，退出码 1 |

仅构建了桌面五子棋，没有启动窗口、验证点击落子或替换根目录的 `五子棋.exe`。未运行 release 构建、兄弟 lyi 工作区的测试或其他平台检查。

## 4. 环境与执行命令

- Cargo：`1.95.0 (f2d3ce0bd 2026-03-21)`。
- Rustc：`1.95.0 (59807616e 2026-04-14)`。
- 活动工具链：`stable-x86_64-pc-windows-msvc`。
- 当前 shell 的 PATH 中没有 `cargo`、`rustc`；安装文件位于 `C:\Users\Xiao Lin\.cargo\bin`。本次使用完整路径，并为检查进程补充 PATH，没有修改系统环境变量。
- `F:\lianyi编程语言` 下的 `lyi_diagnostics`、`lyi_hir`、`lyi_bytecode`、`lyi_vm` 四个依赖清单均存在，实际构建成功。没有修改该兄弟工程。

在项目根目录执行：

```powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' build --workspace --all-targets --locked
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test --workspace --locked
```

运行检查使用本次新构建的 `target\debug\qi.exe`。

## 5. 复现步骤与运行结果

| 工作目录 | 命令 | 退出码 | 关键输出 |
| --- | --- | --- | --- |
| 项目根目录 | `cargo build --workspace --all-targets --locked`（完整路径启动） | 0 | `Finished dev profile ... in 2m 45s` |
| 项目根目录 | `cargo test --workspace --locked`（完整路径启动） | 0 | 四个测试阶段均为 `running 0 tests` |
| `demo/` | `& ..\target\debug\qi.exe check` | 0 | `check ok: 1 module(s), 2 function(s), entry main` |
| `demo/` | `& ..\target\debug\qi.exe run` | 0 | 下列三行预期文本 |
| `gomoku/` | `& ..\target\debug\qi.exe check` | 0 | `check ok: 1 module(s), 14 function(s), entry main` |
| 项目根目录 | `& .\target\debug\qi.exe new demo` | 1 | `error (QI0003): demo already exists; qi never overwrites an existing project` |

demo 实际输出与 README 的三行预期文本匹配（忽略输出末尾的空行）：

```text
Hello, Qi!
1..10 sum = 55
countdown: ---go
```

## 6. 前端与后端运行状态

本项目是编译器、CLI 与桌面程序，没有需要同时启动的 Web 前后端服务。这里的端到端链路是 Qi 前端分析、共享字节码降级、共享 VM 执行；`demo` 的 `qi run` 已实际走通该链路。

## 7. 前端触发后端的证据

`crates/qi_cli/src/main.rs:256` 的 `run_current_project` 调用 `frontend_pass`、`lower_typed_program` 和共享 VM 的 `run`。本次从 demo 目录运行新构建 CLI 成功，与该调用链相符。

桌面棋盘事件到 VM 的交互未在本次检查中验证。

## 8. 后端结果返回的证据

CLI 返回 VM 的 `execution.stdout`（`crates/qi_cli/src/main.rs:266`）；本次 demo 输出包含求和结果 `55` 和递归生成的 `---go`，与源程序和 README 一致。

## 9. 控制台错误

构建和测试输出中未出现编译错误或警告。demo 与控制台五子棋静态检查没有输出错误。

按 README 在现有仓库执行 `qi new demo` 时，出现预期的目录保护诊断 `QI0003`。该步骤没有覆盖或更改现有 demo。

## 10. 网络检查

本次检查没有 Web 请求、端口、鉴权或 CORS 场景；未观察到构建所需的依赖解析或下载失败。没有做网络服务测试。

## 11. 测试证据

| 测试阶段 | 实际执行用例 | 失败用例 |
| --- | --- | --- |
| `qi_cli` 单元测试 | 0 | 0 |
| `qi_frontend` 单元测试 | 0 | 0 |
| `qi_gomoku_app` 单元测试 | 0 | 0 |
| `qi_frontend` 文档测试 | 0 | 0 |
| 合计 | **0** | **0** |

只读盘点也未发现 `#[test]`、`cfg(test)`、`tests/` 目录或自定义测试目标。`cargo test` 成功不能作为已有回归覆盖的证据；本次 CLI 冒烟检查也不等于自动化回归测试套件。

`README.md:12`、`CODEX_CONTEXT.txt:6` 和 `CODEX_CONTEXT.txt:92` 的“13 套测试”明确描述共享 lyi 工作区的历史证据，本次没有复跑，不能计入 Qi 的测试数量。

## 12. 原因与问题定位

| 发现 | 定位与判断 |
| --- | --- |
| 自动化测试覆盖缺失 | 当前三个 Qi crate 没有实际测试用例；这是本次最主要的验证缺口。 |
| README 快速开始步骤失败 | `README.md:40` 创建 `demo`，但仓库已包含该目录；`crates/qi_cli/src/main.rs:113` 拒绝覆盖。已实测退出码 1、诊断 `QI0003`。 |
| 规格文档缺失 | `README.md:6`、`README.md:93`、`CODEX_CONTEXT.txt:18` 引用 `SPEC.md`，当前文件不存在。 |
| 依赖维护说明过期 | `README.md:95` 写有“两个 crate”的路径更新说明，实际三个 crate 的清单都含共享路径依赖。 |
| 当前终端找不到 Cargo/Rustc 简名 | 工具已安装，当前 PATH 缺少安装目录；完整路径可用，不构成源码构建故障。 |

没有发现需要定位到实现代码的构建失败或运行失败。

## 13. 建议修复方向

1. 为词法、语法、类型诊断和 CLI 到共享 VM 的主要行为补充可重复执行的自动化测试。
2. 更新快速开始：直接进入已有 demo 运行，或使用不冲突的新项目名创建示例。
3. 根据已有确认资料恢复 `SPEC.md`，或修正当前失效引用；同时更新共享路径依赖涉及的 crate 数量。

上述建议尚未实施。

## 14. 阻塞与改动边界

本次构建、测试命令和约定的 CLI 检查无外部阻塞。结论限于当前 Windows 开发机；自动化覆盖为空，桌面交互、release 产物和跨平台行为仍需独立验证。

本次新增 `EXECUTION_BRIEF.en.md` 与本报告。构建输出位于已忽略的 `target/`；源码、Cargo 清单、`Cargo.lock`、README、上下文记录及现有示例均保持不变。没有提交、发布或部署。

## 15. 用户选定四项工作的交付结果

### 15.1 当前构建与测试

| 工程 / 测试目标 | 实际用例 | 结果 |
| --- | ---: | --- |
| Qi 前端 `tests/regressions.rs` | 20 | 全部通过 |
| Qi CLI `tests/cli_regressions.rs` | 8 | 全部通过 |
| Qi 其余单元测试与文档测试阶段 | 0 | 命令通过 |
| **Qi 合计** | **28** | **0 失败** |
| lyi_build | 1 | 通过 |
| lyi_bytecode | 8 | 通过 |
| lyi_cli | 0 | 命令通过 |
| lyi_diagnostics | 7 | 通过 |
| lyi_hir | 9 | 通过 |
| lyi_stdlib | 6 | 通过 |
| lyi_vm 单元测试 | 9 | 通过 |
| lyi_vm `execution_limits` 集成测试 | 9 | 通过 |
| **共享 lyi 合计** | **49** | **0 失败、0 忽略** |

共享工程实际运行 8 个测试二进制，另有 6 个零用例文档测试阶段。历史“13 套”并非当前用例数量；本次两个工程合计执行 **77 个 Rust 自动化测试**，不把 GUI 人工操作计入其中。

执行命令（Cargo 使用本机完整安装路径，进程 PATH 已补充其 bin 目录）：

```powershell
# F:\qi语言
cargo test --workspace --locked
cargo build --workspace --all-targets --locked

# F:\lianyi编程语言
cargo test --workspace --locked
```

三个命令退出码均为 0，构建和测试未出现 Rust 编译警告。Qi 全量测试构建耗时约 1m42s，最终全目标构建约 1m35s。最终 demo 的 `check` 和 `run` 再次通过，输出仍为初检所列三行。

本机原始日志：[Qi 测试](target/verification/qi-tests.log)、[Qi 构建](target/verification/qi-build.log)、[共享 lyi 测试](target/verification/lyi-tests.log)。这些日志位于已忽略的 `target/`；本报告的计数保留核心结论。

新增测试分别通过公开 `analyze` 接口和真实 CLI 子进程检查成功路径、诊断代码、源文件定位、类型/递归/循环行为、项目创建与禁止覆盖、退出码、静态检查不执行程序，以及共享 VM 的实际输出。CLI 每个测试使用独立目录，子进程有 10 秒超时；目录递归清理前核对规范路径和父目录。

### 15.2 测试发现并修复的整数缺陷

复现程序：

```qi
fun main() { let value = -9223372036854775809 }
```

修复前，此程序被前端接受；超大幅值经 `as i64` 截断后进入 Typed IR。新增的 20 个前端测试中最初有 1 个失败。根因是 lexer 仅检查 u64 算术溢出，没有限制 Qi Int 可表示的幅值。

在 `crates/qi_frontend/src/lexer.rs:227` 增加幅值上限守卫：只允许至 `2^63`，保留供一元负号生成合法 `i64::MIN` 的特殊幅值，不修改 parser 或 sema。回归覆盖精确 MIN/MAX 值、正数 `2^63`、正负 `2^63+1`、正负 u64 最大值和 u64 溢出。

修复后通过 CLI 复核：越界程序 `qi check` 退出 1，诊断 `QI3001`；合法端点运行退出 0，并精确输出：

```text
-9223372036854775808
9223372036854775807
```

可查看本机证据 [int-boundary-cli.json](target/verification/int-boundary-cli.json)。

### 15.3 文档修正

- 快速开始直接进入仓库已有 `demo/` 执行 `check`、`run`；创建新项目另用未存在的名称，保留 `new` 禁止覆盖的契约。
- 去除两个指向不存在 `SPEC.md` 的 Markdown 链接，明确说明历史规格文件缺失，没有编造替代规格。
- 共享路径依赖涉及的 crate 数量由两个改为三个。
- 增加 locked 构建与 Rust 回归测试命令，区分 Cargo 测试与尚未提供的 Qi `test` 子命令；将历史测试表述与本次实测报告分开。

### 15.4 桌面五子棋实际验证

验证对象是已有 `F:\qi语言\五子棋.exe`，没有重新打包或覆盖它。验证前后 SHA-256 相同：`0AC6C4701126C6103B50C1437DF66D2F4B1BBB712AB9BA3D3C8EE32F25B7E0A8`。

最初默认环境能显示棋盘。后续一次默认后端复启只保留无标题的 1×1 窗口，等待期间没有进入正常棋盘；没有足够日志确定根因。按本机安装的 egui-wgpu 配置接口，在启动进程中指定 `WGPU_BACKEND=dx12` 后约 2 秒显示正常窗口，随后完成以下操作。没有修改系统环境变量或渲染器源码。

| 操作 | 观察结果 | 原始截图 |
| --- | --- | --- |
| 启动 | 9×9 空棋盘，轮到黑方，无引擎错误 | [启动](verification/2026-11-12/gomoku/startup.png) |
| 黑 `(1,1)`、白 `(2,1)`，再点击已占 `(1,1)` | 黑白各一子，仍轮到黑方，占位点击没有增加棋子 | [交替落子与占位保护](verification/2026-11-12/gomoku/alternating-occupied.png) |
| 黑 `(1,2)`、白 `(2,2)`、黑 `(1,3)`、白 `(2,3)`、黑 `(1,4)`、白 `(2,4)`、黑 `(1,5)` | 黑方第一行五连，状态显示“X（黑）获胜！” | [胜局](verification/2026-11-12/gomoku/black-win-terminal.png) |
| 胜局后点击空位 `(3,1)` | 仍为 9 子，胜局状态保持，没有接受额外落子 | 同上胜局截图，摄于额外点击后 |
| 点击“重新开局”，再下中心 `(5,5)` | 原先 9 子清空，仅中心一枚黑子，状态转为白方回合 | [重新开局后的第一手](verification/2026-11-12/gomoku/reset-new-black-move.png) |

行列采用 1 起始编号。截图来自真实窗口，未做图像编辑。Windows 控件读取工具曾超时，窗口消息点击不能可靠控制 egui 指针位置，最终使用本机原生鼠标点击并逐状态截图。验证完成后关闭了本次测试窗口，没有遗留五子棋测试进程。

本次证明了 DX12 条件下这条横向黑胜交互路径和重开行为；未穷举白胜、纵向/斜向获胜、满盘平局、缩放或跨平台交互。默认后端复启现象仍需单独诊断。

### 15.5 最终改动与检查边界

- Qi：新增两份测试文件、四张 GUI 原始证据截图和施工记录；修正 README、更新执行简报/报告，并对 lexer 做 3 行替换的窄修复。
- `git diff --check` 和两个新增测试文件的 rustfmt 检查通过。整个旧 lexer 的默认 rustfmt 检查仍有既存格式差异；对比 HEAD 基线后，格式差异完全相同，没有扩大本次修复为整文件格式化。
- Qi 与共享 lyi 的 Cargo 清单、锁文件保持不变，demo、控制台五子棋、桌面壳和规则源码均未修改；没有提交、打包或部署。
- 共享 lyi 在测试完成时工作区干净；约 11:42 的最终核对发现新出现未跟踪的 `.codexfa/`、`REQUIREMENTS.md`、`REQUIREMENTS_STATE.json`。本任务没有创建或修改这些文件，已保留。共享工程已跟踪文件仍无差异。

## 16. 持续集成与规格恢复资料

### 16.1 持续集成本地接入

新增 [工作流](.github/workflows/qi-regressions.yml)、[统一入口](scripts/ci.ps1) 和 [CI 配置说明](CI.md)。工作流响应 push、pull request 和手动触发，在 Windows runner 上运行当前两组回归目标；本地可调用同一个入口。

入口使用真实共享依赖和 `--locked`，分别要求至少 20 个前端测试与 8 个 CLI 测试实际通过。Cargo 失败、成功但没有有效测试摘要、零用例或数量不足都不能产生通过结果。脚本从自身位置确定项目，不依赖当前工作目录。

两工程需要同级检出为 `qi/` 和 `lianyi编程语言/`，保留现有 Cargo 路径；不改清单或锁文件。云端以 `LYI_REPOSITORY` 指定共享仓库，以 `LYI_REVISION` 指定完整 40 位共享提交，不接受可变分支/tag。私有共享库可配置只读 secret `LYI_READ_TOKEN`。checkout 固定到经官方远端核实的 v6 提交，工作流默认 `contents: read` 并关闭凭据持久化。

验证证据：

- 从 `demo/` 调用 `..\scripts\ci.ps1 -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe'`：退出 0，20 + 8 = 28 tests passed。日志：[ci-entrypoint.log](target/verification/ci-entrypoint.log)。
- 官方发布的 actionlint 1.7.11 静态检查工作流：退出 0；工具仅放在忽略的 `target/`，未新增项目依赖。
- 对工作流的实际配置校验块测试：缺少 `LYI_REPOSITORY` 退出 1；`LYI_REVISION=main` 退出 1；有效仓库名形式与完整 SHA 的语法检查退出 0。使用了隔离测试值，没有配置真实远程服务。证据：[ci-config-cases.json](target/verification/ci-config-cases.json)。
- 在独立 Cargo 替身中核对检查入口的失败处理：前端 Cargo 退出 23 原样返回 23；前端通过后 CLI 退出 37 原样返回 37；命令退出 0 但零测试或缺少摘要均返回 1。四项都符合预期，不把这些模拟检查计入 28 个真实 Rust 测试。证据：[ci-gate-cases.json](target/verification/ci-gate-cases.json)。

**当时未接通的可选云端方案**：Qi 与共享 lyi 均无 remote，也没有云端 Actions 运行记录。用户随后澄清采用本地项目流程，因此不再索取远程仓库信息；没有创建仓库、推送、设置凭据或触发远程任务。本地检查不受此影响。

### 16.2 规格恢复资料边界

[SPEC_RECOVERY.md](SPEC_RECOVERY.md) 收集源码、测试、历史说明与实测记录，用文件和行号支撑当前行为，并把历史规划、矛盾和待确认契约分开列出。

资料包含 19 项现状行为证据和 9 个待确认决策，覆盖恢复目标、绑定/作用域、Unit/返回、诊断兼容、for 精确语义、项目/模块、共享执行契约、运算边界与历史路线。整合时已按最终 README 和报告重核引用行号。

资料稿不等同于正式规格，观察到的实现不自动成为永久语言设计；本轮没有创建 `SPEC.md` 或修改语言实现、现有 28 个测试、Cargo 清单和锁文件。恢复正式规格前，应先解决资料稿中的决策项，再根据用户确认结果整理对应条目。

## 17. 本地流程与 for 行为证据

### 17.1 范围调整

用户澄清“好像没有云端，我们这个是自己做的项目”后，工作流调整为本地持续验证。运行 `scripts/ci.ps1` 不需要 GitHub 账号、remote 或访问凭据。此前准备的 GitHub Actions 文件仅作将来可选参考，云端首次运行与远程合并保护已不再作为本轮交付条件。

另已询问本机 Git 提交/合并前自动检查与手动运行之间的偏好；尚未收到明确选择，因此保持当前手动入口，没有安装 hook 或改动 Git 配置。检查时没有自定义 `core.hooksPath`，也没有实际的 pre-commit、pre-merge-commit 或 pre-push hook；未据此替用户启用自动拦截。

### 17.2 新增可执行例子与测试

[for 示例说明](verification/for-semantics/README.md) 提供三个各自带 `qi.toml` 的独立项目。三个项目的 `check` 与 `run` 均退出 0，输出匹配说明；CLI 回归通过 `include_str!` 直接复用它们的源码。

| 观察项 | 当前实测结果 |
| --- | --- |
| 循环体修改终点 | 终点从 5 改为 2 后仅访问 0、1；输出 `01` 和 `2`，证明终点局部变量会重新读取 |
| 起点和终点函数副作用 | 输出顺序为 `start, end, body:1, end, body:2, end`；起点一次，终点含最终失败检查共三次 |
| 循环体给 i 赋值 | 每轮 i 先加 2，尾部再加 1，依次访问 `0,3,6`，输出 `036` |
| 赋值后 continue | 轨迹为 `024567`，证明该 for 的 continue 执行一次尾增 |
| 嵌套 continue | 输出 `02,12,22,`，内层 continue 没有提前推进外层 |
| 空/逆向区间 | 不执行循环体，逆向区间仍检查一次终点；输出 `end`、`done` |
| Int 端点附近区间 | MAX..MAX 为空；MIN..MIN+1 与 MAX-1..MAX 各执行一次，没有失败条件之后的额外尾增 |

新增 7 项测试位于 [cli_regressions.rs:369](crates/qi_cli/tests/cli_regressions.rs#L369)。本轮未发现需要修复的实现缺陷，没有更改循环语义或其他生产源码。

### 17.3 当前统一检查结果

```powershell
& .\scripts\ci.ps1 -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe'
```

实际结果：**20 frontend + 15 CLI = 35 tests passed，0 failed**，退出 0。脚本的 CLI 最低通过数同步提高到 15；独立模拟 Cargo 返回“20 个前端、14 个 CLI 成功”时，入口退出 1 并要求至少 15 个 CLI 通过，证明新覆盖计数受检查。模拟验证不计入 35 个 Rust 用例。

日志：[local-ci-35.log](target/verification/local-ci-35.log)、[低于新门槛的拒绝记录](target/verification/ci-cli-under-count.log)。CLI 测试文件格式检查通过。共享 lyi 的 49 个通过结果沿用此前检查，本轮未重跑；桌面 GUI 与 release 产物本轮亦未重复验证。

### 17.4 规格确认状态

D01 已通过问题界面请求选择，尚未收到明确答案；D02–D04 仍按顺序待确认。D05 已从源码推断补充为可执行证据，但“终点每次检查求值、循环变量可赋值”是否作为永久契约尚未确认。

没有将推荐选项、默认预选、用户要求继续任务或项目位于本地，等同于对语言设计的确认。`SPEC.md` 仍未创建，决策状态记录在 [SPEC_RECOVERY.md](SPEC_RECOVERY.md) 第 6 节。

## 18. D01–D04 确认与规格恢复

2026-11-12 约 12:53（Asia/Shanghai）。用户在四条明确的 D01–D04 选项后回复 `1.2.3.4`，本轮据此记录既有确认并恢复规格，没有重新请求相同确认。

| 决策 | 本轮已确认范围 |
| --- | --- |
| D01 | 按当前 v0.3 恢复，历史未来路线放附录，不声称逐字找回原规格 |
| D02 | let 类型固定且可赋值；函数参数不可变；遮蔽细则未一并确认 |
| D03 | 保留当前 Unit 与 return 限制，暂不扩展语法 |
| D04 | 稳定错误码与源位置；错误文案不承诺逐字兼容 |

### 18.1 交付范围

- 新增 [SPEC.md](SPEC.md)：当前语言、项目与 CLI、内置和预导入、诊断、共享运行边界、可执行例子、验收证据及历史路线附录。
- [SPEC_RECOVERY.md](SPEC_RECOVERY.md) 第 6 节记录明确选择，D05–D09 以及活动作用域遮蔽细则继续待确认。确认当前规格恢复不等于启动历史路线。
- [REQUIREMENTS.md](REQUIREMENTS.md) 与 [REQUIREMENTS_STATE.json](REQUIREMENTS_STATE.json) 保存本地需求确认投影，确认版本 66。工具的通用领域条目只描述本轮文档恢复范围及范围排除；“没有开放问题”不代表 D05–D09 已作设计决定。
- README 与 CODEX_CONTEXT 同步规格状态、let 语义、历史路线性质及当前能力边界。README 还把桌面胜局“弹出”改为实际的窗口内提示。
- `ast.rs` 与 `parser.rs` 只修改注释：let 类型固定但可赋值；裸 return 在 AST 中保留后由 sema 拒绝。没有更改这些文件的可执行语句。
- 同会话更新英文执行简报，`english-check` 返回 `ok: true`、`status: ready`、CJK 字符数 0。简报未转发给其他模型。

### 18.2 本轮验证

运行现有入口：

```powershell
& .\scripts\ci.ps1 -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe'
```

结果：**20 frontend + 15 CLI = 35 tests passed，0 failed**，退出 0，无 Rust 编译警告。日志见 [spec-restoration-ci.log](target/verification/spec-restoration-ci.log)。不新增与注释或文档实现相互映照的测试。

直接提取 SPEC 第 10 节的 Qi 代码块，写入 `target/verification/` 下隔离的新项目，使用真实 `qi.exe`：`check` 退出 0，`run` 退出 0，输出 **`total=6`**。记录见 [spec-example.json](target/verification/spec-example.json)。文档相对链接、源文件行号锚点与标题锚点检查通过，`git diff --check` 通过。

本轮未重跑共享 lyi、GUI 或 release 验证；此前 49 项共享测试与桌面截图仍保留其原始时间和条件。没有修改语言行为、共享依赖、Cargo 清单、锁文件或已分发可执行文件，没有安装 Git hooks、提交、发布或进行远程写入。

## 19. D05、D06 确认与下一阶段方案

2026-11-12（Asia/Shanghai）。用户再次回复 `1.2.3.4`，对应前一轮明确列出的四项：确认 D05 for 规则、确认 D06 本阶段项目装载范围、比较 D07 执行方式，以及整理 D08–D09 下一阶段范围供选择。

### 19.1 本轮交付

- 本地需求账本通过确认门禁，最新版本 **80**。D05、D06 是已确认决定；D07–D09 是已授权的分析任务，所推荐方案没有被当作已确认实施范围。新增 [REQUIREMENTS_CHANGELOG.md](REQUIREMENTS_CHANGELOG.md) 记录变更。
- 同步 [SPEC.md](SPEC.md)、[SPEC_RECOVERY.md](SPEC_RECOVERY.md)、README、CODEX_CONTEXT 与 [for 例子说明](verification/for-semantics/README.md)：保留递增半开区间、终点每次检查求值、循环变量可赋值和 continue 递增一次；保留本阶段顶层装载与清单存在性检查。
- 新增 [DECISION_OPTIONS.md](DECISION_OPTIONS.md)：比较交互普通执行与无 stdin 的显式受限执行，整理候选 B（CLI 接入）、A（String 不等与 Bool 相等/不等）、C0（P3b 数据契约），并列出验收条件和共享层影响。
- 共享 API 的限制包括：逐指令协作检查、绝对 deadline、每顶层调用计数重置、拒绝 stdin、按 UTF-8 字节限制字符串与 stdout；普通模式仍有调用深度限制。GUI 的动作状态和预算粒度需要单独设计。
- B 的命令、数值和失败行为均为具体待选建议；A 不能仅放开前端类型检查；P3b 不会自动交付完整 JSON parser。详见方案文档，不把候选写成当前已实现功能。

### 19.2 验证与证据时点

本轮只读核对本地共享执行 API、既有测试及历史路线；没有运行 Cargo、GUI 或 release 验证。此前最近一次 Qi 实测是第 18 节的 **35 passed，0 failed**；共享 **49 passed** 继续沿用第 15 节的原始记录。共享执行限制文件现有九项测试，本轮仅核对覆盖点，没有宣称复跑或以它们证明候选 CLI 已实现。

英文执行简报检查通过，需求门禁为 `confirmed` / `ready`。本轮文档链接与行/标题锚点检查、确认状态一致性检查及 `git diff --check` 通过；测试、源码、Cargo 清单和锁文件保持原范围。

没有启用受限 CLI、增加运算符、实现 DataCore、修改共享工程、安装 hooks、提交或写入远程服务。待选条目已做成可审阅范围，后续选择后再更新规格并进入对应交付。

## 20. 受限 CLI 实施、禁止遮蔽确认及 A/C0 分析

2026-11-12（Asia/Shanghai）。用户最新 `1.2.3.4` 明确采用 B 首版实施与验证、授权 A 降级路径研究和 C0 契约建议，并确认禁止遮蔽活动作用域绑定。需求门禁确认版本 **93**；未将 A/C0 的推荐语义升级成已确认语言设计。

### 20.1 实现与文档

| 文件 | 本轮结果 |
| --- | --- |
| [CLI 入口](crates/qi_cli/src/main.rs) | 分发 `run --bounded`；保留源码映射；编译与降级后新建显式固定限额/token，使用现有 Vm 方法；受限错误通过 code/span 渲染 |
| [CLI 回归](crates/qi_cli/tests/cli_regressions.rs) | 保留原 15 项，新增 10 项；双线程排空 stdout/stderr，支持保持 stdin 管道打开，保留 10 秒超时回收及安全 fixture 清理 |
| [统一检查入口](scripts/ci.ps1)、[CI.md](CI.md) | CLI 最低数提高到 25，前端仍为 20；共 45 项，独立运算探针不计入 Rust 回归数量 |
| SPEC、SPEC_RECOVERY、README、CODEX_CONTEXT、DECISION_OPTIONS | 同步 B 已交付、禁止遮蔽已确认、A/C0 仅为分析或提案；更新源码引用行号 |
| [OPERATOR_LOWERING.md](OPERATOR_LOWERING.md) | A0 零共享源码改动与 A1 两 HIR 变体路线、求值/栈合流证明、真实现有 IR/VM 探针及未验证边界 |
| [DATACORE_C0.md](DATACORE_C0.md) | 8 项推荐决定和正反例，涵盖字段、变体、match、递归类型、相等与格式迁移；未实现新语法 |

B 的固定约定为每次 100,000 条指令、编译后新建 1,000 ms deadline、单字符串与 VM stdout 缓冲各 65,536 UTF-8 字节；输入在读取前拒绝，失败退出 1 且不打印运行缓冲。普通 run 的输入、运行错误 Debug 格式和额外末尾换行保持；成功受限运行也保留该包装换行，包装字节不属于 VM 缓冲配额。

限制是逐指令协作式检查，不覆盖编译或诊断文本，不承诺 OS 沙箱、总内存配额或严格进程超时。没有新增可调限额、OS 取消桥接、GUI 接入或字节码格式。

### 20.2 本轮实际验证

```powershell
& .\scripts\ci.ps1 -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe'
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' build --workspace --all-targets --locked
```

结果：**20 frontend + 25 CLI = 45 passed，0 failed**；全工作区全目标 debug 构建退出 0，无 Rust 编译警告。日志：[bounded-ci.log](target/verification/bounded-ci.log)、[bounded-build.log](target/verification/bounded-build.log)。

新增 10 项检查：有限递归/循环程序双模式输出一致；死循环按实际预算或 deadline 原因终止并保留位置；保持 stdin 打开时拒绝 read_line；普通模式实际 stdin 输入；VM stdout 的 UTF-8 精确边界；println 换行计入缓冲；不打印的大字符串界限；跨文件运行错误和缓冲抑制；无效参数和帮助；新模式下前端/布局错误兼容。

仓库 demo 经真实 `target/debug/qi.exe run --bounded` 输出 `Hello, Qi!`、`1..10 sum = 55`、`countdown: ---go`，退出 0。日志见 [bounded-demo.log](target/verification/bounded-demo.log)。两份变更 Rust 文件的 rustfmt 检查与 PowerShell AST 检查通过。只读代码复审未发现阻塞性缺陷。

### 20.3 运算分析的独立证据

- 直接以现有字节码构造的 **19 个配方案例**通过，包括 Bool 真值表、内部取反、字符串相等后取反和嵌套。真实函数打印证明左右各求值一次、顺序正确；额外栈前缀保留。源码与结果见 [probe.rs](target/verification/operator-lowering/probe.rs)、[result.json](target/verification/operator-lowering/result.json)。
- 当前公开 HIR 构造私有 eq/not 函数的 **2 个案例**经现有 lowerer 和 VM 通过；遗漏模块归属的反例被拒绝。见 [typed_helper_probe.rs](target/verification/operator-lowering/typed_helper_probe.rs)、[typed-helper-result.json](target/verification/operator-lowering/typed-helper-result.json)。
- 同一路径的补充复核通过 **12 个 Bool/String 组合**，另核对源 ID、双模块归属、Call 与预算错误位置、额外调用帧及错误类型拒绝。见 [typed_helper_audit.rs](target/verification/operator-lowering/typed_helper_audit.rs)、[typed-helper-audit-result.json](target/verification/operator-lowering/typed-helper-audit-result.json)。
- 探针使用已有 rlib 与 rustc，不修改产品或共享源码，也不把新运算接入 Qi。它们不计入 45 项回归，不代替未来产品接线、诊断和产物兼容测试。A0 的额外帧/计费、源码定位和宿主反射边界见分析稿。

C0 的 DataCore text 示例全部是未实现提案，未运行，也不从本轮探针推定 struct/enum/match 或完整 JSON parser 已可用。

### 20.4 保留范围与最终检查

本轮没有修改共享源码，也未重跑其 Cargo 测试；此前 49 项结果保留原时点。最终核对时相邻共享工程的唯一 tracked diff 是其他工作新增的 `.gitignore` 条目 `/bootstrap/out/`，本轮予以保留；其 tracked Rust 源码、清单和锁文件无差异。Qi 的 Cargo 清单、锁文件和根目录 `五子棋.exe` 共 6 个文件的 SHA-256 与执行前一致，未替换已分发程序。没有重新做 GUI/release 验证，没有新增依赖、提交、发布、安装 hooks 或远程写入。

英文执行简报通过检查，本地需求状态为 confirmed/ready。12 份文档的链接、行/标题锚点及确认状态一致性检查、`git diff --check` 通过；原始工作区更改继续保留。
## 21. A0 比较运算、C0 契约确认与本地方案

用户最新 `1.2.3.4` 选择四项后续，确认门禁版本 **104**。本轮实现仅限 Qi 的 A0 标量比较；C0 只采纳契约，GUI 和共享升级只制定方案。

### 21.1 产品改动与必要调整

[sema.rs](crates/qi_frontend/src/sema.rs) 实现 String `!=`、Bool `==` / `!=`。每个比较独立生成 eq/not TypedFunction，其源码不可命名的内部名称不进入源码名称表和递归状态；源函数 ID、入口、模块成员前缀保持，helper 归属实际来源模块。所有合成节点使用对应比较 span，操作数原 span 保持。新增 `QI4007` 拒绝函数 ID 空间溢出，不截断重用。

为保持 check 原先报告源码函数数的行为，必要扩展 [lib.rs](crates/qi_frontend/src/lib.rs)：新增一次解析的 `analyze_with_source_function_count`，保留原 analyze 包装；[CLI](crates/qi_cli/src/main.rs) 使用该数，不依赖内部名字过滤。该小幅边界调整没有引入依赖或二次解析。

第一轮严格 span 断言发现原 [parser.rs](crates/qi_frontend/src/parser.rs) 在参数列表消费右括号后取下一 token 作调用结尾，导致比较范围过长。已让参数解析返回真实右括号 span，空/非空参数沿用原语法；保留严格断言。第一轮日志见 [a0-ci-first-failure.log](target/verification/a0-ci-first-failure.log)，最终结果见下节。

### 21.2 实际验证

- [本地计数入口](scripts/ci.ps1)：**24 个前端 + 33 个 CLI = 57 passed，0 failed**。保留此前 45 项，新增 4 + 8；最终日志 [a0-ci.log](target/verification/a0-ci.log)。
- `cargo build --workspace --all-targets --locked`：退出 0，无 Rust 警告，耗时 2m 18s；日志 [a0-build.log](target/verification/a0-build.log)。
- README 三比较例子经真实 debug CLI check、run、run --bounded 退出 0；check 为 1 模块、1 源函数，两模式均输出三行 true，结果见 [a0-example-result.json](target/verification/a0-example-result.json)。
- 新增覆盖真值表、Unicode 精确内容不等、左右各求值一次且不短路、嵌套/互递归/循环、源身份和计数、混合类型及排序错误、操作数失败位置。真实预算与深度回归核对费用和来源，未把旧独立探针加入 Cargo 计数。
- helper 比较开销除操作数/消费者外：Bool 相等 5/7 条、Bool 不等 10/12 条、String 不等 6 条；具体写法峰值多一帧，不是语言固定计费承诺。接近深度/预算上限的程序可能更早失败，此成本已明确记录。

独立只读复审未发现 A0 接线的阻塞缺陷。6 份 Rust 文件格式检查、PowerShell 脚本语法检查（0 个错误）、14 份文档的 314 条引用与行/标题锚点检查、`git diff --check` 均通过；无源变动后不重复整套 Cargo。

### 21.3 三项文档交付与界限

[DATACORE_C0.md](DATACORE_C0.md) 的八项推荐已写入 SPEC 并确认为未来契约，所有 DataCore 示例仍未实现、未运行。没有分配新的 envelope 或 opcode。

[DESKTOP_BOUNDED_PLAN.md](DESKTOP_BOUNDED_PLAN.md) 说明每阶段固定预算相加、同一动作绝对 deadline/token、后台单任务与局面代次、候选状态一次提交；数值仍待实施阶段测量采纳。当前 VmExecution 没有耗用指令数，不能假称已有跨顶层调用动态剩余额度；Vm 也不存棋盘或提供事务回滚。

[SHARED_COMPATIBILITY.md](SHARED_COMPATIBILITY.md) 明确 Cargo.lock 不锁 path 源内容、记录实际消费输入、升级前后验证、黄金样本条件及未来读写矩阵。内部 BYTECODE_VERSION 1 与 envelope 10 分开；共享 lyi_build 当前只有 writer，没有 reader，本轮没有建立不可变源快照、黄金产物或读取互操作证据。

### 21.4 保留范围

共享 tracked 源码、Cargo 清单和锁文件本轮未改；相邻工程其他工作产生的 `.gitignore` 与未跟踪内容保留。Qi 清单、锁文件、GUI Rust 源码及根目录分发 exe 共七文件的 SHA-256 与执行前快照全部一致；没有更新已分发程序。未重跑 GUI、release 或共享 Cargo 测试，此前 49 项共享结果不冒充本轮结果。

没有新增依赖、安装 hooks、提交、打包、发布、部署或远程写入。版本 104 与英文简报均保持确认/可执行状态；原有工作区编辑继续保留。

## 22. C1 详细设计与本地验证工具

2026-11-12，用户以 `1.2.3.4` 选定前条四项，需求确认版本 **115**。本轮只实施验证工具和设计文稿，不实施 DataCore、GUI 受限调用或共享升级；C0 契约沿用版本 104 的采纳，C1 的新建议没有自动成为已确认契约。

### 22.1 四项交付

| 交付 | 结果与范围 |
| --- | --- |
| [C1 详细设计](DATACORE_C1_DESIGN.md) | 类型身份、不可变聚合值、typed HIR 与降级、五个候选指令、CFG/栈/类型验证、资源计费、磁盘布局和 v10 边界；仅提案，未实现新语法/API |
| [消费源指纹](verification/shared-inputs/README.md) | 首个基线含 38 文件：共享 20、Qi producer 18；覆盖 9 个本地 crate 及两边根清单/锁文件，verify 不刷新、record 不覆盖，14 项隔离自测通过 |
| [v10 黄金验证](verification/artifact-v10/README.md) | 6 套现有语法/A0 固定样本全部通过：真实内存双模式执行、两次写入与黄金逐字节一致、头部版本、拒绝覆盖、无效模型拒绝；8 项隔离负例均按预期拒绝 |
| [规则预算测量](verification/gomoku-budget/README.md) | 1,650 例真实规则执行全部核验返回值、最小成功预算 N 与 N−1 的 LYI5021；覆盖所有格、合法序列、满盘及四方向扫描压力输入 |

C1 中 envelope 11、内部版本 2、opcode 52–56、聚合资源限额与 legacy reader 约束均为候选，未分配号码或编辑共享实现。设计中的字节流解析和类型验证尚非现有能力。

### 22.2 执行与证据

```powershell
& .\scripts\shared-inputs.ps1 verify
& .\verification\shared-inputs\self-test.ps1
& .\scripts\verify-artifact-v10.ps1 -RustcPath 'C:\Users\Xiao Lin\.cargo\bin\rustc.exe' -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe'
& .\scripts\measure-gomoku.ps1 -RustcPath 'C:\Users\Xiao Lin\.cargo\bin\rustc.exe'
```

指纹整体 SHA-256 为 `E8F02D51874D6C1CFAF3B657204B9A151DAFA7A12206EEA418A1C48E2506B996`；共享与 Qi producer 独立摘要见 [baseline.json](verification/shared-inputs/baseline.json)。初次记录和后续 verify 均保留旧基线；自测结果见 [self-test-result.json](target/verification/shared-inputs/self-test-result.json)。

最新黄金正向证据：[6 套结果](target/verification/artifact-v10/run-20261112T075031522Z-dd7ec91466304f6db1f73264ee5fad85/result.json)。复审发现并修复 emitter 固定身份未比较、输出祖先 junction 和运行后未重新枚举源码集合三处工具缺口；[8 项负例结果](target/verification/artifact-v10/review-final-2c78b0ad2b794edbb0f2c9bb9eeec9ed/result.json)包含源码/黄金/来源记录篡改、黄金缺失、emitter 篡改、输出祖先 junction、新增空源码。最后一项直接调用正式共用集合检查函数前后核验，**不是整轮并发注入测试**。真实黄金、manifest、初始 producer 和 emit.rs 哈希保持；junction 哨兵未变，未向外部创建 run 目录，仅删除隔离链接本身。

黄金首次来自当前 A0 producer，不是旧编译器历史产物。当前 lyi_build 只有 writer，没有 reader；这些结果不证明磁盘读取、跨版本互操作或完整 opcode 集合兼容。指纹仅证明源字节身份，另核对实际 rlib/工具身份并沿用已有构建证据，不冒充完整可重现构建或源码快照。

规则函数样本峰值：`cell_empty=6`、`place=5`、`won=1203`、`next_player=6`、`initial_board=1144`，内部 `won_line=442`、`count_dir=384`。原建议预算余量充足，但没有采纳/降低它们，也不将有限棋盘构造当作全局最坏证明。固定结果和输入见 [measurement.json](verification/gomoku-budget/measurement.json)、[measurement-inputs.json](verification/gomoku-budget/measurement-inputs.json)，本轮原始输出见 [测量结果](target/verification/gomoku-budget/run-20261112T074854341Z-69649f5f91164814bcc08a9481dc8752/results.json)。少量本机计时不证明 100 ms UI 期限；窗口、后台调度、取消竞态和状态提交仍未验。

两个执行工具在运行前后均核验源指纹及实际输入，输出使用新 GUID 目录并拒绝 reparse 路径。所有 rustc 编译输出只写 Qi target。Cargo 仅用于离线元数据/版本查询，**本轮未运行 Cargo build/test**；第 21 节的 57 项与全目标构建、第 15 节的共享 49 项和此前 GUI 证据均保留原时点，不与新脚本用例混计。

### 22.3 保留范围与最终检查

执行前记录的 14 个受保护文件 SHA-256 全部保持：包括 Qi 根/三个 crate 清单及锁文件、前端五源文件、CLI、GUI Rust/规则和根目录分发 exe。共享 tracked 源码/清单/锁文件无改动；相邻工程其他工作的 `.gitignore` 条目及未跟踪内容保留。没有运行 release、GUI、打包、提交、发布、部署、hooks 或远程写入。

独立只读复核确认三项工具缺口已闭合，未见阻塞缺陷。两份 harness 的 rustfmt 检查、四份 PowerShell 脚本 AST 检查、18 份文档的引用/行号/标题锚点及 `git diff --check` 均通过；同会话英文简报检查 ready，需求账本版本 115 ready。完整计数与保留文件核验见 [最终检查记录](target/verification/c1-final-checks.json)。

## 23. 桌面受限执行与本地 CI 整合

2026-11-12，用户再次以 `1.2.3.4` 选定四项，需求确认版本 **128**。本会话先写英文执行简报并通过检查，再按确认范围实施；保留第 22 节的历史验证证据。

### 23.1 四项交付

| 交付 | 实际结果 |
| --- | --- |
| [C1 九项推荐取舍](DATACORE_C1_DECISIONS.md) | 对应 C1 第 12 节，逐项给出推荐、备选、消费者迁移和验证切片；仍待确认，未分配版本/opcode/诊断码，也未改共享实现 |
| [桌面受限执行](DESKTOP_BOUNDED_PLAN.md) | 单后台工作者、有界消息、动作取消、绝对期限、完整候选一次提交；UI 保留旧状态并非阻塞轮询，失败不出现部分更新 |
| [本地 CI](CI.md) | 前后源指纹、保留 24 前端和 33 CLI、加入 19 桌面测试及 6 套 v10 黄金；零测试/少测/缺失汇总/非零退出或源漂移均不能通过 |
| [双工作区快照/恢复方案](LOCAL_SNAPSHOT_PLAN.md) | 仅方案：源/暂存/未跟踪与删除状态、秘密整文件排除、稳定采集、隔离恢复、路径与链接边界；未创建快照或执行恢复 |

桌面实现位于 [main.rs](crates/qi_gomoku_app/src/main.rs)、[engine.rs](crates/qi_gomoku_app/src/engine.rs)及[测试](crates/qi_gomoku_app/src/engine/tests.rs)。落子四阶段上限分别为 5,000/5,000/85,000/5,000 指令，共用接受动作时创建的 100 ms 绝对期限和新 token；重开为独立动作 10,000 指令。每阶段字符串上限 4,096 字节、输出上限 0，stdin 在读取前拒绝。协作式检查不构成强制中断或严格墙钟保证。

board/player/winner/moves/last_move 作为完整 GameState 校验；place 仅允许目标格改变，next_player 必须为另一方，胜局/满盘不继续换玩家。身份匹配及 token/deadline 最终检查通过后，在唯一发布点替换完整状态。任务/结果通道各容量 1，重开最多保留一个最新待发动作，关闭取消后丢弃通道，不等待线程 join。

### 23.2 真实 Cargo 与正式门禁

| 验证 | 最终结果与证据 |
| --- | --- |
| 整合 CI | **24 前端 + 33 CLI + 19 桌面 = 76 passed，0 failed**；[最终日志](target/verification/desktop-ci-final.log) |
| 全目标 debug 构建 | `cargo build --workspace --all-targets --locked` 通过，无 Rust 警告，2m 05s；[构建日志](target/verification/desktop-build-final.log) |
| 正式 v10 黄金 | 6 套通过，保持固定 writer/rlib/emitter/fixture/producer 与黄金身份；[本轮结果](target/verification/artifact-v10/run-20261112T090738574Z-8d44dfb251e94324ac2e656d84f26481/result.json) |
| CI 工具隔离回归 | **24 项通过**；[结果](target/verification/local-ci/run-c0d6e253b9924e65b2c09f35bb8b213d/result.json)。仅 Cargo 测试输出使用显式 stub，正式指纹/黄金和 CI 逻辑实际运行，不计入 76 项 Rust 用例 |
| 输入集合 | 最终 40 文件（共享 20、Qi 20）运行前后指纹相同；37 个非 GUI 输入与封存的初始基线相同 |

19 项桌面自动化覆盖真实规则的四方向胜利、满盘、占位/终局拒绝、各阶段预算与返回值、非法棋盘、输入/输出/字符串限制、来源诊断、取消/期限、旧回执、重开合并、真实后台执行、关闭不等待，以及首帧初始化的两项回归。既有 57 项前端/CLI 源码与测试保持，新增计数未以独立探针或脚本案例填充。

首次候选曾通过 74 项（24+33+17）及全目标构建，但实际窗口暴露首帧绘制使初始化回执过期，见[原始故障截图](target/verification/desktop-first-frame-expiry.png)。修复为首次绘制后的下一**实际帧**才接受自动初始化；同帧多次 pass 不触发，预热时禁止落子，显式重开/取消结束自动计划。期限没有延长。随后新增两项回归并重新完成上述最终 CI 与构建，首次日志继续保留，不冒充最终结果。

### 23.3 窗口验收及边界

使用实际 `target/debug/qi_gomoku.exe`，仅子进程设置 DX12，完成下列窗口交互。证据为未经编辑的 690×870 客户区截图，避免采集其他应用背景。

- [启动](verification/2026-11-12/gomoku-bounded/startup.png)：首帧修复后无初始化期限错误。
- [交替落子与占位拒绝](verification/2026-11-12/gomoku-bounded/alternating-occupied.png)：已有格再次点击未增加棋子或换方。
- [黑方五连与终局拒绝](verification/2026-11-12/gomoku-bounded/black-win-terminal.png)：五黑四白后获胜，终局点击空格未新增棋子。
- [重开后重新落子](verification/2026-11-12/gomoku-bounded/reset-new-black-move.png)：重放胜局后重开，中心仅一黑子、轮到白方；末次自有窗口正常关闭。

[窗口结果](verification/2026-11-12/gomoku-bounded/result.json)记录程序 SHA、进程和限制。一轮窗口在重开前消失，原因尚未确定；使用新窗口补验重开，不能据此宣称长期稳定。窗口状态自动读取工具曾超时，后续使用有目标进程、标题、坐标边界检查的原生鼠标输入并恢复指针。窗口级取消/重开/关闭竞态压力、默认图形后端与跨平台仍未验；确定性自动化测试不替代这些窗口证据。

### 23.4 基线保留与最终检查

初始 [baseline.json](verification/shared-inputs/baseline.json) 的 38 文件整体指纹 `E8F02D51874D6C1CFAF3B657204B9A151DAFA7A12206EEA418A1C48E2506B996` 保留。首候选 [baseline-desktop.json](verification/shared-inputs/baseline-desktop.json) 的 40 文件指纹 `1BE0FEF638E66E02F5506094899010800647F8349BAB36222271C606390EC62A` 保留；首帧修复后另建 [baseline-desktop-verified.json](verification/shared-inputs/baseline-desktop-verified.json)，最终指纹为 **`54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`**。共享摘要保持 `F127F373B6937AC2A9A6C58F93BF9ED26B435F529335E2599EFF8D6AA817B595`。record 的 `baseline_refreshed=true` 表示该新路径初次写入，不是覆盖已有文件；CI 的 verify 均为 false。

黄金门禁规范重算两个源清单，双向校验全部非 GUI 输入集合/长度/SHA，仅允许 `qi_gomoku_app/src|tests` 内 Rust 宿主文件不同；game.qi、frontend/CLI、根/各 crate 清单和锁文件、所有共享输入继续固定。初始 producer 锚定旧基线，fixture 副本也须匹配主目录 manifest/producer，不能自行重封后通过。源身份不等于任意已有 rlib 的构建来源，固定黄金不证明尚不存在的 reader 或跨版本互操作。

执行前保留的 13 个产品文件、10 个旧基线/黄金文件及首候选基线继续核验；共享 tracked 源码/清单/锁文件保持，其他工作的 `.gitignore` 与未跟踪内容保留。根目录 `五子棋.exe` 没有更新，本轮交付开发程序。没有 release、打包、提交、hooks、发布、部署、远程写入或真实快照恢复。

最终格式、脚本语法、文档引用、受保护哈希、需求版本与英文简报检查记录见 [desktop-final-checks.json](target/verification/desktop-final-checks.json)。第 15 节共享 49 项、第 22 节 1,650 个测量案例及既往工具负例保留其执行时点，本轮没有重复共享 Cargo 测试或规则测量。

## 24. C1 采纳、只读预览与 release 分发

2026-11-12，用户以 `1.2.3.4` 明确选择上一回复全部四项，需求确认版本 **141**。它单列授权采纳 C1 方向、实现预览、备份更新根 exe 和窗口调查；不启动共享源码实施、C2/C3、真实源码快照或恢复。本会话英文简报先通过检查，再开始实施。

### 24.1 C1 设计决定与后续切片

[C1 决策单](DATACORE_C1_DECISIONS.md)九项方向已采纳，[详细设计](DATACORE_C1_DESIGN.md)及 SPEC 同步。新增[实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)：先做 C1-REG 登记，再按 schema/不可变值、HIR、lowering/verifier、codec、资源与消费者集成分片，明确 owner、依赖、API 迁移和接受/拒绝矩阵。

envelope 11、内部 2、opcode 52–56、tag/诊断号及资源数值仍是候选；公开 API 真实签名与迁移期限要先登记。已选架构不重新投票，设计采纳也不等于已经编辑共享代码或具备新 reader。原始黄金与兼容边界继续保留。

### 24.2 只读快照预览

[工具](scripts/preview-local-snapshot.ps1)固定 `F:\qi语言` 与 `F:\lianyi编程语言`，通过[内部实现](verification/snapshot-preview/preview-core.ps1)生成元数据清单；无扫描任意根、真实复制或恢复模式。它观察工作树/index、dirty/untracked、删除、部分暂存和未合并 stages，拒绝越界/reparse/外部 Git 布局，并对含秘密路径的所有版本整文件排除。

**29 项隔离测试通过，0 failed**；[结果](target/verification/snapshot-preview/run-1df0dee89263475e8884fa86a64add89/result.json)。测试只在 Qi target 下创建 fixture 仓库和合成内容，没有修改真实 index 或运行 Cargo。

真实[预览报告](target/verification/snapshot-preview-9d1aab3614c44317b9c53b37715be8fd.json)退出 0，两次允许公开的元数据清单相同；[摘要](target/verification/real-snapshot-preview-summary.json)：

| 内容 | Qi | shared | 合计 |
| --- | ---: | ---: | ---: |
| 安全工作树候选 | 138 | 287 | 425 |
| 安全 index 版本 | 18 | 24 | 42 |
| dirty/untracked 路径元数据 | 127 | 264 | 391 |
| 恢复缺口 | 6 | 12 | 18 |

9 个路径因保守 secret 键名规则排除，涉及 token/api_key 等名称，不等于发现 9 个真实凭据；另有 9 个未知二进制待审。只报告路径、键名与原因，不输出值、命中行、内容 hash、OID/blob/patch；[排除结构检查](target/verification/snapshot-preview-redaction-check.json)通过。两边 Git index 字节前后一致。

源码/index payload 和 restore 标志均为 false。清单不是原子快照，排除文件的内部变动不在漂移检测范围；未保存 Git 历史/机器环境、未证明任意内容都能安全纳入，也不能用 JSON 报告恢复文件。后续文档编辑不改变这份报告的采集时点。详见[预览说明](verification/snapshot-preview/README.md)。

### 24.3 release 与旧版保留

`cargo build --release -p qi_gomoku_app --bin qi_gomoku --locked` 退出 0，无 Rust 警告，25.40s；[日志](target/verification/gomoku-release-build.log)。旧根 exe 先复制并核对，再替换根目录，最终[交付记录](verification/releases/20261112T093554Z-6e6a2907/delivery.json)为：

| 文件 | 字节数 | SHA-256 |
| --- | ---: | --- |
| [根目录五子棋.exe](五子棋.exe)，与 target/release/qi_gomoku.exe 一致 | 14,712,832 | `F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1` |
| [旧版备份](verification/releases/20261112T093554Z-6e6a2907/五子棋.previous.exe) | 14,603,776 | `0AC6C4701126C6103B50C1437DF66D2F4B1BBB712AB9BA3D3C8EE32F25B7E0A8` |

备份位于 target 外，未被临时目录清理覆盖；回退说明见[release 文档](verification/gomoku-release/README.md)。这是单文件分发交付，不是双工作区源码快照。本轮没有额外压缩包、提交、发布、部署或远程写入。

### 24.4 窗口调查与真实压力

实际运行交付后的根 exe：[默认后端](verification/releases/20261112T093554Z-6e6a2907/window-evidence/default-result.json)在子进程不设置 WGPU_BACKEND 时完成启动、中心黑子及正常关闭，exit 0。[主压力](verification/releases/20261112T093554Z-6e6a2907/window-stress-23259601/result.json)完成 **20/20 取消、40 个重开输入、8/8 关闭**，其中 4 次观察到处理中再关闭；主动关闭均 exit 0，0 次意外退出。

取消使用仅针对自有进程精确命名规则线程的短暂停顿注入；看到真实按钮后向该 HWND 投递鼠标消息，finally 恢复线程。检查实际取消文本像素及 81 格无已提交棋子，区分取消和 deadline 到期；原始 PNG 保留。重开数是输入数，不能虚称每次都获接受。窗口与输入都核对 PID/标题/owner，文件输出限定 Qi 项目；不强制结束别人的窗口。

[最终补验](verification/releases/20261112T093554Z-6e6a2907/window-stress-4164d938/result.json)逐步确认 9 个棋格，零重试形成首行五黑、次行四白；[胜局截图](verification/releases/20261112T093554Z-6e6a2907/window-stress-4164d938/win-terminal.png)实际显示黑胜，终局空格拒绝及胜局重开 81 格为空通过。末次小样另有 1 取消/1 关闭，不混主压力计数。此前快速输入案例未成胜局，已以[人工复核记录](verification/releases/20261112T093554Z-6e6a2907/window-stress-69c87be1/manual-review.json)排除，随后验证脚本增加每步棋格检查。

旧进程 78144 没有退出码和关闭时序，不能重建其原因。本轮沿用旧启动方式的 debug 进程 43248 跨工具调用存活约 11 分钟，最后主动关闭、exit 0；原观察时段的[Application 事件查询](target/verification/window-historical-events.json)未见匹配崩溃/挂起事件。源码未见规则错误主动关闭路径，新压力也未复现提前退出，故**没有认定根因、没有宣称已修复旧退出、没有改生产 GUI 源码**。PE 子系统或 Job 成员身份单独不足以归因。

受控压力、固定像素与本机默认/DX12 结果不构成跨平台、其他缩放/字体、长期稳定或严格 100 ms 墙钟保证。[窗口验证脚本](verification/gomoku-release/window-stress.ps1)可复跑，使用新 GUID 证据目录。

### 24.5 保留与最终核验

本轮产品 Rust 源码没有改变，40 文件指纹仍为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`；共享摘要不变。原 13 个保护产品文件中只有明确授权的根 exe 更新，其余 12 个保持；旧 10 个基线/黄金文件、首候选及最终源基线保留。共享的其他工作继续保留。

76 项 Rust 测试、6 套金样、24 项 CI 工具隔离检查和全目标 debug 构建沿用版本 128 的已执行结果；本轮新增的是 29 项预览隔离、真实预览、release 构建和窗口验证，不与旧计数混合，也未重跑共享 49 项或 1,650 个规则测量。最终脚本语法、文档引用、输入哈希、分发/备份一致性、需求 141 和英文简报检查见[本轮最终记录](target/verification/release-final-checks.json)。

## 25. 实际软件能力审查与非游戏规划

2026-11-12，用户明确停止继续五子棋工作，并以 `1.2.3.4` 选择紧邻回复的四项审查/规划。需求确认版本 **178**；本会话英文简报检查通过后开始写规划稿。本轮不更新正式语言 SPEC，不实施新应用或语言功能，不运行游戏或产品测试。

| 交付 | 结论与证据 |
| --- | --- |
| [源码能力审查](QI_CAPABILITY_AUDIT.md) | 基础计算、String/Bool/Int、函数/循环和小型规则可表达；集合、业务数据结构、通用系统接口与分发链缺口明确。现有 Rust 编译器/VM 与应用业务分工分别说明 |
| [首个实用工具候选](PRACTICAL_TOOL_PROPOSAL.md) | 推荐本地批量配置检查器，具体产品细节待确认；尚未实现 |
| [输入输出与验收设计](PRACTICAL_TOOL_ACCEPTANCE.md) | 外部文件、规则、诊断/汇总、报告保存、故障和独立机器验证均有预期结果；所有新产品验收未执行 |
| [开发优先级](QI_PRACTICAL_ROADMAP.md) | 先定系统契约，再补数据结构与可靠 I/O，应用业务留在 Qi，分发与独立机器证据单列；既有 C0/C1 架构不重投，新增集合和接口另定范围 |

源码审查发现 `read_line` 忽略读取结果且只返回 String，EOF/空行和读取失败不能可靠区分；bounded 入口拒绝 stdin。VM 缓冲 stdout，CLI 在成功后才输出，使用 assert 制造业务失败不能保证报告保留。源码入口零参 Unit、缺应用 argv/业务退出状态、无通用文件读写和 reader/build/pack 等限制，见能力审查的源码引用。这是静态审查结论，未冒充新执行负例。

本轮不以游戏窗口、测试数量或 Rust 业务替代真实工具验收。24 前端/33 CLI、76 项整合 Rust 与 6 套固定黄金继续保留原执行时点，未重跑，未将新规划样例计作已通过测试。

[最终检查](target/verification/usability-final-checks.json)记录文档链接、空白、正式 SPEC 和 40 产品输入、12 项保留工具/二进制/基线及 10 项旧固定证据的保持情况。共享的其他工作和所有原记录保留，没有修改共享源码、执行快照/恢复或进行提交发布。

## 26. 配置检查器独立规格与实施契约

需求确认版本 **191**。用户选择紧邻回复的四项，采纳首个配置检查器产品，并授权形成独立产品规格、最小系统契约、任务拆分和运行器方案；本轮没有授权实际共享/语言/应用编码。先通过本会话英文执行简报检查，再编写文稿。

| 交付 | 已明确的内容 | 状态 |
| --- | --- | --- |
| [独立产品规格](docs/config-checker/SPEC.md) | 简单键值格式、五列规则、Qi 业务、JSONL、完整与部分失败、文件保持和交付验收 | 产品方案已采纳，未实现；根语言 SPEC 保持 |
| [系统契约草稿](QI_SYSTEM_CONTRACT_DRAFT.md) | 最小序列与通用文件/应用结果 API、错误、所有权、资源和旧接口迁移影响 | 新接口/数值仍待确认；没有源码实现 |
| [开发任务计划](docs/config-checker/DELIVERY_PLAN.md) | 依赖、共享/Qi 文件 owner、未来命令和正反例，以及首批一次性确认清单 | 任务未执行，不将拟运行命令记作已运行 |
| [运行器架构](docs/config-checker/ARCHITECTURE.md) | 嵌入 Qi 源码、启动编译、通用 I/O 和报告提交；必需内存验证/消费者切片与完整 C1 codec 分开 | 方案已具体化，新增 API/提前切片仍待确认 |

旧 C1 九项架构不重投；其协议/资源/API 登记草稿未自动正式占号。集合与 C2 前端属于额外前置。内存运行首版不能绕过验证，也不能宣称完整 C1 或磁盘 reader 已完成。已分发程序、固定黄金和原基线继续保留。

[34 项产品验收](PRACTICAL_TOOL_ACCEPTANCE.md)全部未执行。没有新程序构建/运行、游戏测试、Cargo 或私有输入处理。实际执行的只有文档/样例静态检查、需求门禁与保留身份核验，结果见[本轮最终记录](target/verification/config-contract-final-checks.json)。旧计数不作为本产品通过证据。

## 27. 独立 schema S1a 实现与目标 HIR 验证

2026-11-13，需求确认版本 **208**。用户选择上一回复全部四项，明确采纳 C-02a 最小 REG 和 C-04 三文件源码范围，并要求正反例、HIR 回归、保持核验及下一批范围提案。先确认本轮需求、验证同会话英文简报并记录哈希元数据，再开始实现。

[S1a 结果](docs/config-checker/S1A_RESULT.md)记录实际改动：共享 lyi_hir/src/lib.rs 只增模块导出，新 schema.rs 和 config_tool_types.rs；原 Type/Value/Instruction、其余源码、清单与锁不改。独立 schema 提供名义身份、原序和稀疏/前向引用、迭代无环/最长路径验证、九项必传限额和本地错误，不占协议号或新增生产默认值。

实际只选择 lyi_hir 运行离线锁定 Cargo 测试：**40 新集成 + 3 私有溢出/尺寸 + 9 既有 HIR = 52 passed，0 failed**；新两个 Rust 文件 rustfmt --check 通过。独立代码审阅未见阻塞缺陷。validate 内部计量和后续公开 type_id 查找的预算边界分别说明，没有将其称作全进程内存或执行沙箱。

[下一片提案](docs/config-checker/NEXT_MODEL_INTEGRATION.md)列七文件建议范围，指出 Type 去 Copy 对 HIR/lowerer/Qi sema/回归 helper 的实际迁移，VM/codec/新语法另片；本轮未实施该提案。[最终核验](target/verification/schema-s1a-final-checks.json)记录三文件范围、旧 HIR 回删导出后的相同哈希、其他源/清单/锁及原二进制/备份/黄金/源基线保持。旧 40 输入中一个已授权导出差异单列，不刷新历史基线。

没有运行或构建游戏，没有快照、恢复、提交或远程写入。配置检查器程序仍未实现，34 项产品验收和独立机器验收均未执行；52 个 HIR 测试不作为产品完成证据。

## 28. HIR/schema 接线、旧后端拒绝与七文件兼容迁移

2026-11-13，需求确认 **225**。用户选择紧邻四项，授权采纳七文件建议、登记接口后实施、完整绑定正反例与指定回归，以及受检值/执行验证后续范围提案。本会话英文简报先检查，55个既有源码/清单/锁输入与原证据先记录哈希，再按互斥owner实施。

[接口登记](docs/config-checker/HIR_SCHEMA_REGISTRY.md)和[实现记录](docs/config-checker/HIR_SCHEMA_RESULT.md)明确 Type::Named/非Copy、schema实例身份Eq/Ord/Hash、旧new与新with_schema、真实名称解析、完整迭代类型检查及显式work/pending限额。兼容MAX入口不新增有限生产profile，原结构校验成本仍在该预算之外。旧lowerer拒绝任何schema及无schemaNamed，防止unused或深层注解被擦除。

实际共享suite **99 passed**，Qi最终suite **59 passed**，合计 **158 passed，0 failed**：HIR单元15、原schema40、新绑定25、bytecode原单元8、新拒绝11、frontend26、CLI33。首次Qi新增fixture漏传既有prelude的fallback产生1失败，只修新增测试后重跑Qi，通过；[首轮记录](target/verification/schema-binding-qi-tests-first-failed.json)和原日志保留。七授权文件格式检查通过。独立生产审阅未发现缺陷，未改生产语义去迎合新测试。

[后续提案](docs/config-checker/NEXT_CHECKED_EXECUTION.md)先列四文件独立受检值，再列类型元数据/完整preparation/旧入口与writer拒绝，最后受检执行；无此后续源码实施。完整C1 codec/reader验收不取消，原协议候选号未占用。当前仍无新聚合执行、List、Qi新语法或配置检查器。

[最终核验](target/verification/schema-binding-final-checks.json)检查5个既有文件变化、2个新测试路径，其余50个源码/清单/锁保持；原语言/C1/源基线文档、12项产物及10项固定证据保持。S1a原40测试与声明验证算法保留。历史源身份不刷新，授权差异独立记录。没有游戏运行/构建、源码快照、恢复、提交、发布或远程改动。34项产品验收与独立机继续未执行。

## 29. 独立受检值 V1、十项预算与指定 VM 验证

2026-11-13，需求确认 **238**。用户采纳 V1 四文件范围并授权登记后实施、正反例与指定 VM 回归，以及 V2 候选契约登记。[V1 接口登记](docs/config-checker/CHECKED_VALUE_REGISTRY.md)固定类型、归属、指标、十项必传限额、累计上下文与失败提交规则；[实现记录](docs/config-checker/CHECKED_VALUE_RESULT.md)记录本批实际交付。源码仅为共享 `lyi_vm/src/checked_value.rs`、`src/lib.rs`、`Cargo.toml` 和 `tests/checked_values.rs`，即两个既有文件修改、两个新增文件。

独立 CheckedValue 支持 String/Bool/Int、已验证 schema 的 struct/enum 与只读访问，不开放可变载荷。名义身份按 schema 实例验证；nodes/slots/string bytes 按共享子树的逻辑出现次数累计，depth 按最长子路径加1，保存节点、直接引用槽、实际字符串字节、引用复制和 work 另做同上下文累计。普通 Clone 是宿主外部 O(1) 共享；受控 copy/field/payload 经过计量。失败保留已耗 work，四项保存/引用计数不部分提交。策略没有 Default，不作为生产 profile、总进程内存或硬超时保证；释放、宿主 Clone 和任意新上下文不在该构造额度内。

正常依赖 `cargo check --lib` 已通过：`lyi_hir` 从既有 dev-dependency 移到正常 path dependency，验证新生产模块可正常编译，没有加入外部包。[VM 测试记录](target/verification/checked-value-tests.json)的离线锁定命令退出 0，**68 passed，0 failed**：

| 测试组 | 实际通过 |
| --- | ---: |
| 新 checked_values 外部接口集成 | 47 |
| 新模块私有算术/尺寸边界 | 3 |
| 既有 VM 单元 | 9 |
| 既有 execution_limits 集成 | 9 |
| 合计 | 68 |

测试覆盖 UTF-8 字节、空聚合、kind/count/type/index 错误、异 schema 根和嵌套值、不可变读取、共享逻辑规模、十项限额边界、严格上下文导入、完整父值检查、注册成功 work 公式和失败无部分提交。首次完整 suite 为68/0；审阅后只将原同 schema 异 ID 反例增强为同形，[定点复跑](target/verification/checked-value-nominal-test.json)1 passed、0 failed，生产实现未改，未再次运行完整 suite。新集成仍为47项，定点复验不算第69个独立测试；三个 Rust 文件的最终 rustfmt --check 均通过。本轮68项与225的158项是不同批次，不合并冒称一次全工程或产品验收。

[V2 preparation 登记](docs/config-checker/V2_PREPARATION_REGISTRY.md)仅是候选文稿；没有实施新元数据、VerifiedProgram、VM 受检执行、新指令、reader 或 codec。旧 Value/Vm/control/Instruction/writer 和锁文件不在本轮修改范围，原执行行为仍由既有回归验证。完整 C1、List、Qi 新语法、系统 API、配置检查器及独立机交付均未因本片完成。

最终核验通过：其余55个源码/清单/锁输入、六项原语言/C1/基线文档、12项原产物与10项固定证据均保持，并单列四文件候选身份；原源基线不刷新。[最终核验记录](target/verification/checked-value-final-checks.json)同时记录需求238 ready、英文门禁、三Rust格式及43文档939个链接无问题。未运行或构建游戏；[34项产品验收](PRACTICAL_TOOL_ACCEPTANCE.md)和独立机器验收继续全部未执行。

## 30. V2 静态准备、完整 HIR 降级与锁文件兼容边界

2026-11-13，需求确认 **253 ready**，本会话英文门禁与59输入 preflight 已完成后实施。[精确登记](docs/config-checker/V2_IMPLEMENTATION_REGISTRY.md)及[结果记录](docs/config-checker/V2_RESULT.md)列出唯一九文件：共享 bytecode 的 `src/model.rs`、`src/lib.rs`、`src/lowering.rs`、新增 `src/verifier.rs` 和 `tests/preparation.rs`，VM 的 `src/vm.rs` 和新增 `tests/profile_rejection.rs`，build 的 `src/lib.rs` 和新增 `tests/schema_rejection.rs`，即五个既有文件、四个新文件。

Typed raw 模型保留同一 schema 身份与完整参数/返回/局部类型；`prepare_program` 消费 owned 输入并生成不可变 VerifiedProgram，完整检查现有50种指令、全函数 CFG、局部初始化交集、类型汇合、严格返回、Try 两种结果及不可达代码。独立新 lowerer 先有界检查所有原始 HIR 的结构、声明、引用和 kind/ty 注解，包括未调用函数、两分支与 return 后语句，再生成代码、移除无 CFG 入边指令并重定位分支。降级七项、准备九项限额均由调用方显式提供；累计 workspace 请求和 work 不作为 CPU 时间或全进程内存保证。旧 lowerer 保持其 schema/Named 拒绝规则；旧 VM 五个入口与 writer 使用共同 legacy gate，在执行/输入输出或文件写出前拒绝新 profile/schema/metadata。没有新增指令、wire 版本、聚合执行入口、reader 或 codec。

生产库检查及指定共享 bytecode/VM/build/CLI `--all-targets` 编译通过。共享实际 **179 passed、0 failed**，分组如下；它们是本轮实际运行的测试，不另叠加此前V1的68项：

| 测试组 | 实际通过 |
| --- | ---: |
| build 既有单元 | 1 |
| 新 writer 拒绝集成 | 6 |
| bytecode 单元：既有8、新 lowerer44、verifier 私有边界1 | 53 |
| 新 preparation 集成 | 34 |
| bytecode 既有 schema_rejection 集成 | 11 |
| VM 单元：既有9与V1私有边界3 | 12 |
| V1 checked_values 集成 | 47 |
| 既有 execution_limits 集成 | 9 |
| 新 VM profile 拒绝集成 | 6 |
| 共享合计 | 179 |

原 Qi 离线锁定测试命令退出 **101**，在任何测试开始前被 Cargo 拒绝：原 Qi 锁文件没有记录 V1 将既有 `lyi_hir` 路径依赖移入 VM 正常依赖后的 VM→HIR 条目。本轮禁止改原清单/锁，故保留[原命令结果](target/verification/v2-qi-tests.json)和[原日志](target/verification/v2-qi-tests.log)，不将其记为通过或59项测试失败。

为验证原 Qi 源码兼容性，另在 `target/verification/v2-qi-compat` 建薄清单工作区，lib/bin/tests 直接以 path 指向原源码，使用独立新锁，没有复制或改写原源码。同一组 Qi 测试实际 **59 passed、0 failed**，见[隔离结果](target/verification/v2-qi-isolated-tests.json)和[兼容边界说明](target/verification/v2-qi-compatibility-note.json)。本轮独立测试总数为 **179+59=238**；隔离工作区成功不修复原 Qi `--locked` 工作流。[候选锁补丁](target/verification/v2-qi-lock-update.patch)仅增加 VM→HIR 一行，`git apply --check` 通过，尚未应用。

最终核验通过：九文件范围正确，其余54个输入、V1四文件、六项受保护文档、12原产物、10固定证据与历史源基线保持。[最终核验记录](target/verification/v2-final-checks.json)记录需求253、英文门禁、九Rust格式及46文档991个链接无问题；同时保留原Qi锁定命令阻塞状态。[V3范围提案](docs/config-checker/NEXT_CHECKED_EXECUTION_V3.md)尚未实施；V2不是完整C1或配置检查器交付。[34项产品验收](PRACTICAL_TOOL_ACCEPTANCE.md)和独立机器验收继续未执行。没有游戏运行/构建、源码快照、恢复、提交、发布或远程写入。

## 31. V3a 受检执行与原 Qi 锁定工作流修复

2026-11-13，需求确认 **266 ready**，本会话门禁及 preflight 完成后实施。[精确登记](docs/config-checker/V3_IMPLEMENTATION_REGISTRY.md)限定共享 VM 八文件和 Qi `Cargo.lock` 一行：新增 `checked_control.rs`、`checked_vm.rs`、三份执行集成测试，修改既有 `checked_value.rs`、`lib.rs` 与 `tests/checked_values.rs`；未改旧 VM/control、HIR、bytecode、stdlib、依赖清单或共享锁。

`run_checked` 与 `run_checked_function` 只接受真实 VerifiedProgram，不擦除 metadata 或转交旧 VM。现有50种指令均有明确处理及覆盖，InputLine 始终在读取 stdin 前返回 InputDisabled；其余沿用既有标量、文本、控制流与固定 OptionInt/ResultInt 语义，Try 失败丢弃当前帧前缀并保留 Err origin。名义 struct/enum 由宿主构造后可经参数、local、call、return、Pop 传递；没有新增聚合构造、字段或 match 指令，也没有 Qi 聚合语法。

完整宿主参数逐项检查类型、schema身份和五项缓存逻辑策略，再预检整批引用复制/work及初始帧、槽和容量。后项错误或预检失败的公开用量快照要求 reference_copies、peak_frames、instructions 均为0；这是计量契约检查，不是物理分配或宿主 Clone 的动态观测。每次 invocation 共用执行控制和 ValueContext；operand/frame slots 覆盖所有同时存活帧，work、请求容量、保存与引用计数累计不退款。文本扫描、生成和输出先计量；取消与绝对 deadline 为协作检查，不承诺 OS 硬抢占或全进程内存边界。失败不返回部分 stdout 或成功返回值。

生产库检查通过；root 的统一回归实际 **229+59=288 项独立测试通过，0失败**，详见[V3结果](docs/config-checker/V3_RESULT.md)：

| 测试组 | 实际通过 |
| --- | ---: |
| 共享既有回归，含V2及旧V1用例 | 179 |
| 本轮固定值/严格导入新增集成 | 22 |
| 本轮执行、宿主参数与限额三份新集成 | 27 |
| 本轮control私有边界 | 1 |
| 共享合计 | 229 |
| 原Qi离线锁定工作流 | 59 |
| 合计 | 288 |

27项新执行集成分别为7项语义、9项宿主、11项限额，矩阵内50种指令或44行标量场景不另计为独立 Rust 测试。host 用例增强真实 Named callee 后定点9/0是原用例复验，不把总数增加为297。本轮按授权只在Qi原锁补齐VM→HIR依赖一行，原Qi工作流实际59/0；第30节的253历史仍为原锁命令退出101及隔离59/0，没有追溯改写为当时已修复。

[本轮最终核验记录](target/verification/v3-final-checks.json)已通过，状态为v3a_checked_execution_verified_original_qi_locked_workflow_repaired：九路径准确为四个既有文件、五个新文件；其余59输入、六受保护文档、12原产物、10固定黄金及V2失败证据保持。八Rust文件格式检查与最终指定共享全目标编译均通过，49文档1033链接0问题。原基线不刷新，其他人的修改保留。[V3b依赖文稿](docs/config-checker/NEXT_PRODUCT_DEPENDENCY_V3B.md)只登记下一片提案；完整C1、Qi聚合语法、List、系统I/O、通用runner、codec/reader、配置检查器与独立机器交付均未完成，[34项产品验收](PRACTICAL_TOOL_ACCEPTANCE.md)仍全部未执行。本轮没有游戏运行或构建。

## 32. V3b 真实 Qi 聚合源码链路

2026-11-13，需求 **277 ready**。先完成同会话英文约定、68输入指纹及[十九路径登记](docs/config-checker/V3B_IMPLEMENTATION_REGISTRY.md)，然后分所有权实现非递归struct/enum、具名源码顺序构造、字段读取及穷尽语句match。原CLI带schema路径使用显式有限lowerer→preparation→checked VM，标量路径保持；内存Instruction共55种，新五种不分配wire码。解构需要当前local单例标签证明，覆盖使旧来源失效，合流弱化重排，VM继续检查实际标签并批量预检载荷复制。

共享348项（含原bytecode/VM/build229、既有HIR80和新增共享39）、Qi70项（原59+前端7+CLI4），共 **418通过、0失败**；本片新增50项。最终指定共享/CLI全目标编译和十九Rust格式通过。真实[main.qi](target/verification/v3b-source-demo/src/main.qi)经check、run和run --bounded均exit0，两种运行输出5，见[记录](target/verification/v3b-source-demo.json)。这些命令使用隔离构建缓存，没有覆盖原交付物。

首轮费用、owned API、CLI尾换行测试错误的日志保留。独立交叉审阅发现match某臂break被后续return掩盖的前端缺口，已用四出口flow修复，并在原组合测试加3反例和内层loop正例；修后完整Qi70项再次通过，复核0阻塞。详见[结果](docs/config-checker/V3B_RESULT.md)和[审阅](target/verification/v3b-review.json)。

[最终核验](target/verification/v3b-final-checks.json)检查13既有修改、6新测试、其余55输入保持；清单和锁未变，六受保护文档、12原产物、10固定黄金与17历史记录保持。原基线不刷新，共享.gitignore与他人编辑保留。List、系统I/O、runner、codec/reader、完整C1和配置检查器仍待完成；34产品验收及独立机器未执行。无游戏、源码快照、恢复、提交、发布或远程写入。

## 33. V3b后的四项用法与设计整理

2026-11-13，需求确认 **286 ready** 和同会话英文检查后，完成[真实源码用法](docs/config-checker/QI_AGGREGATE_QUICKSTART.md)、[依赖顺序](docs/config-checker/POST_V3B_DELIVERY_ORDER.md)、[最小List设计](docs/config-checker/LIST_V1_DESIGN.md)、[本地文件与验收范围](docs/config-checker/LOCAL_IO_ACCEPTANCE_SCOPE.md)。这是设计工作授权，未把候选提升为已确认契约或源码范围。

已有示例与CLI身份保持，实际check、run、run --bounded均exit0，两种run精确stdout为5加两个LF，见[本轮示例记录](target/verification/post-v3b-example.json)。没有为文档重跑Cargo或把三条命令冒充新增单元测试；418仍是上一轮通过数。

List候选明确静态同质/Named成员/完整无环图、String句柄共享、累计计量不退款、四操作及预检。线性append构建4096项至少复制8,390,656槽/元素引用，不能套用现CLI一百万额度。候选新费用和AppLimits数字待采纳/核算。独立审阅发现append深度增量漏一层，已改为max(old.depth,item.depth+1)，补入边界验收范围；平台保证不伪称已验证。

系统草稿保持唯一API候选入口，澄清旧深复制/双份类型/退款措辞。具体精确读权限配置、报告早预检与最终发布的差异、AppLimits/清理、SC提前消费等仍待采纳；未暗添builtin或改产品业务规格。PT-01–34逐项映射且全部未执行，独立机器未验。范围、指纹、审阅和链接结果见[最终记录](target/verification/post-v3b-final-checks.json)。

## 34. List V1采纳、准确实施登记与本地IO具体设计

2026-11-13，需求 **301 ready** 及同会话英文门禁通过。用户已采纳推荐List V1和预检B；本轮将四项后续落实为三份新细则及九份现有文稿对齐。新增API形状、选项与回执、工程数字是本轮具体建议，未冒称逐项用户确认或已实现。

[List实施登记](docs/config-checker/LIST_V1_IMPLEMENTATION_REGISTRY.md)定位16现有生产文件和12新增测试，共28条未来路径，明确schema/HIR、bytecode、值/控制/执行、writer及Qi前端/CLI消费者。Jin前端未重建，不登记虚构文件；旧公开limits/result结构不加必填字段，新List入口和独立策略显式选择。旧入口连Named内含List也拒绝，List-only源须建schema且错误映射不伪造span；未来必须all-targets编译覆盖内联穷尽测试。

[启动与预检细则](docs/config-checker/LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)确定精确location授权与首个--分隔，授权缺失输入可NotFound；B固定OutputPreflight/OutputError，真后端回执约束首次读取。完整读授权始终进入保护基线；预检不预留，最终再次核验并无覆盖发布。

[资源预算](docs/config-checker/LIST_V1_RESOURCE_BUDGET.md)区分条件算式与未测容量：1000诊断append为500500槽，批量LF split避免平方成本；跨记录UTF-8 min-fill条件下1MiB报告最多17chunks/153槽，已知分项合计1628019槽。Named成员、动态引用和文本中间副本尚需实际算法计数，未发布虚假完整AppLimits。算式由[独立复算记录](target/verification/list-v1-registry-budget-arithmetic.json)核验，并非运行时List测试。

最终文稿身份、独立审阅、链接和保留检查见[本轮记录](target/verification/list-v1-registry-final-checks.json)。本轮Cargo/示例未重跑，418是历史V3b测试数；全部74源码/清单/锁及原规格/产物/黄金/历史证据保持，34项PT与独立机器未执行。没有游戏构建运行、源码快照、恢复、提交或远程写入。
