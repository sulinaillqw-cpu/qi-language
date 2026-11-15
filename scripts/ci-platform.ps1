#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Windows','Android')][string]$Platform,
    [string]$CargoPath = 'cargo',
    [string]$PythonPath = '',
    [string]$OutputDirectory = '',
    [string]$AndroidSdkRoot = $env:ANDROID_SDK_ROOT,
    [string]$AndroidNdkRoot = $env:ANDROID_NDK_HOME,
    [string]$DeviceSerial = $env:QI_ANDROID_SERIAL,
    [int]$RequirementsVersion = 391
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$OutputEncoding = [Console]::OutputEncoding
$project = Split-Path -Parent $PSScriptRoot
$shared = Join-Path (Split-Path -Parent $project) 'lianyi编程语言'
. (Join-Path $PSScriptRoot 'ci-common.ps1')
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $project ('target/verification/ci-platform-' + $RequirementsVersion + '-' + [guid]::NewGuid().ToString('N')) }
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $output) { throw 'Choose a new platform CI output directory' }
[IO.Directory]::CreateDirectory($output) | Out-Null
$result = [ordered]@{requirements_version=$RequirementsVersion;platform=$Platform;status='failed';ui_status='not_run';started_utc=[DateTime]::UtcNow.ToString('o');hosted_run=($env:GITHUB_ACTIONS -eq 'true');processes=[Collections.Generic.List[object]]::new()}
$before = $null
$exitCode = 0
$environmentBefore = @{}
function Set-CIEnvironment([string]$Name,[string]$Value) {
    if (-not $environmentBefore.ContainsKey($Name)) { $environmentBefore[$Name] = [Environment]::GetEnvironmentVariable($Name,'Process') }
    [Environment]::SetEnvironmentVariable($Name,$Value,'Process')
}
function Invoke-PlatformTool([string]$Name,[string]$Executable,[string[]]$Arguments) {
    $process = Invoke-CINative $Executable $Arguments (Join-Path $output ($Name + '.log'))
    $result.processes.Add(($process | Select-Object * -ExcludeProperty lines))
    Assert-CINative $process $Name
}
Push-Location -LiteralPath $project
try {
    if (-not $IsWindows) { throw 'The current platform CI scripts use Windows runners' }
    $cargo = (Get-Command $CargoPath -CommandType Application -ErrorAction Stop).Source
    $python = Resolve-CIPythonPath $PythonPath
    Set-CIEnvironment 'CARGO_TARGET_DIR' (Join-Path $output 'build')
    $before = Get-CISourceInventory $project $shared
    Write-CIJson (Join-Path $output 'source-before.json') $before
    if ($Platform -eq 'Windows') {
        if (-not [Environment]::UserInteractive -or [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) { throw 'Run the Windows job in an unlocked interactive desktop session' }
        Invoke-PlatformTool 'build-windows' $cargo @('build','-p','qi_inspection_desktop','--locked','--release','--target','x86_64-pc-windows-msvc')
        $exe = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc/release/qi-inspection.exe'
        $result.executable = Get-CIIdentity $exe
        $harness = Join-Path $output 'harness'
        [IO.Directory]::CreateDirectory($harness) | Out-Null
        Copy-Item -LiteralPath (Join-Path $project 'verification/inspection-records/windows-check-388.ps1') -Destination (Join-Path $harness 'windows-check.ps1')
        Copy-Item -LiteralPath (Join-Path $project 'verification/inspection-records/windows-rules-check.ps1') -Destination $harness
        $escapedPython = $python.Replace("'","''")
        $adapter = "if (`$args.Count -gt 0 -and `$args[0] -eq '-3') { `$args = @(`$args | Select-Object -Skip 1) }`n& '$escapedPython' @args`nexit `$LASTEXITCODE`n"
        [IO.File]::WriteAllText((Join-Path $harness 'py.ps1'),$adapter,[Text.UTF8Encoding]::new($false))
        Set-CIEnvironment 'PATH' ($harness + [IO.Path]::PathSeparator + $env:PATH)
        $pwsh = Join-Path $PSHOME 'pwsh.exe'
        $result.ui_status = 'running'
        Invoke-PlatformTool 'generic' $pwsh @('-NoProfile','-File',(Join-Path $harness 'windows-check.ps1'),'-ExePath',$exe,'-AndroidImportPath',(Join-Path $project 'verification/inspection-records/windows-acceptance/android-export-379.json'),'-OutputDirectory',(Join-Path $output 'generic'))
        Invoke-PlatformTool 'rules' $pwsh @('-NoProfile','-File',(Join-Path $harness 'windows-rules-check.ps1'),'-ExePath',$exe,'-OutputDirectory',(Join-Path $output 'rules'),'-TargetRelation','unspecified')
        $generic = Get-Content -LiteralPath (Join-Path $output 'generic/result.json') -Raw | ConvertFrom-Json
        $rules = Get-Content -LiteralPath (Join-Path $output 'rules/result.json') -Raw | ConvertFrom-Json
        if ($generic.status -ne 'passed' -or @($generic.steps).Count -ne 12 -or @($generic.steps|Where-Object status -ne 'passed').Count) { throw 'Windows generic acceptance requires twelve passed stages' }
        if ($rules.status -ne 'passed' -or @($rules.steps).Count -ne 8 -or @($rules.steps|Where-Object status -ne 'passed').Count) { throw 'Windows rule acceptance requires eight passed stages' }
        if ($generic.exe_sha256 -ine $result.executable.sha256 -or $rules.exe_sha256 -ine $result.executable.sha256) { throw 'Windows UI result executable identity differs from this build' }
        $result.passed_stages = 20
    } else {
        if ([string]::IsNullOrWhiteSpace($AndroidSdkRoot) -or [string]::IsNullOrWhiteSpace($DeviceSerial)) { throw 'Set AndroidSdkRoot and an explicit dedicated emulator DeviceSerial' }
        if (-not $AndroidNdkRoot) { $AndroidNdkRoot = Join-Path $AndroidSdkRoot 'ndk/27.3.13750724' }
        $ndk = Join-Path $AndroidNdkRoot 'toolchains/llvm/prebuilt/windows-x86_64/bin'
        $adb = Join-Path $AndroidSdkRoot 'platform-tools/adb.exe'
        $aapt = Join-Path $AndroidSdkRoot 'build-tools/35.0.0/aapt.exe'
        foreach ($file in @($adb,$aapt,(Join-Path $ndk 'clang.exe'))) { if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing Android CI tool $file" } }
        Set-CIEnvironment 'CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER' (Join-Path $ndk 'clang.exe')
        Set-CIEnvironment 'CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS' '-C link-arg=--target=x86_64-linux-android26 -C link-arg=-Wl,-z,max-page-size=16384'
        Set-CIEnvironment 'CC_x86_64_linux_android' (Join-Path $ndk 'clang.exe')
        Set-CIEnvironment 'CFLAGS_x86_64_linux_android' '--target=x86_64-linux-android26'
        Set-CIEnvironment 'AR_x86_64_linux_android' (Join-Path $ndk 'llvm-ar.exe')
        Invoke-PlatformTool 'build-native-android' $cargo @('build','-p','qi_inspection_android','--target','x86_64-linux-android','--release','--locked')
        $stage = Join-Path $output 'android-project'
        [IO.Directory]::CreateDirectory($stage) | Out-Null
        $android = Join-Path $project 'platforms/inspection-android'
        foreach ($name in @('build.gradle.kts','settings.gradle.kts','gradle.properties','gradlew','gradlew.bat','gradle')) { Copy-Item -LiteralPath (Join-Path $android $name) -Destination $stage -Recurse }
        [IO.Directory]::CreateDirectory((Join-Path $stage 'app/src')) | Out-Null
        Copy-Item -LiteralPath (Join-Path $android 'app/build.gradle.kts') -Destination (Join-Path $stage 'app')
        [IO.Directory]::CreateDirectory((Join-Path $stage 'app/src/main')) | Out-Null
        foreach ($item in Get-ChildItem -LiteralPath (Join-Path $android 'app/src/main') | Where-Object Name -ne 'jniLibs') { Copy-Item -LiteralPath $item.FullName -Destination (Join-Path $stage 'app/src/main') -Recurse }
        # The staged APK contains only the freshly compiled emulator ABI.
        $jni = Join-Path $stage 'app/src/main/jniLibs'
        [IO.Directory]::CreateDirectory((Join-Path $jni 'x86_64')) | Out-Null
        $native = Join-Path $env:CARGO_TARGET_DIR 'x86_64-linux-android/release/libqi_inspection_android.so'
        Copy-Item -LiteralPath $native -Destination (Join-Path $jni 'x86_64/libqi_inspection_android.so')
        [IO.File]::WriteAllText((Join-Path $stage 'local.properties'),('sdk.dir=' + $AndroidSdkRoot.Replace('\','/') + "`n"),[Text.UTF8Encoding]::new($false))
        Invoke-PlatformTool 'assemble-android' (Join-Path $stage 'gradlew.bat') @('-p',$stage,'--no-daemon',':app:assembleDebug')
        $apk = Join-Path $output 'qi-inspection-ci.apk'
        Copy-Item -LiteralPath (Join-Path $stage 'app/build/outputs/apk/debug/app-debug.apk') -Destination $apk
        $result.apk = Get-CIIdentity $apk
        Invoke-PlatformTool 'android-preflight' $python @('-B',(Join-Path $project 'verification/inspection-records/android-ui-smoke.py'),'--preflight','--apk',$apk,'--adb',$adb,'--aapt',$aapt,'--device',$DeviceSerial,'--requirements-version',([string]$RequirementsVersion),'--output',(Join-Path $output 'android-preflight'))
        $preflightPath = Join-Path $output 'android-preflight/result.json'
        $preflight = Get-Content -LiteralPath $preflightPath -Raw | ConvertFrom-Json
        Assert-CIAndroidEmulator $preflight $DeviceSerial $result.apk.sha256
        $result.android_preflight = Get-CIIdentity $preflightPath
        $result.ui_status = 'running'
        Invoke-PlatformTool 'android-smoke' $python @('-B',(Join-Path $project 'verification/inspection-records/android-ui-smoke.py'),'--apk',$apk,'--adb',$adb,'--aapt',$aapt,'--device',$DeviceSerial,'--requirements-version',([string]$RequirementsVersion),'--output',(Join-Path $output 'android-ui'))
        $smoke = Get-Content -LiteralPath (Join-Path $output 'android-ui/result.json') -Raw | ConvertFrom-Json
        if (-not $smoke.passed -or $smoke.ui_status -ne 'passed' -or @($smoke.stages).Count -ne 9 -or $smoke.apk_sha256 -ine $result.apk.sha256) { throw 'Android acceptance requires nine stages and the newly built APK identity' }
        if ($smoke.device_facts.fingerprint -cne $preflight.device_facts.fingerprint -or $smoke.device_facts.serial -cne $DeviceSerial) { throw 'Android target identity changed after preflight' }
        $result.passed_stages = 9
        $result.device = $smoke.device_facts
    }
    $result.ui_status='passed'
    $result.status='passed'
} catch {
    $exitCode = if ($_.Exception.Data.Contains('NativeExitCode')) { [int]$_.Exception.Data['NativeExitCode'] } else { 1 }
    $result.error=$_.Exception.Message
    if ($result.ui_status -eq 'running') { $result.ui_status='failed' }
    Write-Host $result.error
} finally {
    if ($before) {
        try {
            $after = Get-CISourceInventory $project $shared
            Write-CIJson (Join-Path $output 'source-after.json') $after
            if ($before.sha256 -cne $after.sha256) { throw 'Platform source inputs drifted during CI' }
        } catch { $exitCode=1;$result.status='failed';$result.source_error=$_.Exception.Message }
    }
    foreach ($name in $environmentBefore.Keys) { [Environment]::SetEnvironmentVariable($name,$environmentBefore[$name],'Process') }
    $result.exit_code=$exitCode
    $result.completed_utc=[DateTime]::UtcNow.ToString('o')
    Write-CIJson (Join-Path $output 'result.json') $result
    Pop-Location
}
exit $exitCode
