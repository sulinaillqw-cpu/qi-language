# 329 独立交付验收

本包仅包含最终 `qi-config-check.exe`、人工合成 fixtures/goldens、Windows PowerShell 验收脚本和哈希/构建来源说明。没有生产 `.qi`/`.rs` 源码、开发会话、配置密钥、Cargo/Git 或开发缓存。`BUILD_INFO.json` 中的源码记录只有相对别名路径和 SHA256；构建日志只记录哈希，不随包复制。不要把本清单或一次本机搬移当作第二台机器验收通过。

## 收包与执行

需要本地 NTFS、原生 Windows AMD64，以及系统 Windows PowerShell 5.1/.NET Framework。目录策略还要求各级目录具有 list-directory 权限；不支持的路径/平台明确失败。脚本使用 .NET 的进程接口和 Windows 命令行引用规则，支持空格、中文路径；stdout/stderr 作为原始字节捕获，不经过 PowerShell 文本重编码。脚本以 UTF-8 BOM 保存，兼容 Windows PowerShell 5.1。

先将 ZIP 的 SHA256 与交付方另行提供的值比较，再解压到一个全新的目录。示例中的 hash 必须替换为本轮真实值；脚本会再次检查 ZIP 与逐文件清单，并逐项比较可信 ZIP 条目和实际解压目录的长度/SHA256（包括清单本身），再执行目录中的 exe。不要修改包内说明或 golden 后再验收；笔记写入独立证据目录。

```powershell
$zip='D:\验收 收包\config-checker-329-r2.zip'
$trustedHash='<交付方提供的64位ZIP SHA256>'
(Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
Expand-Archive -LiteralPath $zip -DestinationPath 'D:\独立 验收\配置检查器 329-r2'
& 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' `
  -NoProfile -ExecutionPolicy Bypass `
  -File 'D:\独立 验收\配置检查器 329-r2\independent-check.ps1' `
  -EnvironmentLabel 'clean-vm-01 Windows AMD64' -RunKind independent-machine `
  -PackageZipPath $zip -ExpectedZipSha256 $trustedHash `
  -EvidenceRoot 'D:\独立 验收\329 evidence clean-vm-01'
