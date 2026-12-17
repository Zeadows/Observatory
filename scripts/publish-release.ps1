<#
.SYNOPSIS
  Prepares (and, only with -Publish, publishes) an Observatory release with a signed update.

.DESCRIPTION
  Three levels, each including the one before:

  (no switch)  DRY RUN. Builds nothing and needs no key. Takes the installer and its .sig
               (from target\release\bundle\nsis, or -Installer / -Signature), writes
               SHA256SUMS.txt and latest.json into -OutDir (default: next to the installer),
               and prints the `gh release create` command it would run. Nothing leaves the PC.

  -Build       Builds the signed installer first:
                 cargo tauri build --bundles nsis --config app\src-tauri\tauri.updater.conf.json
               The overlay turns on bundle.createUpdaterArtifacts, so the bundler signs the
               installer with the updater key and writes <installer>.sig. The key comes only from
               the environment the owner sets for this one command:
                 TAURI_SIGNING_PRIVATE_KEY_PATH      the key file's path
                 TAURI_SIGNING_PRIVATE_KEY_PASSWORD  its password
               This script never opens, reads, copies or prints the key or the password: it
               passes the path on as TAURI_SIGNING_PRIVATE_KEY (the CLI accepts a path there) and
               checks only that the variables are set. Then it runs scripts\check-installer.ps1
               and scripts\checksums.ps1.

  -Publish     Also runs, at the end:
                 gh release create v<version> --repo Zeadows/Observatory-releases ...
               with the installer, its .sig, latest.json, SHA256SUMS.txt and the notes. Only the
               owner runs this. Agents never pass -Publish.

  -LinuxDir    (S9) The folder holding the Linux packages the CI's Linux job built (its
               observatory-linux-x86_64 artifact, downloaded with `gh run download`, which keeps
               its deb\ and appimage\ folders): exactly one Observatory_<version>_amd64.deb and
               one Observatory_<version>_amd64.AppImage anywhere in it, and
               system-libraries-linux.txt (the exact versions of the system libraries the
               AppImage carries, for their licences' source offer) at its top.
               The packages are added to the release and to SHA256SUMS.txt, the versions list to
               the release. The AppImage is signed here,
               on the owner's PC, with the same updater key and the same rule as -Build (the key
               only through TAURI_SIGNING_PRIVATE_KEY_PATH / _PASSWORD, never read here):
                 cargo tauri signer sign --app-version <version> <AppImage>
               which writes <AppImage>.sig beside it. The signature must be minisign and made
               with the same key as the installer's. latest.json then gets a linux-x86_64 entry
               (that signature and the AppImage's release URL), so Linux copies are told about the
               new version. Observatory on Linux never downloads or installs it: it opens the
               releases page. CI never signs and never has the key.
               Without -LinuxDir the release has the Windows installer only, as before.

  -NoAppImage  (with -LinuxDir) The release gets the .deb but no AppImage. Only the .deb is
               required, checked, added to SHA256SUMS.txt and attached; an AppImage in the
               folder is ignored and not uploaded (the output says so), and
               system-libraries-linux.txt (which describes the AppImage's bundled libraries) is
               neither required nor attached. The .deb is signed instead of the AppImage, with
               the same command, key rule and checks, and latest.json's linux-x86_64 entry
               carries the .deb's signature and release URL. Linux copies only use that entry to
               learn a new version exists (they open the releases page and never download), so
               any real file of the release will do. 0.2.0 ships this way: the AppImage's
               bundled GPL libraries are an open question.

  latest.json is the static update file tauri-plugin-updater reads (Observatory asks
  https://github.com/Zeadows/Observatory-releases/releases/latest/download/latest.json):
    { version, notes, pub_date, platforms: { windows-x86_64: { signature, url },
                                             linux-x86_64: { signature, url } (with -LinuxDir) } }
  `signature` is the .sig file's text as the CLI wrote it; `url` is the file's asset on the
  release. The notes are the "## What changed" section of the notes file (the whole file
  when it has none).

  Exit 0 = done. Any missing piece stops it with a plain reason before anything is published.
#>
[CmdletBinding()]
param(
    [switch]$Build,
    [switch]$Publish,
    [string]$Notes,
    [string]$Installer,
    [string]$Signature,
    [string]$OutDir,
    [string]$Version,
    [string]$PubDate,
    [string]$LinuxDir,
    [switch]$NoAppImage,
    [string]$Repo = 'Zeadows/Observatory-releases'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$root = Split-Path -Parent $PSScriptRoot
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Stop-Release([string]$why) {
    Write-Host "STOPPED: $why" -ForegroundColor Red
    exit 1
}

# The signing key is only ever named by the environment the owner sets; it is checked to be set
# and to name a file, never opened here.
function Assert-SigningKey {
    if (-not $env:TAURI_SIGNING_PRIVATE_KEY_PATH) {
        Stop-Release 'TAURI_SIGNING_PRIVATE_KEY_PATH is not set. Set it (and TAURI_SIGNING_PRIVATE_KEY_PASSWORD) in this window for this build only; see docs\RELEASING.md section 13.'
    }
    if (-not (Test-Path -LiteralPath $env:TAURI_SIGNING_PRIVATE_KEY_PATH -PathType Leaf)) {
        Stop-Release 'TAURI_SIGNING_PRIVATE_KEY_PATH does not name a file.'
    }
    if (-not $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) {
        Write-Warning 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD is not set; signing fails if the key has a password.'
    }
}

# A .sig file as the Tauri CLI writes it: base64 of a minisign signature. Returns its text.
function Read-UpdateSignature([string]$path) {
    $text = [IO.File]::ReadAllText($path).Trim()
    if (-not $text) { Stop-Release "the signature file is empty: $path" }
    try { $decoded = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($text)) } catch { Stop-Release "the signature file isn't the bundler's base64 minisign signature: $path" }
    if ($decoded -notmatch '^untrusted comment:' -or $decoded -notmatch 'trusted comment:') { Stop-Release "the signature file isn't a minisign signature: $path" }
    return $text
}

# The 8-byte key id inside a minisign signature (after the 2-byte algorithm), as hex.
function Get-SignatureKeyId([string]$text, [string]$path) {
    $lines = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($text)).Replace("`r", '').Split("`n")
    try { $blob = [Convert]::FromBase64String($lines[1].Trim()) } catch { $blob = @() }
    if ($blob.Length -lt 74) { Stop-Release "the signature file isn't a minisign signature: $path" }
    return (($blob[2..9] | ForEach-Object { $_.ToString('x2') }) -join '')
}

if ($Publish -and -not $Build -and -not $Installer) {
    # Publishing what an earlier -Build made is fine; say which files are used.
    Write-Host 'Publishing the installer built earlier (target\release\bundle\nsis).'
}

# ---- the version ---------------------------------------------------------------------------
if (-not $Version) {
    $cargo = [IO.File]::ReadAllText((Join-Path $root 'Cargo.toml'))
    $m = [regex]::Match($cargo, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"')
    if (-not $m.Success) { Stop-Release 'version not found in [workspace.package] of Cargo.toml' }
    $Version = $m.Groups[1].Value
}
if ($NoAppImage -and -not $LinuxDir) { Stop-Release '-NoAppImage only applies with -LinuxDir (the folder holding the .deb).' }
if ($Version -notmatch '^\d+\.\d+\.\d+([-+][0-9A-Za-z.-]+)?$') { Stop-Release "not a semantic version: $Version" }
$tag = "v$Version"

# ---- the notes -----------------------------------------------------------------------------
if (-not $Notes) { $Notes = Join-Path $root "docs\releases\$tag.md" }
if (-not (Test-Path -LiteralPath $Notes -PathType Leaf)) { Stop-Release "release notes not found: $Notes (write docs\releases\$tag.md first, see docs\RELEASING.md)" }
$notesText = [IO.File]::ReadAllText((Resolve-Path -LiteralPath $Notes).Path).Replace("`r`n", "`n")
$section = [regex]::Match($notesText, '(?ms)^##\s+What changed\s*\n(.*?)(?=^##\s|\z)')
$updateNotes = if ($section.Success -and $section.Groups[1].Value.Trim()) { $section.Groups[1].Value.Trim() } else { $notesText.Trim() }

# ---- build (signed) ------------------------------------------------------------------------
$bundleDir = Join-Path $root 'target\release\bundle\nsis'
if ($Build) {
    Assert-SigningKey
    $overlay = Join-Path $root 'app\src-tauri\tauri.updater.conf.json'
    $saved = $env:TAURI_SIGNING_PRIVATE_KEY
    $env:TAURI_SIGNING_PRIVATE_KEY = $env:TAURI_SIGNING_PRIVATE_KEY_PATH # a path: the CLI reads it, this script doesn't
    Push-Location (Join-Path $root 'app\src-tauri')
    try {
        & cargo tauri build --bundles nsis --config $overlay -- --locked --offline
        if ($LASTEXITCODE -ne 0) { Stop-Release "cargo tauri build failed (exit $LASTEXITCODE)" }
    } finally {
        Pop-Location
        $env:TAURI_SIGNING_PRIVATE_KEY = $saved
    }
    & (Join-Path $PSScriptRoot 'check-installer.ps1')
    if ($LASTEXITCODE -ne 0) { Stop-Release 'check-installer.ps1 failed' }
}

# ---- the files -----------------------------------------------------------------------------
if (-not $Installer) { $Installer = Join-Path $bundleDir "Observatory_${Version}_x64-setup.exe" }
if (-not (Test-Path -LiteralPath $Installer -PathType Leaf)) { Stop-Release "installer not found: $Installer (run with -Build, or pass -Installer)" }
$Installer = (Resolve-Path -LiteralPath $Installer).Path
if (-not $Signature) { $Signature = "$Installer.sig" }
if (-not (Test-Path -LiteralPath $Signature -PathType Leaf)) { Stop-Release "update signature not found: $Signature (the -Build step writes it; a plain cargo tauri build does not)" }
$Signature = (Resolve-Path -LiteralPath $Signature).Path
$sig = Read-UpdateSignature $Signature
$installerName = [IO.Path]::GetFileName($Installer)
$sigName = [IO.Path]::GetFileName($Signature)
if ($sigName -ne "$installerName.sig") { Stop-Release "the signature's name must be $installerName.sig (it is $sigName)" }
$head = New-Object byte[] 2
$fs = [IO.File]::OpenRead($Installer)
try { [void]$fs.Read($head, 0, 2) } finally { $fs.Dispose() }
if ($head[0] -ne 0x4D -or $head[1] -ne 0x5A) { Stop-Release "not a Windows program: $Installer" }

# ---- S9: the Linux packages (optional) ----------------------------------------------------
$linuxFiles = @()
$systemLibraries = $null
if ($LinuxDir) {
    if (-not (Test-Path -LiteralPath $LinuxDir -PathType Container)) { Stop-Release "Linux packages folder not found: $LinuxDir" }
    $LinuxDir = (Resolve-Path -LiteralPath $LinuxDir).Path
    $kinds = @(
        @{ ext = 'deb'; name = 'a .deb package'; magic = [byte[]](0x21, 0x3C, 0x61, 0x72, 0x63, 0x68, 0x3E) }, # "!<arch>"
        @{ ext = 'AppImage'; name = 'an AppImage'; magic = [byte[]](0x7F, 0x45, 0x4C, 0x46) }                  # ELF
    )
    if ($NoAppImage) {
        $kinds = @($kinds[0])
        $skipped = @(Get-ChildItem -LiteralPath $LinuxDir -File -Recurse | Where-Object { $_.Extension -eq '.AppImage' -or $_.Name -like '*.AppImage.sig' })
        foreach ($f in $skipped) { Write-Host "ignored:   $($f.FullName) (-NoAppImage: not checked, signed or uploaded)" -ForegroundColor Yellow }
        Write-Host 'No AppImage (-NoAppImage): for Linux the release has the .deb only, without system-libraries-linux.txt.'
    }
    foreach ($k in $kinds) {
        $want = "Observatory_${Version}_amd64.$($k.ext)"
        $found = @(Get-ChildItem -LiteralPath $LinuxDir -File -Recurse | Where-Object { $_.Extension -eq ".$($k.ext)" })
        if ($found.Count -ne 1) { Stop-Release "expected exactly one .$($k.ext) in $LinuxDir (found $($found.Count))" }
        if ($found[0].Name -ne $want) { Stop-Release "the Linux package must be named $want (it is $($found[0].Name))" }
        $head = New-Object byte[] $k.magic.Length
        $fs = [IO.File]::OpenRead($found[0].FullName)
        try { [void]$fs.Read($head, 0, $head.Length) } finally { $fs.Dispose() }
        for ($i = 0; $i -lt $head.Length; $i++) {
            if ($head[$i] -ne $k.magic[$i]) { Stop-Release "not $($k.name): $($found[0].FullName)" }
        }
        $linuxFiles += $found[0].FullName
    }
    if (-not $NoAppImage) {
        # The versions of the system libraries the AppImage carries; the .deb carries none.
        $systemLibraries = Join-Path $LinuxDir 'system-libraries-linux.txt'
        if (-not (Test-Path -LiteralPath $systemLibraries -PathType Leaf)) { Stop-Release "system-libraries-linux.txt not found in $LinuxDir (CI's Linux job writes it into the artifact)" }
        if ([IO.File]::ReadAllText($systemLibraries) -notmatch "(?m)^webkit2gtk\t") { Stop-Release "system-libraries-linux.txt doesn't list the AppImage's libraries: $systemLibraries" }
    }
}

# ---- S9: the Linux update signature (the AppImage's; the .deb's with -NoAppImage) ----------
$linuxSig = $null
$linuxSigFile = $null
if ($LinuxDir) {
    Assert-SigningKey
    $linuxSigned = $linuxFiles[-1] # the AppImage, or the .deb when it is the only package
    $what = if ($NoAppImage) { 'the .deb' } else { 'the AppImage' }
    $linuxSigFile = "$linuxSigned.sig"
    # Never reuse an old signature, but don't lose it either: it moves aside and comes back if
    # signing fails, so a failed run leaves the folder as it was.
    $linuxSigBackup = $null
    if (Test-Path -LiteralPath $linuxSigFile) {
        $linuxSigBackup = "$linuxSigFile.before-publish"
        Move-Item -LiteralPath $linuxSigFile -Destination $linuxSigBackup -Force
    }
    $linuxSigOk = $false
    try { # every stop below (exit) still runs the finally, which puts the folder back as it was
        $saved = $env:TAURI_SIGNING_PRIVATE_KEY
        $env:TAURI_SIGNING_PRIVATE_KEY = $null # the CLI takes the key from TAURI_SIGNING_PRIVATE_KEY_PATH; both set is refused
        $savedPreference = $ErrorActionPreference
        $ErrorActionPreference = 'Continue' # the CLI's progress on stderr isn't a failure; its exit code is
        try {
            & cargo tauri signer sign --app-version $Version $linuxSigned
            $signed = $LASTEXITCODE
        } finally {
            $ErrorActionPreference = $savedPreference
            $env:TAURI_SIGNING_PRIVATE_KEY = $saved
        }
        if ($signed -ne 0) { Stop-Release "cargo tauri signer sign failed for $what (exit $signed)" }
        if (-not (Test-Path -LiteralPath $linuxSigFile -PathType Leaf)) { Stop-Release "signing wrote no signature: $linuxSigFile" }
        $linuxSig = Read-UpdateSignature $linuxSigFile
        if ((Get-SignatureKeyId $linuxSig $linuxSigFile) -ne (Get-SignatureKeyId $sig $Signature)) {
            Stop-Release "$what was signed with another key than the installer: $linuxSigFile (set TAURI_SIGNING_PRIVATE_KEY_PATH to the updater key)"
        }
        $linuxSigOk = $true
    } finally {
        if (-not $linuxSigOk) {
            if (Test-Path -LiteralPath $linuxSigFile) { Remove-Item -LiteralPath $linuxSigFile -Force } # a rejected new signature never stays
            if ($linuxSigBackup) {
                Move-Item -LiteralPath $linuxSigBackup -Destination $linuxSigFile -Force
                Write-Host "restored:  $linuxSigFile (the signature that was there before)" -ForegroundColor Yellow
            }
        } elseif ($linuxSigBackup) {
            Remove-Item -LiteralPath $linuxSigBackup -Force
        }
    }
    Write-Host "signed:    $linuxSigFile"
}

if (-not $OutDir) { $OutDir = Split-Path -Parent $Installer }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path

# ---- SHA256SUMS.txt ------------------------------------------------------------------------
$sums = Join-Path $OutDir 'SHA256SUMS.txt'
& (Join-Path $PSScriptRoot 'checksums.ps1') -Installer $Installer -OutFile $sums
if (-not $?) { Stop-Release 'checksums.ps1 failed' }
foreach ($f in $linuxFiles) {
    $h = (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLowerInvariant()
    [IO.File]::AppendAllText($sums, "$h  $([IO.Path]::GetFileName($f))`n", $utf8)
    Write-Host "sha256:    $h  $([IO.Path]::GetFileName($f))"
}
if (-not $LinuxDir) { Write-Host 'No Linux packages (-LinuxDir not given): the release has the Windows installer only.' }

# ---- latest.json ---------------------------------------------------------------------------
if (-not $PubDate) { $PubDate = [DateTime]::UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'") }
$url = "https://github.com/$Repo/releases/download/$tag/$installerName"
$latest = [ordered]@{
    version   = $Version
    notes     = $updateNotes
    pub_date  = $PubDate
    platforms = [ordered]@{
        'windows-x86_64' = [ordered]@{ signature = $sig; url = $url }
    }
}
if ($linuxSig) {
    # Linux copies are only told; they never download or install it (updates/service.rs), so the
    # url only has to be a real file of the release: the AppImage, or the .deb with -NoAppImage.
    $linuxUrl = "https://github.com/$Repo/releases/download/$tag/$([IO.Path]::GetFileName($linuxSigned))"
    $latest.platforms['linux-x86_64'] = [ordered]@{ signature = $linuxSig; url = $linuxUrl }
}
$latestPath = Join-Path $OutDir 'latest.json'
[IO.File]::WriteAllText($latestPath, (($latest | ConvertTo-Json -Depth 5) + "`n"), $utf8)
Write-Host "wrote:     $latestPath"
Write-Host "version:   $Version (tag $tag)"
Write-Host "url:       $url"
if ($linuxSig) { Write-Host "linux url: $linuxUrl" }

# ---- publish -------------------------------------------------------------------------------
$assets = @($Installer, $Signature) + $linuxFiles + @($linuxSigFile, $systemLibraries | Where-Object { $_ }) + @($latestPath, $sums)
$ghArgs = @('release', 'create', $tag, '--repo', $Repo, '--title', "Observatory $Version", '--notes-file', (Resolve-Path -LiteralPath $Notes).Path) + $assets
if (-not $Publish) {
    Write-Host ''
    Write-Host 'DRY RUN: nothing was published. With -Publish this runs:' -ForegroundColor Yellow
    Write-Host ('  gh ' + (($ghArgs | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }) -join ' '))
    exit 0
}
if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { Stop-Release 'gh (GitHub CLI) is not installed or not on PATH' }
& gh @ghArgs
if ($LASTEXITCODE -ne 0) { Stop-Release "gh release create failed (exit $LASTEXITCODE)" }
Write-Host "Published $tag on $Repo." -ForegroundColor Green
