[CmdletBinding()]
param(
    [string]$QiPath = '',
    [Parameter(Mandatory = $true)][string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$repositoryRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
if (-not $QiPath) {
    $QiPath = Join-Path $repositoryRoot 'dist\qi-inspection-379\qi.exe'
}
$QiPath = [System.IO.Path]::GetFullPath($QiPath)
$evidenceRoot = [System.IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $evidenceRoot) {
    throw "Evidence directory exists: $evidenceRoot"
}
if (-not (Test-Path -LiteralPath $QiPath -PathType Leaf)) {
    throw "CLI missing: $QiPath"
}
New-Item -ItemType Directory -Path $evidenceRoot | Out-Null
$oldHash = (Get-FileHash -LiteralPath $QiPath -Algorithm SHA256).Hash.ToLowerInvariant()
$processes = [System.Collections.Generic.List[object]]::new()
$samples = [System.Collections.Generic.List[object]]::new()
$started = [DateTime]::UtcNow

function Invoke-Cli([string]$Name, [string]$Directory, [string[]]$Arguments, [int]$TimeoutSeconds = 30) {
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $QiPath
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
        arguments = $Arguments
        working_directory = $Directory
        exit_code = $process.ExitCode
        timed_out = $timedOut
        process_elapsed_ms = $clock.Elapsed.TotalMilliseconds
        stdout = $stdout
        stderr = $stderr
    }
    $processes.Add($result)
    $process.Dispose()
    if ($timedOut) {
        throw "$Name exceeded $TimeoutSeconds seconds"
    }
    return $result
}

function Save-Result([string]$Status, [string]$ErrorText = '') {
    [pscustomobject]@{
        status = $Status
        error = $ErrorText
        requirements_version = 382
        change_event = 381
        started_utc = $started.ToString('o')
        completed_utc = [DateTime]::UtcNow.ToString('o')
        cli_path = $QiPath
        cli_sha256 = $oldHash
        os = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription
        architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        profile = [pscustomobject]@{
            name = '379 CLI checked'
            max_instructions = 100000
            deadline_ms = 1000
            execution_work = 10000000
            value_work = 10000000
            workspace_bytes = 67108864
            max_stdout_bytes = 65536
            max_execution_string_bytes = 65536
            max_call_depth = 1024
            max_operand_slots = 4096
            max_frame_slots = 65536
            value_limits = [pscustomobject]@{
                max_string_bytes = 65536
                max_logical_nodes = 100000
                max_logical_slots = 100000
                max_logical_string_bytes = 1048576
                max_depth = 64
                max_stored_nodes = 1000000
                max_stored_slots = 1000000
                max_stored_string_bytes = 16777216
                max_reference_copies = 1000000
                max_work = 10000000
            }
        }
        algorithm = '379 immutable-copy linear-scan Map lowering'
        measurement_scope = 'whole CLI process includes source analysis and execution; usage contains checked VM counters'
        samples = $samples
        processes = $processes
    } | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $evidenceRoot 'result.json') -Encoding utf8
}

try {
    $version = Invoke-Cli 'version' $evidenceRoot @('--version')
    if ($version.exit_code -ne 0 -or $version.stdout -notmatch 'latest artifact v12') {
        throw 'Expected archived v12 CLI'
    }
    foreach ($size in @(10, 100, 1000)) {
        $project = Join-Path $PSScriptRoot "map-cases\map-$size"
        $sourcePath = Join-Path $project 'src\main.qi'
        $sourceHash = (Get-FileHash -LiteralPath $sourcePath -Algorithm SHA256).Hash.ToLowerInvariant()
        $run = Invoke-Cli "map-$size-run" $project @('run', '--bounded', '--metrics')
        $metricsText = if ($run.exit_code -eq 0) { $run.stdout } else { $run.stderr }
        $metrics = $metricsText | ConvertFrom-Json
        if ($metrics.metrics_format_version -ne 1 -or $null -eq $metrics.usage.instructions) {
            throw "Invalid metrics for size $size"
        }
        if ($run.exit_code -eq 0) {
            if ($metrics.outcome -ne 'ok') {
                throw "Success outcome mismatch for $size"
            }
        } else {
            if ($metrics.outcome -ne 'runtime_error' -or $metrics.error -notmatch 'LYI5021|LYI5023|LYI5025') {
                throw "Unexpected execution failure for $size"
            }
        }
        if ($size -eq 10 -and $run.exit_code -ne 0) {
            throw '10-entry baseline must complete its correctness assertions'
        }
        $artifact = Join-Path $evidenceRoot "map-$size-v12.lybc"
        $build = Invoke-Cli "map-$size-build" $project @('build', '--out', $artifact)
        if ($build.exit_code -ne 0) {
            throw "Artifact build failed for $size"
        }
        $bytes = [System.IO.File]::ReadAllBytes($artifact)
        if ($bytes.Length -lt 8 -or [System.Text.Encoding]::ASCII.GetString($bytes, 0, 6) -ne "LYIBC`0" -or [BitConverter]::ToUInt16($bytes, 6) -ne 12) {
            throw 'Expected actual v12 artifact envelope'
        }
        $identityPath = [System.IO.Path]::ChangeExtension($artifact, 'qi.json')
        $identity = Get-Content -LiteralPath $identityPath -Raw | ConvertFrom-Json
        if ($identity.artifact_format -ne 12) {
            throw 'Identity format mismatch'
        }
        $artifactHash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($artifactHash -ne $identity.artifact_sha256) {
            throw 'Artifact SHA256 mismatch'
        }
        $samples.Add([pscustomobject]@{
            entries = $size
            source = $sourcePath
            source_sha256 = $sourceHash
            outcome = $metrics.outcome
            exit_code = $run.exit_code
            process_elapsed_ms = $run.process_elapsed_ms
            metrics = $metrics
            artifact = $artifact
            artifact_sha256 = $artifactHash
            artifact_format = 12
            build_elapsed_ms = $build.process_elapsed_ms
        })
    }
    if ((Get-FileHash -LiteralPath $QiPath -Algorithm SHA256).Hash.ToLowerInvariant() -ne $oldHash) {
        throw 'Archived CLI binary changed during capture'
    }
    Save-Result 'passed'
    Write-Output 'PASS archived v12 CLI Map 10/100/1000 measurements and verified artifacts'
} catch {
    Save-Result 'failed' $_.Exception.Message
    throw
}
