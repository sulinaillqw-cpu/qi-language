# Android arm64 工具链版本与安装步骤

2026-11-14，Asia/Shanghai。适用项目为 `F:\qi语言`，对应实施计划 P2 与 P4。现有安装事实来自 [ENVIRONMENT_AUDIT.md](ENVIRONMENT_AUDIT.md)，模块位置来自 [ARCHITECTURE.md](ARCHITECTURE.md) 与 [DELIVERY_PLAN.md](DELIVERY_PLAN.md)。下列版本是经官方资料交叉核对的推荐组合，本机安装与构建验收状态为待执行。本文中的下载、安装、环境变量设置和构建命令均供后续执行。

## 推荐组合与精确缺口

| 组件 | 推荐固定值 | 本机记录与需要完成的工作 |
| --- | --- | --- |
| Java | Microsoft OpenJDK **17.0.14+7-LTS**，Windows x64 | 已有 `C:\Program Files (x86)\Android\openjdk\jdk-17.0.14`，构建进程显式选用该路径 |
| SDK Platform | **API 35**，包名 `platforms;android-35` | 已有 `android.jar`，后续核对 SDK 包元数据 |
| SDK Build Tools | **35.0.0**，包名 `build-tools;35.0.0` | 已有 aapt2、d8 与 apksigner，后续核对 zipalign |
| SDK command-line tools | **12.0**，包名 `cmdline-tools;12.0` | 现有 sdkmanager 入口为 `C:\Program Files (x86)\Android\android-sdk\cmdline-tools\12.0\bin\sdkmanager.bat` |
| Android Gradle Plugin | **8.10.1**，插件 `com.android.application` | P2 新项目需锁定版本，插件由 Gradle 依赖解析取得 |
| Gradle Wrapper | **8.11.1**，分发包 `gradle-8.11.1-bin.zip` | P2 生成并提交 wrapper 四个文件 |
| Kotlin Gradle Plugin | **2.2.21**，插件 `org.jetbrains.kotlin.android` | P2 新项目需锁定版本 |
| Android NDK | **r27d / 27.3.13750724**，历史 LTS 候选，包名 `ndk;27.3.13750724` | 审计范围内缺失，后续安装至 SDK 的 side-by-side 目录 |
| Rust | 当前 stable **1.95.0**，host `x86_64-pc-windows-msvc` | 已有工具链，先核对版本，再给该工具链补目标标准库 |
| Rust Android target | **aarch64-linux-android** | 当前 stable 已安装列表缺失，后续用 rustup 安装 |
| Android ABI | **arm64-v8a** | APK 的 `jniLibs/arm64-v8a` 对应上述 Rust target |

