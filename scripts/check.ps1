<#
.SYNOPSIS
  The full local gate: what CI runs (.github/workflows/ci.yml), offline, plus the checks that
  need local Windows tooling (self-tests, the installer's data-safety test).

.DESCRIPTION
  Stops at the first failing step. Offline throughout (`--locked --offline`), so the cargo
  registry must already hold every crate (it does after one online build).

    1. toolchain version (warns when rustc is not the pinned 1.100.1)
    2. cargo fmt --check
    3. cargo clippy -D warnings
    4. cargo test --workspace (with OBSERVATORY_REQUIRE_JUNCTION_TESTS=1 when this user can
       make a junction, so junction tests fail instead of skipping)
    5. node --test (UI tests) and the bench unit tests (Python, no models)
    6. release build of observatory-app
    7. both headless self-tests (skip with -NoSelfTests); they never open a window, use a
       temporary data folder and a fake Ollama
    8. THIRD-PARTY-NOTICES.md and THIRD-PARTY-LICENSES.txt up to date, and their Linux twins
       (THIRD-PARTY-*-linux.*; the AppImage's system-library list is checked by CI's Linux job)
    9. the uninstaller's data-safety test (scripts/test-installer-safety.ps1)
   10. the release script's dry run (scripts/test-publish-release.ps1): no key, no build, no
       network, never -Publish

  The installer itself is built and checked separately (docs/RELEASING.md).
#>
[CmdletBinding()]
param(
    [switch]$NoSelfTests,
    [int]$IdleSeconds = 10
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$repo = Split-Path -Parent $PSScriptRoot
$pinned = '1.100.1'

function Invoke-Step([string]$name, [scriptblock]$body) {
    Write-Host ''
    Write-Host "== $name" -ForegroundColor Cyan
    $start = Get-Date
    $old = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { & $body; $code = $LASTEXITCODE } finally { $ErrorActionPreference = $old }
    if ($code -ne 0) { Write-Host "FAILED: $name (exit $code)" -ForegroundColor Red; exit 1 }
    Write-Host ("ok: {0} ({1:N0} s)" -f $name, ((Get-Date) - $start).TotalSeconds) -ForegroundColor Green
}

# Final review §6: whether this user can make a folder junction (no admin needed on Windows; a
# symbolic link to a folder stands in on Linux). When it can, the link tests must not skip.
function Test-CanMakeJunction {
    $dir = Join-Path ([IO.Path]::GetTempPath()) ('observatory-junction-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
    try {
        New-Item -ItemType Directory -Path (Join-Path $dir 'target') -Force | Out-Null
        $link = Join-Path $dir 'link'
        if ($env:OS -eq 'Windows_NT') {
            & cmd /C mklink /J "$link" (Join-Path $dir 'target') | Out-Null
            $ok = ($LASTEXITCODE -eq 0)
        } else {
            New-Item -ItemType SymbolicLink -Path $link -Target (Join-Path $dir 'target') -ErrorAction Stop | Out-Null
            $ok = $true
        }
        return ($ok -and (Test-Path -LiteralPath $link))
    } catch {
        return $false
    } finally {
        $global:LASTEXITCODE = 0
        # The junction itself first (removing it never touches its target), then the rest.
        $link = Join-Path $dir 'link'
        if (Test-Path -LiteralPath $link) { [IO.Directory]::Delete($link) }
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Invoke-SelfTest([string]$name, [hashtable]$extraEnv) {
    $dir = Join-Path ([IO.Path]::GetTempPath()) ('observatory-check-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory -Path $dir | Out-Null
    $out = Join-Path $dir "$name.json"
    $saved = @{}
    $vars = @{ OBSERVATORY_SELFTEST_OUT = $out; OBSERVATORY_SELFTEST_IDLE_SECS = "$IdleSeconds" } + $extraEnv
    foreach ($k in $vars.Keys) { $saved[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $vars[$k]) }
    try {
        $p = Start-Process -FilePath (Join-Path $repo 'target\release\observatory-app.exe') -Wait -PassThru
        $code = $p.ExitCode
    } finally {
        foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) }
    }
    if ($code -ne 0) { Write-Host "self-test '$name' exited $code (report: $out)"; $global:LASTEXITCODE = 1; return }
    $report = Get-Content -LiteralPath $out -Raw | ConvertFrom-Json
    # The step time above also counts start-up and the idle CPU measurement; the app's own
    # timeout (SELFTEST_TIMEOUT in main.rs) only covers the time until the page reports.
    $page = $report.PSObject.Properties['page']
    $timings = if ($page) { $page.Value.PSObject.Properties['timings_ms'] } else { $null }
    $times = if ($timings) { ' (' + (($timings.Value.PSObject.Properties | ForEach-Object { "$($_.Name) $($_.Value) ms" }) -join ', ') + ')' } else { '' }
    $seconds = $report.PSObject.Properties['seconds_to_report']
    if ($seconds) { Write-Host ("page reported after {0:N1} s of the 30 s allowed{1}" -f $seconds.Value, $times) }
    if ($extraEnv.ContainsKey('OBSERVATORY_SELFTEST_CHAT')) {
        if (-not $report.chat_verification.ok) { Write-Host "chat_verification.ok is false: $($report.chat_verification.problems -join '; ')"; $global:LASTEXITCODE = 1; return }
        Write-Host 'chat_verification.ok = true'
    }
    Remove-Item -LiteralPath $dir -Recurse -Force
    $global:LASTEXITCODE = 0
}

Push-Location $repo
try {
    Invoke-Step 'toolchain' {
        $v = (& rustc --version)
        Write-Host $v
        if ($v -notlike "rustc $pinned *") { Write-Warning "CI pins rustc $pinned; the local version is $v" }
        $global:LASTEXITCODE = 0
    }
    Invoke-Step 'cargo fmt --check' { cargo fmt --all --check }
    Invoke-Step 'cargo clippy -D warnings' { cargo clippy --workspace --all-targets --locked --offline -- -D warnings }
    Invoke-Step 'cargo test' {
        $strict = Test-CanMakeJunction
        $savedStrict = $env:OBSERVATORY_REQUIRE_JUNCTION_TESTS
        if ($strict) {
            Write-Host 'junctions can be made here: junction tests must run (OBSERVATORY_REQUIRE_JUNCTION_TESTS=1)'
            $env:OBSERVATORY_REQUIRE_JUNCTION_TESTS = '1'
        } else {
            Write-Warning 'this user could not make a junction, so junction tests may skip (look for SKIPPED lines)'
        }
        try { cargo test --workspace --locked --offline } finally { $env:OBSERVATORY_REQUIRE_JUNCTION_TESTS = $savedStrict }
    }
    Invoke-Step 'node --test' { node --test 'app/ui/tests/*.test.js' }
    Invoke-Step 'bench unit tests' { python -I -m unittest discover -s bench -t bench -p 'test_*.py' }
    Invoke-Step 'release build' { cargo build -p observatory-app --release --locked --offline }
    if (-not $NoSelfTests) {
        Invoke-Step 'self-test (plain)' { Invoke-SelfTest 'plain' @{} }
        Invoke-Step 'self-test (chat)' { Invoke-SelfTest 'chat' @{ OBSERVATORY_SELFTEST_CHAT = '1' } }
    }
    Invoke-Step 'third-party files up to date' { & (Join-Path $PSScriptRoot 'update-third-party.ps1') -Check }
    Invoke-Step 'installer data-safety test' { & (Join-Path $PSScriptRoot 'test-installer-safety.ps1') }
    Invoke-Step 'publish-release dry run' { & (Join-Path $PSScriptRoot 'test-publish-release.ps1') }
} finally {
    Pop-Location
}
Write-Host ''
Write-Host 'All checks passed.' -ForegroundColor Green
