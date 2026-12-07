# 本机 Windows 与 Android 环境盘点

2026-11-14，Asia/Shanghai。项目 F:\qi语言。本页记录只读查询所得安装与版本事实，构建、签名、安装和设备运行结果待执行阶段采集。产品与阶段依赖见[SPEC](SPEC.md)、[架构](ARCHITECTURE.md)、[计划](DELIVERY_PLAN.md)。

## Windows 与 Rust

| 项目 | 本机事实 | 证据状态 |
| --- | --- | --- |
| Windows | Windows 11 家庭版中文版，10.0.26300，x64 | 系统查询 |
| 当前 PowerShell | 7.6.9 | 进程查询 |
| rustup | C:\Users\Xiao Lin\.cargo\bin\rustup.exe，1.29.0 | 版本查询 |
| 默认 stable | C:\Users\Xiao Lin\.rustup\toolchains\stable-x86_64-pc-windows-msvc，rustc/cargo 1.95.0 | 版本与 toolchain 查询 |
| nightly | C:\Users\Xiao Lin\.rustup\toolchains\nightly-x86_64-pc-windows-msvc，rustc/cargo 1.99.0-nightly | 版本查询 |
| VS Community | C:\Program Files\Microsoft Visual Studio\2022\Community，17.14.33 | vswhere 登记 |
| VS Professional | D:\Visual Studio 2022\VC，17.14.27 | vswhere 登记 |
| MSVC | 两套 VS 的 VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64 下均有 cl.exe、link.exe | 文件与版本 |
| Windows SDK | C:\Program Files (x86)\Windows Kits\10，10.0.22621.0、10.0.26100.0 | 逐项核对头文件、x64 kernel32/ucrt 库及 rc.exe |
| CMake | 两套 VS 的 Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe，3.31.6-msvc6 | 版本查询 |
| Ninja | 两套 VS 的 Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe，1.12.1 | 版本查询 |

Community cl/link 文件版本为 19.44.35227.0 / 14.44.35227.0。Professional 对应版本为 19.44.35223.0 / 14.44.35223.0。安装文件与安装目录版本分别记录。

stable 已安装目标列表如下。

~~~text
x86_64-pc-windows-msvc
x86_64-linux-android
wasm32-unknown-unknown
riscv64gc-unknown-none-elf
x86_64-unknown-none
x86_64-unknown-uefi
~~~

nightly 已安装 x86_64-pc-windows-msvc 与 riscv64gc-unknown-none-elf。两套 toolchain 的已安装列表均未列出 aarch64-linux-android。

当前进程 Get-Command 未解析到 rustc、cargo、rustup、cl、link、cmake、ninja，Rust 用户 bin 目录也未进入当前 PATH。以上查询使用明确的安装路径。P0 可使用绝对路径和项目级工具链设置进行构建预检。

## Android 与 Java

SDK 根目录为 C:\Program Files (x86)\Android\android-sdk。

| 项目 | 本机事实 | 证据状态 |
| --- | --- | --- |
| SDK platforms | platforms\android-30、android-34、android-35，均有 android.jar | 包元数据与文件 |
| Build tools | build-tools\30.0.2、35.0.0，均有 aapt2.exe、d8.bat、apksigner.bat | 文件与包元数据 |
| Command-line tools | cmdline-tools\12.0\bin\sdkmanager.bat | 文件及 source.properties |
| ADB | platform-tools\adb.exe，1.0.41 / 34.0.5-10900879 | 仅版本查询 |
| JDK 17 | C:\Program Files (x86)\Android\openjdk\jdk-17.0.14，Microsoft OpenJDK 17.0.14+7-LTS，x64 | java 版本，javac 文件 |
| 当前默认 Java | C:\Program Files\Eclipse Foundation\jdk-8.0.302.8-hotspot\bin\java.exe，1.8.0_302-b08 | 命令解析与版本 |
| Oracle 代理项 | C:\Program Files\Common Files\Oracle\Java\javapath\java.exe 文件版本为 25.0.0.0，注册 JavaHome 指向 D:\JDK，该目录未发现 | 文件与登记，真实 JDK25 可用性待验 |
| NDK | SDK 下 ndk、ndk-bundle 及相关环境路径在本次探测范围未发现 | 有界目录查询 |
| Emulator / AVD | SDK 下 emulator 与 C:\Users\Xiao Lin\.android\avd 未发现 | 有界目录查询 |
| SDK CMake | SDK 下 cmake 未发现，VS CMake 已列于上表 | 有界目录查询 |
| SDK licenses | SDK 下 licenses 未发现 | 有界目录查询 |
| Android Studio | 命令、常见安装位置、卸载登记及已知包管理位置未发现 | 有界查询 |

