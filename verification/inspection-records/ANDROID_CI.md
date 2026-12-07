# Android 自动 UI 验收

独立工作流 `.github/workflows/qi-android-ui.yml` 在每次 push、pull request 和手动触发时运行完整 Android 16 阶段。执行环境为 GitHub 托管的 Ubuntu 24.04 与 KVM，使用新建的 API 35 Google APIs x86_64 模拟器。GitHub 官方记录了托管 Linux runner 的 Android 硬件加速支持。[GitHub KVM 公告](https://github.blog/changelog/2024-04-02-github-actions-hardware-accelerated-android-virtualization-now-available/)

## 构建输入与工具

工作流沿用现有已验证 shared 快照准备脚本，保留 Qi 与 `lianyi编程语言` 的 sibling 布局。Rust 固定为 1.95.0，NDK 固定为 r27d / 27.3.13750724，使用 API 35 与 build-tools 35.0.0、JDK 17。Gradle 从仓库 wrapper 启动，其发行包 SHA 固定于 `gradle-wrapper.properties`。checkout 与 upload-artifact 均固定到仓库现有已运行的完整 commit SHA。

SDK 工具从 GitHub 官方 runner 镜像和 Android 官方 SDK manager 安装。镜像清单列有 JDK 17、PowerShell、Android SDK 和 NDK，运行回执保存实际工具版本、SDK package 属性与源码摘要。[官方 runner 镜像清单](https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2404-Readme.md) · [SDK manager 用法](https://developer.android.com/tools/sdkmanager)

Ubuntu 24.04 上的模拟器需要 `libpulse.so.0`，工作流在准备 SDK 时通过系统包管理器安装 `libpulse0`。制品中的 `apt-update.log`、`apt-install.log` 保存安装过程，`apt-libpulse0-version.log` 记录 `dpkg-query` 回读的实际包名和版本。Ubuntu 官方包清单列有该共享库。[Ubuntu libpulse0 文件清单](https://packages.ubuntu.com/noble/amd64/libpulse0/filelist)

`scripts/ci-android.py` 从当前 checkout 构建 arm64-v8a 和 x86_64 两份 native 库，校验 ELF PT_LOAD 16KB 对齐，复制到独立 staged Android 工程，再运行 Gradle、aapt、zipalign 与 apksigner。源码清单覆盖 native production path 依赖、内嵌 Qi 业务源、Android 源码和实际 CI recipe。每次 native 构建及完整验收后都复核输入摘要。

Cargo、Gradle 缓存和 staged 工程位于本次调用新建的独占临时目录。APK、两 ABI 库与构建回执完成归档并校验身份后，helper 记录各中间目录大小和磁盘余量，再回收该临时目录。API 35 首次启动会将 userdata 最小容量提升至 6GiB，配置中使用唯一的 `disk.dataPartition.size=6442450944`。启动前实测可用空间须覆盖模拟器实际的 1.2 倍空间检查。helper 同时核对项目目录与可写独立 `/mnt` 挂载的实际容量，再选择符合条件的 AVD 路径。`build-space-recovery.json`、`avd-storage.json` 和启动前后配置原文随制品保存。[Android Emulator userdata 初始化与空间检查](https://android.googlesource.com/platform/external/qemu/+/emu-master-dev/android-qemu2-glue/main.cpp)

空间仍不足时，helper 仅在明确的 Linux GitHub-hosted job 中，通过 `sdkmanager --list_installed` 与组件属性、路径及大小建立真实清单，再用原生 `sdkmanager --uninstall` 有界回收最多三个非选定 SDK 组件。优先选择未用的 NDK，固定 NDK、API35、build-tools35、模拟器、platform-tools 和系统镜像均受保护。每次卸载的退出码、日志及磁盘回读保存在 `sdk-space-recovery.json` 和原始命令日志中，其他环境保留其 SDK。环境判定使用 GitHub 官方的 `RUNNER_ENVIRONMENT`、`RUNNER_OS` 和 `GITHUB_ACTIONS`。[GitHub runner 环境变量](https://docs.github.com/en/actions/reference/workflows-and-actions/variables) · [SDK manager 卸载语义](https://developer.android.com/tools/sdkmanager)

## 自动验收内容

16 阶段包含新增、编辑、筛选命中与空结果、重开、DocumentsUI 旋转与导出、后台进程重建后导出、取消导出清理，以及删除确认窗口、取消删除、受控存储失败反馈、确认删除、重开、导出和后续新增 ID。SQLite 全快照与导出 JSON 比较保留记录全部字段和 next_id。

安装后 base.apk SHA 必须等于本轮 APK，目标必须为 API 35 模拟器，实际选择的 ABI 必须为 x86_64。运行进程映射中各 PT_LOAD 偏移与 APK 内 x86_64 native 库对应，库 SHA 绑定本次 native 构建。故障注入仅针对本轮模拟器的 app files 目录，finally 恢复原权限并回读，旋转设置同样恢复并回读，导出候选缓存须为空。

工作流上传 `qi-android-ui-<run_id>-<run_attempt>` 制品，包含 APK、两 ABI 库、原始 PNG/XML、SQLite/JSON、命令 stdout/stderr、模拟器日志、logcat 与构建/UI 总回执。上传步骤使用 `always()`，失败阶段的已生成证据也会保留。编译缓存、staged 工程和 AVD 磁盘放在制品范围之外，制品保留 14 天。

## 本机兼容入口

两个 UI 脚本均支持 `--sdk-root`、`--adb`、`--aapt`。解析顺序为显式参数、`QI_ANDROID_SDK_ROOT`、现有本地 `target/android-toolchain/sdk`、标准 `ANDROID_SDK_ROOT` / `ANDROID_HOME`。Windows 既有默认调用可继续使用项目内工具，Linux 自动选择无 `.exe` 后缀的 SDK 工具。

```text
python verification/inspection-records/android-ui-smoke.py --preflight --sdk-root <SDK> --apk <APK> --device emulator-5580 --requirements-version 431 --output <新证据目录>
python scripts/ci-android.py --sdk-root <SDK> --java-home <JDK17> --requirements-version 431 --output <新证据目录>
```

CI helper 为本轮创建、启动并停止独占 AVD，已存在的同序号目标会使启动检查失败。历史 APK 与旧证据目录保持独立。本轮托管验收的设备类型为 x86_64 模拟器，arm64 实体设备和实际 16KB 页设备仍有各自的验收范围。
