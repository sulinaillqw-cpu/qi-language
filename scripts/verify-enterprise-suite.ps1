<#
.SYNOPSIS
Unified offline enterprise verification gate for Qi Language:
Rust workspace + release binaries/DLLs + qi_std + Python/Node/.NET/Java SDKs +
flagship enterprise demos + MCP Guardrail Proxy + 10k replay / 40k soak benchmark.
#>
param(
    [string]$OutputDirectory = "",
    [switch]$Offline,
    [switch]$SkipRustWorkspaceTests,
    [switch]$SkipSoakBenchmark
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$UserCargoBin = if ($env:USERPROFILE) { Join-Path $env:USERPROFILE ".cargo\bin" } else { "" }
if ($UserCargoBin -and (Test-Path $UserCargoBin)) {
    $env:PATH = "$UserCargoBin;" + $env:PATH
}
$CargoMode = if ($Offline) { "--offline" } else { "--locked" }

if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $OutputDirectory = Join-Path $RepoRoot "target\verification\enterprise-suite"
}
New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null

$Results = [System.Collections.Generic.List[object]]::new()
$AllPassed = $true

function Invoke-GateStep {
    param(
        [string]$Name,
        [scriptblock]$Action
    )
    Write-Host "==> [$Name]" -ForegroundColor Cyan
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $exitCode = 0
    $logPath = Join-Path $OutputDirectory ($Name -replace '[^A-Za-z0-9_-]', '_')
    $logFile = "$logPath.log"
    try {
        & $Action 2>&1 | Tee-Object -FilePath $logFile | Out-Null
        if ($null -ne $LASTEXITCODE) {
            $exitCode = $LASTEXITCODE
        }
    } catch {
        $_ | Out-File -FilePath $logFile -Append -Encoding utf8
        $exitCode = 1
    }
    $sw.Stop()
    $ok = ($exitCode -eq 0)
    if (-not $ok) { $script:AllPassed = $false }
    $status = if ($ok) { "PASS" } else { "FAIL (exit $exitCode)" }
    $color = if ($ok) { "Green" } else { "Red" }
    Write-Host "    $status ($([math]::Round($sw.Elapsed.TotalSeconds, 2))s) -> $logFile" -ForegroundColor $color
    if (-not $ok -and (Test-Path $logFile)) {
        Write-Host "    --- tail of $logFile ---" -ForegroundColor DarkYellow
        Get-Content -Path $logFile -Tail 35 | ForEach-Object { Write-Host "    $_" }
    }
    $Results.Add([PSCustomObject]@{
        name        = $Name
        passed      = $ok
        exit_code   = $exitCode
        duration_s  = [math]::Round($sw.Elapsed.TotalSeconds, 3)
        log_file    = $logFile
    })
}

