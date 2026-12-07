# 远程包签名密钥的自动轮换和撤销

需求431把离线保存的 Ed25519 信任根、发布端自动轮换和接收端版本记录接入现有依赖包命令。调用者通过本地 `--trust-root` 指定根公钥。发布端保存根私钥和包签名私钥，HTTP(S)目录提供根签署的 `keys.json`、包签名清单、锁文件及源码。

## 初始化发布者

在维护者的私有目录初始化发布者。`--source` 是接收者将使用的完整 HTTP(S) 包目录地址。初始化命令会生成 `root.pk8`、`root.pub`、包签名私钥和 `publisher.json`。

```powershell
qi deps publisher init --dir F:\qi-publisher --source https://packages.example.org/team/app --rotate-after 604800 --valid-for 604800
```

`rotate-after` 指包签名密钥的最长使用时间，`valid-for` 指根签密钥目录的有效期，单位为秒。两者默认604800秒，可以设置为1到2592000秒。Unix发布目录权限为0700，私钥及状态文件为0600。Windows目录应由维护者配置账户访问权限。

维护者通过已有可信渠道把 `root.pub` 交给接收者。接收命令从该本地文件建立信任。根私钥保留在发布者目录。`qi deps keygen` 及原有 `--sign-key`、`--trusted-key` 命令继续可用。

## 正常发包自动轮换

项目已有 `qi.lock` 时，使用发布者目录生成新的交付目录。

```powershell
qi deps lock
qi deps bundle --publisher F:\qi-publisher --out F:\delivery\app-release-001
```

每次正常发包会检查当前签名密钥的年龄。达到 `rotate-after` 时自动生成新密钥、撤销旧密钥，并用根私钥签署新的密钥目录。每次发包也会递增目录版本并刷新有效期。交付目录原子生成，包含 `keys.json` 和原有的 `bundle-signature.json`、`qi.lock`、`packages`。已有输出路径会报错。

将交付目录内容放到初始化时指定的源地址。接收者以后仍使用同一根公钥。

```powershell
qi deps install --from https://packages.example.org/team/app --trust-root F:\trusted\root.pub
qi deps fetch --from https://packages.example.org/team/app --trust-root F:\trusted\root.pub --out F:\received\app-release-001
```

在线命令每次获取并验证当前 `keys.json`，检查有效期、源地址、版本和撤销记录，然后使用当前授权的包公钥验证清单及实际下载内容。普通HTTP内网源需要 `--allow-http`，loopback测试地址可以直接使用。传输沿用已有的超时、大小、路径、摘要和原子安装边界。

## 应急管理

可以立即轮换密钥或刷新目录有效期。

```powershell
qi deps publisher rotate --dir F:\qi-publisher
qi deps publisher renew --dir F:\qi-publisher
```

密钥ID为32字节公钥的SHA256小写十六进制值。`publisher.json` 中的 `catalog.active_key` 是当前公钥的十六进制表示。撤销和单独导出目录可用于立即更新服务器上的 `keys.json`。

```powershell
qi deps publisher revoke --dir F:\qi-publisher --key-id KEY_SHA256
qi deps publisher export --dir F:\qi-publisher --out F:\delivery\keys.json
```

撤销当前密钥后，导出的目录会拒绝全部旧包签名。下次正常 `bundle --publisher` 会自动生成并授权新的包签名密钥。`rotate`、`revoke`、`renew` 使用同一发布者状态和进程锁，导出文件使用新建写入。

发布者在生成交付目录前原子保存新目录版本及对应密钥。若后续项目读取、输出或打包失败，已保存的新版本和密钥可供重试。未完成状态提交的新私钥会清理，进程终止时操作锁由操作系统释放。根私钥保留时，可通过 `publisher rotate` 恢复丢失的包签名私钥。

## 离线接收

`fetch --trust-root` 下载的目录携带当时验证过的 `keys.json`。离线接收需要明确提供原始源地址。

```powershell
qi deps install --offline --from F:\received\app-release-001 --trust-root F:\trusted\root.pub --source https://packages.example.org/team/app
qi check
qi run
```

离线命令验证该快照的根签名、有效期、源地址和本地已知版本，再验证同一内存依赖图的包签名。此前已接受更高版本的项目会拒绝旧快照。离线接收只能确认快照有效期内的授权信息，后续撤销须通过新的目录快照送达。可信本地时钟和本地状态是有效期及回滚检查的基础。

## 版本、失败和并发行为

客户端状态保存在 `.qi/trust/<source-sha256>/state.json`，绑定规范化源地址和本地根公钥摘要。地址规范化包括主机名大小写、默认端口、结尾斜线及非保留字符的百分号编码。不同目录使用不同状态。路径中的点段、编码分隔符和连续斜线会被拒绝。

客户端允许接收跨越多个版本的新目录。旧版本、同版本不同内容、签发时间倒退、撤销集合缩减，以及移除旧密钥却未保留撤销记录，都会报错。已有源的根公钥绑定变化会报错。根密钥变更需要维护者通过可信渠道规划单独的信任迁移。

根签密钥目录采用明确的版本及有效期。更新时只取一次本机UTC时间，要求 `issued <= now < expires`。目录有效期最长30天，撤销ID最多4096个，目录文件最多512KiB。旧版424单公钥模式仍由调用者明确指定受信公钥。

已验证的新目录会先原子写入客户端状态，再处理包。即使包签名错误、下载中断或安装失败，新目录中的撤销记录仍会保留。原 `qi.lock` 和已安装包内容保持一致，可重试下载。网络失败、无效目录、过期目录和未知根签名会中止当前更新。自动目录模式全程使用当前验证结果。

客户端的每个源及发布者各有操作系统文件锁。并发操作遇到占用会返回明确错误，持有者退出后可重试。状态文件使用同步临时文件与重命名发布。拥有本地状态写权限的人可以删除或整体恢复旧状态，这类本地权限操作需要由项目维护者保护。

本实现使用根角色授权、固定更新时间、有效期及版本检查等更新安全原则。协议字段与操作范围由Qi的 `keys.json` 格式定义。[TUF官方规范](https://theupdateframework.github.io/specification/latest/)

Ed25519签名和密钥生成使用现有ring依赖，私钥采用PKCS8 v2，公钥为32字节原始格式。文件锁使用Rust1.89稳定的标准库接口。[ring文档](https://docs.rs/ring/0.17.14/ring/signature/struct.Ed25519KeyPair.html) · [Rust文件锁文档](https://doc.rust-lang.org/std/fs/struct.File.html#method.try_lock)
