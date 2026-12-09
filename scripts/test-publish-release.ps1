<#
.SYNOPSIS
  Tests scripts\publish-release.ps1 without a key, a build or the network.

.DESCRIPTION
  Works in a fresh %TEMP%\observatory-publish-test-* folder with a stand-in installer (an "MZ"
  file), the test signature committed for the updater tests
  (app\src-tauri\src\updates\fixtures\update-payload.bin.sig) and a notes file. Checks:

  - the dry run writes latest.json (version, the "What changed" notes, pub_date, the
    windows-x86_64 signature and release URL) and SHA256SUMS.txt, says DRY RUN, and never runs
    gh (a stand-in gh on PATH would leave a mark);
  - it stops, with a reason and before writing anything, for: -Build without
    TAURI_SIGNING_PRIVATE_KEY_PATH, a missing, empty, non-minisign or misnamed signature, a file
    that isn't a program, missing notes;
  - the release overlay only turns on createUpdaterArtifacts, and tauri.conf.json doesn't;
  - the script only checks the key variables (set, names a file) and passes the path on: it
    never reads, copies or prints the key or the password.

  Never passes -Publish. Exit 0 = every case passed.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$root = Split-Path -Parent $PSScriptRoot
$script = Join-Path $PSScriptRoot 'publish-release.ps1'
$failures = 0
function Check([string]$name, [bool]$ok, [string]$detail = '') {
    if ($ok) { Write-Host "PASS  $name" } else { Write-Host "FAIL  $name $detail" -ForegroundColor Red; $script:failures++ }
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ('observatory-publish-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $tmp | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding($false)

# A stand-in gh: if anything ran it, the mark appears.
$fakeBin = Join-Path $tmp 'bin'
New-Item -ItemType Directory -Path $fakeBin | Out-Null
$mark = Join-Path $tmp 'gh-ran.txt'
[IO.File]::WriteAllText((Join-Path $fakeBin 'gh.cmd'), "@echo %*> `"$mark`"`r`n@exit /b 0`r`n", $utf8)

$build = Join-Path $tmp 'build'
New-Item -ItemType Directory -Path $build | Out-Null
$installer = Join-Path $build 'Observatory_9.8.7_x64-setup.exe'
$bytes = New-Object byte[] 4096
$bytes[0] = 0x4D; $bytes[1] = 0x5A
for ($i = 2; $i -lt $bytes.Length; $i++) { $bytes[$i] = [byte]($i % 251) }
[IO.File]::WriteAllBytes($installer, $bytes)
$sigText = [IO.File]::ReadAllText((Join-Path $root 'app\src-tauri\src\updates\fixtures\update-payload.bin.sig')).Trim()
[IO.File]::WriteAllText("$installer.sig", $sigText, $utf8)
$notes = Join-Path $tmp 'v9.8.7.md'
[IO.File]::WriteAllText($notes, "# Observatory 9.8.7 (2026-12-09)`n`nInstaller: ...`n`n## What changed`n`n- Updates arrive by themselves.`n- Fixed a thing.`n`n## Known issues`n`nNone.`n", $utf8)

function Invoke-Publish([string[]]$extra, [hashtable]$envVars = @{}) {
    $saved = @{}
    $all = @{ PATH = "$fakeBin;$env:PATH"; TAURI_SIGNING_PRIVATE_KEY_PATH = $null; TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $null }
    foreach ($k in $envVars.Keys) { $all[$k] = $envVars[$k] }
    foreach ($k in $all.Keys) { $saved[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $all[$k]) }
    try {
        $out = & powershell -NoProfile -ExecutionPolicy Bypass -File $script @extra 2>&1 | Out-String
        return @{ code = $LASTEXITCODE; out = $out }
    } finally {
        foreach ($k in $saved.Keys) { [Environment]::SetEnvironmentVariable($k, $saved[$k]) }
    }
}

try {
    # ---- the dry run ----
    $outDir = Join-Path $tmp 'out'
    $r = Invoke-Publish @('-Installer', $installer, '-Notes', $notes, '-OutDir', $outDir, '-Version', '9.8.7', '-PubDate', '2026-12-09T10:00:00Z')
    Check 'dry run exits 0' ($r.code -eq 0) $r.out
    Check 'dry run says so' ($r.out -match 'DRY RUN: nothing was published') $r.out
    Check 'dry run shows the gh command' ($r.out -match 'gh release create v9\.8\.7 --repo Zeadows/Observatory-releases') $r.out
    Check 'dry run never runs gh' (-not (Test-Path -LiteralPath $mark))
    $latestPath = Join-Path $outDir 'latest.json'
    Check 'latest.json written' (Test-Path -LiteralPath $latestPath)
    if (Test-Path -LiteralPath $latestPath) {
        $j = [IO.File]::ReadAllText($latestPath) | ConvertFrom-Json
        Check 'latest.json version' ($j.version -eq '9.8.7')
        Check 'latest.json notes are the What changed section' ($j.notes -eq "- Updates arrive by themselves.`n- Fixed a thing.") "got: $($j.notes)"
        Check 'latest.json pub_date' ($j.pub_date -eq '2026-12-09T10:00:00Z') "got: $($j.pub_date)"
        $w = $j.platforms.'windows-x86_64'
        Check 'latest.json signature is the .sig text' ($w.signature -eq $sigText)
        Check 'latest.json url is the release asset' ($w.url -eq 'https://github.com/Zeadows/Observatory-releases/releases/download/v9.8.7/Observatory_9.8.7_x64-setup.exe') "got: $($w.url)"
        Check 'latest.json has only the one platform' (@($j.platforms.PSObject.Properties).Count -eq 1)
        $raw = [IO.File]::ReadAllBytes($latestPath)
        Check 'latest.json has no byte-order mark' (-not ($raw[0] -eq 0xEF -and $raw[1] -eq 0xBB))
    }
    $sums = Join-Path $outDir 'SHA256SUMS.txt'
    $hash = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
    Check 'SHA256SUMS.txt written and right' ((Test-Path -LiteralPath $sums) -and ([IO.File]::ReadAllText($sums) -eq "$hash  Observatory_9.8.7_x64-setup.exe`n"))

    # ---- refusals (each in a fresh output folder that must stay without latest.json) ----
    $n = 0
    function Refused([string]$name, [string[]]$extra, [string]$expect, [hashtable]$envVars = @{}) {
        $script:n++
        $dir = Join-Path $tmp "refused-$script:n"
        $r = Invoke-Publish ($extra + @('-OutDir', $dir, '-Version', '9.8.7')) $envVars
        Check "refuses: $name" ($r.code -ne 0 -and $r.out -match $expect) $r.out
        Check "refuses before writing: $name" (-not (Test-Path -LiteralPath (Join-Path $dir 'latest.json')))
    }
    Refused '-Build without the key path' @('-Build', '-Installer', $installer, '-Notes', $notes) 'TAURI_SIGNING_PRIVATE_KEY_PATH is not set'
    Refused '-Build with a key path that is no file' @('-Build', '-Installer', $installer, '-Notes', $notes) 'does not name a file' @{ TAURI_SIGNING_PRIVATE_KEY_PATH = (Join-Path $tmp 'no-such-file') }
    Refused 'missing notes' @('-Installer', $installer, '-Notes', (Join-Path $tmp 'none.md')) 'release notes not found'
    $lone = Join-Path $tmp 'lone'
    New-Item -ItemType Directory -Path $lone | Out-Null
    $loneExe = Join-Path $lone 'Observatory_9.8.7_x64-setup.exe'
    [IO.File]::WriteAllBytes($loneExe, $bytes)
    Refused 'missing signature' @('-Installer', $loneExe, '-Notes', $notes) 'update signature not found'
    [IO.File]::WriteAllText("$loneExe.sig", '', $utf8)
    Refused 'empty signature' @('-Installer', $loneExe, '-Notes', $notes) 'signature file is empty'
    [IO.File]::WriteAllText("$loneExe.sig", [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes('just some text')), $utf8)
    Refused 'not a minisign signature' @('-Installer', $loneExe, '-Notes', $notes) 'isn.t a minisign signature'
    [IO.File]::WriteAllText("$loneExe.sig", 'not base64 !!', $utf8)
    Refused 'not base64' @('-Installer', $loneExe, '-Notes', $notes) 'base64 minisign'
    $other = Join-Path $tmp 'other.sig'
    [IO.File]::WriteAllText($other, $sigText, $utf8)
    Refused 'misnamed signature' @('-Installer', $installer, '-Signature', $other, '-Notes', $notes) 'signature.s name must be'
    $text = Join-Path $tmp 'Observatory_9.8.7_x64-setup.exe'
    [IO.File]::WriteAllText($text, 'hello', $utf8)
    [IO.File]::WriteAllText("$text.sig", $sigText, $utf8)
    Refused 'not a program' @('-Installer', $text, '-Notes', $notes) 'not a Windows program'
    Check 'no refusal ran gh' (-not (Test-Path -LiteralPath $mark))

    # ---- the overlay and the key handling ----
    $overlay = [IO.File]::ReadAllText((Join-Path $root 'app\src-tauri\tauri.updater.conf.json')) | ConvertFrom-Json
    Check 'overlay turns on createUpdaterArtifacts only' ($overlay.bundle.createUpdaterArtifacts -eq $true -and @($overlay.PSObject.Properties).Count -eq 1 -and @($overlay.bundle.PSObject.Properties).Count -eq 1)
    $conf = [IO.File]::ReadAllText((Join-Path $root 'app\src-tauri\tauri.conf.json'))
    Check 'tauri.conf.json leaves createUpdaterArtifacts off (keyless builds)' ($conf -notmatch 'createUpdaterArtifacts')
    $src = [IO.File]::ReadAllLines($script)
    $keyLines = @($src | Where-Object { $_ -match '\$env:TAURI_SIGNING_PRIVATE_KEY(_PATH|_PASSWORD)?\b' -and $_ -notmatch '^\s*#' })
    $allowed = '^\s*(if \(-not \$env:TAURI_SIGNING_PRIVATE_KEY_(PATH|PASSWORD)\) \{|if \(-not \(Test-Path -LiteralPath \$env:TAURI_SIGNING_PRIVATE_KEY_PATH -PathType Leaf\)\) \{|\$saved = \$env:TAURI_SIGNING_PRIVATE_KEY$|\$env:TAURI_SIGNING_PRIVATE_KEY = \$env:TAURI_SIGNING_PRIVATE_KEY_PATH( #.*)?$|\$env:TAURI_SIGNING_PRIVATE_KEY = \$saved$)'
    $bad = @($keyLines | Where-Object { $_ -notmatch $allowed })
    Check 'the key variables are only checked and passed on' ($bad.Count -eq 0) ($bad -join ' | ')
    Check 'the script never reads a .key file' (-not ($src -match '\.key\b'))
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures -gt 0) { Write-Host "$failures check(s) failed." -ForegroundColor Red; exit 1 }
Write-Host 'Every publish-release check passed.' -ForegroundColor Green
exit 0
