#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$ReceiveDirectory = 'D:\QiAcceptance401',
    [string]$ReturnArchive = '',
    [string]$PowerShellPath = '',
    [string]$PythonPath = '',
    [string]$TargetLabel = 'NetEase-UU-user-provided-cloud',
    [switch]$Preflight
)

$ErrorActionPreference = 'Stop'
$package = [IO.Path]::GetFullPath($PSScriptRoot)
$receive = [IO.Path]::GetFullPath($ReceiveDirectory)
if ([string]::IsNullOrWhiteSpace($ReturnArchive)) { $ReturnArchive = $receive + '-evidence.zip' }
$returnZip = [IO.Path]::GetFullPath($ReturnArchive)
if (Test-Path -LiteralPath $receive) { throw 'Choose a new receive directory. Existing files have been preserved.' }
if (Test-Path -LiteralPath $returnZip) { throw 'Choose a new return ZIP path. Existing files have been preserved.' }
if ($returnZip.StartsWith($receive.TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Place the return ZIP outside the receive directory.'
}
$evidence = Join-Path $receive 'evidence'
New-Item -ItemType Directory -Path $evidence -ErrorAction Stop | Out-Null
$utf8 = [Text.UTF8Encoding]::new($false)
$exitCode = 1
$result = [ordered]@{
    requirements_version = 401
    candidate_requirements_version = 394
    mode = $(if ($Preflight) { 'preflight' } else { 'actual_acceptance' })
    status = 'failed'
    acceptance_passed = $false
    preflight_passed = $false
    product_actions_started = $false
    target_relation = $(if ($Preflight) { 'development_machine' } else { 'independent_target' })
    target_relation_source = 'operator_selected_mode'
    target_label = $TargetLabel
    started_utc = [DateTime]::UtcNow.ToString('o')
    receive_directory = $receive
    return_archive_path = $returnZip
    ui_passed_stages = 0
    cli_commands = 0
    processes = [Collections.Generic.List[object]]::new()
    errors = [Collections.Generic.List[string]]::new()
    device = [ordered]@{
        machine_name = [Environment]::MachineName
        os = [Runtime.InteropServices.RuntimeInformation]::OSDescription
        os_architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        process_architecture = [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()
        powershell_version = $PSVersionTable.PSVersion.ToString()
        user_interactive = [Environment]::UserInteractive
        session_id = [Diagnostics.Process]::GetCurrentProcess().SessionId
        session_name = $env:SESSIONNAME
    }
}

function Get-ReceiverIdentity([string]$Path) {
    $file = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Expected a regular file $Path" }
    [ordered]@{ path = $file.FullName; bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
}

function Invoke-ReceiverProcess([string]$Name, [string]$Executable, [string[]]$Arguments) {
    $stdoutPath = Join-Path $evidence ($Name + '.stdout.log')
    $stderrPath = Join-Path $evidence ($Name + '.stderr.log')
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Executable
    $info.WorkingDirectory = $receive
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    $started = [DateTime]::UtcNow.ToString('o')
    try {
        $process.Start() | Out-Null
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        $process.WaitForExit()
        [IO.File]::WriteAllText($stdoutPath, $stdoutTask.GetAwaiter().GetResult(), $utf8)
        [IO.File]::WriteAllText($stderrPath, $stderrTask.GetAwaiter().GetResult(), $utf8)
        $run = [ordered]@{
            name = $Name; executable = (Get-ReceiverIdentity $Executable); arguments = $Arguments
            started_utc = $started; completed_utc = [DateTime]::UtcNow.ToString('o'); exit_code = $process.ExitCode
            stdout = (Get-ReceiverIdentity $stdoutPath); stderr = (Get-ReceiverIdentity $stderrPath)
        }
        $result.processes.Add($run)
        return $run
    } finally { $process.Dispose() }
}

try {
    if (-not $IsWindows) { throw 'Use PowerShell 7 on Windows.' }
    $result.entry_script = Get-ReceiverIdentity $PSCommandPath
    $manifestPath = Join-Path $package 'source-manifest.json'
    $manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding utf8 | ConvertFrom-Json
    if ($manifest.requirements_version -ne 401 -or $manifest.candidate_requirements_version -ne 394) { throw 'Unexpected receiver manifest version.' }
    foreach ($entry in $manifest.files) {
        $relative = [string]$entry.package_path
        if ([IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or $relative.Contains(':') -or
            @($relative -split '/' | Where-Object { $_ -in @('', '.', '..') }).Count) { throw 'Invalid receiver package path.' }
        $actual = Get-ReceiverIdentity (Join-Path $package $relative)
        if ($actual.bytes -ne $entry.bytes -or $actual.sha256 -cne $entry.sha256) { throw ('Receiver input identity mismatch ' + $relative) }
    }
    $result.source_manifest = Get-ReceiverIdentity $manifestPath
    Copy-Item -LiteralPath $manifestPath -Destination (Join-Path $evidence 'source-manifest.json')
    $harness = Join-Path $package 'harness'
    $candidateZip = Join-Path $harness 'dist/qi-inspection-394.zip'
    $receiptPath = Join-Path $harness 'dist/qi-inspection-394.package-receipt.json'
    $receipt = Get-Content -LiteralPath $receiptPath -Raw -Encoding utf8 | ConvertFrom-Json
    $result.candidate_archive = Get-ReceiverIdentity $candidateZip
    $result.package_receipt = Get-ReceiverIdentity $receiptPath
    if ($receipt.requirements_version -ne 394 -or $receipt.status -cne 'packaged' -or
        $result.candidate_archive.bytes -ne $receipt.archive.bytes -or $result.candidate_archive.sha256 -cne $receipt.archive.sha256) {
        throw 'The frozen 394 package receipt does not identify the supplied candidate ZIP.'
    }
    if ([string]::IsNullOrWhiteSpace($PowerShellPath)) { $PowerShellPath = Join-Path $PSHOME 'pwsh.exe' }
    $pwsh = (Get-Command $PowerShellPath -CommandType Application -ErrorAction Stop).Source
    $result.powershell = Get-ReceiverIdentity $pwsh
    if ([string]::IsNullOrWhiteSpace($PythonPath)) {
        $pythonCandidates = @('D:\QiAcceptance385\tools\python\python.exe', 'D:\QiAcceptance385\tools\python\py.exe', 'py.exe', 'python.exe')
        foreach ($candidate in $pythonCandidates) {
            $command = Get-Command $candidate -CommandType Application -ErrorAction SilentlyContinue
            if ($command) { $PythonPath = $command.Source; break }
        }
    }
    if ([string]::IsNullOrWhiteSpace($PythonPath)) { throw 'Supply -PythonPath for an existing Python 3 with sqlite3.' }
    $python = (Get-Command $PythonPath -CommandType Application -ErrorAction Stop).Source
    $result.python_launcher = Get-ReceiverIdentity $python
    $candidateParent = Join-Path $receive 'candidate'
    [IO.Compression.ZipFile]::ExtractToDirectory($candidateZip, $candidateParent)
    $bundle = Join-Path $candidateParent 'qi-inspection-394'
    $verifier = Join-Path $harness 'verification/releases/394/verify-windows-candidate.ps1'
    $arguments = @('-NoProfile', '-File', $verifier, '-BundleDirectory', $bundle,
        '-OutputDirectory', (Join-Path $evidence 'windows'), '-PythonPath', $python,
        '-PackageReceipt', $receiptPath, '-TargetRelation', $result.target_relation)
    if ($Preflight) { $arguments += '-Preflight' }
    $result.product_actions_started = -not $Preflight
    $windowsRun = Invoke-ReceiverProcess 'windows-394' $pwsh $arguments
    $windowsResultPath = Join-Path $evidence 'windows/result.json'
    $windows = $null
    if (Test-Path -LiteralPath $windowsResultPath) {
        $windows = Get-Content -LiteralPath $windowsResultPath -Raw -Encoding utf8 | ConvertFrom-Json
        $result.windows_receipt = Get-ReceiverIdentity $windowsResultPath
        $result.candidate_identity = $windows.bundle_before
        $result.ui_passed_stages = $windows.passed_stages
        $result.python = $windows.python
    }
    if ($Preflight) {
        if ($windowsRun.exit_code -ne 0 -or -not $windows.preflight_passed -or $windows.product_actions_started -or $windows.mode -cne 'preflight') {
            throw 'The original 394 preflight failed. Inspect the captured windows receipt and logs.'
        }
        $result.preflight_passed = $true
        $result.status = 'preflight_passed'
        $exitCode = 0
    } else {
        $cliVerifier = Join-Path $harness 'verification/releases/394/verify-candidate-cli.py'
        $actualPython = if ($windows.python.path) { $windows.python.path } else { $python }
        $cliArguments = @('-B', '-X', 'utf8', $cliVerifier, '--bundle', $bundle, '--output', (Join-Path $evidence 'cli'))
        if ([IO.Path]::GetFileNameWithoutExtension($actualPython) -ieq 'py') { $cliArguments = @('-3') + $cliArguments }
        $cliRun = Invoke-ReceiverProcess 'cli-394' $actualPython $cliArguments
        $cliResultPath = Join-Path $evidence 'cli/result.json'
        $cli = $null
        if (Test-Path -LiteralPath $cliResultPath) {
            $cli = Get-Content -LiteralPath $cliResultPath -Raw -Encoding utf8 | ConvertFrom-Json
            $result.cli_receipt = Get-ReceiverIdentity $cliResultPath
            $result.cli_commands = @($cli.commands).Count
        }
        $result.acceptance_passed = $windowsRun.exit_code -eq 0 -and $windows.passed -and $windows.passed_stages -eq 20 -and
            $windows.target_relation -ceq 'independent_target' -and $cliRun.exit_code -eq 0 -and $cli.passed -and $result.cli_commands -eq 11
        if ($result.acceptance_passed) { $result.status = 'passed'; $exitCode = 0 }
        else { $result.errors.Add('Original 394 acceptance did not complete all 20 UI stages and 11 CLI commands. Inspect both native receipts.') }
    }
} catch {
    $result.errors.Add($_.Exception.Message)
} finally {
    $result.exit_code = $exitCode
    $result.completed_utc = [DateTime]::UtcNow.ToString('o')
    $resultPath = Join-Path $evidence 'receiver-result.json'
    [IO.File]::WriteAllText($resultPath, ($result | ConvertTo-Json -Depth 45), $utf8)
    try {
        [IO.Compression.ZipFile]::CreateFromDirectory($evidence, $returnZip, [IO.Compression.CompressionLevel]::Optimal, $false)
    } catch {
        $exitCode = 1
        $result.exit_code = 1
        $result.status = 'failed'
        $result.acceptance_passed = $false
        $result.errors.Add('Return ZIP creation failed. ' + $_.Exception.Message)
        [IO.File]::WriteAllText($resultPath, ($result | ConvertTo-Json -Depth 45), $utf8)
    }
}
$summary = [ordered]@{ status = $result.status; mode = $result.mode; acceptance_passed = $result.acceptance_passed; exit_code = $exitCode; receipt = $resultPath }
if (Test-Path -LiteralPath $returnZip) { $summary.return_archive = Get-ReceiverIdentity $returnZip }
Write-Output ($summary | ConvertTo-Json -Depth 8)
exit $exitCode
