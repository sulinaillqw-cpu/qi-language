#Requires -Version 7.0
[CmdletBinding()]
param([string]$OutputDirectory = '')
$ErrorActionPreference='Stop'
$project=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
if(-not $OutputDirectory){$OutputDirectory=Join-Path $project ('target/verification/ci-391-self-test-'+[guid]::NewGuid().ToString('N'))}
if(Test-Path -LiteralPath $OutputDirectory){throw 'Choose a new self-test directory'}
[IO.Directory]::CreateDirectory($OutputDirectory)|Out-Null
. (Join-Path $project 'scripts/ci-common.ps1')
$contract=Get-Content -LiteralPath (Join-Path $project 'scripts/ci-contract.json') -Raw|ConvertFrom-Json
$checks=[Collections.Generic.List[object]]::new()
function Expect-Rejection([string]$Name,[scriptblock]$Action){
    $rejected=$false
    try{&$Action|Out-Null}catch{$rejected=$true}
    if(-not $rejected){throw "Self-test failed to reject $Name"}
    $checks.Add(@{name=$Name;passed=$true})
}
function New-FakeLines($Package){
    $lines=[Collections.Generic.List[string]]::new()
    foreach($target in $Package.targets){
        if($target.name -eq 'lib'){$header='Running unittests src\lib.rs (fixture.exe)'}
        elseif($target.name -eq 'bin'){$header='Running unittests src\main.rs (fixture.exe)'}
        elseif($target.name -eq 'doc'){$header='Doc-tests '+$Package.name}
        else{$header='Running tests\'+$target.name.Substring(5)+'.rs (fixture.exe)'}
        $lines.Add($header)
        $ignored=@($Package.ignored|Where-Object target -eq $target.name)
        foreach($entry in $ignored){$lines.Add('test '+$entry.name+' ... ignored, '+$entry.reason)}
        $lines.Add(('test result: ok. {0} passed; 0 failed; {1} ignored; 0 measured; 0 filtered out; finished in 0.00s' -f $target.minimum_passed,$ignored.Count))
    }
    $lines.ToArray()
}
foreach($package in $contract.packages){
    $actual=Read-CITestOutput (New-FakeLines $package) $package.name $package
    $checks.Add(@{name=('all-target-summary-'+$package.name);passed=$true;synthetic_passed=$actual.passed})
}
$sample=($contract.packages|Where-Object name -eq 'qi_frontend')
$valid=New-FakeLines $sample
Expect-Rejection 'zero-tests' {Read-CITestOutput @('Running tests\regressions.rs (fixture.exe)','test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s') $sample.name $sample}
Expect-Rejection 'missing-summary' {Read-CITestOutput @('Running tests\regressions.rs (fixture.exe)') $sample.name $sample}
Expect-Rejection 'duplicate-summary' {Read-CITestOutput @($valid+$valid) $sample.name $sample}
Expect-Rejection 'filtered-tests' {Read-CITestOutput ($valid -replace '0 filtered out','1 filtered out') $sample.name $sample}
Expect-Rejection 'failed-target' {Read-CITestOutput ($valid -replace 'test result: ok\.','test result: FAILED.') $sample.name $sample}
Expect-Rejection 'unreviewed-ignored-test' {Read-CITestOutput ($valid -replace '0 ignored','1 ignored') $sample.name $sample}
$failure=[pscustomobject]@{exit_code=37}
try{Assert-CINative $failure 'synthetic-native';throw 'Expected native failure'}catch{if($_.Exception.Data['NativeExitCode'] -ne 37){throw}}
$checks.Add(@{name='native-exit-37-preserved';passed=$true})
$emulator=[pscustomobject]@{status='preflight_passed';preflight_passed=$true;ui_status='not_run';apk_sha256='abc';device_facts=[pscustomobject]@{serial='emulator-5580';physical=$false;api=35;abis=@('x86_64');properties=[pscustomobject]@{'ro.kernel.qemu'='1';'ro.boot.qemu'=''}}}
Assert-CIAndroidEmulator $emulator 'emulator-5580' 'abc'
$checks.Add(@{name='observed-api35-x86-emulator-accepted';passed=$true})
Expect-Rejection 'physical-android-target' {$emulator.device_facts.physical=$true;Assert-CIAndroidEmulator $emulator 'emulator-5580' 'abc'}
$emulator.device_facts.physical=$false
Expect-Rejection 'missing-qemu-flag' {$emulator.device_facts.properties.'ro.kernel.qemu'='0';Assert-CIAndroidEmulator $emulator 'emulator-5580' 'abc'}
$emulator.device_facts.properties.'ro.kernel.qemu'='1'
Expect-Rejection 'non-emulator-adb-serial' {Assert-CIAndroidEmulator $emulator 'USB-physical-device' 'abc'}
Expect-Rejection 'different-emulator-serial' {Assert-CIAndroidEmulator $emulator 'emulator-5582' 'abc'}
Expect-Rejection 'wrong-android-abi' {$emulator.device_facts.abis=@('arm64-v8a');Assert-CIAndroidEmulator $emulator 'emulator-5580' 'abc'}
$emulator.device_facts.abis=@('x86_64')
Expect-Rejection 'wrong-preflight-apk' {Assert-CIAndroidEmulator $emulator 'emulator-5580' 'def'}

# Exercise the actual entry in an isolated source layout with explicit native stubs.
$fixture=Join-Path $OutputDirectory 'fixture'
$qi=Join-Path $fixture 'qi'
$shared=Join-Path $fixture 'lianyi编程语言'
foreach($directory in @('scripts','verification/compatibility','verification/artifact-v10','.github/workflows','apps/inspection-records','libraries/qi_std','verification/inspection-records/fixtures','verification/inspection-records/windows-acceptance','platforms/inspection-android/app/src/main/java','platforms/inspection-android/app/src/androidTest','platforms/inspection-android/gradle')+@($contract.packages|ForEach-Object{'crates/'+$_.name})){
    [IO.Directory]::CreateDirectory((Join-Path $qi $directory))|Out-Null
}
[IO.Directory]::CreateDirectory((Join-Path $shared 'crates'))|Out-Null
foreach($root in @($qi,$shared)){foreach($file in @('Cargo.toml','Cargo.lock')){[IO.File]::WriteAllText((Join-Path $root $file),'synthetic fixture')}}
[IO.File]::WriteAllText((Join-Path $qi '.gitattributes'),'synthetic fixture')
foreach($relative in @('verification/inspection-records/windows-check-388.ps1','verification/inspection-records/windows-rules-check.ps1','verification/inspection-records/android-ui-smoke.py','platforms/inspection-android/build.gradle.kts','platforms/inspection-android/settings.gradle.kts','platforms/inspection-android/gradle.properties','platforms/inspection-android/gradlew','platforms/inspection-android/gradlew.bat','platforms/inspection-android/app/build.gradle.kts','platforms/inspection-android/app/src/main/AndroidManifest.xml')){
    [IO.File]::WriteAllText((Join-Path $qi $relative),'synthetic fixture')
}
foreach($file in @('ci.ps1','ci-common.ps1','ci-contract.json')){Copy-Item -LiteralPath (Join-Path $project ('scripts/'+$file)) -Destination (Join-Path $qi 'scripts')}
$stubScript=Join-Path $fixture 'native-stub.ps1'
@'
$NativeArguments=$args
if($NativeArguments[0] -eq '--version'){'synthetic-tool 1.0';exit 0}
if($NativeArguments[0] -eq '-B'){
    $outputIndex=[array]::IndexOf($NativeArguments,'--output')
    [IO.File]::WriteAllText($NativeArguments[$outputIndex+1],'{"status":"passed","scope":"synthetic gate control"}')
    exit 0
}
if($env:QI_CI_STUB_MODE -eq 'native-failure'){exit 37}
$package=$NativeArguments[2]
Get-Content -LiteralPath (Join-Path $env:QI_CI_STUB_REPORTS ($package+'.txt'))
if($env:QI_CI_STUB_MODE -eq 'drift'){[IO.File]::AppendAllText($env:QI_CI_STUB_SOURCE,'drift')}
exit 0
'@|Set-Content -LiteralPath $stubScript -Encoding utf8
$pwsh=Join-Path $PSHOME 'pwsh.exe'
$stubCmd=Join-Path $fixture 'native-stub.cmd'
('@echo off'+"`r`n"+'"'+$pwsh+'" -NoProfile -File "%~dp0native-stub.ps1" %*'+"`r`n"+'exit /b %errorlevel%'+"`r`n")|Set-Content -LiteralPath $stubCmd -Encoding ascii
$reports=Join-Path $fixture 'reports'
[IO.Directory]::CreateDirectory($reports)|Out-Null
foreach($package in $contract.packages){[IO.File]::WriteAllLines((Join-Path $reports ($package.name+'.txt')),(New-FakeLines $package))}
$oldMode=$env:QI_CI_STUB_MODE
$oldReports=$env:QI_CI_STUB_REPORTS
$oldSource=$env:QI_CI_STUB_SOURCE
try{
    $env:QI_CI_STUB_REPORTS=$reports
    $env:QI_CI_STUB_SOURCE=Join-Path $qi 'Cargo.toml'
    foreach($mode in @('success','native-failure','drift')){
        $env:QI_CI_STUB_MODE=$mode
        $run=Join-Path $OutputDirectory $mode
        $process=Invoke-CINative $pwsh @('-NoProfile','-File',(Join-Path $qi 'scripts/ci.ps1'),'-CargoPath',$stubCmd,'-RustcPath',$stubCmd,'-PythonPath',$stubCmd,'-OutputDirectory',$run) (Join-Path $OutputDirectory ($mode+'.log'))
        $result=Get-Content -LiteralPath (Join-Path $run 'result.json') -Raw|ConvertFrom-Json
        $expectedExit=if($mode -eq 'success'){0}elseif($mode -eq 'native-failure'){37}else{1}
        if($process.exit_code -ne $expectedExit -or $result.exit_code -ne $expectedExit){throw "Wrong exit propagation for $mode"}
        if($mode -eq 'success' -and ($result.status -ne 'passed' -or $result.passed -ne $contract.minimum_total_passed)){throw 'Synthetic complete entry did not enforce the contract'}
        if($mode -eq 'drift' -and -not $result.source_error){throw 'Source drift was not reported'}
        $checks.Add(@{name=('entry-'+$mode);passed=$true;expected_exit=$expectedExit})
    }
}finally{
    $env:QI_CI_STUB_MODE=$oldMode;$env:QI_CI_STUB_REPORTS=$oldReports;$env:QI_CI_STUB_SOURCE=$oldSource
}
Write-CIJson (Join-Path $OutputDirectory 'result.json') ([ordered]@{status='passed';scope='Synthetic CI control verification only';passed=$checks.Count;failed=0;checks=$checks.ToArray();fixture_retained=$true})
Write-Host ('CI control checks passed '+$checks.Count)
exit 0
