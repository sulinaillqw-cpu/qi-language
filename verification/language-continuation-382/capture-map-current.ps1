[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$QiPath,
    [Parameter(Mandatory = $true)][string]$MapProfilePath,
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [string]$OldArtifactsDirectory = ''
)

$ErrorActionPreference = 'Stop'
$repositoryRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
if (-not $OldArtifactsDirectory) {
    $OldArtifactsDirectory = Join-Path $repositoryRoot 'target\verification\language-continuation-382-map-v12-final'
}
$QiPath = [System.IO.Path]::GetFullPath($QiPath)
$MapProfilePath = [System.IO.Path]::GetFullPath($MapProfilePath)
$OldArtifactsDirectory = [System.IO.Path]::GetFullPath($OldArtifactsDirectory)
$evidenceRoot = [System.IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $evidenceRoot) {
    throw "Evidence directory exists: $evidenceRoot"
}
foreach ($required in @($QiPath, $MapProfilePath, (Join-Path $OldArtifactsDirectory 'result.json'))) {
    if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
        throw "Required input missing: $required"
    }
}
New-Item -ItemType Directory -Path $evidenceRoot | Out-Null
$started = [DateTime]::UtcNow
$qiHash = (Get-FileHash -LiteralPath $QiPath -Algorithm SHA256).Hash.ToLowerInvariant()
$sdkHash = (Get-FileHash -LiteralPath $MapProfilePath -Algorithm SHA256).Hash.ToLowerInvariant()
$baseline = Get-Content -LiteralPath (Join-Path $OldArtifactsDirectory 'result.json') -Raw | ConvertFrom-Json
$processes = [System.Collections.Generic.List[object]]::new()
$samples = [System.Collections.Generic.List[object]]::new()

