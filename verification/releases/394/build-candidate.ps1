#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Windows','Android')][string]$Platform,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$CargoPath,
    [string]$AndroidSdkRoot,
    [string]$AndroidNdkRoot,
    [string]$JavaHome,
    [int]$RequirementsVersion = 394,
    [string]$BuildCacheDirectory
)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$false
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$OutputEncoding=[Console]::OutputEncoding
$project=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
. (Join-Path $project 'scripts/ci-common.ps1')
$output=[IO.Path]::GetFullPath($OutputDirectory)
if(Test-Path -LiteralPath $output){throw 'Choose a new build output directory'}
[IO.Directory]::CreateDirectory($output)|Out-Null
$result=[ordered]@{requirements_version=$RequirementsVersion;platform=$Platform;status='failed';started_utc=[DateTime]::UtcNow.ToString('o');processes=[Collections.Generic.List[object]]::new()}
$saved=@{}
function Set-BuildEnvironment([string]$Name,[AllowNull()][object]$Value){
    if(-not $saved.ContainsKey($Name)){$saved[$Name]=[Environment]::GetEnvironmentVariable($Name,'Process')}
    [Environment]::SetEnvironmentVariable($Name,$Value,'Process')
}
function Run-BuildTool([string]$Name,[string]$Executable,[string[]]$Arguments){
    $p=Invoke-CINative $Executable $Arguments (Join-Path $output ($Name+'.log'))
    $result.processes.Add(($p|Select-Object * -ExcludeProperty lines))
    Assert-CINative $p $Name
}
$taskExit=0
Push-Location -LiteralPath $project
try{
    $cargo=(Get-Command $CargoPath -CommandType Application).Source
    Set-BuildEnvironment 'PATH' ((Split-Path $cargo -Parent)+';'+$env:PATH)
    if (-not $BuildCacheDirectory) { $BuildCacheDirectory = Join-Path $output 'build' }
    Set-BuildEnvironment 'CARGO_TARGET_DIR' ([IO.Path]::GetFullPath($BuildCacheDirectory))
    Set-BuildEnvironment 'RUSTFLAGS' $null
    Set-BuildEnvironment 'CARGO_ENCODED_RUSTFLAGS' $null
    Run-BuildTool 'cargo-version' $cargo @('--version')
    Run-BuildTool 'rustc-version' (Join-Path (Split-Path $cargo -Parent) 'rustc.exe') @('--version')
    if($Platform -eq 'Windows'){
        # Encoded flags have precedence, including over an inherited empty RUSTFLAGS.
        Set-BuildEnvironment 'CARGO_ENCODED_RUSTFLAGS' ('-C'+[char]31+'target-feature=+crt-static')
        Set-BuildEnvironment 'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS' '-C target-feature=+crt-static'
        Run-BuildTool 'build-windows' $cargo @('build','-p','qi_cli','-p','qi_inspection_desktop','--target','x86_64-pc-windows-msvc','--release','--locked')
        $bin=Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc/release'
        $result.artifacts=@(Get-CIIdentity (Join-Path $bin 'qi.exe');Get-CIIdentity (Join-Path $bin 'qi-inspection.exe'))
        $result.requested_crt_linkage='static'
        $result.crt_dependency_check='pending_import_inspection'
        $result.build_directory=$bin
    }else{
        foreach($v in @($AndroidSdkRoot,$AndroidNdkRoot,$JavaHome)){if([string]::IsNullOrWhiteSpace($v)){throw 'Explicit Android SDK, NDK and JavaHome are required'}}
        $ndk=Join-Path $AndroidNdkRoot 'toolchains/llvm/prebuilt/windows-x86_64/bin'
        Set-BuildEnvironment 'JAVA_HOME' $JavaHome
        Set-BuildEnvironment 'PATH' ((Join-Path $JavaHome 'bin')+';'+$env:PATH)
        $result.native=[Collections.Generic.List[object]]::new()
        foreach($item in @(@{target='aarch64-linux-android';abi='arm64-v8a'},@{target='x86_64-linux-android';abi='x86_64'})){
            $target=$item.target
            $upper=$target.ToUpperInvariant().Replace('-','_')
            $under=$target.Replace('-','_')
            $triple='--target='+$target+'26'
            Set-BuildEnvironment 'CARGO_ENCODED_RUSTFLAGS' (@('-C',('link-arg='+$triple),'-C','link-arg=-Wl,-z,max-page-size=16384') -join [char]31)
            Set-BuildEnvironment ('CARGO_TARGET_'+$upper+'_LINKER') (Join-Path $ndk 'clang.exe')
            Set-BuildEnvironment ('CARGO_TARGET_'+$upper+'_RUSTFLAGS') ('-C link-arg='+$triple+' -C link-arg=-Wl,-z,max-page-size=16384')
            Set-BuildEnvironment ('CC_'+$under) (Join-Path $ndk 'clang.exe')
            Set-BuildEnvironment ('CFLAGS_'+$under) $triple
            Set-BuildEnvironment ('AR_'+$under) (Join-Path $ndk 'llvm-ar.exe')
            Run-BuildTool ('build-'+$item.abi) $cargo @('build','-p','qi_inspection_android','--target',$target,'--release','--locked')
            $library=Join-Path $env:CARGO_TARGET_DIR ($target+'/release/libqi_inspection_android.so')
            Run-BuildTool ('elf-'+$item.abi) (Join-Path $ndk 'llvm-readelf.exe') @('-h','-l',$library)
            $result.native.Add([pscustomobject]@{abi=$item.abi;target=$target;library=(Get-CIIdentity $library)})
        }
        $stage=Join-Path $output 'android-project'
        $android=Join-Path $project 'platforms/inspection-android'
        [IO.Directory]::CreateDirectory($stage)|Out-Null
        foreach($name in @('build.gradle.kts','settings.gradle.kts','gradle.properties','gradlew','gradlew.bat','gradle')){Copy-Item -LiteralPath (Join-Path $android $name) -Destination $stage -Recurse}
        [IO.Directory]::CreateDirectory((Join-Path $stage 'app/src/main'))|Out-Null
        Copy-Item -LiteralPath (Join-Path $android 'app/build.gradle.kts') -Destination (Join-Path $stage 'app')
        foreach($item in Get-ChildItem -LiteralPath (Join-Path $android 'app/src/main')|Where-Object Name -ne 'jniLibs'){Copy-Item -LiteralPath $item.FullName -Destination (Join-Path $stage 'app/src/main') -Recurse}
        foreach($native in $result.native){
            $jni=Join-Path $stage ('app/src/main/jniLibs/'+$native.abi)
            [IO.Directory]::CreateDirectory($jni)|Out-Null
            Copy-Item -LiteralPath $native.library.path -Destination (Join-Path $jni 'libqi_inspection_android.so')
        }
        [IO.File]::WriteAllText((Join-Path $stage 'local.properties'),('sdk.dir='+$AndroidSdkRoot.Replace('\','/')+"`n"),[Text.UTF8Encoding]::new($false))
        Run-BuildTool 'assemble' (Join-Path $stage 'gradlew.bat') @('-p',$stage,'--no-daemon',':app:assembleDebug')
        $apk=Join-Path $output "qi-inspection-android-$RequirementsVersion.apk"
        Copy-Item -LiteralPath (Join-Path $stage 'app/build/outputs/apk/debug/app-debug.apk') -Destination $apk
        # Windows aapt cannot reliably open a non-ASCII APK path.
        $inspectDirectory=Join-Path ([IO.Path]::GetTempPath()) ('qi-apk-394-'+[guid]::NewGuid().ToString('N'))
        [IO.Directory]::CreateDirectory($inspectDirectory)|Out-Null
        $inspectApk=Join-Path $inspectDirectory 'candidate.apk'
        Copy-Item -LiteralPath $apk -Destination $inspectApk
        if((Get-FileHash -LiteralPath $apk).Hash -cne (Get-FileHash -LiteralPath $inspectApk).Hash){throw 'APK inspection copy changed'}
        $result.badging_input=Get-CIIdentity $inspectApk
        Run-BuildTool 'apk-badging' (Join-Path $AndroidSdkRoot 'build-tools/35.0.0/aapt.exe') @('dump','badging',$inspectApk)
        $result.apk=Get-CIIdentity $apk
        $result.signing='debug; not a production release signing identity'
        $result.physical_arm64_validation='deferred_by_user'
    }
    $result.status='passed'
}catch{
    $taskExit=if($_.Exception.Data.Contains('NativeExitCode')){[int]$_.Exception.Data['NativeExitCode']}else{1}
    $result.error=$_.Exception.Message
    Write-Host $result.error
}finally{
    foreach($name in $saved.Keys){[Environment]::SetEnvironmentVariable($name,$saved[$name],'Process')}
    $result.exit_code=$taskExit
    $result.completed_utc=[DateTime]::UtcNow.ToString('o')
    Write-CIJson (Join-Path $output 'result.json') $result
    Pop-Location
}
exit $taskExit
