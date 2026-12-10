<#
.SYNOPSIS
  Checks the installer that `cargo tauri build --bundles nsis` produced, without running it.

.DESCRIPTION
  Reads target\release\nsis\x64\installer.nsi (the script the bundler generated) and checks:
  - the version is the workspace version;
  - Observatory's hooks are included, and each hook sits where hooks.nsh relies on it
    (see the comments there): the include before the template's variables,
    NSIS_HOOK_PREFINISHPAGE before MUI_LANGUAGE, NSIS_HOOK_PREUNINSTALL before the uninstall
    section's app check and the template's own `RmDir /r`, NSIS_HOOK_POSTUNINSTALL after it;
  - the template's `RmDir /r` lines are still guarded by $DeleteAppDataCheckboxState, which the
    hook clears;
  - WebView2 mode, per-user install, default install folder logic and shipped resources;
  - nsis\English.nsh defines the same strings as the bundler's own English file;
  - the whole generated script compiles with makensis warnings-as-errors (in a temporary copy,
    so nothing in target\ is touched).
  Then prints the installer's size and SHA-256. Exit 0 = every check passed.
#>
[CmdletBinding()]
param([string]$BundlerVersion = '2.11.0')

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$repo = Split-Path -Parent $PSScriptRoot
$nsisOut = Join-Path $repo 'target\release\nsis\x64'
$script = Join-Path $nsisOut 'installer.nsi'
if (-not (Test-Path -LiteralPath $script)) { throw "not found: $script (build the installer first)" }
$lines = [IO.File]::ReadAllLines($script)
$failures = 0

function Check([string]$name, [bool]$ok, [string]$detail = '') {
    if ($ok) { Write-Host "PASS  $name" } else { Write-Host "FAIL  $name $detail" -ForegroundColor Red; $script:failures++ }
}
function LineOf([string]$pattern) {
    for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match $pattern) { return $i + 1 } }
    return -1
}
function LinesOf([string]$pattern) {
    $r = @(); for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match $pattern) { $r += $i + 1 } }
    return $r
}

