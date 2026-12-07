# Qi 配置检查器的本地运行

`qi-config-check` 是通用 application runner。产品参数、规则、配置解析、诊断次序和 JSONL 编码全部来自 `apps/config-checker/src/main.qi`；Rust 只负责编译、能力检查、本地 UTF-8 I/O、报告发布和终端输出。固定契约见 [系统契约](../../QI_SYSTEM_CONTRACT_DRAFT.md)、[I/O 登记](../../docs/config-checker/LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)。

## 启动边界

从 Qi workspace 显式选择包；第一个独立 `--` 之前是 runner 参数，之后原样交给 Qi。Cargo 自己的 `--` 只分隔 Cargo 和 runner。

```powershell
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' run -p qi_app_runner --locked --bin qi-config-check -- `
  --app-base 'F:\qi语言\verification\config-checker\fixtures' `
  --allow-read-file 'rules.qrules' `
  --allow-read-file 'good.qcfg' `
  --allow-new-utf8 'report.jsonl' `
  -- --rules 'rules.qrules' --report-new 'report.jsonl' 'good.qcfg'
```

规则/输入来自本目录实际 fixture。报告必须尚不存在；再次运行前应选择新的报告名。runner 不创建父目录、不覆盖现有文件。

`--app-base <ABS_DIR>` 恰好一次；`--allow-read-file <PATH>` 可重复；`--allow-new-utf8 <PATH>` 至多一次。只接受完整名称和独立值，不接受等号形式/短选项。runner 边界必须存在。边界后的空参数、重复 token、后续 `--` 均保留；不读取环境插值，不展开 glob。原始输入在去重前最多 256 项，每项 65,536 UTF-8 字节，总计 1,048,576 字节；Windows 不配对 UTF-16 surrogate 直接拒绝。

所有相对位置都按固定 base 解析。授权只涵盖精确文件位置；一个不存在的已授权位置仍有效，访问时返回 `NotFound`。未授权位置返回 `Denied`，其叶子/父目录不会被 stat、打开或 canonicalize。整个 read allowlist 都是输出保护集，包括业务未读、缺失及 `not_checked` 文件。

## 初版操作系统支持集合

当前后端只支持 Windows 的本地 NTFS；未知文件系统、大小写敏感目录、reparse point、symlink、junction 和其它不能确认的路径种类都拒绝。只接受带盘符绝对路径或按 base 解析的相对路径。拒绝 UNC、用户提供的 device/extended namespace 前缀、root-relative/drive-relative、ADS、NUL、通配符、DOS 保留名、尾点/尾空格和含 `~` 的潜在 8.3 别名。`..` 允许在盘符根以内归一化。

固定 base 的 Unicode 前缀保留原样。后缀和外部绝对位置的非 ASCII 标量必须同时满足 Rust `to_uppercase`/`to_lowercase` 均仍为该标量：中文、补充平面 emoji、combining mark 可以使用；`é`、`K` 等有非 ASCII 大小写变化的字符保守拒绝。ASCII 组件采用固定 ASCII fold；不做 NFC/NFD 或 Unicode lowercase。测试包括 `输入😀`、`报告😀`、`e` 加 combining acute，及 `é`/`K` 拒绝。这是 PT-18 的有限支持策略，并非任意 Unicode 大小写别名支持。

打开授权位置时逐级持有禁止 delete sharing 的目录句柄，拒绝每一级 reparse/大小写敏感属性。后续路径使用从实际根句柄取得的 volume GUID 路径，读取和发布持有对应父链。存在文件使用 volume serial + file index 判断硬链接身份。普通用户修改 DOS drive mapping、管理员卸载/重新映射卷、内核驱动或文件系统故障、崩溃恢复的所有交错尚未证明；本实现不声称全平台、全竞态安全。

329 实测更正：旧目录句柄只请求 `FILE_READ_ATTRIBUTES (0x80)`，即使未启用 delete sharing，确定性并发测试中目录 rename 仍成功，[首次失败日志](../../target/verification/continuation-four-races-first.log)保留了这一结果。现已改成 `FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES (0x81)`；同一父目录及祖先 rename 在持有期间失败，句柄释放后同样的 rename 成功。该策略要求每级目录的 list-directory 权限，缺少权限时按 `Denied` 拒绝；后端不枚举目录内容，也不提供目录树授权。改动见 [Windows 目录打开](../../crates/qi_app_runner/src/windows.rs)，不能再把旧 metadata-only 句柄描述成已阻止目录替换。

## 预检、发布和计量

`sys_preflight_new_utf8` 只检查，不创建文件。后端成功后保存私有收据，绑定当前 backend、同一 control/capabilities 实例、输出位置和所持父目录身份；Qi 自行构造 `OutputPreflight::Clear` 不能获得收据。有 output grant 时，第一次读取之前必须有真实收据。读取使用同一 AppControl，在有界循环内检查取消/截止时间；严格 UTF-8、文件大小、读取前后身份/大小/修改时间都有检查。

发布时重新合并完整 allowlist、历次预检保护、最终保护、读取尝试位置和已读文件身份。报告先写入同目录独占 `create_new` 临时文件，再通过共享 control 的单次发布门，使用所持临时文件句柄执行 `FileRenameInfo` 且 `ReplaceIfExists=false`。已有目标不会覆盖。失败只按自己持有的临时文件句柄清理；清理失败在错误中保留临时位置、OS code、计量和 publication 状态。成功后不回滚；晚到取消与终端写失败不能抹去 `Published` 事实。stdout/stderr 在发布之后按原字节输出，不补换行。

`RunOutcome.local_io` 是 backend 从 startup 到最终发布的生命周期计量；`AppResult.usage.io` 是 VM gateway 执行子集，两者重叠，不能相加。read/preflight 调用次数由 gateway 和 backend 各自在自己的账本计一次；backend 将真实 metadata/read bytes/handle/work/allocation 请求同步至 gateway context。路径转换和容器空间使用预付的保守请求字节上界。取消后的安全清理仍计同一生命周期 work/metadata，可能使用一个保留的清理操作超出普通上限。这里的请求字节与逻辑工作量不是 OS RSS、分配器实际字节或墙钟保证。

`development_limits()` 是显式实验政策，没有生产容量承诺。当前单文件 65,536B，读取总量 1,179,648B（1MiB 配置、一个 64KiB 超额探测、64KiB 规则），单 String 65,536B，报告 1MiB，终端 64KiB，其余执行/构建限额以函数中的数值为准。业务仍负责自己的总量与诊断政策；这些 ceiling 不表示任意规模业务必然完成。编译只进行一次，源字节先检查并预付，frontend 增量 observe 共享 compile work，剩余 work 为 lowering/preparation 划分互不重叠的政策；三阶段使用同一 control。`frontend_control=cooperative_visits` 表示前端扫描和节点访问有合作式回调及受控递归深度，schema 验证使用自身有限政策并在前后观察 control。OS 阻塞调用、分配器、clone、析构和终端 I/O 都不提供硬超时。

## 定点验证

```powershell
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_app_runner --locked --test application_runner
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' check -p qi_app_runner --locked --all-targets
```

测试覆盖参数边界/原始限额、严格 Unicode、有限路径集合、未授权零 metadata、授权缺失、严格 UTF-8、单文件上限、伪造预检、精确 chunk 发布、不覆盖、全 allowlist/硬链接保护和启动取消。

329 新增 [publication_races.rs](../../crates/qi_app_runner/src/publication_races.rs) 使用仅在 Windows 单元测试构建启用的私有观察 hook；作用域 actor 线程通过双向 channel 确认精确事件，不以 sleep 决定顺序。hook 不替换系统调用或其返回值。测试 fixture 位于项目 `target/verification/publication-races-*`；递归清理前核对 canonical 目标确在专属 verification 子目录内。

```powershell
$env:CARGO_TARGET_DIR='F:\qi语言\target\verification\continuation-329-build'
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_app_runner --locked --lib --test application_runner
```

[修复后日志](../../target/verification/continuation-four-races-fixed.log)记录 7 项竞态测试和原 14 项后端测试全部通过、0 warning：父/祖先目录替换受阻；临时文件 rename/delete/truncate 受阻且最终文件身份等于所持临时文件；最终检查后及发布门后抢先 `create_new` 的目标都保留原身份/字节，真实 rename 返回冲突，状态为 `Failed`，只清理自己的临时链接；门前取消保持 `Pending` 且未调用 OS 发布，门后取消为 late cancellation 并保留真实 `Published`；给所持临时文件设置真实 NTFS readonly 属性导致清理返回 OS code 5，错误保留残留身份和计量，测试只在核对该身份后恢复并删除自己的残留。

这些确定性交错的 OS 成功/失败均不能冒称 `PublicationUnknown`。当前 Windows 后端没有自然进入 Unknown 的结果分支；共享 `AppControl` 的显式 Unknown 状态转换已有独立状态测试，不构成磁盘发布结果不确定的实测证据。ACL 矩阵、网络/驱动延迟、崩溃恢复、其它目录交错和 terminal failure 注入仍需专门验证。

Windows API 依据：[CreateFileW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew)、[GetFileInformationByHandle](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getfileinformationbyhandle)、[FILE_RENAME_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_rename_info)、[SetFileInformationByHandle](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-setfileinformationbyhandle)。支持集合与实测结果以本文明确列出的范围为限。
