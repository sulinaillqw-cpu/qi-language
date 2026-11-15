[CmdletBinding()]
param(
    [string]$GoPath = '',
    [string]$DotnetPath = 'C:\Program Files\dotnet\dotnet.exe',
    [string]$CsharpProject = '',
    [string]$CsharpAssembly = 'InspectionComparison.dll',
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [ValidateRange(1, 20)][int]$Samples = 3,
    [int]$RequirementsVersion = 382,
    [int]$ChangeEvent = 381
)

$ErrorActionPreference = 'Stop'
$repositoryRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$fixtureRoot = Join-Path $repositoryRoot 'verification\inspection-records\fixtures'
$manifestPath = Join-Path $fixtureRoot 'manifest.json'
if (-not $GoPath) {
    $GoPath = Join-Path $repositoryRoot 'target\verification\tools\go1.27.4\go\bin\go.exe'
}
if (-not $CsharpProject) {
    $CsharpProject = Join-Path $PSScriptRoot 'csharp\InspectionComparison.csproj'
}
$evidenceRoot = [System.IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $evidenceRoot) {
    throw "Output directory already exists: $evidenceRoot"
}
foreach ($required in @($GoPath, $DotnetPath, $CsharpProject, $manifestPath)) {
    if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
        throw "Required input does not exist: $required"
    }
}
New-Item -ItemType Directory -Path $evidenceRoot | Out-Null
$started = [DateTime]::UtcNow
$processes = [System.Collections.Generic.List[object]]::new()
$runResults = [System.Collections.Generic.List[object]]::new()

