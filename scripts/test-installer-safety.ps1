<#
.SYNOPSIS
  Headless test of the uninstaller's data-safety functions (app/src-tauri/nsis/data-safety.nsh).

.DESCRIPTION
  Compiles app/src-tauri/nsis/tests/data-safety-test.nsi with the makensis the Tauri bundler
  downloaded (%LOCALAPPDATA%\tauri\NSIS*), warnings as errors, then runs it silently against
  folders this script creates under a fresh %TEMP%\observatory-nsis-test-* folder:

  - "Delete app data": a plain folder is deleted; a folder that is, or contains, a junction
    (at any depth, also a dangling one), a symbolic link (when Windows lets this user create
    one), a path that is not canonical, relative, a network path, a file or the wrong folder
    name is refused and nothing in it, or behind its links, is touched.
  - Listing errors fail closed: a forced FindNextFile error and a folder this user may not list
    are both refused.
  - Upgrade detection: the test uninstaller reports "not in place" only when NSIS has run it
    from its %TEMP%\~nsuN.tmp copy (a normal uninstall). Started with `_?=<folder>` (how an
    installer runs it) it reports "in place", also with a trailing backslash, other letter case,
    8.3 short names or through a junction, and from any unrecognised location.
  - The real hooks.nsh (app/src-tauri/nsis/tests/hooks-test.nsi): box unticked deletes nothing;
    box ticked deletes through the guard and never through the template's own RmDir /r; a
    junction inside is refused; an in-place (upgrade) run with /DELETEAPPDATA switches to update
    mode, skips the confirmation page and deletes nothing.
  - WebView2 (app/src-tauri/nsis/tests/webview2-test.nsi): a registered version of "0.0.0.0"
    (and no real version elsewhere) is repaired; a real version, or none at all, is not. Uses a
    temporary key under HKCU\Software, removed at the end.

  It never touches Observatory's real data folders, never runs the real installer or
  uninstaller, opens no window and needs no admin rights. Exit code 0 = every case passed.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

$repo = Split-Path -Parent $PSScriptRoot
$nsisDir = Join-Path $repo 'app\src-tauri\nsis'
$makensis = Get-ChildItem -Path (Join-Path $env:LOCALAPPDATA 'tauri') -Filter 'NSIS*' -Directory -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName 'makensis.exe' } |
    Where-Object { Test-Path -LiteralPath $_ } |
    Select-Object -First 1
if (-not $makensis) {
    Write-Error 'makensis not found under %LOCALAPPDATA%\tauri. Run `cargo tauri build --bundles nsis` once; the bundler downloads NSIS there.'
}

$root = Join-Path ([IO.Path]::GetTempPath()) ('observatory-nsis-test-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $root | Out-Null
$leaf = 'com.zead.observatory'
$script:failures = 0
$script:results = @()

function Write-Result([string]$name, [string]$verdict, [string]$note) {
    $script:results += [pscustomobject]@{ Case = $name; Result = $verdict; Note = $note }
    if ($verdict -eq 'FAIL') { $script:failures++ }
}

function Invoke-Cmd([string[]]$cmdArgs) {
    # Windows PowerShell turns a native program's stderr into errors; run cmd with that off.
    $old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    try { $out = & cmd.exe /d /c @cmdArgs 2>&1; return @($LASTEXITCODE, ($out | Out-String)) }
    finally { $ErrorActionPreference = $old }
}

function New-Junction([string]$link, [string]$target) {
    $r = Invoke-Cmd @('mklink', '/J', $link, $target)
    if ($r[0] -ne 0) { throw "mklink /J failed: $($r[1])" }
}

function New-FileTree([string]$dir) {
    New-Item -ItemType Directory -Path (Join-Path $dir 'chats') -Force | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $dir 'uploads\ab') -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $dir 'settings.json') -Value '{"synthetic":true}' -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $dir 'chats\c1.json') -Value '{"id":"c1","synthetic":true}' -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $dir ('chats\name with spaces ' + [char]0x00FC + '.json')) -Value '{}' -Encoding UTF8
    Set-Content -LiteralPath (Join-Path $dir 'uploads\ab\blob.bin') -Value 'synthetic' -Encoding ASCII
}