```

`EvidenceRoot` 必须尚不存在，并位于包目录之外。使用脚本默认值时，在包的相邻目录创建带时间戳的证据目录。失败保留证据，不清空或重用旧目录。默认执行六项验收、七次真实 CLI 进程调用：

| 验收 | 精确预期 |
| --- | --- |
| 三文件 golden，PT-01 | OS exit=1；stdout=`failed: report saved to 验收 报告.jsonl` 加一个 LF；stderr 为空；报告逐字节等于十条记录的 golden。 |
| 仅 good，PT-02 | exit=0；stdout 为 passed 保存提示及一个 LF；stderr 为空；报告逐字节等于三条记录的 golden。 |
| 坏 UTF-8、截断 UTF-8 后继续 good，PT-10 | exit=2；partial 提示；stderr 为空；两份 unreadable 后仍检查 good；报告逐字节等于七条记录的 golden。 |
| 已有报告，再次请求同一输出，PT-20 | 先成功创建报告，再实际执行第二次 CLI；exit=2；stdout 为空；stderr 精确为 `output preflight failed: AlreadyExists` 加 LF；报告原身份和字节不变。 |
| 输出等于输入，PT-20 | exit=2；stdout 为空；stderr 精确为 `output preflight failed: ProtectedPath` 加 LF；输入原身份和字节不变。 |
| 输出等于规则，PT-20 | 同样拒绝；规则原身份和字节不变。 |

每项还核对全部合成原文件的 SHA256 和 volume/file-index 身份。真实命令向量、OS 退出码（含十六进制状态）、stdout.bin、stderr.bin、报告、各项结果和总结果均保留在证据目录。报告额外检查严格 UTF-8、无 BOM、LF、末尾 LF、JSONL 解析和计数恒等式。文件身份通过系统 kernel32 和 .NET/PowerShell 的内存 Add-Type 观察，不要求第三方 DLL；若策略禁止该标准功能，应保留明确失败。

## PT-31 / PT-32 / PT-34 清单

| 项目 | 操作者应确认与保留 |
| --- | --- |
| PT-31 真正独立环境 | 使用第二台 Windows 机器或独立干净 VM；只有交付物/合成数据及系统 PowerShell/.NET。记录 `EnvironmentLabel`、机器/VM 来源、OS build、架构。运行六项测试，保存完整 `acceptance-result.json` 和各进程/报告。脚本拒绝将与 builder 同机器名的运行标成 independent-machine；不同机器名仍不能自动证明物理独立性，须操作者确认。 |
| PT-32 依赖缺口/不支持平台 | 在确实缺少必需运行依赖的干净环境或不支持的平台记录真实启动失败、OS 退出状态和缺口。不得删除宿主系统 DLL 制造实验，不自动下载或安装 DLL，不回读开发机源码/target。正常启动成功不等于已做缺依赖实验；本包不会替操作者勾选该项。 |
| PT-34 身份和一致性 | ZIP SHA256、逐文件 `SHA256SUMS.json`、exe SHA256、成功 release 收据与源码哈希库存绑定；检查包内容没有源码/私有资料，并引用同一 ZIP/exe 的独立机证据。只有本机搬移时，该项的独立机引用仍未验。 |

`BUILD_INFO.json.pe` 列出实际 PE 架构、直接 import 与 delay-import DLL 名称。每次进程还尽力记录一次真实已加载模块快照；快速退出或权限差异可能使该快照不完整，错误会如实保留。二者都不能单独证明所有传递依赖已列全，更不能伪报一项缺 DLL 实验。实际测试机器与 builder 的机器/OS/架构分开记录。

## 本机解压演练

脚本默认 `local-rehearsal`；只有显式传入 `-RunKind independent-machine` 才登记操作者声明的不同机运行。开发机可将同一个 ZIP 解压到全新的中文空格目录，按上面的命令改用 `-RunKind local-rehearsal -EnvironmentLabel 'builder-local 中文 空格演练'`。结果只能登记为 PT-33 补充证据，PT-31 和 PT-32 仍未验。即使六项全部通过，也不会据此声称第二台机器、干净 VM 或缺依赖环境已通过。

## 构建方打包入口

只有最终 329 release 完成、源码库存和成功构建收据均已写入后才能打包；脚本没有旧 exe 默认路径，也不会重建或下载依赖：

```powershell
& 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' -NoProfile -ExecutionPolicy Bypass `
  -File '.\verification\config-checker\package-independent.ps1' `
  -FinalExePath '<root确认的最终329 exe绝对路径>' `
  -ExpectedExeSha256 '<root确认的最终exe SHA256>' `
  -BuildEvidencePath '.\target\verification\continuation-four-release-build.json' `
  -SourceInventoryPath '.\target\verification\continuation-four-source-hashes.json' `
  -PackageName config-checker-329-r2
```

推荐交付 revision 为 `329-r2`。打包脚本只接受 `config-checker-329` 或 `config-checker-329-r2`，默认后者；旧初包保留作为首失败历史，不作为推荐包。发布前先在中文空格 staging 内用实际 Windows PowerShell 5.1 的 `-File` 方式完整执行六项/七进程验收，再绑定 ZIP 逐文件内容并发布。新增产物为 `dist/config-checker-329-r2/`、`dist/config-checker-329-r2.zip`、ZIP `.sha256` 与 `.package.json`。逐项发布使用目标存在即拒绝的 .NET Move，避免并发时目录被嵌入已有交付物；四项发布不是跨文件事务，中断时可能保留部分产物，重试会拒绝覆盖。失败的 staging 保留在 `target/verification/独立 包 staging-*`。旧 312 产物不变。SHA256 提供与交付方给定值的一致性检查；来源信任仍依赖实际分发渠道。