Process、User、Machine 范围均未见 ANDROID_HOME、ANDROID_SDK_ROOT、ANDROID_NDK_HOME、ANDROID_NDK_ROOT、JAVA_HOME、JDK_HOME。ADB 与上述 JDK17 的 bin 未进入当前进程 PATH。

目录中未发现 cargo-ndk、cargo-apk。P2 可以采用明确 NDK 链接器与构建脚本，是否采用这些辅助工具在批次登记时决定。

当前构建请求需要选定 JDK17 路径并核对 Gradle/Android 插件的版本组合。Android Studio 可作为开发工具选择，命令行构建所需的 SDK、NDK、JDK、Gradle 和目标架构分别验收。

## .NET 与 Go 对照路线

| 项目 | 本机事实 | 证据状态 |
| --- | --- | --- |
| .NET SDK | C:\Program Files\dotnet\dotnet.exe，SDK 9.0.311 | --list-sdks |
| .NET runtimes | NETCore、AspNetCore 和 WindowsDesktop 存在 8.x、9.x 版本，另有部分 6.x | --list-runtimes |
| MAUI packs | C:\Program Files\dotnet\packs\Microsoft.Maui.Sdk，8.0.100 与 9.0.111 | 文件与 InstalledPacks 登记 |
| Android .NET packs | C:\Program Files\dotnet\packs\Microsoft.Android.Sdk.Windows，34.0.154 与 35.0.78 | 文件与 InstalledPacks 登记 |
| Android runtime packs | packs 下有 arm、arm64、x64、x86 包，已核对 arm64/x64 的 35.0.78 | 文件查询 |
| MAUI manifest | sdk-manifests\9.0.100\microsoft.net.sdk.maui\9.0.111\WorkloadManifest.json | 文件与 InstalledManifests 登记 |
| Android manifest | sdk-manifests\9.0.100\microsoft.net.sdk.android\35.0.78\WorkloadManifest.json | 文件与 InstalledManifests 登记 |
| VS MAUI | 安装状态登记含 NetCrossPlat、Maui.Android、Maui.Shared、Maui.All | VS selectedPackages |
| Go | 当前命令及标准安装、用户 Programs、Scoop、Chocolatey 等探测位置未发现 | 有界查询 |

MAUI 的安装登记已有证据，workload CLI 识别、版本组合及实际构建仍待验证。Go 对照实现需定位已有工具链或补齐安装。比较实验记录各路线的环境准备成本。

## 阶段可用条件

| 阶段 | 已具备证据 | 需要补齐或验证 |
| --- | --- | --- |
| P0 Windows 核心 | Rust stable、MSVC、Windows SDK | 依赖解析、实际编译链接、资源 profile |
| P1 SQLite 保存 | 原生 C/C++ 工具和 Rust | 新依赖构建、事务及中断恢复 |
| P2 Android arm64 | SDK、build tools、ADB、JDK17 | aarch64 Rust target、NDK、Gradle/插件版本、SDK许可状态、目标设备 |
| P3 Windows UI | 原生构建工具及项目已有 eframe 锁记录 | 字体、窗口、安装包和独立目录运行 |
| P4 Android UI | SDK 与 Java 安装事实 | 实际 APK 构建、装载、设备授权和生命周期 |
| Go / C# 对照 | C#/.NET/MAUI 登记，原生工具 | Go 环境、两路线完整构建和验收 |

设备连接、驱动、ADB 授权、签名及虚拟化能力均待验证。现场观察未见 adb、emulator、qemu-system-x86_64 或 studio64 进程。

## 查询范围

查询使用操作系统和命令解析、vswhere、Rust 版本与已安装列表、CMake/Ninja 版本、ADB 版本、Java 版本及 .NET SDK/runtime 列表。

文件与登记检查覆盖标准 Program Files、用户 .cargo/.rustup/AppData/Programs、Android/Scoop/Chocolatey/JetBrains Toolbox 已知位置，以及 D/E/F/G 盘根的名称匹配。限定递归用于 .NET 注册表与 workload 元数据。完整 PATH 与凭据值保持在环境内。

本轮采集内容为系统、目录、登记和版本事实。编译、安装、更新、下载、ADB 设备枚举、服务启动与模拟器运行属于后续执行步骤。