function New-Victim([string]$dir) {
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
    Set-Content -LiteralPath (Join-Path $dir 'must-survive.txt') -Value 'outside data' -Encoding ASCII
    return (Join-Path $dir 'must-survive.txt')
}

$exe = Join-Path $root 'data-safety-test.exe'
$nsi = Join-Path $nsisDir 'tests\data-safety-test.nsi'
$ErrorActionPreference = 'Continue'
$log = & $makensis -V2 -WX -INPUTCHARSET UTF8 "/DOUTFILE=$exe" "/DOBS_NSIS_DIR=$nsisDir" $nsi 2>&1
$compileExit = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
if ($compileExit -ne 0 -or -not (Test-Path -LiteralPath $exe)) {
    $log | Write-Host
    Write-Error 'makensis failed to compile the test harness (warnings count as errors).'
}
# The same harness with every FindNextFileW forced to fail with ERROR_ACCESS_DENIED (5), to prove
# the walk fails closed. The define exists only in test builds.
$exeFindNextFails = Join-Path $root 'data-safety-test-findnext.exe'
$ErrorActionPreference = 'Continue'
$log = & $makensis -V2 -WX -INPUTCHARSET UTF8 "/DOUTFILE=$exeFindNextFails" "/DOBS_NSIS_DIR=$nsisDir" '/DOBS_TEST_FORCE_FINDNEXT_ERROR=5' $nsi 2>&1
$compileExit = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
if ($compileExit -ne 0) { $log | Write-Host; Write-Error 'makensis failed to compile the FindNext test harness.' }
$script:removeExe = $exe

function Invoke-Remove([string]$target, [string]$expectedLeaf = $leaf) {
    $out = Join-Path $root ('result-' + [guid]::NewGuid().ToString('N').Substring(0, 8) + '.txt')
    $p = Start-Process -FilePath $script:removeExe -ArgumentList @('/MODE=remove', "/TARGET=$target", "/LEAF=$expectedLeaf", "/OUT=$out") -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -ne 0) { return @('error', "exit code $($p.ExitCode)") }
    if (-not (Test-Path -LiteralPath $out)) { return @('error', 'no result file') }
    $text = [IO.File]::ReadAllText($out, [Text.Encoding]::Unicode).TrimStart([char]0xFEFF)
    $parts = $text.Split('|', 2)
    return @($parts[0], $(if ($parts.Count -gt 1) { $parts[1] } else { '' }))
}

function Test-Case([string]$name, [string]$target, [string]$expected, [string[]]$mustExist, [string[]]$mustBeGone, [string]$expectedLeaf = $leaf) {
    $r = Invoke-Remove $target $expectedLeaf
    $problems = @()
    if ($r[0] -ne $expected) { $problems += "status '$($r[0])', expected '$expected'" }
    foreach ($p in $mustExist) { if (-not (Test-Path -LiteralPath $p)) { $problems += "missing: $p" } }
    foreach ($p in $mustBeGone) { if (Test-Path -LiteralPath $p) { $problems += "still there: $p" } }
    if ($problems.Count -eq 0) { Write-Result $name 'PASS' "$($r[0]): $($r[1])" }
    else { Write-Result $name 'FAIL' ($problems -join '; ') }
}

