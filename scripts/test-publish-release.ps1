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
  - (S9) with -LinuxDir (laid out like CI's artifact: deb\, appimage\ and
    system-libraries-linux.txt), the .deb and .AppImage join the release and SHA256SUMS.txt
    and the versions list joins the release; a missing or empty versions list stops it; the
    AppImage is signed with `cargo tauri signer sign` (a stand-in cargo on PATH records how it
    was called and writes the test signature: no key, no real signing) and latest.json gets a
    linux-x86_64 entry with that signature and the AppImage's release URL; a missing,
    misnamed or wrong-format package, a missing key variable, a failed signing, a signature by
    another key or no signature at all stops it before latest.json is written;
  - with -LinuxDir -NoAppImage (how 0.2.0 ships), only the .deb and its signature join the
    release (an AppImage in the folder is ignored and said so; the versions list is neither
    needed nor attached), the .deb is signed the same way and latest.json's linux-x86_64 entry
    points at it; -NoAppImage without -LinuxDir, no .deb, a wrong header or version, no key, a
    failed signing, no signature, a non-minisign signature or another key stop it (and put back
    any signature that was there before, so a failed run leaves the folder as it was);
  - CI's workflow never mentions the signing key;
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
# A stand-in cargo for `cargo tauri signer sign --app-version <v> <file>`: records its arguments
# and which key variables it saw, then writes STANDIN_SIG as <file>.sig (or fails with
# STANDIN_EXIT, or writes nothing with STANDIN_NO_SIG).
$cargoMark = Join-Path $tmp 'cargo-ran.txt'
[IO.File]::WriteAllText((Join-Path $fakeBin 'cargo.cmd'), (@(
    "@echo %*> `"$cargoMark`"",
    "@if `"%TAURI_SIGNING_PRIVATE_KEY%`"==`"`" (echo KEY-UNSET>> `"$cargoMark`") else (echo KEY-SET>> `"$cargoMark`")",
    "@echo KEYPATH=%TAURI_SIGNING_PRIVATE_KEY_PATH%>> `"$cargoMark`"",
    '@if not "%STANDIN_EXIT%"=="" exit /b %STANDIN_EXIT%',
    '@if not "%STANDIN_NO_SIG%"=="" exit /b 0',
    '@copy /y "%STANDIN_SIG%" "%~6.sig" > nul',
    '@exit /b 0'
) -join "`r`n") + "`r`n", $utf8)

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
    $all = @{ PATH = "$fakeBin;$env:PATH"; TAURI_SIGNING_PRIVATE_KEY = $null; TAURI_SIGNING_PRIVATE_KEY_PATH = $null; TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $null; STANDIN_SIG = $null; STANDIN_EXIT = $null; STANDIN_NO_SIG = $null }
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
    # ---- S9: the Linux packages ----
    # Laid out like the CI artifact after `gh run download`: deb\, appimage\ and the lists on top.
    $linux = Join-Path $tmp 'linux'
    New-Item -ItemType Directory -Path (Join-Path $linux 'deb'), (Join-Path $linux 'appimage') | Out-Null
    $deb = Join-Path $linux 'deb\Observatory_9.8.7_amd64.deb'
    $appimage = Join-Path $linux 'appimage\Observatory_9.8.7_amd64.AppImage'
    $versions = Join-Path $linux 'system-libraries-linux.txt'
    [IO.File]::WriteAllText($versions, "# versions`nwebkit2gtk`t2.48.0-0ubuntu0.22.04.1`tlibwebkit2gtk-4.1-0`t2.48.0-0ubuntu0.22.04.1`n", $utf8)
    [IO.File]::WriteAllBytes($deb, [byte[]](0x21, 0x3C, 0x61, 0x72, 0x63, 0x68, 0x3E, 0x0A, 1, 2, 3))
    [IO.File]::WriteAllBytes($appimage, [byte[]](0x7F, 0x45, 0x4C, 0x46, 2, 1, 1, 0, 9, 9))
    # A stand-in key file: the script must only check that it exists (it is not a key).
    $keyFile = Join-Path $tmp 'stand-in-signing-key.txt'
    [IO.File]::WriteAllText($keyFile, 'not a key', $utf8)
    $standInSig = Join-Path $tmp 'stand-in.sig'
    [IO.File]::WriteAllText($standInSig, $sigText, $utf8)
    function Merge-Env([hashtable]$a, [hashtable]$b) { $m = @{} + $a; foreach ($k in $b.Keys) { $m[$k] = $b[$k] }; return $m }
    $signEnv = @{ TAURI_SIGNING_PRIVATE_KEY_PATH = $keyFile; TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'stand-in'; TAURI_SIGNING_PRIVATE_KEY = 'set by the owner'; STANDIN_SIG = $standInSig }
    [IO.File]::WriteAllText("$appimage.sig", 'an old signature', $utf8)
    $linuxOut = Join-Path $tmp 'out-linux'
    $r = Invoke-Publish @('-Installer', $installer, '-Notes', $notes, '-OutDir', $linuxOut, '-Version', '9.8.7', '-LinuxDir', $linux) $signEnv
    Check 'with Linux packages: exits 0' ($r.code -eq 0) $r.out
    Check 'with Linux packages: gh gets both and the AppImage signature' ($r.out -match 'Observatory_9\.8\.7_amd64\.deb' -and $r.out -match 'Observatory_9\.8\.7_amd64\.AppImage ' -and $r.out -match 'Observatory_9\.8\.7_amd64\.AppImage\.sig') $r.out
    $cargoRan = if (Test-Path -LiteralPath $cargoMark) { @([IO.File]::ReadAllLines($cargoMark) | ForEach-Object { $_.Trim() }) } else { @() }
    Check 'the AppImage is signed with cargo tauri signer sign and its version' ($cargoRan.Count -eq 3 -and $cargoRan[0] -eq "tauri signer sign --app-version 9.8.7 $appimage") ($cargoRan -join ' | ')
    Check 'signing gets the key only by its path variable' ($cargoRan.Count -eq 3 -and $cargoRan[1] -eq 'KEY-UNSET' -and $cargoRan[2] -eq "KEYPATH=$keyFile") ($cargoRan -join ' | ')
    Check 'the versions of the system libraries join the release' ($r.out -match 'system-libraries-linux\.txt') $r.out
    Check 'the old AppImage signature was replaced' ([IO.File]::ReadAllText("$appimage.sig").Trim() -eq $sigText)
    $lines = @([IO.File]::ReadAllText((Join-Path $linuxOut 'SHA256SUMS.txt')).TrimEnd("`n").Split("`n"))
    $debHash = (Get-FileHash -LiteralPath $deb -Algorithm SHA256).Hash.ToLowerInvariant()
    $aiHash = (Get-FileHash -LiteralPath $appimage -Algorithm SHA256).Hash.ToLowerInvariant()
    Check 'with Linux packages: SHA256SUMS.txt lists all three' ($lines.Count -eq 3 -and $lines[0] -eq "$hash  Observatory_9.8.7_x64-setup.exe" -and $lines[1] -eq "$debHash  Observatory_9.8.7_amd64.deb" -and $lines[2] -eq "$aiHash  Observatory_9.8.7_amd64.AppImage") ($lines -join ' | ')
    $j = [IO.File]::ReadAllText((Join-Path $linuxOut 'latest.json')) | ConvertFrom-Json
    $names = @($j.platforms.PSObject.Properties | ForEach-Object { $_.Name }) -join ','
    Check 'with Linux packages: latest.json lists Windows and Linux' ($names -eq 'windows-x86_64,linux-x86_64') $names
    $l = $j.platforms.'linux-x86_64'
    Check 'latest.json linux signature is the AppImage .sig text' ($l.signature -eq $sigText)
    Check 'latest.json linux url is the AppImage release asset' ($l.url -eq 'https://github.com/Zeadows/Observatory-releases/releases/download/v9.8.7/Observatory_9.8.7_amd64.AppImage') "got: $($l.url)"
    Check 'latest.json windows entry unchanged' ($j.platforms.'windows-x86_64'.url -eq 'https://github.com/Zeadows/Observatory-releases/releases/download/v9.8.7/Observatory_9.8.7_x64-setup.exe')
    Remove-Item -LiteralPath $cargoMark
    Refused 'Linux packages without the key path' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $linux) 'TAURI_SIGNING_PRIVATE_KEY_PATH is not set'
    Refused 'Linux packages with a key path that is no file' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $linux) 'does not name a file' @{ TAURI_SIGNING_PRIVATE_KEY_PATH = (Join-Path $tmp 'no-such-file') }
    Check 'no key, no signing' (-not (Test-Path -LiteralPath $cargoMark))
    [IO.File]::WriteAllText("$appimage.sig", 'the signature that was there', $utf8)
    Refused 'a failed signing' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $linux) 'signer sign failed for the AppImage' (Merge-Env $signEnv @{ STANDIN_EXIT = '3' })
    Check 'a failed signing puts the old signature back' ((Test-Path -LiteralPath "$appimage.sig") -and [IO.File]::ReadAllText("$appimage.sig") -eq 'the signature that was there' -and -not (Test-Path -LiteralPath "$appimage.sig.before-publish"))
    Refused 'a signing that wrote nothing' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $linux) 'signing wrote no signature' (Merge-Env $signEnv @{ STANDIN_NO_SIG = '1' })
    Check 'a signing that wrote nothing puts the old signature back' ([IO.File]::ReadAllText("$appimage.sig") -eq 'the signature that was there')
    # The same signature with another key id (bytes 2..9 of the minisign blob).
    $sigLines = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($sigText)).Split("`n")
    $blob = [Convert]::FromBase64String($sigLines[1].Trim())
    $blob[2] = $blob[2] -bxor 0xFF
    $sigLines[1] = [Convert]::ToBase64String($blob)
    $otherKeySig = Join-Path $tmp 'other-key.sig'
    [IO.File]::WriteAllText($otherKeySig, [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($sigLines -join "`n")), $utf8)
    Refused 'an AppImage signed with another key' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $linux) 'signed with another key than the installer' (Merge-Env $signEnv @{ STANDIN_SIG = $otherKeySig })
    Check 'a wrong-key signature never stays; the old one is back' ([IO.File]::ReadAllText("$appimage.sig") -eq 'the signature that was there' -and -not (Test-Path -LiteralPath "$appimage.sig.before-publish"))
    $notMinisign = Join-Path $tmp 'not-minisign.sig'
    [IO.File]::WriteAllText($notMinisign, [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes('just some text')), $utf8)
    Refused 'an AppImage signature that is not minisign' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $linux) 'isn.t a minisign signature' (Merge-Env $signEnv @{ STANDIN_SIG = $notMinisign })
    # ---- -NoAppImage: the .deb only (how 0.2.0 ships) ----
    # The CI layout with an AppImage (and an old AppImage signature) present but no versions list:
    # the AppImage must be ignored and the list not required.
    $debOnly = Join-Path $tmp 'linux-deb-only'
    New-Item -ItemType Directory -Path (Join-Path $debOnly 'deb'), (Join-Path $debOnly 'appimage') | Out-Null
    $deb2 = Join-Path $debOnly 'deb\Observatory_9.8.7_amd64.deb'
    $appimage2 = Join-Path $debOnly 'appimage\Observatory_9.8.7_amd64.AppImage'
    Copy-Item -LiteralPath $deb -Destination $deb2
    Copy-Item -LiteralPath $appimage -Destination $appimage2
    [IO.File]::WriteAllText("$appimage2.sig", 'an old AppImage signature', $utf8)
    [IO.File]::WriteAllText("$deb2.sig", 'an old signature', $utf8)
    $debOut = Join-Path $tmp 'out-deb-only'
    if (Test-Path -LiteralPath $cargoMark) { Remove-Item -LiteralPath $cargoMark }
    $r = Invoke-Publish @('-Installer', $installer, '-Notes', $notes, '-OutDir', $debOut, '-Version', '9.8.7', '-LinuxDir', $debOnly, '-NoAppImage') $signEnv
    Check '.deb only: exits 0' ($r.code -eq 0) $r.out
    $ghLine = @($r.out.Split("`n") | Where-Object { $_ -match 'gh release create' }) -join "`n"
    Check '.deb only: gh gets the .deb and its signature' ($ghLine -match 'Observatory_9\.8\.7_amd64\.deb ' -and $ghLine -match 'Observatory_9\.8\.7_amd64\.deb\.sig') $ghLine
    Check '.deb only: the AppImage is not attached' ($ghLine -and $ghLine -notmatch 'AppImage') $ghLine
    Check '.deb only: the versions list is not attached' ($ghLine -and $ghLine -notmatch 'system-libraries-linux') $ghLine
    Check '.deb only: says the AppImage is ignored' ($r.out -match 'ignored:.*Observatory_9\.8\.7_amd64\.AppImage \(-NoAppImage' -and $r.out -match 'No AppImage \(-NoAppImage\)') $r.out
    $cargoRan = if (Test-Path -LiteralPath $cargoMark) { @([IO.File]::ReadAllLines($cargoMark) | ForEach-Object { $_.Trim() }) } else { @() }
    Check '.deb only: the .deb is signed with cargo tauri signer sign and its version' ($cargoRan.Count -eq 3 -and $cargoRan[0] -eq "tauri signer sign --app-version 9.8.7 $deb2") ($cargoRan -join ' | ')
    Check '.deb only: signing gets the key only by its path variable' ($cargoRan.Count -eq 3 -and $cargoRan[1] -eq 'KEY-UNSET' -and $cargoRan[2] -eq "KEYPATH=$keyFile") ($cargoRan -join ' | ')
    Check '.deb only: the old .deb signature was replaced' ([IO.File]::ReadAllText("$deb2.sig").Trim() -eq $sigText)
    Check '.deb only: the AppImage is not signed' ([IO.File]::ReadAllText("$appimage2.sig") -eq 'an old AppImage signature')
    $lines = @([IO.File]::ReadAllText((Join-Path $debOut 'SHA256SUMS.txt')).TrimEnd("`n").Split("`n"))
    Check '.deb only: SHA256SUMS.txt lists the installer and the .deb' ($lines.Count -eq 2 -and $lines[0] -eq "$hash  Observatory_9.8.7_x64-setup.exe" -and $lines[1] -eq "$debHash  Observatory_9.8.7_amd64.deb") ($lines -join ' | ')
    $j = [IO.File]::ReadAllText((Join-Path $debOut 'latest.json')) | ConvertFrom-Json
    $names = @($j.platforms.PSObject.Properties | ForEach-Object { $_.Name }) -join ','
    Check '.deb only: latest.json lists Windows and Linux' ($names -eq 'windows-x86_64,linux-x86_64') $names
    $l = $j.platforms.'linux-x86_64'
    Check '.deb only: latest.json linux signature is the .deb .sig text' ($l.signature -eq $sigText)
    Check '.deb only: latest.json linux url is the .deb release asset' ($l.url -eq 'https://github.com/Zeadows/Observatory-releases/releases/download/v9.8.7/Observatory_9.8.7_amd64.deb') "got: $($l.url)"
    Check '.deb only: latest.json windows entry unchanged' ($j.platforms.'windows-x86_64'.url -eq 'https://github.com/Zeadows/Observatory-releases/releases/download/v9.8.7/Observatory_9.8.7_x64-setup.exe')
    Refused '-NoAppImage without -LinuxDir' @('-Installer', $installer, '-Notes', $notes, '-NoAppImage') 'NoAppImage only applies with -LinuxDir'
    Refused '.deb only without the key path' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $debOnly, '-NoAppImage') 'TAURI_SIGNING_PRIVATE_KEY_PATH is not set'
    Refused '.deb only: a failed signing' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $debOnly, '-NoAppImage') 'signer sign failed for the \.deb' (Merge-Env $signEnv @{ STANDIN_EXIT = '3' })
    Refused '.deb only: a signing that wrote nothing' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $debOnly, '-NoAppImage') 'signing wrote no signature' (Merge-Env $signEnv @{ STANDIN_NO_SIG = '1' })
    Refused '.deb only: signed with another key' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $debOnly, '-NoAppImage') 'the \.deb was signed with another key than the installer' (Merge-Env $signEnv @{ STANDIN_SIG = $otherKeySig })
    Refused '.deb only: a signature that is not minisign' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $debOnly, '-NoAppImage') 'isn.t a minisign signature' (Merge-Env $signEnv @{ STANDIN_SIG = $notMinisign })
    $noDeb = Join-Path $tmp 'linux-no-deb'
    New-Item -ItemType Directory -Path $noDeb | Out-Null
    Copy-Item -LiteralPath $appimage -Destination $noDeb
    Refused '.deb only: no .deb' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $noDeb, '-NoAppImage') 'exactly one \.deb .* \(found 0\)' $signEnv
    [IO.File]::WriteAllText((Join-Path $noDeb 'Observatory_9.8.7_amd64.deb'), 'not a package', $utf8)
    Refused '.deb only: a .deb with the wrong header' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $noDeb, '-NoAppImage') 'not a \.deb package' $signEnv
    Remove-Item -LiteralPath (Join-Path $noDeb 'Observatory_9.8.7_amd64.deb')
    [IO.File]::WriteAllBytes((Join-Path $noDeb 'Observatory_1.0.0_amd64.deb'), [byte[]](0x21, 0x3C, 0x61, 0x72, 0x63, 0x68, 0x3E))
    Refused '.deb only: a .deb of another version' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $noDeb, '-NoAppImage') 'must be named Observatory_9\.8\.7_amd64\.deb' $signEnv
    Check 'without Linux packages: says so' ((Invoke-Publish @('-Installer', $installer, '-Notes', $notes, '-OutDir', (Join-Path $tmp 'out-nolinux'), '-Version', '9.8.7')).out -match 'No Linux packages')
    Refused 'a Linux folder that does not exist' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', (Join-Path $tmp 'no-linux')) 'Linux packages folder not found'
    $badLinux = Join-Path $tmp 'linux-bad'
    New-Item -ItemType Directory -Path $badLinux | Out-Null
    [IO.File]::WriteAllBytes((Join-Path $badLinux 'Observatory_9.8.7_amd64.AppImage'), [byte[]](0x7F, 0x45, 0x4C, 0x46))
    Refused 'no .deb' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $badLinux) 'exactly one \.deb'
    [IO.File]::WriteAllText((Join-Path $badLinux 'Observatory_9.8.7_amd64.deb'), 'not a package', $utf8)
    Refused 'a .deb that is not one' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $badLinux) 'not a \.deb package'
    Remove-Item -LiteralPath (Join-Path $badLinux 'Observatory_9.8.7_amd64.deb')
    [IO.File]::WriteAllBytes((Join-Path $badLinux 'Observatory_1.0.0_amd64.deb'), [byte[]](0x21, 0x3C, 0x61, 0x72, 0x63, 0x68, 0x3E))
    Refused 'a .deb of another version' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $badLinux) 'must be named Observatory_9\.8\.7_amd64\.deb'
    Remove-Item -LiteralPath (Join-Path $badLinux 'Observatory_1.0.0_amd64.deb')
    New-Item -ItemType Directory -Path (Join-Path $badLinux 'deb') | Out-Null
    [IO.File]::WriteAllBytes((Join-Path $badLinux 'deb\Observatory_9.8.7_amd64.deb'), [byte[]](0x21, 0x3C, 0x61, 0x72, 0x63, 0x68, 0x3E))
    Refused 'no list of the system libraries' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $badLinux) 'system-libraries-linux\.txt not found'
    [IO.File]::WriteAllText((Join-Path $badLinux 'system-libraries-linux.txt'), "nothing`n", $utf8)
    Refused 'an empty list of the system libraries' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $badLinux) 'doesn.t list the AppImage.s libraries'
    New-Item -ItemType Directory -Path (Join-Path $badLinux 'more') | Out-Null
    [IO.File]::WriteAllBytes((Join-Path $badLinux 'more\Observatory_9.8.7_amd64.deb'), [byte[]](0x21, 0x3C, 0x61, 0x72, 0x63, 0x68, 0x3E))
    Refused 'two .deb files' @('-Installer', $installer, '-Notes', $notes, '-LinuxDir', $badLinux) 'exactly one \.deb .* \(found 2\)'
    Check 'no refusal ran gh' (-not (Test-Path -LiteralPath $mark))

    # ---- the overlay and the key handling ----
    $overlay = [IO.File]::ReadAllText((Join-Path $root 'app\src-tauri\tauri.updater.conf.json')) | ConvertFrom-Json
    Check 'overlay turns on createUpdaterArtifacts only' ($overlay.bundle.createUpdaterArtifacts -eq $true -and @($overlay.PSObject.Properties).Count -eq 1 -and @($overlay.bundle.PSObject.Properties).Count -eq 1)
    $conf = [IO.File]::ReadAllText((Join-Path $root 'app\src-tauri\tauri.conf.json'))
    Check 'tauri.conf.json leaves createUpdaterArtifacts off (keyless builds)' ($conf -notmatch 'createUpdaterArtifacts')
    $src = [IO.File]::ReadAllLines($script)
    $keyLines = @($src | Where-Object { $_ -match '\$env:TAURI_SIGNING_PRIVATE_KEY(_PATH|_PASSWORD)?\b' -and $_ -notmatch '^\s*#' })
    $allowed = '^\s*(if \(-not \$env:TAURI_SIGNING_PRIVATE_KEY_(PATH|PASSWORD)\) \{|if \(-not \(Test-Path -LiteralPath \$env:TAURI_SIGNING_PRIVATE_KEY_PATH -PathType Leaf\)\) \{|\$saved = \$env:TAURI_SIGNING_PRIVATE_KEY$|\$env:TAURI_SIGNING_PRIVATE_KEY = \$env:TAURI_SIGNING_PRIVATE_KEY_PATH( #.*)?$|\$env:TAURI_SIGNING_PRIVATE_KEY = \$null( #.*)?$|\$env:TAURI_SIGNING_PRIVATE_KEY = \$saved$)'
    $bad = @($keyLines | Where-Object { $_ -notmatch $allowed })
    Check 'the key variables are only checked and passed on' ($bad.Count -eq 0) ($bad -join ' | ')
    Check 'the script never reads a .key file' (-not ($src -match '\.key\b'))
    $ci = [IO.File]::ReadAllText((Join-Path $root '.github\workflows\ci.yml'))
    Check 'CI never has the signing key' ($ci -notmatch 'TAURI_SIGNING_PRIVATE_KEY' -and $ci -notmatch 'signer sign')
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures -gt 0) { Write-Host "$failures check(s) failed." -ForegroundColor Red; exit 1 }
Write-Host 'Every publish-release check passed.' -ForegroundColor Green
exit 0
