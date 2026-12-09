<#
.SYNOPSIS
  The command steps of CHECKLIST.md, so they can be run inside Windows Sandbox without typing
  or pasting (the Sandbox has no clipboard).

.DESCRIPTION
  Double-click the matching <step>-<name>.cmd file in this folder; it runs this script with
  -Step <step> and keeps the window open. Each step prints what it did, what the checklist
  expects, and its own verdict where it can judge it (OK / NOT OK). Write the result in the
  checklist yourself.

  Only for the throw-away Sandbox: some steps install, uninstall, copy test data over
  Observatory's data folder or create a junction.
#>
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Step)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

$kit = Split-Path -Parent $PSScriptRoot
$dataDir = Join-Path $env:APPDATA 'com.zead.observatory'
$profileDir = Join-Path $env:LOCALAPPDATA 'com.zead.observatory'
$installDir = Join-Path $env:LOCALAPPDATA 'Observatory'
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Observatory'
$webview2Guid = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'

function Say([string]$text) { Write-Host $text }
function Expect([string]$text) { Write-Host "Expected: $text" -ForegroundColor Cyan }
function Verdict([bool]$ok, [string]$what) {
    if ($ok) { Write-Host "OK      $what" -ForegroundColor Green } else { Write-Host "NOT OK  $what" -ForegroundColor Red }
}
function Get-Installer {
    $found = @(Get-ChildItem -Path (Join-Path $kit 'installer') -Filter 'Observatory_*_x64-setup.exe')
    if ($found.Count -ne 1) { throw "expected one installer in $kit\installer, found $($found.Count)" }
    return $found[0].FullName
}
function Test-AppRunning { return [bool](Get-Process -Name 'observatory-app' -ErrorAction SilentlyContinue) }
function Stop-IfAppRunning {
    if (Test-AppRunning) { throw 'Observatory is running. Close it first, then run this step again.' }
}
function Show-Folder([string]$path) {
    if (Test-Path -LiteralPath $path) {
        Get-ChildItem -LiteralPath $path -Force | Format-Table Mode, Length, Name -AutoSize | Out-String | Write-Host
    } else {
        Say "$path does not exist"
    }
}
function Wait-Uninstaller([int]$seconds = 60) {
    # The uninstaller copies itself to %TEMP% and returns at once; wait for it to finish
    for ($i = 0; $i -lt $seconds; $i++) {
        Start-Sleep -Seconds 1
        if (-not (Test-Path -LiteralPath (Join-Path $installDir 'uninstall.exe')) -and
            -not (Get-Process -Name 'Un*' -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$env:TEMP\~nsu*" })) { return $true }
    }
    return $false
}
function Install-Silent([string[]]$extra = @()) {
    $setup = Get-Installer
    Say "Running: $setup /S $($extra -join ' ')"
    $p = Start-Process -FilePath $setup -ArgumentList (@('/S') + $extra) -Wait -PassThru
    Verdict ($p.ExitCode -eq 0) "installer exit code $($p.ExitCode)"
}
function Show-InstallEntry {
    if (Test-Path $uninstallKey) {
        Get-ItemProperty $uninstallKey | Select-Object DisplayName, Publisher, DisplayVersion, InstallLocation | Format-List | Out-String | Write-Host
    } else {
        Say 'No Add/Remove entry for Observatory'
    }
}

Write-Host "=== Step $Step ===" -ForegroundColor Yellow
switch ($Step) {
    '1.1' {
        foreach ($folder in 'installer', 'upgrade') {
            $dir = Join-Path $kit $folder
            $sums = Join-Path $dir 'SHA256SUMS.txt'
            if (-not (Test-Path -LiteralPath $sums)) { continue }
            foreach ($line in [IO.File]::ReadAllLines($sums)) {
                if ($line -notmatch '^([0-9a-fA-F]{64})\s+\*?(.+)$') { continue }
                $file = Join-Path $dir $Matches[2].Trim()
                $actual = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash
                Say "$folder\$($Matches[2].Trim())"
                Say "  listed: $($Matches[1].ToUpperInvariant())"
                Say "  actual: $actual"
                Verdict ($actual -eq $Matches[1].ToUpperInvariant()) 'hashes match'
            }
        }
    }
    '2.9' {
        Show-InstallEntry
        Expect 'Observatory, zead, the version you built, "C:\Users\WDAGUtilityAccount\AppData\Local\Observatory"'
    }
    '2.10' {
        Show-Folder $installDir
        $want = @('LICENSE-APACHE', 'LICENSE-MIT', 'THIRD-PARTY-LICENSES.txt', 'THIRD-PARTY-NOTICES.md', 'observatory-app.exe', 'uninstall.exe')
        $got = @(Get-ChildItem -LiteralPath $installDir -Force -ErrorAction SilentlyContinue | ForEach-Object Name | Sort-Object)
        Verdict ($got.Count -gt 0 -and @(Compare-Object $want $got).Count -eq 0) 'exactly the six expected files'
    }
    '2.13' {
        Show-Folder $dataDir
        Expect 'the data folder exists (settings, logs, observatory.lock)'
    }
    '4.1' {
        Stop-IfAppRunning
        $chats = Join-Path $dataDir 'chats'
        New-Item -ItemType Directory -Path $chats -Force | Out-Null
        Copy-Item -Path (Join-Path $kit 'fixtures\good-data\chats\*.json') -Destination $chats
        Show-Folder $chats
        Say 'Copied the synthetic chat. Next: start Observatory and open Chat (step 4.2).'
    }
    '7.1' {
        Stop-IfAppRunning
        Copy-Item -LiteralPath (Join-Path $kit 'fixtures\damaged-settings\settings.json') -Destination (Join-Path $dataDir 'settings.json') -Force
        Say 'Damaged settings.json copied in. Next: start Observatory (step 7.2).'
    }
    '7.2' {
        Show-Folder $dataDir
        Expect 'a settings.damaged-<time>.json copy next to settings.json'
    }
    '7.3' {
        Stop-IfAppRunning
        $chats = Join-Path $dataDir 'chats'
        if (Test-Path -LiteralPath "$chats.real") { throw "$chats.real already exists; run 7.5 first" }
        Rename-Item -LiteralPath $chats -NewName 'chats.real'
        Copy-Item -LiteralPath (Join-Path $kit 'fixtures\chats-as-file\chats') -Destination $dataDir
        Show-Folder $dataDir
        Say '"chats" is now a file and the real folder is "chats.real". Next: start Observatory (step 7.4).'
    }
    '7.5' {
        Stop-IfAppRunning
        $chats = Join-Path $dataDir 'chats'
        if ((Test-Path -LiteralPath $chats -PathType Leaf)) { Remove-Item -LiteralPath $chats -Force }
        if (Test-Path -LiteralPath "$chats.real") { Rename-Item -LiteralPath "$chats.real" -NewName 'chats' }
        Show-Folder $chats
        Say 'Restored. Next: start Observatory; the synthetic chat should be there.'
    }
    '8.3' {
        Show-Folder (Join-Path $dataDir 'chats')
        Expect 'still there, with the synthetic chat'
    }
    '8.5' {
        $paths = @($dataDir, $profileDir, 'HKCU:\Software\zead\Observatory')
        foreach ($p in $paths) { Say ("{0,-6} {1}" -f (Test-Path -LiteralPath $p), $p) }
        Verdict (-not ($paths | Where-Object { Test-Path -LiteralPath $_ })) 'all three are gone'
    }
    '9.1' {
        foreach ($key in "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$webview2Guid", "HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$webview2Guid") {
            $pv = (Get-ItemProperty -Path $key -Name pv -ErrorAction SilentlyContinue)
            Say ("{0}`n  pv = {1}" -f $key, $(if ($pv) { $pv.pv } else { '(none)' }))
        }
        Expect 'a real version number (not empty, not 0.0.0.0) in at least one of them'
    }
    '10.2' {
        $outside = Join-Path $HOME 'Desktop\outside'
        New-Item -ItemType Directory -Path $outside -Force | Out-Null
        Set-Content -LiteralPath (Join-Path $outside 'keep.txt') -Value 'must survive'
        $link = Join-Path $dataDir 'link-test'
        if (-not (Test-Path -LiteralPath $dataDir)) { throw "$dataDir does not exist; do 10.1 first" }
        cmd /c mklink /J "$link" "$outside"
        Verdict (((Get-Item -LiteralPath $link -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) "junction $link -> $outside"
        Say 'Next: uninstall from Settings > Apps with the box ticked (step 10.4).'
    }
    '10.5' {
        $keep = Join-Path $HOME 'Desktop\outside\keep.txt'
        $text = if (Test-Path -LiteralPath $keep) { (Get-Content -LiteralPath $keep) -join '' } else { '(missing)' }
        Verdict ($text -eq 'must survive') "10.5 keep.txt says: $text"
        Show-Folder $dataDir
        Verdict (Test-Path -LiteralPath (Join-Path $dataDir 'link-test')) '10.6 data folder still there with the link'
        Verdict (-not (Test-Path -LiteralPath $profileDir)) '10.7 WebView profile folder deleted'
        Verdict (-not (Test-Path -LiteralPath 'HKCU:\Software\zead\Observatory')) '10.8 registry key HKCU\Software\zead\Observatory removed (expected even though a folder was refused)'
    }
    { $_ -in '11.1', '11.4' } {
        Install-Silent
        Show-InstallEntry
        Show-Folder $installDir
        Say 'Check the Start menu and the desktop shortcut too.'
    }
    '11.5' {
        $un = Join-Path $installDir 'uninstall.exe'
        Say "Running: $un /S"
        Start-Process -FilePath $un -ArgumentList '/S' -Wait
        Verdict (Wait-Uninstaller) 'uninstaller finished'
        Verdict (-not (Test-Path $uninstallKey)) 'Add/Remove entry gone'
        Verdict (Test-Path -LiteralPath (Join-Path $dataDir 'chats')) 'data folder and chats kept'
    }
    '11.6' {
        Install-Silent
        $un = Join-Path $installDir 'uninstall.exe'
        Say "Running: $un /S /DELETEAPPDATA"
        Start-Process -FilePath $un -ArgumentList '/S', '/DELETEAPPDATA' -Wait
        Verdict (Wait-Uninstaller) 'uninstaller finished'
        Verdict (-not (Test-Path -LiteralPath $dataDir)) "$dataDir removed"
        Verdict (-not (Test-Path -LiteralPath $profileDir)) "$profileDir removed"
    }
    '11.7' {
        Install-Silent @('/D=C:\ObsTest')
        Show-InstallEntry
        Verdict (Test-Path -LiteralPath 'C:\ObsTest\observatory-app.exe') 'installed in C:\ObsTest'
    }
    default { throw "unknown step '$Step'" }
}
