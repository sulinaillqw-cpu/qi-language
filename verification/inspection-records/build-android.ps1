param(
    [ValidateSet('arm64-v8a','x86_64')][string]$Abi = 'arm64-v8a',
    [Alias('Profile')][ValidateSet('debug','release')][string]$BuildProfile = 'release',
    [switch]$Assemble,
    [string]$BuildDirectory
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$project = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
$tools = Join-Path $project 'target\android-toolchain'
$ndkBin = Join-Path $tools 'android-ndk-r27d\toolchains\llvm\prebuilt\windows-x86_64\bin'
$target = if ($Abi -eq 'arm64-v8a') { 'aarch64-linux-android' } else { 'x86_64-linux-android' }
$rustArgs = if ($Abi -eq 'arm64-v8a') { '--target=aarch64-linux-android26' } else { '--target=x86_64-linux-android26' }
$key = $target.ToUpperInvariant().Replace('-','_')
$ccKey = $target.Replace('-','_')
if (!$BuildDirectory) { $BuildDirectory = Join-Path $project 'target\verification\inspection-p1-build' }
$env:CARGO_TARGET_DIR = [IO.Path]::GetFullPath($BuildDirectory)
[Environment]::SetEnvironmentVariable(('CARGO_TARGET_'+$key+'_LINKER'), (Join-Path $ndkBin 'clang.exe'), 'Process')
[Environment]::SetEnvironmentVariable(('CARGO_TARGET_'+$key+'_RUSTFLAGS'), "-C link-arg=$rustArgs -C link-arg=-Wl,-z,max-page-size=16384", 'Process')
[Environment]::SetEnvironmentVariable(('CC_'+$ccKey), (Join-Path $ndkBin 'clang.exe'), 'Process')
[Environment]::SetEnvironmentVariable(('CFLAGS_'+$ccKey), $rustArgs, 'Process')
[Environment]::SetEnvironmentVariable(('AR_'+$ccKey), (Join-Path $ndkBin 'llvm-ar.exe'), 'Process')
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
Push-Location $project
try {
    $buildArguments = @('build', '-p', 'qi_inspection_android', '--target', $target, '--locked')
    if ($BuildProfile -eq 'release') { $buildArguments += '--release' }
    & 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' @buildArguments
    $library = Join-Path $env:CARGO_TARGET_DIR "$target\$BuildProfile\libqi_inspection_android.so"
    $destination = Join-Path $project "platforms\inspection-android\app\src\main\jniLibs\$Abi"
    New-Item -ItemType Directory -Path $destination -Force | Out-Null
    Copy-Item -LiteralPath $library -Destination (Join-Path $destination 'libqi_inspection_android.so')
    & (Join-Path $ndkBin 'llvm-readelf.exe') -h -l $library
    if ($Assemble) {
        $env:JAVA_HOME = 'C:\Program Files (x86)\Android\openjdk\jdk-17.0.14'
        $env:GRADLE_USER_HOME = Join-Path $project 'target\gradle-home'
        & (Join-Path $tools 'gradle-8.11.1\bin\gradle.bat') -p (Join-Path $project 'platforms\inspection-android') --no-daemon :app:assembleDebug
    }
} finally {
    Pop-Location
}
