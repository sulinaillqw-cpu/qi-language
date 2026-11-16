# 签名依赖包的远程下载与失败恢复

Qi 在已有目录离线包上增加 Ed25519 签名和 HTTP(S) 下载。生产者使用自己的密钥签名，接收方通过另行取得的可信公钥验签。下载结果仍是 `qi.lock` 和 `packages/<sha256>` 目录，可继续离线传递。这里提供下载与安装客户端；托管目录由项目方选择，本轮没有部署公共注册服务。

## 生成密钥与签名

以下命令直接使用 Qi，不需要安装 OpenSSL。两个输出文件必须是新路径，父目录需已存在。

```powershell
qi deps keygen --private 'D:\keys\qi-publisher.pk8' --public 'D:\keys\qi-publisher.pub'
```

私钥是 Ed25519 PKCS8 v2 DER，公钥为原始 32 字节。命令只输出公钥的 SHA256，不打印密钥内容。已存在的文件不会被覆盖；写入失败会删除本次创建的输出。Unix 上输出文件使用 `0600` 权限，Windows 上继承目标目录的访问权限。把私钥放在自己控制的密钥目录，并将公钥通过已经信任的渠道交给接收方。下载服务器返回的公钥不用于建立信任。

在已经锁定且校验通过的工程目录执行以下命令。

```powershell
qi deps lock
qi deps bundle --out 'D:\publish\rules-1' --sign-key 'D:\keys\qi-publisher.pk8'
```

新目录包含 `qi.lock`、`packages` 和 `bundle-signature.json`，不包含私钥。签名绑定锁文件和每个清单及 Qi 源码文件的相对路径、原始字节数与 SHA256。整个目录在临时位置完成后才发布。签名失败或目标目录已存在时，不会覆盖目标目录。

将此目录原样提供为静态 HTTP(S) 目录。例如把该目录的内容托管在 `https://packages.example.org/rules-1/`，使 `bundle-signature.json` 可由该地址直接读取。文件需要按原始字节返回，关闭内容改写、压缩转换和重定向。生产者不应把私钥放在托管目录中。

## 下载并离线安装

接收工程的 `qi.toml` 需要与包中锁文件绑定的原文相同。接收方在工程目录执行以下命令。

```powershell
qi deps fetch --from 'https://packages.example.org/rules-1/' --trusted-key 'D:\trust\qi-publisher.pub' --out 'D:\received\rules-1'
qi deps install --offline --from 'D:\received\rules-1' --trusted-key 'D:\trust\qi-publisher.pub'
qi check
qi run
```

`fetch` 先读取签名清单并使用给定公钥验证，然后下载清单绑定的文件，逐个比较大小与摘要，再校验整个依赖图、版本约束、根清单及包内容摘要。全部通过后才发布指定的新目录。`fetch` 不更新工程的锁文件或包缓存。输出目录已存在时立即拒绝，不发出网络请求，也不覆盖文件。

断网后，带 `--trusted-key` 的离线安装会重新验签并核对文件，再进入现有原子安装流程。验签覆盖实际安装的完整依赖图，锁文件与源码使用同一份已验证的字节快照。原始 catalog 或路径库无需可用。417 的不带公钥离线命令仍可使用，它沿用锁文件和内容摘要校验，适合调用方已经信任的本地离线目录。

也可直接下载并安装。

```powershell
qi deps install --from 'https://packages.example.org/rules-1/' --trusted-key 'D:\trust\qi-publisher.pub'
```

直接安装先在工程内独立临时目录下载和验证。通过后复用离线安装的完整快照写入和最后替换 `qi.lock` 的流程；结束后清理临时下载目录。

默认接受 HTTPS，以及用于本机验收的 loopback HTTP。内网 HTTP 需要明确追加 `--allow-http`。

```powershell
qi deps fetch --from 'http://192.168.1.20/packages/rules-1/' --allow-http --trusted-key 'D:\trust\qi-publisher.pub' --out 'D:\received\rules-1'
```

客户端不使用隐式代理，拒绝重定向、URL 用户名密码、query 和 fragment。HTTPS 使用 ureq/rustls 的证书验证与信任根；没有跳过证书检查的选项。

## 失败与重试

错误公钥、错误签名、大小或摘要不符、HTTP 状态错误、连接中断和超时都会使命令失败。未完成的下载不作为正式目录发布，临时目录会清理；原来的锁文件和正式缓存保持原状。可以修复托管内容或网络后，重跑同一命令。下载重试会重新请求文件，不提供断点续传。

网络下载全部验证通过后，安装仍可能遇到本地 I/O 错误。此时保留旧锁文件，已经完整写入的不可变缓存包可供下次复用。已有缓存如果被篡改会被拒绝；命令不会自动覆盖损坏的不可变缓存。417 的缓存与锁更新保证继续适用，见[版本锁定和离线安装](PACKAGES_417.md)。

## 格式与边界

签名清单 schema 为 1，algorithm 固定为 `Ed25519`。`files` 按相对路径严格升序排列，每项包含 `path`、`bytes`、`sha256`，`signature` 为 64 字节签名的小写十六进制。签名消息为以下二进制序列。

```text
UTF8("Qi signed dependency bundle\0v1\0Ed25519\0")
u32le(file_count)
for each sorted file:
  u32le(path_utf8_bytes)
  path_utf8
  u64le(file_bytes)
  sha256_lowercase_ascii_64_bytes
```

只允许 `qi.lock`、`packages/<64位摘要>/qi.toml` 和对应 `src/**/*.qi`。禁止目录穿越、绝对路径、Windows 特殊设备名、不便携的路径字符以及重复或仅大小写不同的路径。URL 请求对每个路径的 UTF-8 字节编码，不接受清单中的任意外部 URL。

每个锁文件、清单与源码文件最多 1 MiB，每包最多 16 MiB，整个依赖图最多 64 MiB，继续遵守已有源码发现和解析边界。签名清单最多 4 MiB，最多 16384 个文件，下载内容合计最多 65 MiB（含锁文件）。单响应头最多 16 KiB，连接和单次读取最多 5 秒，单请求最多 30 秒，完整下载最多 120 秒。声明超大或非整数大小会在下载包文件前被拒绝。

签名确认内容由所提供公钥对应的持有者发布，不替代发布者选择、密钥撤销与轮换制度，也不限制发布者重新提供历史签名包。尚无在线注册服务、自动密钥分发或撤销列表。

真实 CLI 回归位于 [remote_dependency_cli.rs](../../crates/qi_cli/tests/remote_dependency_cli.rs)，通过临时本机 TCP HTTP 服务覆盖签名下载、离线与直接安装、错误公钥/签名/摘要、截断响应、路径与大小边界、旧目录保护、失败后重试及正式锁/缓存保持。

实现使用 [ring Ed25519KeyPair](https://docs.rs/ring/0.17.14/ring/signature/struct.Ed25519KeyPair.html) 和 [ureq 3.5.2](https://docs.rs/ureq/3.5.2/ureq/) 的公开 API。
