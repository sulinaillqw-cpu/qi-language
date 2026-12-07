[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$acceptanceRoot = 'D:\QiAcceptance385'
$archivePath = 'D:\qi-acceptance-385.zip'
$returnArchive = 'D:\qi-cloud-evidence-385.zip'
if (Test-Path -LiteralPath $acceptanceRoot) {
    Write-Error 'D:\QiAcceptance385 already exists. Its files have been preserved.'
    exit 2
}
[IO.Directory]::CreateDirectory($acceptanceRoot) | Out-Null
$evidenceRoot = Join-Path $acceptanceRoot 'evidence'
$toolsRoot = Join-Path $acceptanceRoot 'tools'
[IO.Directory]::CreateDirectory($evidenceRoot) | Out-Null
[IO.Directory]::CreateDirectory($toolsRoot) | Out-Null
$utf8 = New-Object Text.UTF8Encoding($false)
$result = [ordered]@{
    requirements_version = 385
    status = 'setup_failed'
    started_utc = [DateTime]::UtcNow.ToString('o')
    target_relation = 'independent_target'
    target_relation_source = 'caller_supplied'
    target_label = 'NetEase-UU-user-provided-cloud'
    environment = [ordered]@{
        machine_name = [Environment]::MachineName
        os = [Environment]::OSVersion.VersionString
        os_64_bit = [Environment]::Is64BitOperatingSystem
        process_64_bit = [Environment]::Is64BitProcess
        powershell = $PSVersionTable.PSVersion.ToString()
        user_interactive = [Environment]::UserInteractive
        session_id = [Diagnostics.Process]::GetCurrentProcess().SessionId
        session_name = $env:SESSIONNAME
        user_name = [Environment]::UserName
    }
    inputs = [Collections.Generic.List[object]]::new()
    dependencies = [Collections.Generic.List[object]]::new()
    runs = [Collections.Generic.List[object]]::new()
}

function Write-JsonFile($Path, $Value) {
    [IO.File]::WriteAllText($Path, ($Value | ConvertTo-Json -Depth 40), $utf8)
}

function Get-FileIdentity([string]$Path) {
    $file = Get-Item -LiteralPath $Path
    [ordered]@{ path = $file.FullName; bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
}

function Assert-FileHash([string]$Path, [string]$Expected) {
    $identity = Get-FileIdentity $Path
    $result.inputs.Add($identity)
    if ($identity.sha256 -ine $Expected) { throw ('SHA256 mismatch for ' + $Path) }
    return $identity
}

function Get-OfficialDependency([string]$Name, [string]$Url, [string]$Hash) {
    $placed = Join-Path 'D:\' $Name
    if (Test-Path -LiteralPath $placed) {
        Assert-FileHash $placed $Hash | Out-Null
        $result.dependencies.Add(@{ name = $Name; source = 'preplaced'; path = $placed; sha256 = $Hash })
        return $placed
    }
    $download = Join-Path $toolsRoot $Name
    $started = [DateTime]::UtcNow
    Write-Host ('Downloading ' + $Url)
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    try {
        Invoke-WebRequest -Uri $Url -OutFile $download -UseBasicParsing -TimeoutSec 240
        Assert-FileHash $download $Hash | Out-Null
        $result.dependencies.Add(@{ name = $Name; source = $Url; path = $download; sha256 = $Hash; download_ms = ([DateTime]::UtcNow - $started).TotalMilliseconds; status = 'verified' })
    } catch {
        $result.dependencies.Add(@{ name = $Name; source = $Url; path = $download; status = 'failed'; message = $_.Exception.Message; elapsed_ms = ([DateTime]::UtcNow - $started).TotalMilliseconds })
        throw
    }
    return $download
}

function Stop-OwnedProcessTree([int]$ProcessId) {
    $children = @(Get-CimInstance Win32_Process -Filter ('ParentProcessId=' + $ProcessId) -ErrorAction SilentlyContinue)
    foreach ($child in $children) { Stop-OwnedProcessTree ([int]$child.ProcessId) }
    Stop-Process -Id $ProcessId -Force -ErrorAction SilentlyContinue
}

function Invoke-OwnedProcess([string]$Name, [string]$Executable, [string[]]$Arguments, [int]$TimeoutSeconds = 600) {
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = $Executable
    $quoted = foreach ($argument in $Arguments) {
        if ($argument.Contains('"') -or $argument.Contains("`n") -or $argument.Contains("`r")) { throw 'Unsupported quote in a fixed bootstrap argument.' }
        '"' + $argument + '"'
    }
    $start.Arguments = $quoted -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = New-Object Diagnostics.Process
    $process.StartInfo = $start
    $started = [DateTime]::UtcNow
    $process.Start() | Out-Null
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $timedOut = -not $process.WaitForExit($TimeoutSeconds * 1000)
    if ($timedOut) { Stop-OwnedProcessTree $process.Id; $process.WaitForExit() }
    $outPath = Join-Path $evidenceRoot ($Name + '.stdout.log')
    $errPath = Join-Path $evidenceRoot ($Name + '.stderr.log')
    [IO.File]::WriteAllText($outPath, $stdout.GetAwaiter().GetResult(), $utf8)
    [IO.File]::WriteAllText($errPath, $stderr.GetAwaiter().GetResult(), $utf8)
    $run = [ordered]@{ name = $Name; executable = $Executable; arguments = $Arguments; exit_code = $process.ExitCode; timed_out = $timedOut; elapsed_ms = ([DateTime]::UtcNow - $started).TotalMilliseconds; stdout = $outPath; stderr = $errPath }
    $result.runs.Add($run)
    Write-Host ($Name + ' exit ' + $process.ExitCode)
    $process.Dispose()
    return $run
}

function Find-PythonLauncher {
    $command = Get-Command py.exe -CommandType Application -ErrorAction SilentlyContinue
    $candidates = @()
    if ($command) { $candidates += $command.Source }
    $candidates += @(
        (Join-Path $env:LOCALAPPDATA 'Programs\Python\Launcher\py.exe'),
        (Join-Path $env:LOCALAPPDATA 'Python\bin\py.exe'),
        (Join-Path $toolsRoot 'python\py.exe')
    )
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate) {
            try {
                $version = & $candidate -3 -B -c 'import sys; print(sys.version.split()[0])' 2>$null
                if ($LASTEXITCODE -eq 0) { return $candidate }
            } catch { }
        }
    }
    return $null
}

