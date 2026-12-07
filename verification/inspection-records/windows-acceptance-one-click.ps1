[CmdletBinding()]
param(
    [string]$PackageDirectory = $PSScriptRoot,
    [string]$OutputDirectory = '',
    [string]$PowerShellPath = '',
    [string]$PythonPath = '',
    [ValidateSet('unspecified', 'development_machine', 'independent_target')][string]$TargetRelation = 'unspecified',
    [string]$TargetLabel = '',
    [switch]$Preflight,
    [switch]$SkipRules,
    [switch]$NoPause
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$utf8 = New-Object Text.UTF8Encoding($false)
function Resolve-InputPath([string]$Value) {
    if (-not [IO.Path]::IsPathRooted($Value)) { $Value = Join-Path $PSScriptRoot $Value }
    [IO.Path]::GetFullPath($Value)
}
$packageRoot = Resolve-InputPath $PackageDirectory
if (-not $OutputDirectory) {
    $base = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { [IO.Path]::GetTempPath() }
    $OutputDirectory = Join-Path $base ('Qi\Acceptance\388\run-' + [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N'))
}
$evidenceRoot = Resolve-InputPath $OutputDirectory
if (Test-Path -LiteralPath $evidenceRoot) {
    Write-Host ('证据目录已存在，请选择新目录。原内容保留 ' + $evidenceRoot)
    exit 2
}
[IO.Directory]::CreateDirectory($evidenceRoot) | Out-Null
$result = [ordered]@{
    requirements_version = 388
    status = 'preflight_failed'
    passed = $false
    ui_status = 'not_run'
    started_utc = [DateTime]::UtcNow.ToString('o')
    package_directory = $packageRoot
    evidence_directory = $evidenceRoot
    invocation_directory = (Get-Location).Path
    target_relation = $TargetRelation
    target_relation_source = 'caller_supplied'
    target_label = $TargetLabel
    preflight_only = [bool]$Preflight
    include_rules = -not [bool]$SkipRules
    environment = [ordered]@{
        machine_name = [Environment]::MachineName
        os = [Environment]::OSVersion.VersionString
        bootstrap_powershell = $PSVersionTable.PSVersion.ToString()
        os_64_bit = [Environment]::Is64BitOperatingSystem
        process_64_bit = [Environment]::Is64BitProcess
        process_architecture = $env:PROCESSOR_ARCHITECTURE
        user_interactive = [Environment]::UserInteractive
        session_id = [Diagnostics.Process]::GetCurrentProcess().SessionId
    }
    checks = [Collections.Generic.List[object]]::new()
    runtime_probes = [Collections.Generic.List[object]]::new()
    missing_dependencies = [Collections.Generic.List[object]]::new()
    runs = [Collections.Generic.List[object]]::new()
}

function Get-AcceptanceIdentity([string]$Path) {
    $file = Get-Item -LiteralPath $Path
    [ordered]@{ path = $file.FullName; bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
}
function Add-AcceptanceCheck([string]$Name, [bool]$Passed, [object]$Details) {
    $result.checks.Add([ordered]@{ name = $Name; passed = $Passed; details = $Details })
    Write-Host ((@{ $true = '通过 '; $false = '未通过 ' })[$Passed] + $Name)
}
function Quote-AcceptanceArgument([string]$Value) {
    if ($Value -and $Value -notmatch '[\s"]') { return $Value }
    $escaped = [regex]::Replace($Value, '(\\*)"', '$1$1\"')
    $escaped = [regex]::Replace($escaped, '(\\+)$', '$1$1')
    '"' + $escaped + '"'
}
function New-Utf8PowerShellArguments([string]$ScriptPath, [string[]]$ScriptArguments) {
    $literalPath = "'" + $ScriptPath.Replace("'", "''") + "'"
    if ($ScriptArguments.Count % 2 -ne 0) { throw 'Named script arguments require name/value pairs.' }
    $fields = @(
        for ($index = 0; $index -lt $ScriptArguments.Count; $index += 2) {
            $name = $ScriptArguments[$index]
            if ($name -notmatch '^-[A-Za-z][A-Za-z0-9]*$') { throw 'Unexpected script parameter name.' }
            "'" + $name.Substring(1) + "'='" + $ScriptArguments[$index + 1].Replace("'", "''") + "'"
        }
    )
    $command = '[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);$OutputEncoding=[Text.UTF8Encoding]::new($false);$ErrorActionPreference=''Stop'';$parameters=@{' +
        ($fields -join ';') + '};try { & ' + $literalPath + ' @parameters;if($null -eq $LASTEXITCODE){exit 0};exit $LASTEXITCODE } catch {[Console]::Error.WriteLine($_.Exception.ToString());exit 1}'
    return @('-NoProfile','-ExecutionPolicy','Bypass','-EncodedCommand',[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command)))
}
function Stop-AcceptanceChildren([Diagnostics.Process]$Parent) {
    $tracked = [Collections.Generic.List[object]]::new()
    $actions = [Collections.Generic.List[object]]::new()
    function Track-AcceptanceChildren([Diagnostics.Process]$Owner) {
        if ($Owner.HasExited) { return }
        foreach ($child in @(Get-CimInstance Win32_Process -Filter ('ParentProcessId=' + $Owner.Id) -ErrorAction SilentlyContinue)) {
            $process = $null
            try {
                $process = [Diagnostics.Process]::GetProcessById([int]$child.ProcessId)
                $pinnedHandle = $process.Handle
                $actualStart = $process.StartTime.ToUniversalTime().ToString('yyyyMMddHHmmssffffff')
                $expectedStart = $child.CreationDate.ToUniversalTime().ToString('yyyyMMddHHmmssffffff')
                if ($actualStart -cne $expectedStart -or $process.HasExited) {
                    $actions.Add(@{ pid = $child.ProcessId; action = 'skipped_identity_mismatch_or_exit' })
                    $process.Dispose()
                    continue
                }
                $tracked.Add(@{ process = $process; pid = $process.Id; started_utc = $process.StartTime.ToUniversalTime().ToString('o') })
                Track-AcceptanceChildren $process
            } catch {
                $actions.Add(@{ pid = $child.ProcessId; action = 'skipped_unavailable'; message = $_.Exception.Message })
                if ($process) { $process.Dispose() }
            }
        }
    }
    Track-AcceptanceChildren $Parent
    for ($index = $tracked.Count - 1; $index -ge 0; $index--) {
        $entry = $tracked[$index]
        try {
            if (-not $entry.process.HasExited) { $entry.process.Kill() }
            $actions.Add(@{ pid = $entry.pid; started_utc = $entry.started_utc; action = 'terminated_owned_handle' })
        } catch { $actions.Add(@{ pid = $entry.pid; action = 'already_exited_or_unavailable'; message = $_.Exception.Message }) }
        finally { $entry.process.Dispose() }
    }
    if (-not $Parent.HasExited) { $Parent.Kill() }
    return ,$actions
}
function Invoke-AcceptanceChild([string]$Name, [string]$Executable, [string[]]$Arguments, [int]$TimeoutSeconds) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $Executable
    $info.Arguments = (@($Arguments | ForEach-Object { Quote-AcceptanceArgument $_ }) -join ' ')
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = $utf8
    $info.StandardErrorEncoding = $utf8
    $process = New-Object Diagnostics.Process
    $process.StartInfo = $info
    $started = [DateTime]::UtcNow
    $process.Start() | Out-Null
    $pinnedHandle = $process.Handle
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $timeout = -not $process.WaitForExit($TimeoutSeconds * 1000)
    $cleanup = $null
    if ($timeout) { $cleanup = Stop-AcceptanceChildren $process; $process.WaitForExit() }
    $stdoutText = $stdout.GetAwaiter().GetResult()
    $stderrText = $stderr.GetAwaiter().GetResult()
    $outPath = Join-Path $evidenceRoot ($Name + '.stdout.log')
    $errPath = Join-Path $evidenceRoot ($Name + '.stderr.log')
    [IO.File]::WriteAllText($outPath, $stdoutText, $utf8)
    [IO.File]::WriteAllText($errPath, $stderrText, $utf8)
    $run = [ordered]@{ name = $Name; executable = $Executable; arguments = $Arguments; exit_code = $process.ExitCode; timed_out = $timeout;
        elapsed_ms = ([DateTime]::UtcNow - $started).TotalMilliseconds; stdout_path = $outPath; stderr_path = $errPath; stdout = $stdoutText; timeout_cleanup = $cleanup }
    $process.Dispose()
    return $run
}
function Check-AcceptanceFiles([string]$Root, [object[]]$Entries) {
    $prefix = $Root.TrimEnd('\') + '\'
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $Entries) {
        if (-not ($entry.path -is [string]) -or [IO.Path]::IsPathRooted($entry.path)) { throw '清单含有无效相对路径' }
        $path = [IO.Path]::GetFullPath((Join-Path $Root $entry.path))
        if (-not $path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -or -not $seen.Add($path)) { throw '清单路径越界或重复' }
        $actual = Get-AcceptanceIdentity $path
        if ($actual.bytes -ne $entry.bytes -or $actual.sha256 -ine $entry.sha256) { throw ('文件身份不一致 ' + $entry.path) }
    }
    return ,$seen
}

$exitCode = 2
$transcriptStarted = $false
try {
    Start-Transcript -Path (Join-Path $evidenceRoot 'launcher.log') | Out-Null
    $transcriptStarted = $true
    $result.launcher = Get-AcceptanceIdentity $PSCommandPath
    try {
        $manifestPath = Join-Path $packageRoot 'MANIFEST.json'
        $manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($manifest.requirements_version -ne 388 -or @($manifest.files).Count -ne 48) { throw '需要需求388的完整48项清单' }
        $outerFiles = Check-AcceptanceFiles $packageRoot @($manifest.files)
        $bundle = Join-Path $packageRoot 'bundle'
        $buildInfoPath = Join-Path $bundle 'BUILD_INFO.json'
        $buildInfo = Get-Content -LiteralPath $buildInfoPath -Raw -Encoding UTF8 | ConvertFrom-Json
        $bundleFiles = Check-AcceptanceFiles $bundle @($buildInfo.files)
        $actualFiles = @(Get-ChildItem -LiteralPath $bundle -File -Recurse)
        if ($actualFiles.Count -ne 40 -or $bundleFiles.Count -ne 39) { throw '产品bundle必须包含40个文件' }
        foreach ($file in $actualFiles) {
            if ($file.FullName -ne $buildInfoPath -and -not $bundleFiles.Contains($file.FullName)) { throw ('bundle存在未登记文件 ' + $file.FullName) }
        }
        foreach ($pair in @(
            @('windows-check.ps1','3f4b1b34c53ab392e57598cd48bfee541f8c3771557df2988548dbd36df4324e'),
            @('independent-windows-check.ps1','355a5d5faca1641525e6971e44e47ec165b2c3438da6a1e3418392eeaa3fb6bb'),
            @('windows-rules-check.ps1','91a4401c8576c00e5147d5aa9918f87b5d7d46c365b1e3fa27bc5577b9406643'),
            @('windows-check-388.ps1','c0cb0aa79edce8c7f966935bece74c74f906c3d4eb45c6b0bf2cadae407e6949'),
            @('windows-acceptance\android-export-379.json','5b6ebaddb36c02805d033c90d202fb4dd1c0c023952550bbd80e6dd4bbe0ee2b')
        )) {
            if ((Get-AcceptanceIdentity (Join-Path $packageRoot $pair[0])).sha256 -ine $pair[1]) { throw ('固定验收输入发生变化 ' + $pair[0]) }
        }
        $result.manifest = Get-AcceptanceIdentity $manifestPath
        $result.payload_requirements_version = $buildInfo.requirements_version
        $result.product_executable = Get-AcceptanceIdentity (Join-Path $bundle 'Qi巡检记录.exe')
        $result.compatibility_helper = Get-AcceptanceIdentity (Join-Path $packageRoot 'windows-check-388.ps1')
        Add-AcceptanceCheck 'package_manifest_and_40_product_files' $true @{ listed_payload_files = $outerFiles.Count; bundle_files = $actualFiles.Count }
    } catch { Add-AcceptanceCheck 'package_manifest_and_40_product_files' $false $_.Exception.Message }

    $windowsX64 = [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT -and [Environment]::Is64BitOperatingSystem -and [Environment]::Is64BitProcess -and $env:PROCESSOR_ARCHITECTURE -eq 'AMD64'
    Add-AcceptanceCheck 'windows_x64' $windowsX64 $result.environment.process_architecture
    try {
        if (-not [Environment]::UserInteractive -or [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) { throw '需要登录用户的交互桌面会话' }
        Add-Type -AssemblyName UIAutomationClient
        if (-not [System.Windows.Automation.AutomationElement]::RootElement) { throw '无法访问UI Automation桌面' }
        Add-AcceptanceCheck 'interactive_desktop' $true @{ session_id = $result.environment.session_id }
    } catch { Add-AcceptanceCheck 'interactive_desktop' $false $_.Exception.Message }

    $pwshCandidates = @()
    if ($PowerShellPath) { $pwshCandidates = @(Resolve-InputPath $PowerShellPath) }
    else {
        $pwshCandidates += @((Join-Path $packageRoot 'tools\pwsh\pwsh.exe'), (Join-Path $packageRoot 'runtimes\pwsh\pwsh.exe'), (Join-Path $PSHOME 'pwsh.exe'))
        $command = Get-Command pwsh.exe -CommandType Application -ErrorAction SilentlyContinue
        if ($command) { $pwshCandidates += $command.Source }
        if ($env:ProgramFiles) { $pwshCandidates += Join-Path $env:ProgramFiles 'PowerShell\7\pwsh.exe' }
    }
    $pwsh = $null
    foreach ($candidate in @($pwshCandidates | Select-Object -Unique)) {
        if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) { continue }
        try {
            $probe = Invoke-AcceptanceChild ('pwsh-probe-' + $result.runtime_probes.Count) $candidate @('-NoProfile','-NonInteractive','-Command','$PSVersionTable.PSVersion.ToString()') 20
            $result.runtime_probes.Add($probe)
            if (-not $probe.timed_out -and $probe.exit_code -eq 0 -and ([version]$probe.stdout.Trim()).Major -ge 7) { $pwsh = $candidate; break }
        } catch { $result.runtime_probes.Add(@{ path = $candidate; error = $_.Exception.Message }) }
    }
    if ($pwsh) {
        $result.powershell_runtime = Get-AcceptanceIdentity $pwsh
        Add-AcceptanceCheck 'powershell_7' $true $result.powershell_runtime
    } else {
        $help = @{ name = 'PowerShell 7 x64'; message = '安装PowerShell 7 x64，或将便携版放在tools\pwsh，或使用-PowerShellPath指定已有pwsh.exe。'; url = 'https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows'; candidates = $pwshCandidates }
        $result.missing_dependencies.Add($help)
        Add-AcceptanceCheck 'powershell_7' $false $help
    }

    $pythonCandidates = @()
    if ($PythonPath) { $pythonCandidates = @(Resolve-InputPath $PythonPath) }
    else {
        foreach ($name in @('py.exe','python.exe')) {
            $command = Get-Command $name -CommandType Application -ErrorAction SilentlyContinue
            if ($command) { $pythonCandidates += $command.Source }
        }
        $pythonCandidates += @((Join-Path $packageRoot 'tools\python\py.exe'), (Join-Path $packageRoot 'tools\python\python.exe'), (Join-Path $packageRoot 'runtimes\python\python.exe'))
        if ($env:LOCALAPPDATA) { $pythonCandidates += Join-Path $env:LOCALAPPDATA 'Programs\Python\Launcher\py.exe' }
        $pythonCandidates += Join-Path $env:SystemRoot 'py.exe'
    }
    $python = $null
    foreach ($candidate in @($pythonCandidates | Select-Object -Unique)) {
        if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) { continue }
        try {
            $isLauncher = [IO.Path]::GetFileName($candidate) -ieq 'py.exe'
            $arguments = @('-B','-X','utf8','-c','import json,platform,sqlite3,sys; print(json.dumps(dict(major=sys.version_info[0],version=platform.python_version(),executable=sys.executable,sqlite_version=sqlite3.sqlite_version)))')
            if ($isLauncher) { $arguments = @('-3') + $arguments }
            $probe = Invoke-AcceptanceChild ('python-probe-' + $result.runtime_probes.Count) $candidate $arguments 20
            $result.runtime_probes.Add($probe)
            if ($probe.exit_code -eq 0 -and -not $probe.timed_out) {
                $info = $probe.stdout | ConvertFrom-Json
                if ($info.major -eq 3 -and $info.sqlite_version) { $python = $candidate; $pythonInfo = $info; $pythonIsLauncher = $isLauncher; break }
            }
        } catch { $result.runtime_probes.Add(@{ path = $candidate; error = $_.Exception.Message }) }
    }
    if ($python) {
        $result.python_runtime = Get-AcceptanceIdentity $pythonInfo.executable
        $result.environment.python = $pythonInfo
        Add-AcceptanceCheck 'python_3_sqlite' $true $pythonInfo
    } else {
        $help = @{ name = 'Python 3 with sqlite3'; message = '安装带sqlite3的Python 3及py launcher，或将已有便携解释器放在tools\python，或使用-PythonPath指定py.exe或python.exe。'; url = 'https://www.python.org/downloads/windows/'; candidates = $pythonCandidates }
        $result.missing_dependencies.Add($help)
        Add-AcceptanceCheck 'python_3_sqlite' $false $help
    }

    if (@($result.checks | Where-Object { -not $_.passed }).Count -eq 0) {
        if ($Preflight) { $result.status = 'preflight_passed'; $exitCode = 0 }
        else {
            $originalPath = $env:PATH
            $originalPythonEncoding = $env:PYTHONIOENCODING
            try {
                if ($pythonIsLauncher) { $pythonCommandDirectory = Split-Path -Parent $python }
                else {
                    $pythonCommandDirectory = Join-Path $evidenceRoot 'runtime-adapter'
                    [IO.Directory]::CreateDirectory($pythonCommandDirectory) | Out-Null
                    $escapedPython = $python.Replace("'", "''")
                    $shim = 'if ($args.Count -lt 1 -or [string]$args[0] -ne ''-3'') { exit 2 }' + "`r`n" + '$remaining = @($args | Select-Object -Skip 1)' + "`r`n" + "& '$escapedPython' @remaining" + "`r`n" + 'exit $LASTEXITCODE' + "`r`n"
                    [IO.File]::WriteAllText((Join-Path $pythonCommandDirectory 'py.ps1'), $shim, [Text.UTF8Encoding]::new($true))
                    $result.python_adapter = Get-AcceptanceIdentity (Join-Path $pythonCommandDirectory 'py.ps1')
                }
                $env:PATH = $pythonCommandDirectory + ';' + (Split-Path -Parent $pwsh) + ';' + $originalPath
                $env:PYTHONIOENCODING = 'utf-8'
                $harness = Join-Path $evidenceRoot 'harness'
                [IO.Directory]::CreateDirectory($harness) | Out-Null
                foreach ($name in @('independent-windows-check.ps1','windows-rules-check.ps1')) {
                    Copy-Item -LiteralPath (Join-Path $packageRoot $name) -Destination (Join-Path $harness $name)
                }
                Copy-Item -LiteralPath (Join-Path $packageRoot 'windows-check-388.ps1') -Destination (Join-Path $harness 'windows-check.ps1')
                $result.runtime_helper = Get-AcceptanceIdentity (Join-Path $harness 'windows-check.ps1')
                $result.ui_status = 'running'
                $genericOutput = Join-Path $evidenceRoot 'generic'
                $genericScript = Join-Path $harness 'independent-windows-check.ps1'
                $genericScriptArguments = @('-BundleDirectory',(Join-Path $packageRoot 'bundle'),'-AndroidImportPath',(Join-Path $packageRoot 'windows-acceptance\android-export-379.json'),'-OutputDirectory',$genericOutput,'-TargetRelation',$TargetRelation,'-TargetLabel',$TargetLabel)
                $genericArguments = New-Utf8PowerShellArguments $genericScript $genericScriptArguments
                $generic = Invoke-AcceptanceChild 'generic' $pwsh $genericArguments 600
                $generic.script_path = $genericScript
                $generic.script_arguments = $genericScriptArguments
                $result.runs.Add($generic)
                $genericResultPath = Join-Path $genericOutput 'result.json'
                if (Test-Path -LiteralPath $genericResultPath) { $result.generic_result = Get-Content -LiteralPath $genericResultPath -Raw -Encoding UTF8 | ConvertFrom-Json }
                $genericPassed = $generic.exit_code -eq 0 -and -not $generic.timed_out -and $result.generic_result.status -eq 'passed' -and @($result.generic_result.ui_steps).Count -eq 12
                $rulesPassed = $true
                if (-not $SkipRules) {
                    $rulesOutput = Join-Path $evidenceRoot 'rules'
                    $rulesScript = Join-Path $harness 'windows-rules-check.ps1'
                    $rulesScriptArguments = @('-ExePath',(Join-Path $packageRoot 'bundle\Qi巡检记录.exe'),'-OutputDirectory',$rulesOutput,'-TargetRelation',$TargetRelation)
                    $rulesArguments = New-Utf8PowerShellArguments $rulesScript $rulesScriptArguments
                    $rules = Invoke-AcceptanceChild 'rules' $pwsh $rulesArguments 300
                    $rules.script_path = $rulesScript
                    $rules.script_arguments = $rulesScriptArguments
                    $result.runs.Add($rules)
                    $rulesResultPath = Join-Path $rulesOutput 'result.json'
                    if (Test-Path -LiteralPath $rulesResultPath) { $result.rules_result = Get-Content -LiteralPath $rulesResultPath -Raw -Encoding UTF8 | ConvertFrom-Json }
                    $rulesPassed = $rules.exit_code -eq 0 -and -not $rules.timed_out -and $result.rules_result.status -eq 'passed' -and @($result.rules_result.steps).Count -eq 8
                }
                $result.status = 'failed'; $result.ui_status = 'failed'; $exitCode = 1
                if (-not $genericPassed) {
                    if ($generic.timed_out) { $exitCode = 124 }
                    elseif ($generic.exit_code -ne 0) { $exitCode = $generic.exit_code }
                } elseif (-not $rulesPassed) {
                    if ($rules.timed_out) { $exitCode = 124 }
                    elseif ($rules.exit_code -ne 0) { $exitCode = $rules.exit_code }
                }
                if ($genericPassed -and $rulesPassed) { $result.status = 'passed'; $result.ui_status = 'passed'; $result.passed = $true; $exitCode = 0 }
            } finally { $env:PATH = $originalPath; $env:PYTHONIOENCODING = $originalPythonEncoding }
        }
    }
} catch {
    $result.error = $_.Exception.Message
    $result.script_stack = $_.ScriptStackTrace
    if ($result.ui_status -eq 'running') { $result.status = 'failed'; $result.ui_status = 'failed'; $exitCode = 1 }
    Write-Host ('验收未完成 ' + $_.Exception.Message)
} finally {
    $result.completed_utc = [DateTime]::UtcNow.ToString('o')
    $result.exit_code = $exitCode
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'result.json'), ($result | ConvertTo-Json -Depth 40), $utf8)
    foreach ($dependency in $result.missing_dependencies) { Write-Host $dependency.message; Write-Host $dependency.url }
    Write-Host ('结果 ' + $result.status)
    Write-Host ('证据目录 ' + $evidenceRoot)
    if ($transcriptStarted) { Stop-Transcript | Out-Null }
}
exit $exitCode
