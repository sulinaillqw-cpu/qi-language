# Shared helpers for core and platform acceptance.
function Write-CIJson([string]$Path, $Value) {
    [IO.File]::WriteAllText($Path, ($Value | ConvertTo-Json -Depth 40), [Text.UTF8Encoding]::new($false))
}

function Get-CIIdentity([string]$Path) {
    $file = Get-Item -LiteralPath $Path -ErrorAction Stop
    [pscustomobject]@{ path = $file.FullName; bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
}

function Resolve-CIPythonPath([string]$RequestedPath) {
    if ($RequestedPath) {
        $command = Get-Command $RequestedPath -CommandType Application -ErrorAction Stop
    } else {
        $command = @('py','python','python3') | ForEach-Object { Get-Command $_ -CommandType Application -ErrorAction SilentlyContinue } | Select-Object -First 1
        if (-not $command) { throw 'Python 3.11+ is required through py, python or PythonPath' }
    }
    if ([IO.Path]::GetFileNameWithoutExtension($command.Source) -eq 'py') {
        $interpreter = (& $command.Source -3 -c 'import sys;print(sys.executable)') -join ''
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $interpreter -PathType Leaf)) { throw 'Cannot resolve the Python 3 interpreter from py -3' }
        return $interpreter
    }
    $command.Source
}

