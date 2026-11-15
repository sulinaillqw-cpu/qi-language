# 巡检记录双平台交付

2026-11-14，需求379。业务源码为 apps/inspection-records/src/main.qi。Windows 和 Android 共用 qi_inspection_core 的 codec、SQLite、Session 与 Qi 执行链。

## 本机工具与目标

| 项目 | 本次采用 |
| --- | --- |
| Windows | Windows 11 家庭版中文 x64，10.0.26300 |
| Rust | 1.95.0，Windows MSVC、aarch64-linux-android、x86_64-linux-android |
| Android | minSdk26、target/compileSdk35，arm64-v8a 与 x86_64 |
| 构建 | JDK17.0.14、Gradle8.11.1、AGP8.10.1、Kotlin2.2.21、Build Tools35.0.0 |
| Native | NDK r27d 27.3.13750724，两个ABI实际链接，ELF LOAD对齐0x4000 |
| Android执行 | 专用API35 x86_64模拟器 emulator-5580，WHPX |

NDK、Gradle、SDK及系统镜像安装在项目 target/android-toolchain。英文路径连接 F:\qi-android-tools-379 指向该目录，供 Android 工具使用。环境变量限定于构建子进程，JDK使用本机已有安装。Gradle wrapper校验固定分发包SHA256。local.properties为本机文件。

## Windows

qi-inspection.exe 使用 eframe，支持新增、编辑、状态、组合筛选、导入预览确认、全库导出与重新载入。启动时在后台打开会话，操作中可取消，保存失败保留编辑草稿。中文和emoji使用本机字体。

默认数据目录为 %LOCALAPPDATA%\Qi\Inspection，数据库为 inspection.sqlite3。`--data-dir`可指定隔离目录。便携式包移除程序目录即可卸载程序，数据目录由用户管理。

verification/inspection-records/package-windows.ps1 接受BuildDirectory及新OutputDirectory，复制实际构建的程序、CLI、参考文档、本地库、扩展和示例，生成逐文件SHA256身份及ZIP。构建与UI验收分别保存在原始日志和windows-check.ps1的新目录。

## Android

NativeBridge以标准UTF-8 byte[]传输，使用generation句柄注册表。JNI验证输入长度及请求形状，异常转为Java RuntimeException。Activity使用单一后台执行器。会话创建与销毁共享短锁，阻止生命周期结束后发布无人持有的句柄。

导入通过系统文档选择器取得URI，并按64KiB分块读取至16MiB上限。Qi完成校验后显示预览，确认绑定同一候选。导出候选写入应用私有文件，采用每份16MiB、最多4份候选的工程额度。Bundle保存token与选择器状态，重建后继续处理。最终URI写入、flush和close均报告实际结果。

本地安装产物采用Android debug签名。正式发布的签名身份与商店发行由项目发布流程登记。

~~~powershell
Set-Location 'F:\qi语言'
& '.\verification\inspection-records\build-android.ps1' -Abi x86_64
& '.\verification\inspection-records\build-android.ps1' -Abi arm64-v8a -Assemble
~~~

## 实际验证与证据

- P1严格JSON、事务与恢复结果见P1_IMPLEMENTATION.md及maturity-sdk-p1-system-tests.log。实际Qi消费74个快照和25步操作。
- Windows JVM启用-Xcheck:jni，实际验证UTF-8中文、emoji、保存重开、坏请求与旧句柄拒绝。
- android-roundtrip.py以实际Windows窗口导出的JSON进入最终APK，Android恢复、编辑并导出，再由WindowsJNI恢复。Python逐字段比较id、next_id、状态、中文、emoji与精确CRLF，结果为cross-platform-379-gui-final-second/result.json。
- windows-ui-379-cross-final通过Windows原生选择器导入上述Android文件并再次导出，独立解析结果逐字段一致。
- 最终10,773,391字节APK的9阶段UI验收见android-ui-379-release-final-second/result.json，覆盖旋转和应用进程重建。两个ABI的优化运行库均已核对包内内容哈希，签名及ZIP/ELF16KiB对齐通过。
- Windows便携ZIP的35个文件哈希通过解压核验，PATH只含Windows系统目录时，包内示例的check/run/build/fmt与System32中的制品执行通过。
- Windows发布程序12步最终验收见windows-ui-379-storage-retry-final-second/result.json。真实SQLite读锁导致COMMIT失败后，UI草稿与旧库核验通过，释放读锁后重试成功并只增加一次revision。

arm64原生库已完成链接与打包。当前可执行Android目标为x86_64模拟器，arm64真机运行需要实际设备。当前Windows执行目标为上述开发机，独立干净Windows目标尚未提供。