$transcriptStarted = $false
try {
    Start-Transcript -Path (Join-Path $evidenceRoot 'bootstrap.log') | Out-Null
    $transcriptStarted = $true
    Write-JsonFile (Join-Path $evidenceRoot 'environment-initial.json') $result.environment
    $result.bootstrap = Get-FileIdentity $PSCommandPath
    Assert-FileHash $archivePath '5702983c207958aee28a6fd5a0321fcbeaa67e78c0d9ea6b151a114b5dfca108' | Out-Null
    Expand-Archive -LiteralPath $archivePath -DestinationPath $acceptanceRoot
    $bundlePath = Join-Path $acceptanceRoot 'bundle'
    $genericScript = Join-Path $acceptanceRoot 'independent-windows-check.ps1'
    $ruleScript = Join-Path $acceptanceRoot 'windows-rules-check.ps1'
    foreach ($inputPath in @($genericScript, $ruleScript, (Join-Path $acceptanceRoot 'windows-check.ps1'))) {
        $result.inputs.Add((Get-FileIdentity $inputPath))
    }
    $command = Get-Command pwsh.exe -CommandType Application -ErrorAction SilentlyContinue
    $pwsh = $null
    if ($command) {
        try {
            $version = & $command.Source -NoProfile -Command '$PSVersionTable.PSVersion.ToString()'
            if ($LASTEXITCODE -eq 0 -and ([version]$version).Major -ge 7) { $pwsh = $command.Source }
        } catch { $pwsh = $null }
    }
    if (-not $pwsh) {
        $pwshZip = Get-OfficialDependency 'PowerShell-7.6.9-win-x64.zip' 'https://github.com/PowerShell/PowerShell/releases/download/v7.6.9/PowerShell-7.6.9-win-x64.zip' 'ce7484804c0f0ad4dda10c958e71acdaf7eebfb22505c1b480f89e0e9f1da94d'
        $pwshDirectory = Join-Path $toolsRoot 'pwsh'
        Expand-Archive -LiteralPath $pwshZip -DestinationPath $pwshDirectory
        $pwsh = Join-Path $pwshDirectory 'pwsh.exe'
    }
    $result.powershell_executable = Get-FileIdentity $pwsh
    $launcher = Find-PythonLauncher
    if (-not $launcher) {
        $installer = Get-OfficialDependency 'python-3.14.3-amd64.exe' 'https://www.python.org/ftp/python/3.14.3/python-3.14.3-amd64.exe' 'b68ad91421afbbd1a628105199c8c5f6179b21ba799067a8d8c0bbac3b7defb0'
        $pythonDirectory = Join-Path $toolsRoot 'python'
        $install = Invoke-OwnedProcess 'python-install' $installer @('/quiet', 'InstallAllUsers=0', ('TargetDir=' + $pythonDirectory), 'Include_launcher=1', 'InstallLauncherAllUsers=0', 'PrependPath=0', 'Include_test=0', 'Include_pip=0', 'Shortcuts=0') 600
        if ($install.timed_out -or $install.exit_code -notin @(0, 3010)) { throw 'Per-user Python installation failed.' }
        $launcher = Find-PythonLauncher
        if (-not $launcher) { throw 'Python installation finished but a working py -3 launcher was not found.' }
    }
    $env:PATH = (Split-Path -Parent $launcher) + ';' + (Join-Path $toolsRoot 'python') + ';' + (Split-Path -Parent $pwsh) + ';' + $env:PATH
    $env:PYTHONIOENCODING = 'utf-8'
    $result.python_launcher = Get-FileIdentity $launcher
    $pythonInfo = & $launcher -3 -B -c 'import json,platform,sqlite3,sys; print(json.dumps(dict(version=platform.python_version(),executable=sys.executable,sqlite_version=sqlite3.sqlite_version)))'
    if ($LASTEXITCODE -ne 0) { throw 'Python sqlite3 verification failed.' }
    $result.environment.python = $pythonInfo | ConvertFrom-Json
    $result.inputs.Add((Get-FileIdentity $result.environment.python.executable))
    $genericDirectory = Join-Path $evidenceRoot 'generic-first'
    $rulesDirectory = Join-Path $evidenceRoot 'rules-first'
    try {
        $generic = Invoke-OwnedProcess 'generic-acceptance' $pwsh @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $genericScript, '-BundleDirectory', $bundlePath, '-OutputDirectory', $genericDirectory, '-TargetRelation', 'independent_target', '-TargetLabel', 'NetEase-UU-user-provided-cloud') 600
    } catch {
        $generic = @{ name = 'generic-acceptance'; exit_code = -1; timed_out = $false; error = $_.Exception.Message }
        $result.runs.Add($generic)
    }
    try {
        $rules = Invoke-OwnedProcess 'rules-acceptance' $pwsh @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $ruleScript, '-ExePath', (Join-Path $bundlePath 'Qi巡检记录.exe'), '-OutputDirectory', $rulesDirectory, '-TargetRelation', 'independent_target') 300
    } catch {
        $rules = @{ name = 'rules-acceptance'; exit_code = -1; timed_out = $false; error = $_.Exception.Message }
        $result.runs.Add($rules)
    }
    $result.status = 'failed'
    $genericResult = Join-Path $genericDirectory 'result.json'
    $rulesResult = Join-Path $rulesDirectory 'result.json'
    if (Test-Path -LiteralPath $genericResult) { $result.generic_result = Get-Content -LiteralPath $genericResult -Raw -Encoding UTF8 | ConvertFrom-Json }
    if (Test-Path -LiteralPath $rulesResult) { $result.rules_result = Get-Content -LiteralPath $rulesResult -Raw -Encoding UTF8 | ConvertFrom-Json }
    if ($generic.exit_code -eq 0 -and -not $generic.timed_out -and $rules.exit_code -eq 0 -and -not $rules.timed_out -and
        $result.generic_result.status -eq 'passed' -and $result.rules_result.status -eq 'passed') { $result.status = 'passed' }
} catch {
    $result.error = $_.Exception.Message
    $result.script_stack = $_.ScriptStackTrace
    Write-Output ('BOOTSTRAP FAILED ' + $_.Exception.Message)
} finally {
    $result.completed_utc = [DateTime]::UtcNow.ToString('o')
    Write-JsonFile (Join-Path $evidenceRoot 'result.json') $result
    if ($transcriptStarted) { Stop-Transcript | Out-Null }
    try {
        if (Test-Path -LiteralPath $returnArchive) { throw 'The return evidence ZIP already exists and has been preserved.' }
        Compress-Archive -LiteralPath $evidenceRoot -DestinationPath $returnArchive
        Write-Output ('Evidence ZIP ' + $returnArchive)
        Write-Output ('Evidence SHA256 ' + (Get-FileHash -LiteralPath $returnArchive -Algorithm SHA256).Hash.ToLowerInvariant())
    } catch { Write-Output ('Evidence ZIP failed ' + $_.Exception.Message) }
}
Write-Output ('RESULT ' + $result.status)
if ($result.status -ne 'passed') { exit 1 }
exit 0