$cargo = [IO.File]::ReadAllText((Join-Path $repo 'Cargo.toml'))
$version = [regex]::Match($cargo, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"').Groups[1].Value
Check "version is $version" ((LineOf "^!define VERSION `"$([regex]::Escape($version))`"$") -gt 0)

$hooks = LineOf '^!include ".*\\nsis\\hooks\.nsh"$'
$passive = LineOf '^Var PassiveMode\b'
$prefinish = LineOf '^\s*!insertmacro NSIS_HOOK_PREFINISHPAGE'
$language = LineOf '^!insertmacro MUI_LANGUAGE '
$uninstSection = LineOf '^Section Uninstall'
$preUninst = LineOf '^\s*!insertmacro NSIS_HOOK_PREUNINSTALL'
$appCheck = @(LinesOf '^\s*!insertmacro CheckIfAppIsRunning ' | Where-Object { $_ -gt $uninstSection })[0]
$rmdirs = @(LinesOf '^\s*RmDir /r ')
$postUninst = LineOf '^\s*!insertmacro NSIS_HOOK_POSTUNINSTALL'
$guard = @(LinesOf '^\s*\$\{If\} \$DeleteAppDataCheckboxState = 1' | Where-Object { $_ -gt $uninstSection })

Check 'hooks.nsh is included' ($hooks -gt 0)
Check 'hooks are included before the template declares its variables' ($hooks -gt 0 -and $hooks -lt $passive)
Check 'NSIS_HOOK_PREFINISHPAGE comes after the variables and before MUI_LANGUAGE' ($passive -lt $prefinish -and $prefinish -lt $language)
Check 'NSIS_HOOK_PREUNINSTALL is the first thing in Section Uninstall' ($uninstSection -lt $preUninst -and $preUninst -lt $appCheck)
Check 'the template has exactly two RmDir /r lines, both after PREUNINSTALL and before POSTUNINSTALL' ($rmdirs.Count -eq 2 -and $rmdirs[0] -gt $preUninst -and $rmdirs[1] -lt $postUninst)
Check 'those RmDir /r lines are guarded by $DeleteAppDataCheckboxState' ($guard.Count -eq 1 -and $guard[0] -lt $rmdirs[0] -and $rmdirs[0] - $guard[0] -lt 15)
Check 'WebView2: embedBootstrapper' ((LineOf '^!define INSTALLWEBVIEW2MODE "embedBootstrapper"$') -gt 0)
$webview2Include = LineOf '^!include "webview2\.nsh"$'
Check 'the WebView2 repair (in NSIS_HOOK_PREFINISHPAGE) is declared before the stock WebView2 section' ($prefinish -gt 0 -and $prefinish -lt $webview2Include)
$hookSources = Get-ChildItem -LiteralPath (Join-Path $repo 'app\src-tauri\nsis') -Filter '*.nsh' | ForEach-Object { [IO.File]::ReadAllText($_.FullName) }
Check 'no test-only switch is defined in the shipped .nsh files' (-not (($hookSources -join "`n") -match '(?m)^\s*!define\s+OBS_(TEST_|WV2_TEST)'))
$bootstrapperLine = [regex]::Match([IO.File]::ReadAllText($script), '(?m)^!define WEBVIEW2BOOTSTRAPPERPATH "([^"]+)"').Groups[1].Value
if ($bootstrapperLine -and (Test-Path -LiteralPath $bootstrapperLine)) {
    $sig = Get-AuthenticodeSignature -LiteralPath $bootstrapperLine
    $signer = if ($sig.SignerCertificate) { $sig.SignerCertificate.Subject } else { '' }
    Check 'embedded WebView2 bootstrapper has a valid Microsoft signature' ($sig.Status -eq 'Valid' -and $signer -match '^CN=Microsoft Corporation,') "$($sig.Status) $signer"
    Write-Host "      bootstrapper: $bootstrapperLine"
    Write-Host "      sha256:       $((Get-FileHash -LiteralPath $bootstrapperLine -Algorithm SHA256).Hash)"
    Write-Host "      signer:       $signer"
} else {
    Check 'embedded WebView2 bootstrapper found' $false $bootstrapperLine
}
Check 'downgrades refused in silent, passive and update modes (S8b: updates can only go up)' ((LineOf '^!define ALLOWDOWNGRADES "false"$') -gt 0)
Check 'per-user install (currentUser)' ((LineOf '^!define INSTALLMODE "currentUser"$') -gt 0)
Check 'default folder is %LOCALAPPDATA%\Observatory, previous location and /D= respected' (
    (LineOf '^\s*StrCpy \$INSTDIR "\$LOCALAPPDATA\\\$\{PRODUCTNAME\}"$') -gt 0 -and
    (LineOf '^\s*Call RestorePreviousInstallLocation$') -gt 0 -and
    (LineOf '^\s*StrCpy \$INSTDIR \$CmdLineInstallDir$') -gt 0)
foreach ($res in 'LICENSE-MIT', 'LICENSE-APACHE', 'THIRD-PARTY-NOTICES.md', 'THIRD-PARTY-LICENSES.txt') {
    Check "ships $res" ((LineOf ('^\s*File /a "/oname=' + [regex]::Escape($res) + '"')) -gt 0)
}

# The custom English strings must match the bundler's set of strings
$bundlerEnglish = Get-ChildItem -Path "$env:USERPROFILE\.cargo\registry\src\*\tauri-bundler-$BundlerVersion\src\bundle\windows\nsis\languages\English.nsh" -ErrorAction SilentlyContinue | Select-Object -First 1
if ($bundlerEnglish) {
    $names = { param($path) @([regex]::Matches([IO.File]::ReadAllText($path), '(?m)^LangString (\w+) ') | ForEach-Object { $_.Groups[1].Value } | Sort-Object) }
    $ours = & $names (Join-Path $repo 'app\src-tauri\nsis\English.nsh')
    $theirs = & $names $bundlerEnglish.FullName
    Check "nsis\English.nsh has the same strings as tauri-bundler $BundlerVersion" (@(Compare-Object $ours $theirs).Count -eq 0) ((Compare-Object $ours $theirs | Out-String).Trim())
} else {
    Check "tauri-bundler $BundlerVersion sources found in the cargo registry" $false
}

# Recompile the generated script with warnings as errors, in a temporary copy
$makensis = Get-ChildItem -Path (Join-Path $env:LOCALAPPDATA 'tauri') -Filter 'NSIS*' -Directory -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName 'makensis.exe' } | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if ($makensis) {
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('observatory-nsis-compile-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
    Copy-Item -LiteralPath $nsisOut -Destination $tmp -Recurse
    try {
        $old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
        Push-Location $tmp
        # 6040 is the stock template's own `choowHowToInstall` fallback string (present without our hooks too)
        $log = & $makensis -WX -V2 -INPUTCHARSET UTF8 -OUTPUTCHARSET UTF8 '-X!pragma warning disable 6040' (Join-Path $tmp 'installer.nsi') 2>&1
        $code = $LASTEXITCODE
        Pop-Location
        $ErrorActionPreference = $old
        Check 'generated installer.nsi compiles with warnings as errors (except the stock 6040)' ($code -eq 0) (($log | Select-Object -Last 15) -join "`n")
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
} else {
    Check 'makensis found under %LOCALAPPDATA%\tauri' $false
}

$exe = Join-Path $repo "target\release\bundle\nsis\Observatory_${version}_x64-setup.exe"
if (Test-Path -LiteralPath $exe) {
    $item = Get-Item -LiteralPath $exe
    Write-Host ''
    Write-Host "installer: $($item.FullName)"
    Write-Host "size:      $($item.Length) bytes ($([math]::Round($item.Length / 1MB, 2)) MiB)"
    Write-Host "sha256:    $((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash)"
    Write-Host "signature: $((Get-AuthenticodeSignature -LiteralPath $exe).Status)"
} else {
    Check "installer exists: $exe" $false
}

if ($failures -gt 0) { Write-Host "$failures check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'All installer checks passed.'
exit 0
