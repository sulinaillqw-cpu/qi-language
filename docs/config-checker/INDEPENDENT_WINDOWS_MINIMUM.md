# 独立Windows验收：最少目标信息

需求367；范围见[本轮登记](CONTINUATION_PT15_27_REGISTRY.md)。**不需要云端**，现有第二台Windows电脑或已就绪的独立干净Windows虚拟机即可。目前仍缺可用目标及访问/目录信息，PT-31尚未验；本页只说明需要补齐什么，不表示已经连接或执行。

## 目标需要满足什么

- **环境**：原生Windows AMD64。可选现有物理机，或已安装好Windows、可以进入的独立干净VM；WSL/Linux不满足本次目标。记录目标标签、Windows版本/build、架构和机器/VM来源或配置身份，说明它与开发机的关系。仅改hostname不能证明独立；VM可位于开发机上，但客户系统不能依赖开发target、相邻源码、Cargo/Git或开发缓存。
- **入口**：可以由用户在目标上自行运行脚本。需要Codex操作时，提供已经可访问的连接入口/现有会话标识；现成VirtualBox VM则提供已有`.vbox`绝对路径或已登记VM标识，以及进入Windows客户系统的方式。主机上的VM配置路径不等于客户系统访问入口。不需要在聊天或文档提供密码、私钥、验证码。
- **目录及权限**：目标Windows内自有、本地NTFS目录；普通用户可列出各级父目录，并在验收目录创建、读写、重命名和删除自有文件。不要求管理员。包解压目录全新，证据目录必须尚不存在、位于包目录之外；例如同一父目录下的`C:\QiAcceptance\329-r2-package`和`C:\QiAcceptance\329-r2-evidence-01`。这是客户系统内路径，不是主机共享目录、UNC或带reparse/junction的路径；失败证据保留，不复用旧目录。
- **系统能力**：现有Windows PowerShell 5.1/.NET Framework，允许脚本使用.NET进程接口、`Add-Type`及kernel32文件身份API。原生exe运行依赖由实际启动确认；系统策略或缺DLL导致失败时保留真实错误，不通过自动下载/安装DLL把它改记成功。无需Rust、Cargo或Git。

## 已有交付物，无需重新提供

开发侧现成包为[config-checker-329-r2.zip](../../dist/config-checker-329-r2.zip)，来源和构建身份见[打包收据](../../dist/config-checker-329-r2.package.json)。传输时使用这个固定包及现有可用渠道；目标收包后先核对已知[ZIP SHA256](../../dist/config-checker-329-r2.zip.sha256)：

```text
9F34EFB104BB8FFE262470F9959433082FCC7B770AF709C0EF986D95C17DFE10
```

包位置、哈希和执行脚本已经明确，不需要用户再查开发侧资料。目标信息齐备后，按[独立验收说明](../../verification/config-checker/INDEPENDENT_ACCEPTANCE.md)将同一包传入目标，以`-RunKind independent-machine`和真实`-EnvironmentLabel`运行；不修改包内golden或清单。329-r2是冻结的既有构建，其独立结果不会自动覆盖364或本轮新CLI构建。

## 可直接复制的三字段回复

```text
目标：物理机/现成干净VM；标签___；Windows版本/build___；AMD64；来源或VM配置身份___；与开发机关系___。
执行入口：我在目标自行运行 / Codex使用现有入口___；若是VirtualBox，已有.vbox路径或VM标识___，进入Windows客户系统的方式___。
目标目录：客户系统本地NTFS；全新包解压目录___；尚不存在且在包外的证据目录___；普通用户可列父目录并读写这些自有文件。
```

执行后应保留完整`acceptance-result.json`、命令向量、OS退出码、stdout/stderr原字节、报告及文件身份。现有脚本覆盖PT-01/02/10/20的六案、七次真实CLI调用，预期OS退出顺序为`1,0,2,0,2,2,2`；其中已有报告案包含先建后拒绝两次调用。这些结果可支持PT-31及同包的PT-34独立运行引用。**PT-32缺依赖/不支持平台的真实失败实验不会随正常验收成功而自动完成。**