AGP 8.10 官方记录要求 Gradle 8.11.1、JDK 17 与 Build Tools 35.0.0，并支持最高 API 36。KGP 2.2.20–2.2.21 的官方全支持范围覆盖 Gradle 7.6.3–8.14、AGP 7.3.1–8.11.1。推荐组合取这些范围的交集，并使用本机已有 API 35。AGP 8.10.1 是该版本线的稳定修订版。以上为资料兼容性判断，实际通过结果由后面的验收采集。[AGP 8.10 官方说明](https://developer.android.com/build/releases/agp-8-10-0-release-notes)、[KGP 兼容表](https://kotlinlang.org/docs/gradle-configure-project.html)、[Android Kotlin 工具兼容表](https://developer.android.com/build/kotlin-support)

另一组可选固定值为 **AGP 8.7.2 + Gradle 8.9 + Kotlin 2.1.21 + JDK 17 + compileSdk 35**，显式使用本机 Build Tools 35.0.0。AGP 8.7 要求 Gradle 8.9、JDK 17，支持最高 API 35。KGP 2.1.20–2.1.21 的全支持范围覆盖 Gradle 7.6.3–8.12.1 与 AGP 7.3.1–8.7.2。更换组合时成组修改插件版本与 wrapper 分发版本。[AGP 8.7 官方说明](https://developer.android.com/build/releases/agp-8-7-0-release-notes)、[KGP 兼容表](https://kotlinlang.org/docs/gradle-configure-project.html)

本页选择 **NDK r27d / 27.3.13750724** 作为固定 Rust 1.95.0 的历史 LTS 兼容候选，官方现将其归档至 Unsupported Downloads。Rust 1.95.0 对应源码中的 Android 平台说明采用最新 LTS NDK 的支持策略，并列出 aarch64-linux-android。历史候选与固定 Rust 的实际链接兼容性由下面的探针验收，当前状态为待执行。AGP 8.10 默认 NDK 为 27.0.12077973，应用模块显式固定 27.3.13750724。[r27d 官方发布记录](https://github.com/android/ndk/releases/tag/r27d)、[官方历史版本归档](https://github.com/android/ndk/wiki/Unsupported-Downloads)、[Rust 1.95.0 Android 平台说明](https://raw.githubusercontent.com/rust-lang/rust/1.95.0/src/doc/rustc/src/platform-support/android.md)

本页最小探针选择 **minSdk 26、targetSdk 35、Java/Kotlin 字节码目标 17**。minSdk 26 是本次工具链验收的建议值，产品最低系统版本需要在 P2 按实际设备确定。NDK 编译参数中的 API 后缀与 minSdk 同为 26。独立 Rust 探针直接调用 NDK Clang，后续 bundled SQLite 的 C 编译可使用同一工具链。项目引入 externalNativeBuild/CMake 时再登记对应组件版本。

## 1. 后续执行前的路径与版本探测

下列代码使用审计记录中的 PowerShell 7。环境变量作用于当前进程及其子进程。所有带空格的可执行文件路径通过调用运算符 `&` 调用，SDK 包名作为带引号的独立参数传入。

```powershell
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$env:JAVA_HOME = 'C:\Program Files (x86)\Android\openjdk\jdk-17.0.14'
$env:ANDROID_HOME = 'C:\Program Files (x86)\Android\android-sdk'
$env:Path = 'C:\Program Files (x86)\Android\openjdk\jdk-17.0.14\bin;C:\Users\Xiao Lin\.cargo\bin;' + $env:Path

& 'C:\Program Files (x86)\Android\openjdk\jdk-17.0.14\bin\java.exe' -version
& 'C:\Program Files (x86)\Android\openjdk\jdk-17.0.14\bin\javac.exe' -version
& 'C:\Users\Xiao Lin\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin\rustc.exe' --version
& 'C:\Users\Xiao Lin\.cargo\bin\rustup.exe' target list --installed --toolchain stable-x86_64-pc-windows-msvc
Get-Content -LiteralPath 'C:\Program Files (x86)\Android\android-sdk\platforms\android-35\source.properties'
Get-Content -LiteralPath 'C:\Program Files (x86)\Android\android-sdk\build-tools\35.0.0\source.properties'
& 'C:\Program Files (x86)\Android\android-sdk\cmdline-tools\12.0\bin\sdkmanager.bat' '--sdk_root=C:\Program Files (x86)\Android\android-sdk' --list --channel=0 --include_obsolete
```

期望 Java/javac 为 17.0.14，rustc 为 1.95.0。保存 sdkmanager 输出中的 installed 与 available package 对应行，确认精确包名可用。若 stable 的版本已变化，先更新验收登记中的 Rust 版本选择，接着使用同一工具链完成目标安装和构建。

官方目前把 sdkmanager 标为 deprecated，并提供 Android CLI 后继命令。本页沿用本机已有的 12.0 入口及官方仍公布的 sdkmanager 安装语法。若该入口因仓库 schema 解析错误而无法列出精确包名，需记录错误并从官方命令行工具下载页补齐可用入口后重做列表探测。[sdkmanager 语法与状态](https://developer.android.com/tools/sdkmanager)、[Android 命令行工具](https://developer.android.com/studio#command-tools)

## 2. SDK 许可、NDK 与 Rust target

在前一步的同一个 PowerShell 进程中执行。`--licenses` 会交互展示尚待接受的许可，按执行者实际选择回答。SDK 根目录位于 Program Files，安装进程需要对该根目录有写权限。[SDK 许可与包安装](https://developer.android.com/tools/sdkmanager)

```powershell
& 'C:\Program Files (x86)\Android\android-sdk\cmdline-tools\12.0\bin\sdkmanager.bat' '--sdk_root=C:\Program Files (x86)\Android\android-sdk' --licenses
& 'C:\Program Files (x86)\Android\android-sdk\cmdline-tools\12.0\bin\sdkmanager.bat' '--sdk_root=C:\Program Files (x86)\Android\android-sdk' --install --channel=0 'platforms;android-35' 'build-tools;35.0.0' 'ndk;27.3.13750724'
& 'C:\Users\Xiao Lin\.cargo\bin\rustup.exe' target add --toolchain stable-x86_64-pc-windows-msvc aarch64-linux-android

Get-Content -LiteralPath 'C:\Program Files (x86)\Android\android-sdk\ndk\27.3.13750724\source.properties'
& 'C:\Program Files (x86)\Android\android-sdk\ndk\27.3.13750724\toolchains\llvm\prebuilt\windows-x86_64\bin\clang.exe' --version
& 'C:\Users\Xiao Lin\.cargo\bin\rustup.exe' target list --installed --toolchain stable-x86_64-pc-windows-msvc
```

验收输出应包含 `Pkg.Revision = 27.3.13750724`、NDK Clang 版本和 `aarch64-linux-android`。rustup 的 target add 安装相应 Rust 标准库，Android 链接阶段使用 NDK 提供的工具。[rustup 交叉编译说明](https://rust-lang.github.io/rustup/cross-compilation.html)、[NDK 特定版本安装](https://developer.android.com/studio/projects/install-ndk)

## 3. 下载 Gradle 8.11.1 并准备独立探针

建议工具目录为 `C:\Users\Xiao Lin\AppData\Local\QiAndroidTools`。官方校验页公布 Gradle 8.11.1 的 bin ZIP SHA-256 为 `f397b287023acdba1e9f6fc5ea72d22dd63669d59ed4a289a29b1a76eee151c6`。下面先核对该值，再解压并检查 Java/Gradle 版本。首次依赖解析还会访问 Google Maven 与 Maven Central。[Gradle 8.11.1 发布说明](https://docs.gradle.org/8.11.1/release-notes.html)、[官方分发校验值](https://gradle.org/release-checksums/)、[Java 与 Gradle 运行兼容表](https://docs.gradle.org/current/userguide/compatibility.html)

```powershell
New-Item -ItemType Directory -Path 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools' -Force | Out-Null
Invoke-WebRequest -Uri 'https://services.gradle.org/distributions/gradle-8.11.1-bin.zip' -OutFile 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\gradle-8.11.1-bin.zip'
$expectedGradleSha = 'f397b287023acdba1e9f6fc5ea72d22dd63669d59ed4a289a29b1a76eee151c6'
$actualGradleSha = (Get-FileHash -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\gradle-8.11.1-bin.zip' -Algorithm SHA256).Hash
if ($actualGradleSha -ne $expectedGradleSha) { throw 'Gradle ZIP SHA-256 校验失败' }
Expand-Archive -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\gradle-8.11.1-bin.zip' -DestinationPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools' -Force
& 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\gradle-8.11.1\bin\gradle.bat' --version

New-Item -ItemType Directory -Path 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\src\main\java\dev\qi\toolchainprobe' -Force | Out-Null
New-Item -ItemType Directory -Path 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\src\main\jniLibs\arm64-v8a' -Force | Out-Null
```

## 4. 最小 Rust arm64 链接验收

将以下完整源码写入独立探针，然后调用已有 Rust 1.95.0 和新装 NDK。Windows 的 NDK host tag 为 windows-x86_64，Clang 的 `--target` 后缀 26 对应最低 Android API 26。[NDK 自定义构建系统指南](https://developer.android.com/ndk/guides/other_build_systems)

```powershell
@'
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_qi_toolchainprobe_MainActivity_nativeAnswer(
    _env: *mut core::ffi::c_void,
    _instance: *mut core::ffi::c_void,
) -> i32 {
    42
}
'@ | Set-Content -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\probe.rs' -Encoding utf8NoBOM

$probeRustArgs = @(
    '--edition=2024'
    '--crate-name=qi_toolchain_probe'
    '--crate-type=cdylib'
    '--target=aarch64-linux-android'
    '-C'
    'linker=C:\Program Files (x86)\Android\android-sdk\ndk\27.3.13750724\toolchains\llvm\prebuilt\windows-x86_64\bin\clang.exe'
    '-C'
    'link-arg=--target=aarch64-linux-android26'
    '-C'
    'link-arg=-Wl,-z,max-page-size=16384'
    'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\probe.rs'
    '-o'
    'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\src\main\jniLibs\arm64-v8a\libqi_toolchain_probe.so'
)
& 'C:\Users\Xiao Lin\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin\rustc.exe' @probeRustArgs
& 'C:\Program Files (x86)\Android\android-sdk\ndk\27.3.13750724\toolchains\llvm\prebuilt\windows-x86_64\bin\llvm-readelf.exe' -h -l -d 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\src\main\jniLibs\arm64-v8a\libqi_toolchain_probe.so'
```

通过条件为 rustc 退出码 0、生成 `.so`、ELF 为 ELF64/AArch64，且每个 LOAD 段的 Align 至少为 `0x4000`。此处同时采集动态依赖条目，后续库升级后重新核对。Android API 35 的 arm64 原生打包需要覆盖 16 KB 页设备，ELF 与 APK ZIP 对齐分别验收。[16 KB 页兼容与检查方法](https://developer.android.com/guide/practices/page-sizes)

## 5. Kotlin 与 APK 打包验收

在相同探针目录写入最小 Android 工程。该探针只依赖平台 Activity、Kotlin 标准库与前一步的 Rust `.so`。

```powershell
@'
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "QiAndroidToolchainProbe"
include(":app")
'@ | Set-Content -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\settings.gradle.kts' -Encoding utf8NoBOM

@'
plugins {
    id("com.android.application") version "8.10.1" apply false
    id("org.jetbrains.kotlin.android") version "2.2.21" apply false
}
'@ | Set-Content -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\build.gradle.kts' -Encoding utf8NoBOM

@'
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}
android {
    namespace = "dev.qi.toolchainprobe"
    compileSdk = 35
    buildToolsVersion = "35.0.0"
    ndkVersion = "27.3.13750724"
    defaultConfig {
        applicationId = "dev.qi.toolchainprobe"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1"
        ndk { abiFilters += "arm64-v8a" }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}
'@ | Set-Content -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\build.gradle.kts' -Encoding utf8NoBOM

@'
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <application android:label="Qi Toolchain Probe">
        <activity android:name=".MainActivity" android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>
'@ | Set-Content -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\src\main\AndroidManifest.xml' -Encoding utf8NoBOM

@'
package dev.qi.toolchainprobe

import android.app.Activity
import android.os.Bundle
import android.widget.TextView

class MainActivity : Activity() {
    external fun nativeAnswer(): Int

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        System.loadLibrary("qi_toolchain_probe")
        setContentView(TextView(this).apply { text = "Rust JNI = ${nativeAnswer()}" })
    }
}
'@ | Set-Content -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\src\main\java\dev\qi\toolchainprobe\MainActivity.kt' -Encoding utf8NoBOM

@'
org.gradle.java.home=C:/Program Files (x86)/Android/openjdk/jdk-17.0.14
'@ | Set-Content -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\gradle.properties' -Encoding utf8NoBOM

@'
sdk.dir=C:/Program Files (x86)/Android/android-sdk
'@ | Set-Content -LiteralPath 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\local.properties' -Encoding utf8NoBOM

& 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\gradle-8.11.1\bin\gradle.bat' -p 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe' --no-daemon wrapper --gradle-version 8.11.1 --distribution-type bin --gradle-distribution-sha256-sum 'f397b287023acdba1e9f6fc5ea72d22dd63669d59ed4a289a29b1a76eee151c6'
& 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\gradlew.bat' -p 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe' --version
& 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\gradlew.bat' -p 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe' --no-daemon :app:assembleDebug

& 'C:\Program Files (x86)\Android\openjdk\jdk-17.0.14\bin\jar.exe' tf 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\build\outputs\apk\debug\app-debug.apk'
& 'C:\Program Files (x86)\Android\android-sdk\build-tools\35.0.0\zipalign.exe' -v -c -P 16 4 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\build\outputs\apk\debug\app-debug.apk'
& 'C:\Program Files (x86)\Android\android-sdk\build-tools\35.0.0\apksigner.bat' verify --verbose 'C:\Users\Xiao Lin\AppData\Local\QiAndroidTools\arm64-probe\app\build\outputs\apk\debug\app-debug.apk'
```

通过条件为 wrapper 报告 Gradle 8.11.1 与 JDK 17、assembleDebug 退出码 0、APK 存在、包内包含 `lib/arm64-v8a/libqi_toolchain_probe.so`、zipalign 输出 `Verification successful`、apksigner 校验通过。wrapper 应同时生成 `gradlew`、`gradlew.bat`、`gradle/wrapper/gradle-wrapper.jar` 与 `gradle/wrapper/gradle-wrapper.properties`，其中固定分发 URL 与 SHA-256。[Gradle Wrapper 与分发校验](https://docs.gradle.org/current/userguide/gradle_wrapper.html)、[Android 16 KB ZIP 对齐验收](https://developer.android.com/guide/practices/page-sizes)

此探针的构建验收范围包含 Rust 链接、Kotlin 编译与 arm64 APK 打包。设备 JNI 装载结果进入 P2 的设备运行记录，目标结果为界面显示 `Rust JNI = 42`。P2 产品验收还需在相同目标设备完成真实 Qi 新增与筛选，记录源码哈希和 Windows 结果对照。

## 6. 接入项目时登记

| 项目文件或配置 | P2 接入内容 |
| --- | --- |
| `F:\qi语言\platforms\inspection-android\build.gradle.kts` | 锁定 AGP 8.10.1 与 KGP 2.2.21 |
| `F:\qi语言\platforms\inspection-android\gradle\wrapper\gradle-wrapper.properties` | 锁定 Gradle 8.11.1 的 bin URL 与上述 SHA-256 |
| `F:\qi语言\platforms\inspection-android\app\build.gradle.kts` | compileSdk 35、Build Tools 35.0.0、NDK 27.3.13750724、arm64-v8a、选定的 minSdk 和 JVM 17 |
| Rust Android target 配置 | 由 NDK Clang 链接 aarch64-linux-android，Clang API 后缀与应用 minSdk 一致 |
| bundled SQLite 的 C 工具链 | 给目标架构使用 NDK Clang/llvm-ar，在 P1/P4 的实际依赖构建中验证 |
| JNI `.so` 交接 | 生成后放入对应 arm64-v8a 源目录，记录构建输入、输出 SHA-256 与 APK 中的库身份 |

Cargo 可通过 `CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER` 选定目标链接器，通过 `CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS` 传入该 target 的 Clang API 与页大小参数。工程实施时结合既有 Cargo 配置合并，并给含空格的 NDK 路径保留完整单个参数。C/C++ 依赖采用各自构建器支持的目标编译配置。[Cargo target 配置](https://doc.rust-lang.org/cargo/reference/config.html#targettriplelinker)

最终记录应包含执行日期、Java/Rust/Clang/Gradle 输出、SDK 已安装包条目、AGP/Kotlin 固定版本、`.so` ELF 与 LOAD 对齐、APK SHA-256、ZIP 对齐和签名验证结果。P2 的设备型号、Android API、arm64 ABI、JNI 实际输出及 Qi 同用例对照在设备执行后补齐。

## 官方资料核对日期

本页所有官方网页的访问核对日为 **2026-11-14**。NDK、KGP 和 Gradle 的当前文档会继续更新，后续执行以本页固定版本与下载校验值重现。

- Android AGP 8.10 与 8.7 发布说明分别用于核对稳定修订版、Gradle、JDK、Build Tools 和支持 API 上限。[AGP 8.10](https://developer.android.com/build/releases/agp-8-10-0-release-notes)、[AGP 8.7](https://developer.android.com/build/releases/agp-8-7-0-release-notes)
- JetBrains KGP 表与 Android Kotlin 表用于交叉核对 Kotlin 编译、插件和 Android 工具版本范围。[KGP](https://kotlinlang.org/docs/gradle-configure-project.html)、[Android Kotlin](https://developer.android.com/build/kotlin-support)
- Android NDK 官方仓库用于核对历史 LTS 候选的准确 revision 与归档状态。[r27d 发布](https://github.com/android/ndk/releases/tag/r27d)、[历史版本归档](https://github.com/android/ndk/wiki/Unsupported-Downloads)
- Rust 平台资料使用 1.95.0 tag 固定内容，rustup 文档用于目标标准库安装。[Rust 1.95.0](https://raw.githubusercontent.com/rust-lang/rust/1.95.0/src/doc/rustc/src/platform-support/android.md)、[rustup](https://rust-lang.github.io/rustup/cross-compilation.html)
- Android 和 Gradle 官方文档用于核对包安装、目标工具链、页对齐及分发身份。[sdkmanager](https://developer.android.com/tools/sdkmanager)、[NDK 自定义构建](https://developer.android.com/ndk/guides/other_build_systems)、[16 KB 页](https://developer.android.com/guide/practices/page-sizes)、[Gradle 校验值](https://gradle.org/release-checksums/)、[Wrapper](https://docs.gradle.org/current/userguide/gradle_wrapper.html)