Push-Location $RepoRoot
try {
    if (-not $SkipRustWorkspaceTests) {
        Invoke-GateStep "rust_workspace_tests" {
            cargo test --workspace --exclude qi_inspection_core -j 2 $CargoMode
        }

        # Match scripts/ci-contract.json: qi_inspection_core capacity_profile requires release optimization.
        Invoke-GateStep "rust_inspection_core_release_tests" {
            cargo test -p qi_inspection_core --release -j 2 $CargoMode
        }
    }

    Invoke-GateStep "rust_release_builds" {
        cargo build --release -j 2 -p qi_cli -p qi_runtime_capi -p qi_runtime_jni -p qi_runtime_napi $CargoMode
    }

    Invoke-GateStep "qi_std_tests" {
        Push-Location (Join-Path $RepoRoot "libraries\qi_std")
        try {
            & (Join-Path $RepoRoot "target\release\qi.exe") test
        } finally {
            Pop-Location
        }
    }

    Invoke-GateStep "sdk_python_ctypes" {
        python (Join-Path $RepoRoot "sdk\python\test_qi_runtime.py")
    }

    Invoke-GateStep "sdk_node_napi" {
        node (Join-Path $RepoRoot "sdk\node\test_qi_runtime.mjs")
    }

    Invoke-GateStep "sdk_dotnet_pinvoke" {
        dotnet run --project (Join-Path $RepoRoot "sdk\dotnet\QiRuntime\QiRuntime.csproj")
    }

    Invoke-GateStep "sdk_java_jni" {
        $outDir = Join-Path $RepoRoot "sdk\java\out"
        New-Item -ItemType Directory -Force -Path $outDir | Out-Null
        javac -d $outDir (Get-ChildItem (Join-Path $RepoRoot "sdk\java\src\dev\qi\runtime\*.java")).FullName
        if ($LASTEXITCODE -eq 0) {
            java -cp $outDir dev.qi.runtime.QiSmokeTest
        }
    }

    Invoke-GateStep "demo_ai_guardrail" {
        python (Join-Path $RepoRoot "examples\python_ai_agent_guardrail\demo_guardrail.py")
    }

    Invoke-GateStep "demo_guardrail_middleware_replay" {
        python (Join-Path $RepoRoot "examples\python_ai_agent_guardrail\demo_middleware_replay.py")
    }

    Invoke-GateStep "demo_crm_cmdb_gateway" {
        python (Join-Path $RepoRoot "examples\python_crm_cmdb_gateway\demo_gateway.py")
    }

    Invoke-GateStep "demo_http_signed_lybc_autorollback" {
        python (Join-Path $RepoRoot "examples\python_crm_cmdb_gateway\demo_http_pull_hotswap.py")
    }

    Invoke-GateStep "mcp_guardrail_proxy_e2e" {
        node (Join-Path $RepoRoot "examples\mcp_guardrail_proxy\test_mcp_proxy.mjs")
    }

    Invoke-GateStep "mcp_http_sse_gateway_e2e" {
        node (Join-Path $RepoRoot "examples\mcp_guardrail_proxy\test_mcp_http_gateway.mjs")
    }

    Invoke-GateStep "official_ai_security_policy_pack_replay" {
        & (Join-Path $RepoRoot "target\release\qi.exe") replay `
            --source (Join-Path $RepoRoot "policies\ai_agent_security_pack.qi") `
            --dataset (Join-Path $RepoRoot "policies\golden_ai_agent_security_pack.jsonl")
    }

    Invoke-GateStep "modular_policy_packs_replay" {
        $qiExe = Join-Path $RepoRoot "target\release\qi.exe"
        foreach ($pack in @("sql_readonly", "ssrf_egress", "dlp_secret", "finance_spend", "prompt_injection", "pii_redaction")) {
            & $qiExe replay `
                --source (Join-Path $RepoRoot "policies\packs\$pack.qi") `
                --dataset (Join-Path $RepoRoot "policies\packs\golden_$pack.jsonl")
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
    }

    Invoke-GateStep "moat_non_regression_gate" {
        python (Join-Path $RepoRoot "scripts\verify-no-regression.py") `
            --qi-bin (Join-Path $RepoRoot "target\release\qi.exe") `
            --with-release-perf
    }

    Invoke-GateStep "ai_framework_integrations_e2e" {
        python (Join-Path $RepoRoot "examples\integrations\test_integrations.py")
    }

    Invoke-GateStep "prebuilt_sdk_wheel_and_tarball_verify" {
        python (Join-Path $RepoRoot "scripts\stage-release-archive.py") `
            --version 1.4.0 --target windows-x64 --package-sdks --verify-wheel
    }

    Invoke-GateStep "vscode_extension_protocol_and_commands" {
        $prevBin = $env:QI_TEST_BIN
        $env:QI_TEST_BIN = (Join-Path $RepoRoot "target\release\qi.exe")
        try {
            node --test `
                (Join-Path $RepoRoot "editors\vscode-qi\test\protocol.test.cjs") `
                (Join-Path $RepoRoot "editors\vscode-qi\test\commands.test.cjs")
        } finally {
            $env:QI_TEST_BIN = $prevBin
        }
    }

    if (-not $SkipSoakBenchmark) {
        Invoke-GateStep "benchmark_10k_replay_and_40k_soak" {
            python (Join-Path $RepoRoot "verification\benchmark_10k_soak.py")
        }
    }
} finally {
    Pop-Location
}

$Receipt = [PSCustomObject]@{
    timestamp_utc = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    repo_root     = $RepoRoot
    all_passed    = $AllPassed
    unverified_on_this_host = @(
        "Go cgo SDK & Go HTTP gateway (verified in Ubuntu x64 and macOS arm64 GitHub CI)",
        "macOS Swift/XCFramework bridge (verified in macOS arm64 GitHub CI)",
        "Physical ARM64 / 16 KiB Android hardware device",
        "Physical iOS hardware device"
    )
    steps         = $Results
}

$ReceiptPath = Join-Path $OutputDirectory "result.json"
$Receipt | ConvertTo-Json -Depth 6 | Set-Content -Path $ReceiptPath -Encoding utf8
Write-Host ""
Write-Host "Enterprise verification receipt written to: $ReceiptPath" -ForegroundColor Yellow

if (-not $AllPassed) {
    Write-Error "One or more enterprise verification gates failed."
    exit 1
}
Write-Host "ENTERPRISE_SUITE_ALL_GREEN" -ForegroundColor Green
exit 0
