<#
.SYNOPSIS
  Writes SHA256SUMS.txt for the built Observatory installer.

.DESCRIPTION
  Finds target\release\bundle\nsis\Observatory_<version>_x64-setup.exe for the version in the
  workspace Cargo.toml (or the file given with -Installer), hashes it with Get-FileHash and
  writes SHA256SUMS.txt next to it, in the usual `sha256sum` format:

      <64 lowercase hex digits>  <file name>

  Anyone can check a download with:
      (Get-FileHash .\Observatory_<version>_x64-setup.exe -Algorithm SHA256).Hash
  and compare it with the line in SHA256SUMS.txt (Windows prints it in upper case).
#>
[CmdletBinding()]
param(
    [string]$Installer,
    [string]$OutFile
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$repo = Split-Path -Parent $PSScriptRoot

if (-not $Installer) {
    $cargo = [IO.File]::ReadAllText((Join-Path $repo 'Cargo.toml'))
    $m = [regex]::Match($cargo, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"')
    if (-not $m.Success) { throw 'version not found in [workspace.package] of Cargo.toml' }
    $version = $m.Groups[1].Value
    $Installer = Join-Path $repo "target\release\bundle\nsis\Observatory_${version}_x64-setup.exe"
}
if (-not (Test-Path -LiteralPath $Installer)) {
    throw "installer not found: $Installer (build it with: cargo tauri build --bundles nsis -- --locked --offline)"
}
$item = Get-Item -LiteralPath $Installer
if (-not $OutFile) { $OutFile = Join-Path $item.DirectoryName 'SHA256SUMS.txt' }

$hash = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
$line = "$hash  $($item.Name)`n"
[IO.File]::WriteAllText($OutFile, $line, (New-Object System.Text.UTF8Encoding($false)))

Write-Host "installer: $($item.FullName)"
Write-Host "size:      $($item.Length) bytes ($([math]::Round($item.Length / 1MB, 2)) MiB)"
Write-Host "sha256:    $hash"
Write-Host "wrote:     $OutFile"