try {
    # 1. Plain folder with nested files: deleted.
    $c = Join-Path $root 'plain'; $d = Join-Path $c $leaf; New-FileTree $d
    Test-Case 'plain folder is deleted' $d 'removed' @($c) @($d)

    # 2. A junction inside (chats -> a folder elsewhere): refused, nothing touched.
    $c = Join-Path $root 'inner-junction'; $d = Join-Path $c $leaf; New-FileTree $d
    $victim = New-Victim (Join-Path $c 'elsewhere')
    Remove-Item -LiteralPath (Join-Path $d 'chats') -Recurse -Force
    New-Junction (Join-Path $d 'chats') (Join-Path $c 'elsewhere')
    Test-Case 'junction inside is refused' $d 'refused' @($victim, (Join-Path $d 'settings.json'), (Join-Path $d 'uploads\ab\blob.bin')) @()

    # 3. A junction three levels down: refused.
    $c = Join-Path $root 'deep-junction'; $d = Join-Path $c $leaf; New-FileTree $d
    $victim = New-Victim (Join-Path $c 'elsewhere')
    New-Item -ItemType Directory -Path (Join-Path $d 'uploads\ab\cd') -Force | Out-Null
    New-Junction (Join-Path $d 'uploads\ab\cd\link') (Join-Path $c 'elsewhere')
    Test-Case 'deep junction is refused' $d 'refused' @($victim, (Join-Path $d 'chats\c1.json')) @()

    # 4. The data folder itself is a junction: refused, the target is untouched.
    $c = Join-Path $root 'top-junction'; $d = Join-Path $c $leaf
    $target = Join-Path $c 'real-data'; New-FileTree $target
    New-Junction $d $target
    Test-Case 'folder that is a junction is refused' $d 'refused' @((Join-Path $target 'settings.json'), (Join-Path $target 'chats\c1.json')) @()

    # 5. A dangling junction inside (its target was deleted): refused.
    $c = Join-Path $root 'dangling'; $d = Join-Path $c $leaf; New-FileTree $d
    $gone = Join-Path $c 'gone'; New-Item -ItemType Directory -Path $gone | Out-Null
    New-Junction (Join-Path $d 'old-link') $gone
    Remove-Item -LiteralPath $gone -Force
    Test-Case 'dangling junction is refused' $d 'refused' @((Join-Path $d 'settings.json')) @()

    # 6. Symbolic links need a privilege (admin or Developer Mode); test them when available.
    $c = Join-Path $root 'symlink-dir'; $d = Join-Path $c $leaf; New-FileTree $d
    $victim = New-Victim (Join-Path $c 'elsewhere')
    $r = Invoke-Cmd @('mklink', '/D', (Join-Path $d 'dirlink'), (Join-Path $c 'elsewhere'))
    if ($r[0] -eq 0) {
        Test-Case 'directory symbolic link is refused' $d 'refused' @($victim, (Join-Path $d 'settings.json')) @()
    } else {
        Write-Result 'directory symbolic link is refused' 'SKIPPED' 'this user may not create symbolic links (needs admin or Developer Mode)'
    }
    $c = Join-Path $root 'symlink-file'; $d = Join-Path $c $leaf; New-FileTree $d
    $victim = New-Victim (Join-Path $c 'elsewhere')
    $r = Invoke-Cmd @('mklink', (Join-Path $d 'filelink.txt'), $victim)
    if ($r[0] -eq 0) {
        Test-Case 'file symbolic link is refused' $d 'refused' @($victim, (Join-Path $d 'settings.json')) @()
    } else {
        Write-Result 'file symbolic link is refused' 'SKIPPED' 'this user may not create symbolic links (needs admin or Developer Mode)'
    }

    # 7. A hard link inside is a plain file name: the folder is deleted, the other name keeps its data.
    $c = Join-Path $root 'hardlink'; $d = Join-Path $c $leaf; New-FileTree $d
    $victim = New-Victim (Join-Path $c 'elsewhere')
    $r = Invoke-Cmd @('mklink', '/H', (Join-Path $d 'hard.txt'), $victim)
    if ($r[0] -eq 0) {
        Test-Case 'hard link: folder deleted, other name kept' $d 'removed' @($victim) @($d)
    } else {
        Write-Result 'hard link: folder deleted, other name kept' 'SKIPPED' 'mklink /H failed'
    }

    # 8. Wrong folder name, relative, network, non-canonical, file, absent.
    $c = Join-Path $root 'wrong-name'; $d = Join-Path $c 'com.zead.observatory-old'; New-FileTree $d
    Test-Case 'wrong folder name is refused' $d 'refused' @((Join-Path $d 'settings.json')) @()

    $c = Join-Path $root 'dotdot'; $d = Join-Path $c $leaf; New-FileTree $d
    Test-Case 'non-canonical path (..) is refused' (Join-Path $c "x\..\$leaf") 'refused' @((Join-Path $d 'settings.json')) @()
    Test-Case 'forward slashes are refused' ($d -replace '\\', '/') 'refused' @((Join-Path $d 'settings.json')) @()
    Test-Case 'relative path is refused' $leaf 'refused' @((Join-Path $d 'settings.json')) @()
    Test-Case 'network path is refused' "\\localhost\c$\$leaf" 'refused' @() @()
    Test-Case 'empty folder name is refused' $d 'refused' @((Join-Path $d 'settings.json')) @() ''

    $c = Join-Path $root 'is-file'; New-Item -ItemType Directory -Path $c | Out-Null
    $f = Join-Path $c $leaf; Set-Content -LiteralPath $f -Value 'not a folder' -Encoding ASCII
    Test-Case 'a file with the name is refused' $f 'refused' @($f) @()

    Test-Case 'absent folder is reported as absent' (Join-Path $root "absent\$leaf") 'absent' @() @()

    # 9. A path longer than Windows' classic limit cannot be checked: refused, nothing deleted.
    $c = Join-Path $root 'long-path'; $d = Join-Path $c $leaf; New-FileTree $d
    $deep = '\\?\' + $d
    for ($i = 0; $i -lt 30; $i++) { $deep += '\' + ('segment' + $i).PadRight(12, 'x') }
    [IO.Directory]::CreateDirectory($deep) | Out-Null
    Test-Case 'over-long path inside is refused' $d 'refused' @((Join-Path $d 'settings.json')) @()

    # 10. A file another program holds open: what can go goes, the rest is reported as partial.
    $c = Join-Path $root 'locked'; $d = Join-Path $c $leaf; New-FileTree $d
    $lockedFile = Join-Path $d 'chats\c1.json'
    $handle = [IO.File]::Open($lockedFile, 'Open', 'Read', 'None')
    try { Test-Case 'locked file is reported as partial' $d 'partial' @($lockedFile) @((Join-Path $d 'settings.json')) }
    finally { $handle.Dispose() }

    # 10b. Listing failures fail closed.
    $c = Join-Path $root 'findnext'; $d = Join-Path $c $leaf; New-FileTree $d
    $script:removeExe = $exeFindNextFails
    Test-Case 'FindNext error (forced, access denied) is refused' $d 'refused' @((Join-Path $d 'settings.json'), (Join-Path $d 'chats\c1.json')) @()
    $script:removeExe = $exe
    $c = Join-Path $root 'unlistable'; $d = Join-Path $c $leaf; New-FileTree $d
    $locked = Join-Path $d 'chats'
    $who = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $r = Invoke-Cmd @('icacls', $locked, '/deny', "${who}:(RD)")
    if ($r[0] -eq 0) {
        try { Test-Case 'folder that cannot be listed is refused' $d 'refused' @((Join-Path $d 'settings.json')) @() }
        finally { $null = Invoke-Cmd @('icacls', $locked, '/remove:d', $who) }
    } else {
        Write-Result 'folder that cannot be listed is refused' 'SKIPPED' "icacls failed: $($r[1])"
    }

    # 11. Upgrade detection (see OBS_UPGRADE_DETECT_FUNCTION in data-safety.nsh).
    $inst = Join-Path $root 'inst'; New-Item -ItemType Directory -Path $inst | Out-Null
    $p = Start-Process -FilePath $exe -ArgumentList @('/MODE=uninstaller', "/OUT=$inst") -Wait -PassThru -WindowStyle Hidden
    $un = Join-Path $inst 'uninstall.exe'
    $script:detectIndex = 0
    function Invoke-Detect([string]$name, [string]$exePath, [string[]]$extra, [string]$expected) {
        $script:detectIndex++
        $out = Join-Path $root ("detect-$($script:detectIndex).txt")
        Start-Process -FilePath $exePath -ArgumentList (@('/S', "/OUT=$out") + $extra) -Wait -WindowStyle Hidden | Out-Null
        # Without _?= the stub copies itself to %TEMP% and exits at once; wait for the copy.
        for ($i = 0; $i -lt 100 -and -not (Test-Path -LiteralPath $out); $i++) { Start-Sleep -Milliseconds 100 }
        Start-Sleep -Milliseconds 300
        if (-not (Test-Path -LiteralPath $out)) { Write-Result "detect: $name" 'FAIL' 'no result file'; return }
        $t = [IO.File]::ReadAllText($out, [Text.Encoding]::Unicode).TrimStart([char]0xFEFF)
        $problems = @()
        if (-not $t.StartsWith("$expected|")) { $problems += "expected $expected" }
        if ($t.Split('|')[3] -like '*_?=*') { $problems += '$CMDLINE unexpectedly contains _?=' }
        if ($problems.Count -eq 0) { Write-Result "detect: $name" 'PASS' $t } else { Write-Result "detect: $name" 'FAIL' (($problems -join '; ') + ": $t") }
    }
    if ($p.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $un)) {
        Write-Result 'uninstaller written' 'FAIL' "exit $($p.ExitCode)"
    } else {
        Invoke-Detect 'normal uninstall (NSIS temp copy) is not in place' $un @() '0'
        Invoke-Detect 'started with _?= is in place' $un @("_?=$inst") '1'
        Invoke-Detect '_?= with a trailing backslash is in place' $un @("_?=$inst\") '1'
        Invoke-Detect '_?= in different letter case is in place' $un @("_?=$($inst.ToUpperInvariant())") '1'

        $r = Invoke-Cmd @('for', '%I', 'in', "(`"$inst`")", 'do', '@echo', '%~sI')
        $short = $r[1].Trim()
        if ($r[0] -eq 0 -and $short -and $short -ne $inst) {
            Invoke-Detect '8.3 short path to the uninstaller, long _?= is in place' (Join-Path $short 'uninstall.exe') @("_?=$inst") '1'
            Invoke-Detect 'long path to the uninstaller, 8.3 short _?= is in place' $un @("_?=$short") '1'
        } else {
            Write-Result 'detect: 8.3 short paths' 'SKIPPED' 'no 8.3 name on this volume'
        }

        $j = Join-Path $root 'inst-junction'
        New-Junction $j $inst
        Invoke-Detect 'started through a junction to the install folder is in place' (Join-Path $j 'uninstall.exe') @("_?=$inst") '1'

        $other = Join-Path $root 'elsewhere-un'; New-Item -ItemType Directory -Path $other | Out-Null
        Copy-Item -LiteralPath $un -Destination $other
        Invoke-Detect 'unrecognised location with _?= counts as in place (fails safe)' (Join-Path $other 'uninstall.exe') @("_?=$inst") '1'
        Invoke-Detect 'copy elsewhere started normally is not in place' (Join-Path $other 'uninstall.exe') @() '0'
    }
    # 12. The real hooks.nsh, around a stand-in for the template's delete block.
    $hooksExe = Join-Path $root 'hooks-test.exe'
    $ErrorActionPreference = 'Continue'
    $log = & $makensis -V2 -WX -INPUTCHARSET UTF8 "/DOUTFILE=$hooksExe" "/DOBS_TAURI_DIR=$(Split-Path -Parent $nsisDir)" (Join-Path $nsisDir 'tests\hooks-test.nsi') 2>&1
    $compileExit = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    $hinst = Join-Path $root 'hinst'; New-Item -ItemType Directory -Path $hinst | Out-Null
    if ($compileExit -ne 0) {
        Write-Result 'hooks harness compiles' 'FAIL' (($log | Select-Object -Last 10) -join ' ')
    } else {
        Start-Process -FilePath $hooksExe -ArgumentList @("/OUT=$hinst") -Wait -WindowStyle Hidden | Out-Null
        $hun = Join-Path $hinst 'uninstall.exe'
        function Invoke-HookRun([string]$name, [string[]]$extra, [bool]$inPlace) {
            $out = Join-Path $root ("hooks-$name.txt")
            $argv = @('/S', "/OUT=$out") + $extra
            if ($inPlace) { $argv += "_?=$hinst" }
            Start-Process -FilePath $hun -ArgumentList $argv -Wait -WindowStyle Hidden | Out-Null
            for ($i = 0; $i -lt 100 -and -not (Test-Path -LiteralPath $out); $i++) { Start-Sleep -Milliseconds 100 }
            Start-Sleep -Milliseconds 300
            if (-not (Test-Path -LiteralPath $out)) { return 'no result file' }
            return [IO.File]::ReadAllText($out, [Text.Encoding]::Unicode).TrimStart([char]0xFEFF)
        }
        function Test-HookRun([string]$name, [string]$got, [string]$want, [string[]]$mustExist, [string[]]$mustBeGone) {
            $problems = @()
            if ($got -ne $want) { $problems += "got '$got', expected '$want'" }
            foreach ($p in $mustExist) { if (-not (Test-Path -LiteralPath $p)) { $problems += "missing: $p" } }
            foreach ($p in $mustBeGone) { if (Test-Path -LiteralPath $p) { $problems += "still there: $p" } }
            if ($problems.Count -eq 0) { Write-Result $name 'PASS' $got } else { Write-Result $name 'FAIL' ($problems -join '; ') }
        }
        # Fields: upgrade|update|passive after GUI init|passive after hook|requested|template flag|template would delete|remove status
        $c = Join-Path $root 'h-keep'; $d = Join-Path $c $leaf; New-FileTree $d
        Test-HookRun 'hooks: uninstall, box unticked: nothing deleted' (Invoke-HookRun 'keep' @("/TARGET=$d") $false) '0|0|0|0|0|0|0|not-run' @((Join-Path $d 'settings.json')) @()

        $c = Join-Path $root 'h-delete'; $d = Join-Path $c $leaf; New-FileTree $d
        Test-HookRun 'hooks: uninstall, box ticked: guarded delete, template RmDir off' (Invoke-HookRun 'delete' @("/TARGET=$d", '/DELETEAPPDATA') $false) '0|0|0|0|1|0|0|removed' @($c) @($d)

        $c = Join-Path $root 'h-junction'; $d = Join-Path $c $leaf; New-FileTree $d
        $victim = New-Victim (Join-Path $c 'elsewhere')
        New-Junction (Join-Path $d 'link') (Join-Path $c 'elsewhere')
        Test-HookRun 'hooks: uninstall, box ticked, junction inside: refused' (Invoke-HookRun 'junction' @("/TARGET=$d", '/DELETEAPPDATA') $false) '0|0|0|0|1|0|0|refused' @($victim, (Join-Path $d 'settings.json')) @()

        $c = Join-Path $root 'h-upgrade'; $d = Join-Path $c $leaf; New-FileTree $d
        Test-HookRun 'hooks: upgrade (in place), even with /DELETEAPPDATA: update mode, page skipped, nothing deleted' (Invoke-HookRun 'upgrade' @("/TARGET=$d", '/DELETEAPPDATA') $true) '1|1|1|0|0|0|0|not-run' @((Join-Path $d 'settings.json')) @()
    }

    # 13. WebView2 repair decision (webview2-repair.nsh), against a throw-away key under HKCU.
    $wv2Key = "Software\ObservatoryNsisTest-$([guid]::NewGuid().ToString('N'))"
    $script:wv2KeyPath = "HKCU:\$wv2Key"
    $wv2Exe = Join-Path $root 'webview2-test.exe'
    $ErrorActionPreference = 'Continue'
    $log = & $makensis -V2 -WX -INPUTCHARSET UTF8 "/DOUTFILE=$wv2Exe" "/DOBS_NSIS_DIR=$nsisDir" "/DOBS_WV2_TEST_KEY=$wv2Key" (Join-Path $nsisDir 'tests\webview2-test.nsi') 2>&1
    $compileExit = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($compileExit -ne 0) {
        Write-Result 'WebView2 harness compiles' 'FAIL' (($log | Select-Object -Last 10) -join ' ')
    } else {
        function Test-Wv2([string]$name, $machine, $user, [string]$want) {
            Remove-Item -LiteralPath $script:wv2KeyPath -Recurse -Force -ErrorAction SilentlyContinue
            foreach ($pair in @(@('machine', $machine), @('user', $user))) {
                if ($null -ne $pair[1]) {
                    $k = New-Item -Path (Join-Path $script:wv2KeyPath $pair[0]) -Force
                    New-ItemProperty -LiteralPath $k.PSPath -Name 'pv' -Value $pair[1] -PropertyType String | Out-Null
                }
            }
            $script:wv2Index++
            $out = Join-Path $root "wv2-$($script:wv2Index).txt"
            Start-Process -FilePath $wv2Exe -ArgumentList @("/OUT=$out") -Wait -WindowStyle Hidden | Out-Null
            if (-not (Test-Path -LiteralPath $out)) { Write-Result "webview2: $name" 'FAIL' 'no result file'; return }
            $got = [IO.File]::ReadAllText($out, [Text.Encoding]::Unicode).TrimStart([char]0xFEFF)
            if ($got -eq $want) { Write-Result "webview2: $name" 'PASS' $got } else { Write-Result "webview2: $name" 'FAIL' "got '$got', expected '$want'" }
        }
        $script:wv2Index = 0
        # Fields: needs repair|machine pv|user pv. "Not registered" is left to the stock section.
        Test-Wv2 'not registered: left to the stock section' $null $null '0||'
        Test-Wv2 'installed per machine: no repair' '120.0.2210.91' $null '0|120.0.2210.91|'
        Test-Wv2 'installed per user: no repair' $null '120.0.2210.91' '0||120.0.2210.91'
        Test-Wv2 'per machine 0.0.0.0, nothing per user: repair' '0.0.0.0' $null '1|0.0.0.0|'
        Test-Wv2 'per user 0.0.0.0 only: repair' $null '0.0.0.0' '1||0.0.0.0'
        Test-Wv2 'both 0.0.0.0: repair' '0.0.0.0' '0.0.0.0' '1|0.0.0.0|0.0.0.0'
        Test-Wv2 'per machine 0.0.0.0, valid per user: no repair' '0.0.0.0' '120.0.2210.91' '0|0.0.0.0|120.0.2210.91'
        Test-Wv2 'valid per machine, per user 0.0.0.0: no repair' '120.0.2210.91' '0.0.0.0' '0|120.0.2210.91|0.0.0.0'
        Test-Wv2 'per machine empty value, per user 0.0.0.0: repair' '' '0.0.0.0' '1||0.0.0.0'
    }
}
finally {
    if (Get-Variable -Name wv2KeyPath -Scope Script -ErrorAction SilentlyContinue) {
        Remove-Item -LiteralPath $script:wv2KeyPath -Recurse -Force -ErrorAction SilentlyContinue
    }
    # Remove links first (rmdir on a junction removes only the link), then the rest.
    Get-ChildItem -LiteralPath $root -Recurse -Force -Attributes ReparsePoint -ErrorAction SilentlyContinue |
        Sort-Object { $_.FullName.Length } -Descending |
        ForEach-Object {
            if ($_.PSIsContainer) { $null = Invoke-Cmd @('rmdir', $_.FullName) }
            else { $null = Invoke-Cmd @('del', '/f', '/q', $_.FullName) }
        }
    $null = Invoke-Cmd @('rmdir', '/s', '/q', "\\?\$root")
}

$script:results | Format-Table -AutoSize -Wrap | Out-String -Width 200 | Write-Host
$passed = @($script:results | Where-Object Result -eq 'PASS').Count
$skipped = @($script:results | Where-Object Result -eq 'SKIPPED').Count
Write-Host "data-safety test: $passed passed, $($script:failures) failed, $skipped skipped"
if ($script:failures -gt 0) { exit 1 }
exit 0
