param(
    [Parameter(Mandatory = $true)][string] $CodePath,
    [Parameter(Mandatory = $true)][string] $QiPath,
    [Parameter(Mandatory = $true)][string] $OutputDirectory
)

$ErrorActionPreference = 'Stop'
$smokeCodePath = (Resolve-Path -LiteralPath $CodePath).Path
$smokeQiPath = (Resolve-Path -LiteralPath $QiPath).Path
$smokeRoot = [System.IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $smokeRoot) { throw 'The smoke output directory must be new.' }
$smokeExtensionRoot = [System.IO.Directory]::GetParent($PSScriptRoot).FullName
$smokeTestsPath = Join-Path $PSScriptRoot 'vscode-smoke.cjs'
$smokeWorkspace = Join-Path $smokeRoot 'workspace'
$smokeUserData = Join-Path $smokeRoot 'user-data'
$smokeExtensions = Join-Path $smokeRoot 'extensions'
foreach ($smokeDirectory in @((Join-Path $smokeWorkspace 'src'), (Join-Path $smokeWorkspace '.vscode'), (Join-Path $smokeUserData 'User'), $smokeExtensions)) {
    [System.IO.Directory]::CreateDirectory($smokeDirectory) | Out-Null
}
$smokeUtf8 = [System.Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText((Join-Path $smokeWorkspace 'qi.toml'), "[project]`nname = 'vscode_smoke'`n", $smokeUtf8)
$smokeSource = @'
fun helper(value: Int) -> Int {
    return value + 1
}
fun main() {
    println(helper(4))
}
'@
[System.IO.File]::WriteAllText((Join-Path $smokeWorkspace 'src\main.qi'), $smokeSource, $smokeUtf8)
$smokeWorkspaceSettings = @{ 'qi.executablePath' = $smokeQiPath; 'qi.traceServer' = $true } | ConvertTo-Json
[System.IO.File]::WriteAllText((Join-Path $smokeWorkspace '.vscode\settings.json'), $smokeWorkspaceSettings, $smokeUtf8)
$smokeUserSettings = @{
    'update.mode' = 'none'
    'extensions.autoUpdate' = $false
    'extensions.autoCheckUpdates' = $false
    'telemetry.telemetryLevel' = 'off'
    'workbench.startupEditor' = 'none'
    'security.workspace.trust.enabled' = $false
    'debug.internalConsoleOptions' = 'neverOpen'
} | ConvertTo-Json
[System.IO.File]::WriteAllText((Join-Path $smokeUserData 'User\settings.json'), $smokeUserSettings, $smokeUtf8)
$smokeResultPath = Join-Path $smokeRoot 'result.json'
$smokeArguments = @(
    '--new-window', '--disable-gpu', '--disable-workspace-trust', '--disable-extensions',
    '--skip-welcome', '--skip-release-notes', '--skip-add-to-recently-opened',
    ('--user-data-dir=' + $smokeUserData), ('--extensions-dir=' + $smokeExtensions),
    ('--extensionDevelopmentPath=' + $smokeExtensionRoot), ('--extensionTestsPath=' + $smokeTestsPath),
    $smokeWorkspace
)
$smokeArgumentLine = ($smokeArguments | ForEach-Object { '"' + $_ + '"' }) -join ' '
$smokePreviousResult = $env:QI_VSCODE_SMOKE_RESULT
$smokePreviousNodeMode = $env:ELECTRON_RUN_AS_NODE
try {
    $env:QI_VSCODE_SMOKE_RESULT = $smokeResultPath
    Remove-Item -LiteralPath 'Env:\ELECTRON_RUN_AS_NODE' -ErrorAction SilentlyContinue
    $smokeProcess = Start-Process -FilePath $smokeCodePath -ArgumentList $smokeArgumentLine -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput (Join-Path $smokeRoot 'stdout.log') -RedirectStandardError (Join-Path $smokeRoot 'stderr.log')
} finally {
    $env:QI_VSCODE_SMOKE_RESULT = $smokePreviousResult
    $env:ELECTRON_RUN_AS_NODE = $smokePreviousNodeMode
}
Write-Output ('Isolated VS Code smoke process ' + $smokeProcess.Id + ', evidence ' + $smokeRoot)
$smokeDeadline = [DateTime]::UtcNow.AddSeconds(180)
while (-not $smokeProcess.HasExited) {
    if ([DateTime]::UtcNow -ge $smokeDeadline) {
        $smokeProcess.Kill()
        throw 'The isolated VS Code smoke exceeded 180 seconds.'
    }
    Start-Sleep -Milliseconds 200
    $smokeProcess.Refresh()
}
$smokeProcess.WaitForExit()
if (-not (Test-Path -LiteralPath $smokeResultPath)) { throw ('VS Code did not write a smoke result. Inspect logs in ' + $smokeRoot) }
$smokeResult = Get-Content -LiteralPath $smokeResultPath -Raw | ConvertFrom-Json
if ($smokeProcess.ExitCode -ne 0 -or $smokeResult.status -ne 'passed') {
    throw ('VS Code smoke failed. Inspect ' + $smokeResultPath)
}
Get-Content -LiteralPath $smokeResultPath -Raw | Write-Output
