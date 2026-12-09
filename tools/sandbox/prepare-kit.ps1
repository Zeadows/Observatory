<#
.SYNOPSIS
  Assembles the read-only folder the Windows Sandbox test sees (decision D23).

.DESCRIPTION
  Creates target\sandbox-kit\ObservatoryTest\ (emptied first) with only test artifacts:
    installer\Observatory_<version>_x64-setup.exe and SHA256SUMS.txt   (the build under test)
    upgrade\<file name>.exe and SHA256SUMS.txt                         (optional, -UpgradeInstaller)
    CHECKLIST.md                                                       (tools\sandbox\CHECKLIST.md)
    fixtures\                                                          (tools\sandbox\fixtures, synthetic)
    commands\                                                          (tools\sandbox\commands: double-click a step's .cmd)
  and target\sandbox-kit\observatory-test.wsb pointing at that folder.

  It copies files only. It does not start Windows Sandbox, enable any Windows feature or run
  the installer. Open the .wsb yourself when you are ready.
#>
[CmdletBinding()]
param(
    [string]$Installer,
    [string]$UpgradeInstaller
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$here = $PSScriptRoot

if (-not $Installer) {
    $cargo = [IO.File]::ReadAllText((Join-Path $repo 'Cargo.toml'))
    $version = [regex]::Match($cargo, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"').Groups[1].Value
    $Installer = Join-Path $repo "target\release\bundle\nsis\Observatory_${version}_x64-setup.exe"
}
if (-not (Test-Path -LiteralPath $Installer)) { throw "installer not found: $Installer" }

$kitRoot = Join-Path $repo 'target\sandbox-kit'
$kit = Join-Path $kitRoot 'ObservatoryTest'
if (Test-Path -LiteralPath $kit) { Remove-Item -LiteralPath $kit -Recurse -Force }
New-Item -ItemType Directory -Path (Join-Path $kit 'installer') -Force | Out-Null

function Add-Installer([string]$source, [string]$folder) {
    $dest = Join-Path $kit $folder
    New-Item -ItemType Directory -Path $dest -Force | Out-Null
    $item = Get-Item -LiteralPath $source
    Copy-Item -LiteralPath $item.FullName -Destination $dest
    & (Join-Path $repo 'scripts\checksums.ps1') -Installer (Join-Path $dest $item.Name) -OutFile (Join-Path $dest 'SHA256SUMS.txt') | Out-Host
}

Add-Installer $Installer 'installer'
if ($UpgradeInstaller) { Add-Installer $UpgradeInstaller 'upgrade' }
Copy-Item -LiteralPath (Join-Path $here 'CHECKLIST.md') -Destination $kit
Copy-Item -LiteralPath (Join-Path $here 'fixtures') -Destination $kit -Recurse
Copy-Item -LiteralPath (Join-Path $here 'commands') -Destination $kit -Recurse

$wsb = [IO.File]::ReadAllText((Join-Path $here 'observatory-test.wsb'))
$wsb = [regex]::Replace($wsb, '<HostFolder>[^<]*</HostFolder>', "<HostFolder>$([Security.SecurityElement]::Escape($kit))</HostFolder>")
[IO.File]::WriteAllText((Join-Path $kitRoot 'observatory-test.wsb'), $wsb, (New-Object System.Text.UTF8Encoding($false)))

Write-Host ''
Write-Host "Kit ready (read-only inside the Sandbox): $kit"
Get-ChildItem -LiteralPath $kit -Recurse -File | ForEach-Object { '  ' + $_.FullName.Substring($kit.Length + 1) } | Write-Host
Write-Host "Open this when ready: $(Join-Path $kitRoot 'observatory-test.wsb')"