function Invoke-Measured([string]$Name, [string]$Executable, [string]$Directory, [string[]]$Arguments, [int]$TimeoutSeconds) {
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $Executable
    $startInfo.WorkingDirectory = $Directory
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    foreach ($argument in $Arguments) {
        $startInfo.ArgumentList.Add($argument)
    }
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $process = [System.Diagnostics.Process]::Start($startInfo)
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    $timedOut = -not $process.WaitForExit($TimeoutSeconds * 1000)
    if ($timedOut) {
        $process.Kill($true)
        $process.WaitForExit()
    }
    $clock.Stop()
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    [System.IO.File]::WriteAllText((Join-Path $evidenceRoot "$Name.stdout.log"), $stdout, [Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText((Join-Path $evidenceRoot "$Name.stderr.log"), $stderr, [Text.UTF8Encoding]::new($false))
    $result = [pscustomobject]@{
        name = $Name
        executable = $Executable
        working_directory = $Directory
        arguments = $Arguments
        exit_code = $process.ExitCode
        timed_out = $timedOut
        process_elapsed_ms = $clock.Elapsed.TotalMilliseconds
        stdout = $stdout
        stderr = $stderr
    }
    $processes.Add($result)
    $process.Dispose()
    if ($timedOut) {
        throw "$Name exceeded its $TimeoutSeconds second process guard"
    }
    return $result
}

function Read-SdkReport([string]$Name, [string]$Artifact, [int]$Version) {
    $process = Invoke-Measured $Name $MapProfilePath $env:WINDIR @($Artifact) 120
    $report = $process.stdout | ConvertFrom-Json
    if ($report.measurement_format_version -ne 1 -or $report.artifact_format_version -ne $Version) {
        throw "$Name has an unexpected SDK report or artifact version"
    }
    if ($report.profile.name -ne 'qi_host_sdk::OperationLimits::default()') {
        throw "$Name used an unexpected SDK profile"
    }
    if ($report.stage -ne 'complete' -or $null -eq $report.usage.execution.instructions -or $null -eq $report.usage.values.work -or $null -eq $report.usage.lists.array_request_bytes) {
        throw "$Name did not expose complete runtime resource counters"
    }
    if ($process.exit_code -eq 0) {
        if ($report.outcome -ne 'ok') {
            throw "$Name reports an inconsistent success outcome"
        }
    } elseif ($process.exit_code -ne 1 -or $report.outcome -ne 'runtime_error' -or $report.error.code -notin @('LYI5021', 'LYI5023', 'LYI5025', 'LYI5006')) {
        throw "$Name has an unexpected SDK execution failure"
    }
    $report | ConvertTo-Json -Depth 25 | Set-Content -LiteralPath (Join-Path $evidenceRoot "$Name.json") -Encoding utf8
    return [pscustomobject]@{
        exit_code = $process.exit_code
        process_elapsed_ms = $process.process_elapsed_ms
        report = $report
    }
}

function Save-Result([string]$Status, [string]$ErrorText = '') {
    [pscustomobject]@{
        status = $Status
        error = $ErrorText
        requirements_version = 382
        change_event = 381
        started_utc = $started.ToString('o')
        completed_utc = [DateTime]::UtcNow.ToString('o')
        qi_path = $QiPath
        qi_sha256 = $qiHash
        sdk_example_path = $MapProfilePath
        sdk_example_sha256 = $sdkHash
        sdk_example_source_sha256 = (Get-FileHash -LiteralPath (Join-Path $repositoryRoot 'crates\qi_host_sdk\examples\map_profile.rs') -Algorithm SHA256).Hash.ToLowerInvariant()
        baseline_result = Join-Path $OldArtifactsDirectory 'result.json'
        baseline_cli_sha256 = $baseline.cli_sha256
        cli_profile = $baseline.profile
        sdk_profile_source = 'unmodified OperationLimits::default() from the measured SDK example'
        decode_control = 'independent bounded codec policy with its own 30 second deadline'
        samples = $samples
        processes = $processes
    } | ConvertTo-Json -Depth 30 | Set-Content -LiteralPath (Join-Path $evidenceRoot 'result.json') -Encoding utf8
}

try {
    if ($baseline.status -ne 'passed') {
        throw 'Old artifact baseline did not pass its capture checks'
    }
    $version = Invoke-Measured 'current-version' $QiPath $evidenceRoot @('--version') 30
    if ($version.exit_code -ne 0) {
        throw 'Current CLI version query failed'
    }
    foreach ($size in @(10, 100, 1000)) {
        $oldSample = @($baseline.samples | Where-Object entries -eq $size)
        if ($oldSample.Count -ne 1) {
            throw "Missing unique old artifact for $size entries"
        }
        $oldSample = $oldSample[0]
        $oldArtifact = Join-Path $OldArtifactsDirectory "map-$size-v12.lybc"
        $oldArtifactHash = (Get-FileHash -LiteralPath $oldArtifact -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($oldArtifactHash -ne $oldSample.artifact_sha256) {
            throw "Old v12 artifact identity mismatch for $size entries"
        }
        $project = Join-Path $PSScriptRoot "map-cases\map-$size"
        $source = Join-Path $project 'src\main.qi'
        $sourceHash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($sourceHash -ne $oldSample.source_sha256) {
            throw "Source differs from old capture for $size entries"
        }
        $run = Invoke-Measured "map-$size-current-cli" $QiPath $project @('run', '--bounded', '--metrics') 30
        $metricsText = if ($run.exit_code -eq 0) { $run.stdout } else { $run.stderr }
        $metrics = $metricsText | ConvertFrom-Json
        if ($metrics.metrics_format_version -ne 1 -or $null -eq $metrics.usage.instructions) {
            throw "Current CLI metrics missing for $size entries"
        }
        if ($run.exit_code -eq 0) {
            if ($metrics.outcome -ne 'ok') {
                throw "Current CLI success mismatch for $size entries"
            }
        } elseif ($run.exit_code -ne 1 -or $metrics.outcome -ne 'runtime_error' -or $metrics.error -notmatch 'LYI5021|LYI5023|LYI5025') {
            throw "Unexpected current CLI failure for $size entries"
        }
        $artifact = Join-Path $evidenceRoot "map-$size-current.lybc"
        $build = Invoke-Measured "map-$size-current-build" $QiPath $project @('build', '--out', $artifact) 30
        if ($build.exit_code -ne 0) {
            throw "Current artifact build failed for $size entries"
        }
        $bytes = [System.IO.File]::ReadAllBytes($artifact)
        if ($bytes.Length -lt 8 -or [System.Text.Encoding]::ASCII.GetString($bytes, 0, 6) -ne "LYIBC`0") {
            throw 'Current artifact magic mismatch'
        }
        $artifactVersion = [BitConverter]::ToUInt16($bytes, 6)
        $identity = Get-Content -LiteralPath ([System.IO.Path]::ChangeExtension($artifact, 'qi.json')) -Raw | ConvertFrom-Json
        $artifactHash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($artifactVersion -lt 13 -or $identity.artifact_format -ne $artifactVersion -or $artifactHash -ne $identity.artifact_sha256) {
            throw 'Current artifact format or identity mismatch'
        }
        $sdkOld = Read-SdkReport "map-$size-sdk-v12" $oldArtifact 12
        $sdkCurrent = Read-SdkReport "map-$size-sdk-current" $artifact $artifactVersion
        if ($size -eq 10 -and ($run.exit_code -ne 0 -or $sdkOld.exit_code -ne 0 -or $sdkCurrent.exit_code -ne 0)) {
            throw '10-entry correctness assertions did not finish under every profile'
        }
        $samples.Add([pscustomobject]@{
            entries = $size
            source = $source
            source_sha256 = $sourceHash
            old_cli = [pscustomobject]@{ exit_code = $oldSample.exit_code; process_elapsed_ms = $oldSample.process_elapsed_ms; metrics = $oldSample.metrics }
            current_cli = [pscustomobject]@{ exit_code = $run.exit_code; process_elapsed_ms = $run.process_elapsed_ms; metrics = $metrics }
            old_artifact = $oldArtifact
            old_artifact_sha256 = $oldArtifactHash
            current_artifact = $artifact
            current_artifact_sha256 = $artifactHash
            current_artifact_version = $artifactVersion
            current_build_elapsed_ms = $build.process_elapsed_ms
            sdk_old_artifact = $sdkOld
            sdk_current_artifact = $sdkCurrent
        })
        if ((Get-FileHash -LiteralPath $oldArtifact -Algorithm SHA256).Hash.ToLowerInvariant() -ne $oldArtifactHash) {
            throw 'Old artifact changed during execution'
        }
        if ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant() -ne $sourceHash) {
            throw 'Map source changed during execution'
        }
    }
    if ((Get-FileHash -LiteralPath $QiPath -Algorithm SHA256).Hash.ToLowerInvariant() -ne $qiHash -or (Get-FileHash -LiteralPath $MapProfilePath -Algorithm SHA256).Hash.ToLowerInvariant() -ne $sdkHash) {
        throw 'A measured executable changed during capture'
    }
    Save-Result 'passed'
    Write-Output 'PASS current CLI and SDK default profile for original v12 and current artifacts at 10/100/1000 entries'
} catch {
    Save-Result 'failed' $_.Exception.Message
    throw
}
