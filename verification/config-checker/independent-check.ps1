[CmdletBinding()]
param(
    [string]$EnvironmentLabel,
    [ValidateSet('local-rehearsal','independent-machine')][string]$RunKind='local-rehearsal',
    [string]$PackageRoot,
    [string]$PackageZipPath,
    [string]$ExpectedZipSha256,
    [string]$EvidenceRoot,
    [switch]$FunctionsOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'

function Write-IndependentUtf8([string]$Path,[string]$Text) {
    [IO.File]::WriteAllText($Path,$Text,(New-Object Text.UTF8Encoding($false)))
}
function Write-IndependentJson([string]$Path,$Value) {
    Write-IndependentUtf8 $Path (($Value | ConvertTo-Json -Depth 14)+"`n")
}
function Get-IndependentSha256([string]$Path) { return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
function Get-IndependentPayloadPaths {
    return @('qi-config-check.exe','independent-check.ps1','INDEPENDENT_ACCEPTANCE.md','BUILD_INFO.json',
        'fixtures/rules.qrules','fixtures/good.qcfg','fixtures/bad-values.qcfg','fixtures/missing.qcfg',
        'fixtures/bad-utf8.qcfg','fixtures/truncated-utf8.qcfg',
        'goldens/original-three.expected.jsonl','goldens/good.expected.jsonl','goldens/utf8-continue.expected.jsonl')
}
function ConvertTo-IndependentWindowsArgument([string]$Value) {
    # CreateProcessW/CRT quoting, including empty args, embedded quotes and a
    # trailing backslash. ProcessStartInfo.Arguments is used on .NET Framework.
    $builder=New-Object Text.StringBuilder
    [void]$builder.Append('"'); $slashes=0
    foreach($character in $Value.ToCharArray()) {
        if($character -eq '\') { $slashes++; continue }
        if($character -eq '"') {
            if($slashes) { [void]$builder.Append(('\' * (2*$slashes))) }
            [void]$builder.Append('\"'); $slashes=0; continue
        }
        if($slashes) { [void]$builder.Append(('\' * $slashes)); $slashes=0 }
        [void]$builder.Append($character)
    }
    if($slashes) { [void]$builder.Append(('\' * (2*$slashes))) }
    [void]$builder.Append('"'); return $builder.ToString()
}
function Get-IndependentHost {
    $native=$env:PROCESSOR_ARCHITECTURE
    if(-not [string]::IsNullOrWhiteSpace($env:PROCESSOR_ARCHITEW6432)) { $native=$env:PROCESSOR_ARCHITEW6432 }
    $osCaption=$null; $osBuild=$null; $osQueryError=$null
    try { $os=Get-CimInstance -ClassName Win32_OperatingSystem -ErrorAction Stop; $osCaption=$os.Caption; $osBuild=$os.BuildNumber }
    catch { $osQueryError=$_.Exception.Message }
    return [pscustomobject][ordered]@{ machine_name=[Environment]::MachineName; platform=[Environment]::OSVersion.Platform.ToString();
        os_version_api=[Environment]::OSVersion.VersionString; os_caption=$osCaption; os_build=$osBuild; os_query_error=$osQueryError;
        native_architecture=$native; is_64_bit_os=[Environment]::Is64BitOperatingSystem; process_bits=([IntPtr]::Size*8);
        powershell_version=$PSVersionTable.PSVersion.ToString(); clr_version=[Environment]::Version.ToString() }
}
function Get-IndependentPe([string]$Path) {
    $length=(Get-Item -LiteralPath $Path).Length
    if($length -lt 128 -or $length -gt 67108864) { throw 'PE size is outside the inspector limit' }
    [byte[]]$bytes=[IO.File]::ReadAllBytes($Path)
    function Read-U16([long]$Offset) { if($Offset -lt 0 -or $Offset+2 -gt $bytes.Length) { throw 'Truncated PE field' }; return [BitConverter]::ToUInt16($bytes,[int]$Offset) }
    function Read-U32([long]$Offset) { if($Offset -lt 0 -or $Offset+4 -gt $bytes.Length) { throw 'Truncated PE field' }; return [BitConverter]::ToUInt32($bytes,[int]$Offset) }
    if((Read-U16 0) -ne 0x5a4d) { throw 'Not an MZ executable' }
    $pe=[long](Read-U32 60)
    if((Read-U32 $pe) -ne 0x4550) { throw 'Not a PE executable' }
    $machine=Read-U16 ($pe+4); $sectionCount=Read-U16 ($pe+6); $optionalSize=Read-U16 ($pe+20); $optional=$pe+24
    $magic=Read-U16 $optional
    if($magic -eq 0x20b) { $directory=$optional+112; $number=Read-U32 ($optional+108); $imageBase=[BitConverter]::ToUInt64($bytes,[int]($optional+24)); $bits=64 }
    elseif($magic -eq 0x10b) { $directory=$optional+96; $number=Read-U32 ($optional+92); $imageBase=[uint64](Read-U32 ($optional+28)); $bits=32 }
    else { throw 'Unsupported PE optional header' }
    if($sectionCount -lt 1 -or $sectionCount -gt 96 -or $optional+$optionalSize+40*$sectionCount -gt $bytes.Length) { throw 'Invalid PE section table' }
    $sections=@()
    for($index=0; $index -lt $sectionCount; $index++) {
        $offset=$optional+$optionalSize+40*$index
        $sections+=@([pscustomobject]@{virtual_size=(Read-U32 ($offset+8));rva=(Read-U32 ($offset+12));raw_size=(Read-U32 ($offset+16));raw=(Read-U32 ($offset+20))})
    }
    $headers=Read-U32 ($optional+60)
    function Convert-Rva([uint64]$Rva) {
        if($Rva -lt $headers -and $Rva -lt $bytes.Length) { return [long]$Rva }
        foreach($section in $sections) {
            $span=[Math]::Max([long]$section.virtual_size,[long]$section.raw_size)
            if($Rva -ge [uint64]$section.rva -and $Rva -lt ([uint64]$section.rva+[uint64]$span)) {
                $result=[uint64]$section.raw+($Rva-[uint64]$section.rva)
                if($result -ge [uint64]$bytes.Length) { throw 'PE RVA points outside the file' }; return [long]$result
            }
        }
        throw 'PE RVA has no section'
    }
    function Read-PeString([uint64]$Rva) {
        $offset=Convert-Rva $Rva; $end=$offset
        while($end -lt $bytes.Length -and $end-$offset -lt 1024 -and $bytes[$end] -ne 0) { $end++ }
        if($end -ge $bytes.Length -or $end-$offset -ge 1024) { throw 'Invalid PE import name' }
        $name=[Text.Encoding]::ASCII.GetString($bytes,[int]$offset,[int]($end-$offset))
        if($name -notmatch '^[A-Za-z0-9_.-]+\.dll$') { throw 'Unexpected PE DLL import name' }; return $name
    }
    $imports=@(); $delay=@()
    foreach($kind in @(1,13)) {
        if($number -le $kind -or $directory+8*$kind+8 -gt $optional+$optionalSize) { continue }
        $rva=Read-U32 ($directory+8*$kind); $size=Read-U32 ($directory+8*$kind+4)
        if($rva -eq 0 -or $size -eq 0) { continue }
        $table=Convert-Rva $rva; $stride=20; if($kind -eq 13) { $stride=32 }
        $terminated=$false
        for($index=0; $index -lt 512 -and ($index+1)*$stride -le $size; $index++) {
            $descriptor=$table+$index*$stride
            if($descriptor+$stride -gt $bytes.Length) { throw 'Truncated PE import table' }
            $allZero=$true
            for($field=0; $field -lt $stride; $field+=4) { if((Read-U32 ($descriptor+$field)) -ne 0) { $allZero=$false } }
            if($allZero) { $terminated=$true; break }
            if($kind -eq 1) { $imports+=@(Read-PeString (Read-U32 ($descriptor+12))) }
            else {
                $flags=Read-U32 $descriptor; $name=[uint64](Read-U32 ($descriptor+4))
                if(($flags -band 1) -eq 0) { if($name -lt $imageBase) { throw 'Invalid delay import VA' }; $name-=$imageBase }
                $delay+=@(Read-PeString $name)
            }
        }
        if(-not $terminated) { throw 'PE import table did not terminate within its finite limit' }
    }
    $architecture='unsupported'; if($machine -eq 0x8664) { $architecture='AMD64' } elseif($machine -eq 0xaa64) { $architecture='ARM64' } elseif($machine -eq 0x14c) { $architecture='I386' }
    return [pscustomobject][ordered]@{machine=('0x{0:X4}' -f $machine);architecture=$architecture;bits=$bits;
        imports=@($imports | Sort-Object -Unique);delay_imports=@($delay | Sort-Object -Unique);
        method='PE import and delay-import tables; direct names, not a transitive dependency proof'}
}
function Get-IndependentFileIdentity([string]$Path) {
    if(-not ('QiIndependent329.Native' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
namespace QiIndependent329 {
  public static class Native {
    [StructLayout(LayoutKind.Sequential)] struct Time { public uint Low, High; }
    [StructLayout(LayoutKind.Sequential)] struct Info {
      public uint Attributes; public Time Creation, Access, Write;
      public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }
    [DllImport("kernel32.dll", SetLastError=true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool GetFileInformationByHandle(SafeFileHandle file, out Info info);
    public static string Identity(string path) {
      using (FileStream file = new FileStream(path, FileMode.Open, FileAccess.Read,
          FileShare.ReadWrite | FileShare.Delete)) {
        Info info;
        if (!GetFileInformationByHandle(file.SafeFileHandle, out info))
          throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return String.Format("{0:X8}:{1:X8}{2:X8}", info.Volume, info.IndexHigh, info.IndexLow);
      }
    }
  }
}
'@
    }
    return [QiIndependent329.Native]::Identity($Path)
}
function Assert-IndependentBytes([byte[]]$Actual,[byte[]]$Expected,[string]$Label) {
    if($Actual.Length -ne $Expected.Length) { throw "$Label byte length mismatch ($($Actual.Length) vs $($Expected.Length))" }
    for($index=0; $index -lt $Actual.Length; $index++) { if($Actual[$index] -ne $Expected[$index]) { throw "$Label differs at byte $index" } }
}
function Assert-IndependentJsonl([string]$Path) {
    [byte[]]$raw=[IO.File]::ReadAllBytes($Path)
    if($raw.Length -eq 0 -or $raw[-1] -ne 10 -or ($raw.Length -ge 3 -and $raw[0] -eq 239 -and $raw[1] -eq 187 -and $raw[2] -eq 191)) { throw 'Report must be nonempty UTF-8 without BOM and end in LF' }
    $strict=New-Object Text.UTF8Encoding($false,$true); $text=$strict.GetString($raw)
    if($text.Contains("`r") -or $text.Contains("`n`n")) { throw 'Report contains CR or an empty record' }
    $records=@($text.TrimEnd([char]10).Split([char]10) | ForEach-Object { $_ | ConvertFrom-Json })
    $summary=$records[-1]
    if($records[0].record -ne 'header' -or $summary.record -ne 'summary' -or
        $summary.files_processed -ne $summary.files_passed+$summary.files_failed -or
        $summary.files_requested -ne $summary.files_processed+$summary.files_unreadable+$summary.files_not_checked) { throw 'Report structure/count invariant failed' }
    return $records.Count
}
function Assert-IndependentManifest([string]$Root) {
    $manifestPath=Join-Path $Root 'SHA256SUMS.json'
    foreach($path in @($Root,$manifestPath,(Join-Path $Root 'fixtures'),(Join-Path $Root 'goldens'))) {
        if(((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Package metadata/directories cannot be reparse points' }
    }
    $manifest=[IO.File]::ReadAllText($manifestPath) | ConvertFrom-Json
    if($manifest.schema -ne 'qi-config-checker-payload-sha256-329') { throw 'Unexpected manifest schema' }
    $expected=@(Get-IndependentPayloadPaths); $seen=@{}
    foreach($entry in @($manifest.files)) {
        $relative=[string]$entry.path
        if($relative -notin $expected -or $seen.ContainsKey($relative)) { throw "Unexpected/duplicate manifest path: $relative" }
        $seen[$relative]=$true
        $path=[IO.Path]::GetFullPath((Join-Path $Root $relative))
        if(-not $path.StartsWith($Root.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)) { throw 'Manifest escaped package root' }
        $item=Get-Item -LiteralPath $path
        if($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Payload must contain regular files' }
        if($item.Length -ne [long]$entry.length -or (Get-IndependentSha256 $path) -ne ([string]$entry.sha256).ToLowerInvariant()) { throw "Manifest mismatch: $relative" }
    }
    if($seen.Count -ne $expected.Count) { throw 'Manifest is incomplete' }
    $actual=@()
    foreach($item in Get-ChildItem -LiteralPath $Root -Force) {
        if($item.PSIsContainer) {
            if($item.Name -notin @('fixtures','goldens')) { throw 'Unexpected package directory' }
            foreach($child in Get-ChildItem -LiteralPath $item.FullName -Force) {
                if($child.PSIsContainer -or ($child.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Only regular flat fixture/golden files are allowed' }
                $actual+=@($item.Name+'/'+$child.Name)
            }
        } else { $actual+=@($item.Name) }
    }
    $allowed=@($expected)+@('SHA256SUMS.json')
    foreach($path in $actual) { if($path -notin $allowed) { throw "Unexpected file in package: $path" } }
    return $expected.Count
}
function Assert-IndependentZipPayload([string]$ZipPath,[string]$Root) {
    # The trusted ZIP hash must bind the directory actually executed, including
    # its manifest. A self-consistent edited directory is not sufficient.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive=[IO.Compression.ZipFile]::OpenRead($ZipPath)
    try {
        $expected=@(Get-IndependentPayloadPaths)+@('SHA256SUMS.json'); $seen=@{}
        if($archive.Entries.Count -ne $expected.Count) { throw 'Trusted ZIP entry count mismatch' }
        foreach($entry in $archive.Entries) {
            $relative=$entry.FullName.Replace('\','/')
            if($relative -notin $expected -or $seen.ContainsKey($relative)) { throw 'Unexpected/duplicate trusted ZIP entry' }
            $seen[$relative]=$true; $path=Join-Path $Root $relative
            if((Get-Item -LiteralPath $path).Length -ne $entry.Length) { throw "Extracted file length differs from trusted ZIP: $relative" }
            $stream=$null; $algorithm=$null
            try {
                $stream=$entry.Open(); $algorithm=[Security.Cryptography.SHA256]::Create()
                $sha=[BitConverter]::ToString($algorithm.ComputeHash($stream)).Replace('-','').ToLowerInvariant()
            } finally {
                if($null -ne $stream) { $stream.Dispose() }; if($null -ne $algorithm) { $algorithm.Dispose() }
            }
            if((Get-IndependentSha256 $path) -ne $sha) { throw "Extracted file differs from trusted ZIP: $relative" }
        }
        return $seen.Count
    } finally { $archive.Dispose() }
}
function Invoke-IndependentProcess([string]$Executable,[string[]]$Arguments,[string]$WorkingDirectory,[string]$LogRoot,[string]$Name) {
    $stdout=Join-Path $LogRoot ($Name+'.stdout.bin'); $stderr=Join-Path $LogRoot ($Name+'.stderr.bin')
    $info=New-Object Diagnostics.ProcessStartInfo
    $info.FileName=$Executable; $info.Arguments=(@($Arguments | ForEach-Object { ConvertTo-IndependentWindowsArgument $_ }) -join ' ')
    $info.WorkingDirectory=$WorkingDirectory; $info.UseShellExecute=$false; $info.CreateNoWindow=$true
    $info.WindowStyle=[Diagnostics.ProcessWindowStyle]::Hidden; $info.RedirectStandardOutput=$true; $info.RedirectStandardError=$true
    $process=New-Object Diagnostics.Process; $process.StartInfo=$info
    $watch=[Diagnostics.Stopwatch]::StartNew(); $started=$false; $timedOut=$false; $exitCode=$null; $errorText=$null
    $modules=@(); $moduleError=$null; $outFile=$null; $errFile=$null; $outTask=$null; $errTask=$null
    try {
        $outFile=New-Object IO.FileStream($stdout,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
        $errFile=New-Object IO.FileStream($stderr,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
        $started=$process.Start()
        if(-not $started) { throw 'CreateProcess did not start the executable' }
        $outTask=$process.StandardOutput.BaseStream.CopyToAsync($outFile)
        $errTask=$process.StandardError.BaseStream.CopyToAsync($errFile)
        try { $modules=@($process.Modules | ForEach-Object { [pscustomobject]@{name=$_.ModuleName;path=$_.FileName} }) }
        catch { $moduleError=$_.Exception.Message }
        if(-not $process.WaitForExit(120000)) { $timedOut=$true; $process.Kill(); [void]$process.WaitForExit(10000) }
        if($process.HasExited) { $exitCode=$process.ExitCode }
        if(-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($outTask,$errTask),10000)) { throw 'Raw stream drain timed out' }
    } catch { $errorText=$_.Exception.Message }
    finally {
        if($started -and -not $process.HasExited) { try { $process.Kill(); [void]$process.WaitForExit(5000) } catch {} }
        if($null -ne $outFile) { $outFile.Dispose() }; if($null -ne $errFile) { $errFile.Dispose() }
        $watch.Stop(); $process.Dispose()
    }
    $hex=$null; if($null -ne $exitCode) { $hex=('0x{0:X8}' -f [uint32]([long]$exitCode -band 4294967295L)) }
    $result=[pscustomobject][ordered]@{argv=$Arguments;working_directory=$WorkingDirectory;started=$started;exit_code=$exitCode;exit_code_hex=$hex;
        elapsed_seconds=$watch.Elapsed.TotalSeconds;timed_out=$timedOut;process_error=$errorText;stdout_file=$stdout;stderr_file=$stderr;
        stdout_sha256=(Get-IndependentSha256 $stdout);stderr_sha256=(Get-IndependentSha256 $stderr);observed_modules=$modules;module_observation_error=$moduleError;
        module_observation='single actual process sample; may be incomplete or unavailable after fast exit'}
    Write-IndependentJson (Join-Path $LogRoot ($Name+'.process.json')) $result
    if($timedOut -or $null -ne $errorText) { throw "Process failed; retained $Name.process.json and raw streams" }
    return $result
}
function New-IndependentCase([string]$Root,[string]$Name,[string]$Payload) {
    $path=Join-Path $Root $Name; [void][IO.Directory]::CreateDirectory($path)
    $data=Join-Path $path 'data 中文 space'; [void][IO.Directory]::CreateDirectory($data)
    foreach($name in @('rules.qrules','good.qcfg','bad-values.qcfg','missing.qcfg','bad-utf8.qcfg','truncated-utf8.qcfg')) {
        Copy-Item -LiteralPath (Join-Path $Payload ('fixtures/'+$name)) -Destination (Join-Path $data $name)
    }
    $baseline=@{}
    foreach($file in Get-ChildItem -LiteralPath $data -File) { $baseline[$file.Name]=[pscustomobject]@{sha256=(Get-IndependentSha256 $file.FullName);identity=(Get-IndependentFileIdentity $file.FullName)} }
    return [pscustomobject]@{path=$path;data=$data;baseline=$baseline}
}
function Assert-IndependentInputs($Case) {
    foreach($name in $Case.baseline.Keys) {
        $path=Join-Path $Case.data $name
        if((Get-IndependentSha256 $path) -ne $Case.baseline[$name].sha256 -or (Get-IndependentFileIdentity $path) -ne $Case.baseline[$name].identity) { throw "Synthetic original changed: $name" }
    }
}
function Invoke-IndependentCli($Case,[string]$Executable,[string[]]$Inputs,[string]$Report,[string]$Name,[int]$Exit,[string]$Out,[string]$Err,[string]$Golden) {
    $arguments=@('--app-base',$Case.data,'--allow-read-file','rules.qrules')
    foreach($inputName in $Inputs) { $arguments+=@('--allow-read-file',$inputName) }
    $arguments+=@('--allow-new-utf8',$Report,'--','--rules','rules.qrules','--report-new',$Report)+$Inputs
    $process=Invoke-IndependentProcess $Executable $arguments $Case.data $Case.path $Name
    if($process.exit_code -ne $Exit) { throw "Unexpected OS exit code: $($process.exit_code); expected $Exit" }
    Assert-IndependentBytes ([IO.File]::ReadAllBytes($process.stdout_file)) ([Text.Encoding]::UTF8.GetBytes($Out)) 'stdout'
    Assert-IndependentBytes ([IO.File]::ReadAllBytes($process.stderr_file)) ([Text.Encoding]::UTF8.GetBytes($Err)) 'stderr'
    $reportPath=Join-Path $Case.data $Report; $reportHash=$null; $reportIdentity=$null; $records=$null
    if(-not [string]::IsNullOrWhiteSpace($Golden)) {
        Assert-IndependentBytes ([IO.File]::ReadAllBytes($reportPath)) ([IO.File]::ReadAllBytes($Golden)) 'report'
        $records=Assert-IndependentJsonl $reportPath; $reportHash=Get-IndependentSha256 $reportPath; $reportIdentity=Get-IndependentFileIdentity $reportPath
    }
    Assert-IndependentInputs $Case
    return [pscustomobject]@{process=$process;report=$reportPath;report_sha256=$reportHash;report_identity=$reportIdentity;records=$records}
}

if($FunctionsOnly) { return }
if([string]::IsNullOrWhiteSpace($PackageRoot)) { $PackageRoot=$PSScriptRoot }
if([string]::IsNullOrWhiteSpace($PackageRoot)) { throw 'PackageRoot could not be resolved from the script path' }
$package=[IO.Path]::GetFullPath($PackageRoot).TrimEnd('\')
if([string]::IsNullOrWhiteSpace($EvidenceRoot)) {
    $stamp=[DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss-fff')
    $EvidenceRoot=Join-Path (Split-Path $package -Parent) ('config-checker-329-evidence-'+$stamp+'-'+$PID)
}
$evidence=[IO.Path]::GetFullPath($EvidenceRoot)
if($package.StartsWith('\\') -or $evidence.StartsWith('\\')) { throw 'UNC/device package or evidence paths are not supported; no remote directory is created' }
if($evidence.StartsWith($package.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase) -or $evidence -eq $package) { throw 'EvidenceRoot must be outside the sealed package' }
if(Test-Path -LiteralPath $evidence) { throw 'EvidenceRoot must be a fresh directory; previous evidence is preserved' }
[void][IO.Directory]::CreateDirectory($evidence)
$hostRecord=Get-IndependentHost
$cases=@(); $overall='failed'; $failure=$null; $manifestCount=0; $zipPayloadCount=0; $pe=$null; $build=$null
try {
    if([string]::IsNullOrWhiteSpace($EnvironmentLabel)) { throw 'EnvironmentLabel is required' }
    if($hostRecord.platform -ne 'Win32NT' -or $hostRecord.native_architecture -ne 'AMD64') { throw 'Unsupported platform: this package is tested for native Windows AMD64 only; no dependencies will be downloaded' }
    $drive=New-Object IO.DriveInfo([IO.Path]::GetPathRoot($evidence))
    if($drive.DriveFormat -ne 'NTFS') { throw 'Evidence base must be on local NTFS; no platform fallback is performed' }
    if([string]::IsNullOrWhiteSpace($PackageZipPath) -or $ExpectedZipSha256 -notmatch '^[a-fA-F0-9]{64}$') { throw 'PackageZipPath and trusted ExpectedZipSha256 are required' }
    $zip=(Resolve-Path -LiteralPath $PackageZipPath).Path
    if((Get-IndependentSha256 $zip) -ne $ExpectedZipSha256.ToLowerInvariant()) { throw 'ZIP SHA256 mismatch' }
    $manifestCount=Assert-IndependentManifest $package
    $zipPayloadCount=Assert-IndependentZipPayload $zip $package
    $build=[IO.File]::ReadAllText((Join-Path $package 'BUILD_INFO.json')) | ConvertFrom-Json
    if($build.schema -ne 'qi-config-checker-independent-package-329' -or $build.confirmed_requirements -ne 329) { throw 'Package is not bound to the 329 build' }
    if($RunKind -eq 'independent-machine' -and $build.builder.machine_name -eq $hostRecord.machine_name) { throw 'Builder machine name matches this machine: use local-rehearsal; this is not independent-machine evidence' }
    $executable=Join-Path $package 'qi-config-check.exe'; $pe=Get-IndependentPe $executable
    if($pe.architecture -ne 'AMD64' -or (Get-IndependentSha256 $executable) -ne $build.exe_sha256) { throw 'Executable architecture/build identity mismatch' }
    $report='验收 报告.jsonl'
    $definitions=@(
        @{name='01 三文件 golden';inputs=@('good.qcfg','bad-values.qcfg','missing.qcfg');exit=1;status='failed';golden='original-three.expected.jsonl'},
        @{name='02 仅 good';inputs=@('good.qcfg');exit=0;status='passed';golden='good.expected.jsonl'},
        @{name='03 坏 UTF8 后继续';inputs=@('bad-utf8.qcfg','truncated-utf8.qcfg','good.qcfg');exit=2;status='partial';golden='utf8-continue.expected.jsonl'},
        @{name='04 已存在报告';inputs=@('good.qcfg');protection='existing'},
        @{name='05 输出同输入';inputs=@('good.qcfg');protection='good.qcfg'},
        @{name='06 输出同规则';inputs=@('good.qcfg');protection='rules.qrules'}
    )
    foreach($definition in $definitions) {
        $case=New-IndependentCase $evidence $definition.name $package
        $result=$null; $caseError=$null
        try {
            if($definition.ContainsKey('golden')) {
                $expectedOut=$definition.status+': report saved to '+$report+"`n"
                $result=Invoke-IndependentCli $case $executable $definition.inputs $report 'run' $definition.exit $expectedOut '' (Join-Path $package ('goldens/'+$definition.golden))
            } elseif($definition.protection -eq 'existing') {
                $result=Invoke-IndependentCli $case $executable $definition.inputs $report 'seed' 0 ("passed: report saved to $report`n") '' (Join-Path $package 'goldens/good.expected.jsonl')
                [byte[]]$before=[IO.File]::ReadAllBytes($result.report); $beforeIdentity=Get-IndependentFileIdentity $result.report
                $result=Invoke-IndependentCli $case $executable $definition.inputs $report 'reject' 2 '' "output preflight failed: AlreadyExists`n" ''
                Assert-IndependentBytes ([IO.File]::ReadAllBytes($result.report)) $before 'existing report'
                if((Get-IndependentFileIdentity $result.report) -ne $beforeIdentity) { throw 'Existing report identity changed' }
            } else {
                $target=[string]$definition.protection; [byte[]]$before=[IO.File]::ReadAllBytes((Join-Path $case.data $target))
                $beforeIdentity=Get-IndependentFileIdentity (Join-Path $case.data $target)
                $result=Invoke-IndependentCli $case $executable $definition.inputs $target 'reject' 2 '' "output preflight failed: ProtectedPath`n" ''
                Assert-IndependentBytes ([IO.File]::ReadAllBytes((Join-Path $case.data $target))) $before 'protected original'
                if((Get-IndependentFileIdentity (Join-Path $case.data $target)) -ne $beforeIdentity) { throw 'Protected original identity changed' }
            }
        } catch { $caseError=$_.Exception.Message }
        $entry=[pscustomobject]@{name=$definition.name;status=$(if($null -eq $caseError){'passed'}else{'failed'});error=$caseError;result=$result}
        Write-IndependentJson (Join-Path $case.path 'case-result.json') $entry; $cases+=@($entry)
    }
    if(@($cases | Where-Object {$_.status -ne 'passed'}).Count -ne 0) { throw 'One or more actual CLI cases failed; raw evidence was retained' }
    $overall='passed'
} catch { $failure=$_.Exception.Message }
$result=[pscustomobject][ordered]@{schema='qi-config-checker-independent-check-329';created_utc=[DateTime]::UtcNow.ToString('o');environment_label=$EnvironmentLabel;
    run_kind=$RunKind;status=$overall;failure=$failure;host=$hostRecord;package_root=$package;zip_path=$PackageZipPath;expected_zip_sha256=$ExpectedZipSha256;
    manifest_files_verified=$manifestCount;zip_payload_files_verified=$zipPayloadCount;pe=$pe;build=$build;cases=$cases;
    pt31=$(if($overall -eq 'passed' -and $RunKind -eq 'independent-machine'){'operator-declared different-machine run passed; physical independence requires operator confirmation'}else{'unverified; local rehearsal or failed run does not establish PT-31'});
    pt32='Missing-dependency/unsupported-platform experiment is not claimed by a successful normal run. Actual failures and exit codes are retained; no DLL is downloaded.';
    pt34_local_consistency=$(if($overall -eq 'passed'){'payload hashes, reviewed source hash inventory and actual outputs match'}else{'not established'});
    development_dependencies='No Cargo/Git/source tree is accessed by this checker. Standard Windows PowerShell/.NET is required; file identity uses in-memory Add-Type plus kernel32.';
    evidence_retained=$true}
Write-IndependentJson (Join-Path $evidence 'acceptance-result.json') $result
Write-Output $evidence
if($overall -ne 'passed') { Write-Error ('Independent acceptance failed: '+$failure) -ErrorAction Continue; exit 1 }
Write-Output ('Six actual CLI cases passed; run kind: '+$RunKind)
exit 0