function Get-CISourceInventory([string]$ProjectRoot, [string]$SharedRoot) {
    $entries = [Collections.Generic.List[object]]::new()
    $roots = @(
        @{ group = 'qi'; root = $ProjectRoot; paths = @('crates/qi_frontend','crates/qi_cli','crates/qi_app_runner','crates/qi_host_sdk','crates/qi_inspection_core','crates/qi_inspection_desktop','crates/qi_inspection_android','apps/inspection-records','apps/config-checker','libraries/qi_std','verification/artifact-v10','verification/config-checker/fixtures','verification/for-semantics','verification/inspection-records/fixtures','verification/inspection-records/upgrade-v1/fixtures','verification/inspection-records/windows-acceptance','platforms/inspection-android/app/src/main','platforms/inspection-android/app/src/androidTest','platforms/inspection-android/gradle','scripts','verification/compatibility','verification/ci-394','_ci/shared-source','.github/workflows') },
        @{ group = 'shared'; root = $SharedRoot; paths = @('crates') }
    )
    $roots[0].paths += @('editors/vscode-qi','verification/releases/424','verification/releases/431','verification/ci-424')
    foreach ($workspace in $roots) {
        $files = [Collections.Generic.List[object]]::new()
        foreach ($relative in @('Cargo.toml','Cargo.lock')) { $files.Add((Get-Item -LiteralPath (Join-Path $workspace.root $relative) -ErrorAction Stop)) }
        if ($workspace.group -eq 'qi') {
            $files.Add((Get-Item -LiteralPath (Join-Path $workspace.root '.gitattributes') -ErrorAction Stop))
            $files.Add((Get-Item -LiteralPath (Join-Path $workspace.root 'verification/inspection-records/android-delete-ui-smoke.py') -ErrorAction Stop))
            foreach ($relative in @('verification/inspection-records/windows-check-388.ps1','verification/inspection-records/windows-rules-check.ps1','verification/inspection-records/windows-delete-check.ps1','verification/inspection-records/sqlite-operation-probe.py','verification/inspection-records/windows-notes-capacity-check.ps1','verification/inspection-records/notes-capacity-gui.py','verification/inspection-records/android-ui-smoke.py','platforms/inspection-android/build.gradle.kts','platforms/inspection-android/settings.gradle.kts','platforms/inspection-android/gradle.properties','platforms/inspection-android/gradlew','platforms/inspection-android/gradlew.bat','platforms/inspection-android/app/build.gradle.kts')) {
                $files.Add((Get-Item -LiteralPath (Join-Path $workspace.root $relative) -ErrorAction Stop))
            }
        }
        foreach ($relative in $workspace.paths) {
            $directory = Join-Path $workspace.root $relative
            if (-not (Test-Path -LiteralPath $directory -PathType Container)) { throw "CI source directory is missing $directory" }
            foreach ($item in Get-ChildItem -LiteralPath $directory -Recurse -Force) {
                $relativePath = [IO.Path]::GetRelativePath($workspace.root,$item.FullName).Replace('\','/')
                if ($workspace.group -eq 'qi' -and $relativePath -match '^platforms/inspection-android/app/src/main/jniLibs(?:/|$)') { continue }
                if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "CI source input uses a reparse point $($item.FullName)" }
                if ($item.Name -in @('CODEX_CONTEXT.txt','EXECUTION_BRIEF.en.md','AGENTS.md')) { continue }
                if (-not $item.PSIsContainer -and $relativePath -notmatch '(^|/)(target|__pycache__|\.git)/') { $files.Add($item) }
            }
        }
        foreach ($file in $files) {
            $id = Get-CIIdentity $file.FullName
            $entries.Add([pscustomobject]@{ group = $workspace.group; path = [IO.Path]::GetRelativePath($workspace.root,$file.FullName).Replace('\','/'); bytes = $id.bytes; sha256 = $id.sha256 })
        }
    }
    $sorted = @($entries | Sort-Object group,path)
    $canonical = $sorted | ConvertTo-Json -Depth 5 -Compress
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($canonical))).ToLowerInvariant()
    [pscustomobject]@{ sha256 = $digest; files = $sorted; file_count = $sorted.Count }
}

function Invoke-CINative([string]$Executable, [string[]]$Arguments, [string]$LogPath) {
    $lines = [Collections.Generic.List[string]]::new()
    $watch = [Diagnostics.Stopwatch]::StartNew()
    & $Executable @Arguments 2>&1 | ForEach-Object { $line = $_.ToString(); $lines.Add($line); Write-Host $line }
    $nativeExit = $LASTEXITCODE
    $watch.Stop()
    [IO.File]::WriteAllLines($LogPath,$lines,[Text.UTF8Encoding]::new($false))
    [pscustomobject]@{ executable = $Executable; arguments = $Arguments; exit_code = $nativeExit; elapsed_ms = $watch.Elapsed.TotalMilliseconds; log_path = $LogPath; lines = @($lines) }
}

function Assert-CINative($Process, [string]$Name) {
    if ($Process.exit_code -ne 0) {
        $failure = [Exception]::new("$Name failed with exit $($Process.exit_code)")
        $failure.Data['NativeExitCode'] = $Process.exit_code
        throw $failure
    }
}

function Assert-CIAndroidEmulator($Preflight, [string]$Serial, [string]$ApkSha256) {
    $facts = $Preflight.device_facts
    if ($Preflight.status -ne 'preflight_passed' -or -not $Preflight.preflight_passed -or $Preflight.ui_status -ne 'not_run') { throw 'Android read-only preflight did not pass' }
    if ($Serial -notmatch '^emulator-[0-9]+$' -or $facts.serial -cne $Serial -or $facts.physical -ne $false) { throw 'Android CI requires the explicitly selected emulator serial' }
    if (@($facts.properties.'ro.kernel.qemu',$facts.properties.'ro.boot.qemu') -notcontains '1') { throw 'Android CI requires an observed qemu emulator flag' }
    if ($facts.api -ne 35 -or @($facts.abis) -notcontains 'x86_64') { throw 'Android CI requires the API35 x86_64 emulator baseline' }
    if ($Preflight.apk_sha256 -ine $ApkSha256) { throw 'Android preflight APK identity differs from this build' }
}

function Read-CITestOutput([string[]]$Lines, [string]$Package, $Contract) {
    $targets = [Collections.Generic.List[object]]::new()
    $ignored = [Collections.Generic.List[object]]::new()
    # Cargo target names use stderr while libtest results use stdout. Their
    # relative arrival can differ, but each stream preserves target order.
    $names = [Collections.Generic.List[string]]::new()
    foreach ($line in $Lines) {
        if ($line -match '^\s*Running unittests src[\\/]lib\.rs ') { $names.Add('lib') }
        elseif ($line -match '^\s*Running unittests src[\\/]main\.rs ') { $names.Add('bin') }
        elseif ($line -match '^\s*Running tests[\\/](?<name>[^\\/]+)\.rs ') { $names.Add('test:' + $Matches.name) }
        elseif ($line -match '^\s*Doc-tests ') { $names.Add('doc') }
    }
    foreach ($line in $Lines) {
        $current = if ($targets.Count -lt $names.Count) { $names[$targets.Count] } else { $null }
        if ($line -match '^test (?<name>\S+) \.\.\. ignored(?:, (?<reason>.*))?$') {
            if (-not $current) { throw "Unassociated ignored test in $Package" }
            $ignored.Add([pscustomobject]@{target=$current;name=$Matches.name;reason=$Matches.reason})
        }
        elseif ($line -match '^test result: (?<status>ok|FAILED)\. (?<passed>\d+) passed; (?<failed>\d+) failed; (?<ignored>\d+) ignored; .*?(?<filtered>\d+) filtered out;') {
            if (-not $current) { throw "Unassociated libtest summary in $Package" }
            if ($Matches.status -ne 'ok' -or [int]$Matches.failed -ne 0 -or [int]$Matches.filtered -ne 0) { throw "Failed or filtered test target in $Package/$current" }
            if (@($targets | Where-Object target -eq $current).Count) { throw "Duplicate test summary in $Package/$current" }
            $targets.Add([pscustomobject]@{target=$current;passed=[int]$Matches.passed;failed=[int]$Matches.failed;ignored=[int]$Matches.ignored;filtered=[int]$Matches.filtered})
        }
    }
    if (-not $targets.Count) { throw "No libtest summaries in $Package" }
    if ($targets.Count -ne $names.Count) { throw "Missing libtest summary in $Package" }
    foreach ($required in $Contract.targets) {
        $actual = @($targets | Where-Object target -eq $required.name)
        if ($actual.Count -ne 1 -or $actual[0].passed -lt $required.minimum_passed) { throw "Missing or insufficient tests in $Package/$($required.name)" }
    }
    $expectedIgnored = @($Contract.ignored)
    if (($targets | Measure-Object ignored -Sum).Sum -ne $expectedIgnored.Count -or $ignored.Count -ne $expectedIgnored.Count) { throw "Ignored test count differs from the reviewed allowlist in $Package" }
    foreach ($entry in $ignored) {
        if (@($expectedIgnored | Where-Object { $_.target -eq $entry.target -and $_.name -eq $entry.name }).Count -ne 1) { throw "Unreviewed ignored test $Package/$($entry.name)" }
    }
    [pscustomobject]@{package=$Package;passed=[int](($targets|Measure-Object passed -Sum).Sum);failed=0;ignored=$ignored;targets=@($targets);host_test_scope=$Contract.host_test_scope}
}