function Get-SourceIdentity([string]$Directory, [string[]]$Extensions) {
    $directoryPath = [System.IO.Path]::GetFullPath($Directory)
    $files = @(Get-ChildItem -LiteralPath $directoryPath -Recurse -File |
        Where-Object { $_.Extension -in $Extensions -and $_.FullName -notmatch '[\\/](bin|obj)[\\/]' } |
        Sort-Object FullName)
    $identities = @($files | ForEach-Object {
        [pscustomobject]@{
            path = [System.IO.Path]::GetRelativePath($directoryPath, $_.FullName).Replace('\', '/')
            bytes = $_.Length
            lines = [System.IO.File]::ReadAllLines($_.FullName).Count
            sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        }
    })
    $identityText = ($identities | ForEach-Object { "$($_.path)`t$($_.sha256)" }) -join "`n"
    $identityHash = [Convert]::ToHexString([System.Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($identityText))).ToLowerInvariant()
    return [pscustomobject]@{ sha256 = $identityHash; files = $identities; total_lines = ($identities | Measure-Object lines -Sum).Sum }
}

function Invoke-MeasuredProcess([string]$Name, [string]$Executable, [string[]]$Arguments, [string]$WorkingDirectory, [int]$TimeoutSeconds = 120, [hashtable]$Environment = @{}) {
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = $Executable
    $startInfo.WorkingDirectory = $WorkingDirectory
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    foreach ($argument in $Arguments) { $startInfo.ArgumentList.Add($argument) }
    foreach ($entry in $Environment.GetEnumerator()) { $startInfo.Environment[$entry.Key] = $entry.Value }
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $process = [System.Diagnostics.Process]::Start($startInfo)
    $standardOutput = $process.StandardOutput.ReadToEndAsync()
    $standardError = $process.StandardError.ReadToEndAsync()
    $timedOut = -not $process.WaitForExit($TimeoutSeconds * 1000)
    if ($timedOut) {
        $process.Kill($true)
        $process.WaitForExit()
    }
    $clock.Stop()
    $stdoutPath = Join-Path $evidenceRoot "$Name.stdout.log"
    $stderrPath = Join-Path $evidenceRoot "$Name.stderr.log"
    [System.IO.File]::WriteAllText($stdoutPath, $standardOutput.GetAwaiter().GetResult(), [Text.UTF8Encoding]::new($false))
    [System.IO.File]::WriteAllText($stderrPath, $standardError.GetAwaiter().GetResult(), [Text.UTF8Encoding]::new($false))
    $measurement = [pscustomobject]@{
        name = $Name
        executable = $Executable
        arguments = $Arguments
        working_directory = $WorkingDirectory
        exit_code = $process.ExitCode
        timed_out = $timedOut
        elapsed_ms = $clock.Elapsed.TotalMilliseconds
        stdout = $stdoutPath
        stderr = $stderrPath
    }
    $processes.Add($measurement)
    $process.Dispose()
    if ($timedOut -or $measurement.exit_code -ne 0) {
        throw "$Name failed with exit $($measurement.exit_code), timeout $timedOut. See $stderrPath"
    }
    return $measurement
}

function Save-Json([string]$Path, [object]$Value) {
    $Value | ConvertTo-Json -Depth 30 | Set-Content -LiteralPath $Path -Encoding utf8
}

$fixtureIdentity = Get-SourceIdentity $fixtureRoot @('.json', '.bytes', '.py')
$goIdentity = Get-SourceIdentity (Join-Path $PSScriptRoot 'go') @('.go', '.mod')
$csharpIdentity = Get-SourceIdentity (Split-Path -Parent $CsharpProject) @('.cs', '.csproj', '.json')
$goExecutable = Join-Path $evidenceRoot 'inspection-go.exe'
$csharpOutput = Join-Path $evidenceRoot 'csharp-build'
$goCache = Join-Path $repositoryRoot 'target\verification\comparisons-go-cache'
$goEnvironment = @{ GOTOOLCHAIN = 'local'; GOCACHE = $goCache }
$dotnetEnvironment = @{ DOTNET_CLI_TELEMETRY_OPTOUT = '1'; DOTNET_SKIP_FIRST_TIME_EXPERIENCE = '1'; DOTNET_CLI_WORKLOAD_UPDATE_NOTIFY_DISABLE = 'true'; DOTNET_NOLOGO = '1' }

try {
    $goVersion = Invoke-MeasuredProcess 'go-version' $GoPath @('version') $evidenceRoot
    $csharpDirectory = Split-Path -Parent $CsharpProject
    $dotnetVersion = Invoke-MeasuredProcess 'dotnet-version' $DotnetPath @('--version') $csharpDirectory
    $dotnetInfo = Invoke-MeasuredProcess 'dotnet-info' $DotnetPath @('--info') $csharpDirectory
    $goSetupPath = Join-Path (Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $GoPath))) 'setup.json'
    $goSetup = if (Test-Path -LiteralPath $goSetupPath -PathType Leaf) { Get-Content -LiteralPath $goSetupPath -Raw | ConvertFrom-Json } else { $null }
    $environmentInfo = [pscustomobject]@{
        os = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription
        architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        processor = @(Get-CimInstance Win32_Processor | Select-Object Name, NumberOfCores, NumberOfLogicalProcessors)
        logical_processors = [Environment]::ProcessorCount
        powershell = $PSVersionTable.PSVersion.ToString()
        go_version = [System.IO.File]::ReadAllText($goVersion.stdout).Trim()
        dotnet_sdk = [System.IO.File]::ReadAllText($dotnetVersion.stdout).Trim()
        go_cache = $goCache
        go_cache_condition = 'reused local cache after first measured build'
        csharp_build_condition = 'new per-run output and intermediate directories'
        dependency_scope = 'Go standard library and .NET base class library only'
        go_tool_setup = $goSetup
        dotnet_tool_setup = 'existing installation, original installation time unmeasured'
        active_hours = $null
    }
    Save-Json (Join-Path $evidenceRoot 'environment.json') $environmentInfo
    Save-Json (Join-Path $evidenceRoot 'source-identities.json') ([pscustomobject]@{ fixtures = $fixtureIdentity; go = $goIdentity; csharp = $csharpIdentity })
    $goBuild = Invoke-MeasuredProcess 'go-build' $GoPath @('build', '-trimpath', '-o', $goExecutable, '.') (Join-Path $PSScriptRoot 'go') 180 $goEnvironment
    $csharpBuild = Invoke-MeasuredProcess 'csharp-build' $DotnetPath @('build', $CsharpProject, '--configuration', 'Release', '--output', $csharpOutput, '--artifacts-path', (Join-Path $evidenceRoot 'csharp-artifacts'), '--disable-build-servers', '-p:UseSharedCompilation=false', '-p:NuGetAudit=false') $csharpDirectory 180 $dotnetEnvironment
    $csharpDll = Join-Path $csharpOutput $CsharpAssembly
    if (-not (Test-Path -LiteralPath $csharpDll -PathType Leaf)) { throw "C# assembly missing: $csharpDll" }
    $binaryHashes = [pscustomobject]@{
        go = (Get-FileHash -LiteralPath $goExecutable -Algorithm SHA256).Hash.ToLowerInvariant()
        csharp_dll = (Get-FileHash -LiteralPath $csharpDll -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    Save-Json (Join-Path $evidenceRoot 'binary-identities.json') $binaryHashes
    for ($sample = 1; $sample -le $Samples; $sample++) {
        foreach ($implementation in @('Go', 'C#')) {
            $name = if ($implementation -eq 'Go') { "go-fixtures-$sample" } else { "csharp-fixtures-$sample" }
            $reportPath = Join-Path $evidenceRoot "$name.json"
            if ($implementation -eq 'Go') {
                $measurement = Invoke-MeasuredProcess $name $goExecutable @('fixtures', $manifestPath, $reportPath) $env:WINDIR 30
            } else {
                $measurement = Invoke-MeasuredProcess $name $DotnetPath @($csharpDll, 'fixtures', $manifestPath, $reportPath) $env:WINDIR 30 $dotnetEnvironment
            }
            $report = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
            if ($report.status -ne 'passed' -or $report.snapshot_cases -ne 74 -or $report.operation_suites -ne 4 -or $report.operation_steps -ne 25 -or $report.failures -ne 0 -or @($report.cases).Count -ne 99) {
                throw "$name report failed acceptance counts"
            }
            if (@($report.cases | Where-Object status -ne 'passed').Count -gt 0) { throw "$name contains failed case results" }
            $runResults.Add([pscustomobject]@{ implementation = $implementation; sample = $sample; process_elapsed_ms = $measurement.elapsed_ms; internal_elapsed_ms = $report.elapsed_ms; report = $reportPath; status = $report.status })
        }
    }
    $afterFixtureIdentity = Get-SourceIdentity $fixtureRoot @('.json', '.bytes', '.py')
    if ($afterFixtureIdentity.sha256 -ne $fixtureIdentity.sha256) { throw 'Original fixture files changed during comparison' }
    $costRows = foreach ($implementation in @('Go', 'C#')) {
        $isGo = $implementation -eq 'Go'
        $identity = if ($isGo) { $goIdentity } else { $csharpIdentity }
        $build = if ($isGo) { $goBuild } else { $csharpBuild }
        $runtime = if ($isGo) { $environmentInfo.go_version } else { ".NET SDK $($environmentInfo.dotnet_sdk)" }
        $binary = if ($isGo) { $binaryHashes.go } else { $binaryHashes.csharp_dll }
        $implementationRuns = @($runResults | Where-Object implementation -eq $implementation)
        [pscustomobject]@{
            implementation = $implementation
            requirements_version = $RequirementsVersion
            change_event = $ChangeEvent
            phase = 'business_logic'
            status = 'shared_fixture_verified'
            requirements_baseline = 'docs/inspection-records/SPEC.md@2026-11-14;fixtures/manifest.json'
            source_revision = $identity.sha256
            environment_id = "$($environmentInfo.os);$runtime"
            device_target = 'Windows-x64-development CLI'
            active_hours = ''
            code_added_lines = $identity.total_lines
            code_changed_lines = ''
            dependency_changes = 'standard library only'
            build_identity = $binary
            build_elapsed_ms = $build.elapsed_ms
            process_samples_ms = ($implementationRuns.process_elapsed_ms -join '|')
            internal_samples_ms = ($implementationRuns.internal_elapsed_ms -join '|')
            change_summary = 'Strict UTF8 JSON codec and in-memory add/edit/filter/export/restore/cancel business operations'
            evidence_path = $evidenceRoot
            recorded_at = [DateTime]::UtcNow.ToString('o')
            notes = '74 snapshots and 25 operation steps per sample. Active human hours unmeasured. SQLite/session persistence/UI/Android/packaged application not implemented in this baseline. Source line count includes fixture adapter and project metadata.'
        }
    }
    $costRows | Export-Csv -LiteralPath (Join-Path $evidenceRoot 'cost-record.csv') -NoTypeInformation -Encoding utf8BOM
    Save-Json (Join-Path $evidenceRoot 'result.json') ([pscustomobject]@{
        status = 'passed'
        requirements_version = $RequirementsVersion
        change_event = $ChangeEvent
        started_utc = $started.ToString('o')
        completed_utc = [DateTime]::UtcNow.ToString('o')
        scope = 'Strict JSON and in-memory business fixture baseline'
        fixture_identity = $fixtureIdentity.sha256
        fixture_manifest_sha256 = (Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant()
        source_identity_go = $goIdentity.sha256
        source_identity_csharp = $csharpIdentity.sha256
        original_fixtures_unchanged = $true
        samples_per_implementation = $Samples
        snapshot_cases_per_sample = 74
        operation_steps_per_sample = 25
        results = $runResults
        processes = $processes
    })
    Write-Output "PASS Go and C# each 74 snapshots and 25 steps across $Samples process samples"
} catch {
    Save-Json (Join-Path $evidenceRoot 'result.json') ([pscustomobject]@{ status = 'failed'; requirements_version = $RequirementsVersion; change_event = $ChangeEvent; started_utc = $started.ToString('o'); failed_utc = [DateTime]::UtcNow.ToString('o'); error = $_.Exception.Message; results = $runResults; processes = $processes })
    throw
}
