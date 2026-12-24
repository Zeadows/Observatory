<#
.SYNOPSIS
  Regenerates the third-party notices and licence texts, for Windows and for Linux, from the
  locked dependencies.

.DESCRIPTION
  Offline. For each target it reads `cargo metadata --locked --offline --filter-platform
  <target>`, takes every crate the app (observatory-app) depends on through normal dependencies
  on that target (what is compiled into the program, proc-macro crates included), and reads the
  licence and notice files each crate ships in the local cargo registry. pdf.js's two LICENSE
  files come from app/ui/vendor/pdfjs; KaTeX's and Prism's (S11) from app/ui/vendor/katex and
  app/ui/vendor/prism, with their versions from katex.min.js and prism/SOURCE.txt; litegraph's
  from app/ui/vendor/litegraph and its SOURCE.txt.

  Windows (x86_64-pc-windows-msvc), shipped by the installer:
    THIRD-PARTY-NOTICES.md         the inventory: crate, version, licence expression, source.
    THIRD-PARTY-LICENSES.txt       every distinct licence text once, the crates under it with the
                                   copyright lines each crate's own file carries, every NOTICE
                                   file, the crates that ship no licence file, and the web
                                   components (pdf.js, KaTeX, Prism, litegraph).
  Linux (x86_64-unknown-linux-gnu, S9), the same two lists with the Linux-only crates (gtk-rs,
  webkit2gtk-rs and the others); tauri.linux.conf.json ships them under the names above:
    THIRD-PARTY-NOTICES-linux.md
    THIRD-PARTY-LICENSES-linux.txt
  (The system libraries the AppImage carries are listed by hand in
  THIRD-PARTY-SYSTEM-LIBRARIES-linux.md; scripts/linux-system-libraries.sh checks that list
  against a built AppImage in CI.)

  Crate sources must be in the cargo registry (`cargo fetch --locked` fetches every target's).
  -Target windows|linux|all (default all) picks the lists.
  -Check writes nothing and exits 1 when any file is out of date.
#>
[CmdletBinding()]
param(
    [switch]$Check,
    [ValidateSet('all', 'windows', 'linux')][string]$Target = 'all'
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

$repo = Split-Path -Parent $PSScriptRoot
$utf8 = New-Object System.Text.UTF8Encoding($false)
$ordinal = [StringComparer]::Ordinal

function Read-Text([string]$path) {
    $t = [IO.File]::ReadAllText($path, $utf8)
    $t = $t.TrimStart([char]0xFEFF).Replace("`r`n", "`n").Replace("`r", "`n")
    $lines = $t.Split("`n") | ForEach-Object { $_.TrimEnd() }
    return (($lines -join "`n").Trim("`n"))
}

function Sort-Ordinal([object[]]$items, [scriptblock]$key) {
    # Ordinal (byte-wise) sort on a string key: the same order on every machine and PowerShell
    # version (Sort-Object is culture-aware and differs between 5.1 and 7). List.Sort is not
    # stable and .NET Framework and .NET break ties differently, so equal keys keep their
    # input order through the index.
    $l = New-Object 'System.Collections.Generic.List[object]'
    $n = 0
    foreach ($i in $items) { $l.Add([pscustomobject]@{ K = [string](& $key $i); N = $n; V = $i }); $n++ }
    $l.Sort([Comparison[object]] {
            param($a, $b)
            $c = $ordinal.Compare($a.K, $b.K)
            if ($c -ne 0) { return $c }
            return $a.N.CompareTo($b.N)
        })
    return @($l | ForEach-Object { $_.V })
}

function Test-CopyrightLine([string]$line) {
    $s = $line.Trim()
    if ($s -cmatch '^(Copyright\b|COPYRIGHT\s+\(?[cC0-9]|\(c\)\s*\d|©)') {
        # Template placeholders in licence texts (Apache's appendix, MIT templates) are not owners
        return -not ($s -match '\[yyyy\]|\{yyyy\}|<year>|\[year\]|<copyright holders>')
    }
    return $false
}

function Get-LicenceId([string]$body) {
    if ($body -match 'Apache License' -and $body -match 'Version 2\.0') { return 'Apache-2.0' }
    if ($body -match 'Mozilla Public License,? [Vv]ersion 2\.0') { return 'MPL-2.0' }
    if ($body -match 'UNICODE LICENSE V3') { return 'Unicode-3.0' }
    if ($body -match 'UNICODE, INC\. LICENSE AGREEMENT') { return 'Unicode-DFS-2016' }
    if ($body -match 'This is free and unencumbered software') { return 'Unlicense' }
    if ($body -match 'Boost Software License') { return 'BSL-1.0' }
    if ($body -match 'CC0 1\.0 Universal') { return 'CC0-1.0' }
    if ($body -match "This software is provided 'as-is'") { return 'Zlib' }
    if ($body -match 'Permission is hereby granted, free of charge') {
        if ($body -match 'The above copyright notice and this permission notice shall be included') { return 'MIT' }
        return 'MIT-0'
    }
    if ($body -match 'Permission to use, copy, modify, and/or distribute this software for any\s+purpose with or without fee is hereby granted') {
        if ($body -match 'provided that the above\s+copyright notice and this permission notice appear') { return 'ISC' }
        return '0BSD'
    }
    if ($body -match 'Redistribution and use in source and binary forms') {
        if ($body -match 'Neither the name') { return 'BSD-3-Clause' }
        return 'BSD-2-Clause'
    }
    if ($body -match '^SPDXVersion:') { return 'SPDX document' }
    if ($body -match 'licen[cs]ed under') { return 'licence statement' }
    return 'other'
}

function Get-Sha([string]$text) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [BitConverter]::ToString($sha.ComputeHash($utf8.GetBytes($text))).Replace('-', '') }
    finally { $sha.Dispose() }
}

function ConvertTo-NumberWord([int]$n) {
    $words = @('No', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine', 'Ten', 'Eleven', 'Twelve')
    if ($n -lt $words.Count) { return $words[$n] }
    return "$n"
}

$platforms = @(
    @{ Name = 'windows'; Triple = 'x86_64-pc-windows-msvc'; Suffix = ''; Program = 'observatory-app.exe' },
    @{ Name = 'linux'; Triple = 'x86_64-unknown-linux-gnu'; Suffix = '-linux'; Program = 'observatory-app' }
)
$stale = 0
foreach ($plat in @($platforms | Where-Object { $Target -eq 'all' -or $_.Name -eq $Target })) {
    Write-Host "== $($plat.Triple)"
    # ---------------------------------------------------------------- the crates in the app

    Push-Location $repo
    try {
        $old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
        $raw = & cargo metadata --format-version 1 --locked --offline --filter-platform $plat.Triple 2>$null
        $code = $LASTEXITCODE; $ErrorActionPreference = $old
        if ($code -ne 0) { throw "cargo metadata failed (exit $code)" }
    } finally { Pop-Location }
    $meta = ($raw -join "`n") | ConvertFrom-Json

    $packages = @{}
    foreach ($p in $meta.packages) { $packages[$p.id] = $p }
    $members = @{}
    foreach ($id in $meta.workspace_members) { $members[$id] = $true }
    $nodes = @{}
    foreach ($n in $meta.resolve.nodes) { $nodes[$n.id] = $n }

    $app = $meta.packages | Where-Object { $_.name -eq 'observatory-app' -and $members.ContainsKey($_.id) }
    if (-not $app) { throw 'observatory-app not found in cargo metadata' }

    $seen = @{}
    $queue = New-Object System.Collections.Queue
    $queue.Enqueue($app.id)
    while ($queue.Count -gt 0) {
        $id = $queue.Dequeue()
        foreach ($dep in $nodes[$id].deps) {
            $normal = @($dep.dep_kinds | Where-Object { $null -eq $_.kind }).Count -gt 0
            if ($normal -and -not $seen.ContainsKey($dep.pkg)) {
                $seen[$dep.pkg] = $true
                $queue.Enqueue($dep.pkg)
            }
        }
    }

    $crates = @($seen.Keys | Where-Object { -not $members.ContainsKey($_) } | ForEach-Object { $packages[$_] })
    $crates = @($crates | Sort-Object -Property @{ Expression = { $_.name }; Ascending = $true }, @{ Expression = { $_.version }; Ascending = $true } -CaseSensitive)
    # Sort-Object is culture-aware; re-sort with ordinal comparison so the order never depends on the machine
    $list = New-Object 'System.Collections.Generic.List[object]'
    $crates | ForEach-Object { $list.Add($_) }
    $list.Sort([Comparison[object]] {
            param($a, $b)
            $c = $ordinal.Compare($a.name, $b.name)
            if ($c -ne 0) { return $c }
            return $ordinal.Compare($a.version, $b.version)
        })
    $crates = $list.ToArray()

    # ---------------------------------------------------------------- licence files per crate

    $groups = @{}      # hash -> @{ Id; Text; Members = list of @{ Crate; File; Copyright } }
    $notices = @()     # @{ Crate; File; Text }
    $noFile = @()      # crates without any licence file

    foreach ($c in $crates) {
        $dir = Split-Path -Parent $c.manifest_path
        if (-not (Test-Path -LiteralPath $dir)) { throw "source of $($c.name) $($c.version) is not in the cargo registry ($dir); build the app once" }
        $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object { $_.Name -match '^(licen[cs]e|copying|unlicense|notice|copyright)' })
        foreach ($sub in @(Get-ChildItem -LiteralPath $dir -Directory | Where-Object { $_.Name -match '^licen[cs]es$' })) {
            $files += @(Get-ChildItem -LiteralPath $sub.FullName -File)
        }
        if ($c.PSObject.Properties['license_file'] -and $c.license_file) {
            $lf = Join-Path $dir $c.license_file
            if ((Test-Path -LiteralPath $lf) -and -not ($files | Where-Object { $_.FullName -eq (Resolve-Path -LiteralPath $lf).Path })) {
                $files += Get-Item -LiteralPath $lf
            }
        }
        $files = @(Sort-Ordinal $files { param($f) $f.FullName })
        $seen = @{}
        $files = @($files | Where-Object { if ($seen.ContainsKey($_.FullName)) { $false } else { $seen[$_.FullName] = 1; $true } })
        $label = "$($c.name) $($c.version)"
        $counted = 0
        foreach ($f in $files) {
            $rel = $f.FullName.Substring($dir.Length + 1).Replace('\', '/')
            $text = Read-Text $f.FullName
            if ($text.Length -eq 0) { continue }
            if ($f.Name -match '^notice') {
                $notices += @{ Crate = $label; File = $rel; Text = $text }
                continue
            }
            $lines = $text.Split("`n")
            $copyright = @($lines | Where-Object { Test-CopyrightLine $_ } | ForEach-Object { $_.Trim() })
            $body = (($lines | Where-Object { -not (Test-CopyrightLine $_) }) -join "`n").Trim("`n")
            # Collapse blank-line runs left where copyright lines were
            $body = [regex]::Replace($body, "`n{3,}", "`n`n")
            $key = [regex]::Replace($body, '\s+', ' ').Trim()
            if ($key.Length -lt 40) {
                # Only a copyright line (some COPYRIGHT files): keep it with the crate's other texts
                if ($copyright.Count -gt 0) { $notices += @{ Crate = $label; File = $rel; Text = $text } }
                continue
            }
            $hash = Get-Sha $key
            if (-not $groups.ContainsKey($hash)) {
                $groups[$hash] = @{ Id = (Get-LicenceId $key); Text = $body; Members = New-Object System.Collections.ArrayList }
            }
            [void]$groups[$hash].Members.Add(@{ Crate = $label; Expr = $c.license; File = $rel; Copyright = $copyright })
            $counted++
        }
        if ($counted -eq 0) { $noFile += $c }
    }

    # ---------------------------------------------------------------- THIRD-PARTY-LICENSES.txt

    # Ordinal sort (Id, then most members first, then first crate): Sort-Object is culture-aware and
    # differs between Windows PowerShell 5.1 and PowerShell 7 (CI), which made -Check disagree.
    $orderList = New-Object 'System.Collections.Generic.List[object]'
    $groups.Values | ForEach-Object { $orderList.Add($_) }
    $orderList.Sort([Comparison[object]] {
            param($a, $b)
            $c = $ordinal.Compare([string]$a.Id, [string]$b.Id)
            if ($c -ne 0) { return $c }
            $c = $b.Members.Count.CompareTo($a.Members.Count)
            if ($c -ne 0) { return $c }
            $c = $ordinal.Compare([string]$a.Members[0].Crate, [string]$b.Members[0].Crate)
            if ($c -ne 0) { return $c }
            # Never a tie: each group is one distinct licence text
            return $ordinal.Compare([string]$a.Text, [string]$b.Text)
        })
    $order = @($orderList.ToArray())
    $pdfDir = Join-Path $repo 'app/ui/vendor/pdfjs'
    $pdfHead = [IO.File]::ReadAllText((Join-Path $pdfDir 'pdf.min.mjs'), $utf8)
    $m = [regex]::Match($pdfHead, 'pdfjsVersion = ([0-9][0-9.]*)')
    if (-not $m.Success) { throw 'pdf.js version not found in app/ui/vendor/pdfjs/pdf.min.mjs' }
    $pdfVersion = $m.Groups[1].Value
    # S11: KaTeX (maths) and Prism (code colouring), vendored from npm.
    $katexDir = Join-Path $repo 'app/ui/vendor/katex'
    $m = [regex]::Match([IO.File]::ReadAllText((Join-Path $katexDir 'katex.min.js'), $utf8), 'version:"([0-9][0-9.]*)"')
    if (-not $m.Success) { throw 'KaTeX version not found in app/ui/vendor/katex/katex.min.js' }
    $katexVersion = $m.Groups[1].Value
    $prismDir = Join-Path $repo 'app/ui/vendor/prism'
    $m = [regex]::Match([IO.File]::ReadAllText((Join-Path $prismDir 'SOURCE.txt'), $utf8), '(?m)^Package\s+prismjs ([0-9][0-9.]*) ')
    if (-not $m.Success) { throw 'Prism version not found in app/ui/vendor/prism/SOURCE.txt' }
    $prismVersion = $m.Groups[1].Value
    # litegraph (the Workflows canvas), vendored from npm.
    $litegraphDir = Join-Path $repo 'app/ui/vendor/litegraph'
    $m = [regex]::Match([IO.File]::ReadAllText((Join-Path $litegraphDir 'SOURCE.txt'), $utf8), '(?m)^Package\s+@comfyorg/litegraph ([0-9][0-9.]*) ')
    if (-not $m.Success) { throw 'litegraph version not found in app/ui/vendor/litegraph/SOURCE.txt' }
    $litegraphVersion = $m.Groups[1].Value

    $sb = New-Object System.Text.StringBuilder
    function Add-Line([string]$s = '') { [void]$sb.Append($s).Append("`n") }
    $rule = '=' * 78

    Add-Line 'THIRD-PARTY LICENCES'
    Add-Line
    Add-Line 'Observatory is copyright (c) 2026 zead and licensed under MIT OR Apache-2.0 (LICENSE-MIT,'
    Add-Line 'LICENSE-APACHE). It contains the third-party components listed in THIRD-PARTY-NOTICES.md.'
    Add-Line 'This file holds their licence texts: each distinct text once, followed by the components'
    Add-Line 'that ship it and the copyright lines found in each component''s own copy. Where a crate'
    Add-Line 'offers a choice of licences (for example "MIT OR Apache-2.0"), Observatory uses it under'
    Add-Line 'any one of them; every text the crate ships is reproduced.'
    Add-Line
    Add-Line 'Generated by scripts/update-third-party.ps1 from the locked dependencies and the crate'
    Add-Line 'sources in the cargo registry. Do not edit by hand.'
    Add-Line
    Add-Line "Sections: 1. web components (pdf.js $pdfVersion, KaTeX $katexVersion, Prism $prismVersion, litegraph $litegraphVersion)"
    Add-Line "          2. $($order.Count) licence texts used by $($crates.Count) Rust crates"
    Add-Line "          3. NOTICE and COPYRIGHT files ($($notices.Count))   4. crates that ship no licence file ($($noFile.Count))"
    Add-Line
    Add-Line $rule
    Add-Line "1. Web components bundled in the app's page: pdf.js $pdfVersion (Mozilla Foundation),"
    Add-Line "   app/ui/vendor/pdfjs; KaTeX $katexVersion, app/ui/vendor/katex; Prism $prismVersion, app/ui/vendor/prism;"
    Add-Line "   litegraph $litegraphVersion, app/ui/vendor/litegraph"
    Add-Line $rule
    Add-Line
    Add-Line '--- app/ui/vendor/pdfjs/LICENSE (pdf.min.mjs, pdf.worker.min.mjs) ---'
    Add-Line
    Add-Line (Read-Text (Join-Path $pdfDir 'LICENSE'))
    Add-Line
    Add-Line '--- app/ui/vendor/pdfjs/cmaps/LICENSE (the character maps in cmaps/) ---'
    Add-Line
    Add-Line (Read-Text (Join-Path $pdfDir 'cmaps/LICENSE'))
    Add-Line
    Add-Line "--- KaTeX $katexVersion (Khan Academy and contributors), MIT: app/ui/vendor/katex/LICENSE (katex.min.js, katex.min.css, fonts/) ---"
    Add-Line
    Add-Line (Read-Text (Join-Path $katexDir 'LICENSE'))
    Add-Line
    Add-Line "--- Prism $prismVersion (Lea Verou and contributors), MIT: app/ui/vendor/prism/LICENSE (prism-*.min.js) ---"
    Add-Line
    Add-Line (Read-Text (Join-Path $prismDir 'LICENSE'))
    Add-Line
    Add-Line "--- litegraph $litegraphVersion (Javi Agenjo and contributors), MIT: app/ui/vendor/litegraph/LICENSE (litegraph.es.js) ---"
    Add-Line
    Add-Line (Read-Text (Join-Path $litegraphDir 'LICENSE'))
    Add-Line
    Add-Line $rule
    Add-Line "2. Licence texts of the Rust crates compiled into $($plat.Program)"
    Add-Line $rule
    $i = 0
    foreach ($g in $order) {
        $i++
        Add-Line
        Add-Line ('-' * 78)
        Add-Line "Text 2.$i  [$($g.Id)]  used by $($g.Members.Count) crate(s)"
        Add-Line ('-' * 78)
        Add-Line
        Add-Line $g.Text
        Add-Line
        Add-Line "Crates that ship text 2.${i}:"
        foreach ($mem in @(Sort-Ordinal @($g.Members) { param($m) "$($m.Crate)`0$($m.File)" })) {
            Add-Line "  - $($mem.Crate) ($($mem.Expr)), file $($mem.File)"
            foreach ($line in $mem.Copyright) { Add-Line "      $line" }
        }
    }
    Add-Line
    Add-Line $rule
    Add-Line '3. NOTICE and COPYRIGHT files shipped by the crates'
    Add-Line $rule
    foreach ($n in @(Sort-Ordinal @($notices) { param($n) "$($n.Crate)`0$($n.File)" })) {
        Add-Line
        Add-Line "--- $($n.Crate): $($n.File) ---"
        Add-Line
        Add-Line $n.Text
    }
    Add-Line
    Add-Line $rule
    Add-Line '4. Crates that ship no licence file'
    Add-Line $rule
    Add-Line
    if ($noFile.Count -eq 0) {
        Add-Line 'None.'
    } else {
        Add-Line 'These crates name their licence in Cargo.toml but include no licence file. The standard'
        Add-Line 'text of each licence named below is in section 2 (look for the [identifier]).'
        Add-Line
        $ids = @{}
        foreach ($g in $order) { $ids[$g.Id] = $true }
        foreach ($c in $noFile) {
            Add-Line "  - $($c.name) $($c.version): $($c.license)"
            $named = [regex]::Matches([string]$c.license, '[A-Za-z0-9.\-]+') | ForEach-Object { $_.Value } | Where-Object { $_ -notin @('OR', 'AND', 'WITH') }
            $covered = @($named | Where-Object { $ids.ContainsKey($_) })
            if ($covered.Count -eq 0) { throw "no text in section 2 covers $($c.name) $($c.version) ($($c.license))" }
        }
    }
    $licences = $sb.ToString()

    # ---------------------------------------------------------------- THIRD-PARTY-NOTICES.md

    $mpl = @($crates | Where-Object { $_.license -match 'MPL-2\.0' }).Count
    $sb = New-Object System.Text.StringBuilder
    Add-Line '# Third-party notices'
    Add-Line
    Add-Line 'Observatory is copyright (c) 2026 zead and licensed under MIT OR Apache-2.0 (see'
    Add-Line '`LICENSE-MIT` and `LICENSE-APACHE`). It is built on the open-source components below, which'
    Add-Line 'keep their own licences. Their licence texts, with the copyright lines each component ships,'
    if ($plat.Name -eq 'windows') {
        Add-Line 'are in `THIRD-PARTY-LICENSES.txt`, which the installer puts next to this list.'
    } else {
        Add-Line 'are in `THIRD-PARTY-LICENSES.txt`, which the Linux packages put next to this list.'
        Add-Line
        Add-Line 'This is the list for Observatory on Linux (x86_64). The system libraries the AppImage'
        Add-Line 'carries (GTK, WebKitGTK and the others, some under the LGPL) are listed, with their'
        Add-Line 'licences and where to get their source, in `THIRD-PARTY-SYSTEM-LIBRARIES.md`, beside it.'
        Add-Line '(In the source repository these files are `THIRD-PARTY-NOTICES-linux.md`,'
        Add-Line '`THIRD-PARTY-LICENSES-linux.txt` and `THIRD-PARTY-SYSTEM-LIBRARIES-linux.md`.)'
    }
    Add-Line
    Add-Line 'Both files are generated by `scripts/update-third-party.ps1`; run it whenever dependencies'
    Add-Line 'change (see `docs/RELEASING.md`).'
    Add-Line
    Add-Line '## Bundled web components'
    Add-Line
    Add-Line '| Component | Version | Licence | Where |'
    Add-Line '|---|---|---|---|'
    Add-Line "| PDF.js (``pdfjs-dist``), Mozilla | $pdfVersion | Apache-2.0 (``app/ui/vendor/pdfjs/LICENSE``); its character maps (``cmaps/*.bcmap``) are Adobe's, BSD-3-Clause (``app/ui/vendor/pdfjs/cmaps/LICENSE``) | ``app/ui/vendor/pdfjs/``: ``pdf.min.mjs``, ``pdf.worker.min.mjs`` and ``cmaps/``, copied unmodified from the npm package; used only to read the text of attached PDFs (``app/ui/js/chat/pdftext.js``) |"
    Add-Line "| KaTeX (``katex``), Khan Academy and contributors | $katexVersion | MIT (``app/ui/vendor/katex/LICENSE``) | ``app/ui/vendor/katex/``: ``katex.min.js`` and the woff2 fonts copied unmodified from the npm package, and ``katex.min.css`` cut to the woff2 fonts (``SOURCE.txt`` records the hashes); draws LaTeX maths in replies (``app/ui/js/chat/richtext.js``) |"
    Add-Line "| Prism (``prismjs``), Lea Verou and contributors | $prismVersion | MIT (``app/ui/vendor/prism/LICENSE``) | ``app/ui/vendor/prism/``: ``prism-core.min.js`` and 25 language files copied unmodified from the npm package (``SOURCE.txt`` lists them); colours code blocks in replies, in a worker (``app/ui/js/chat/prismworker.js``) |"
    Add-Line "| litegraph (``@comfyorg/litegraph``), Javi Agenjo and contributors | $litegraphVersion | MIT (``app/ui/vendor/litegraph/LICENSE``) | ``app/ui/vendor/litegraph/litegraph.es.js``, copied unmodified from the npm package (``SOURCE.txt`` records the commit and hashes); draws the canvas of Labs > Workflows (``app/ui/js/workflows/wfgraph.js``) |"
    Add-Line
    Add-Line '## Rust crates compiled into the app'
    Add-Line
    if ($mpl -gt 0) {
        Add-Line "$($crates.Count) crates. $(ConvertTo-NumberWord $mpl) $(if ($mpl -eq 1) { 'is' } else { 'are' }) MPL-2.0 and used unmodified; their source is available from"
        Add-Line 'crates.io at the versions listed.'
    } else {
        Add-Line "$($crates.Count) crates."
    }
    Add-Line
    Add-Line '| Crate | Version | Licence | Source |'
    Add-Line '|---|---|---|---|'
    foreach ($c in $crates) {
        $src = if ($c.repository) { $c.repository } else { "https://crates.io/crates/$($c.name)/$($c.version)" }
        Add-Line "| $($c.name) | $($c.version) | $($c.license) | $src |"
    }
    $noticesMd = $sb.ToString()

    # ---------------------------------------------------------------- write or check

    $targets = @(
        @{ Path = (Join-Path $repo "THIRD-PARTY-NOTICES$($plat.Suffix).md"); Text = $noticesMd },
        @{ Path = (Join-Path $repo "THIRD-PARTY-LICENSES$($plat.Suffix).txt"); Text = $licences }
    )
    foreach ($t in $targets) {
        $current = if (Test-Path -LiteralPath $t.Path) { [IO.File]::ReadAllText($t.Path, $utf8) } else { '' }
        if ($current -ne $t.Text) {
            $stale++
            if ($Check) {
                Write-Host "out of date: $(Split-Path -Leaf $t.Path)"
                # Show where it differs, so a machine-specific difference can be diagnosed from a log
                $a = $current.Split("`n"); $b = $t.Text.Split("`n")
                for ($i = 0; $i -lt [Math]::Max($a.Count, $b.Count); $i++) {
                    $x = if ($i -lt $a.Count) { $a[$i] } else { '<end of file>' }
                    $y = if ($i -lt $b.Count) { $b[$i] } else { '<end of file>' }
                    if ($x -cne $y) {
                        Write-Host "  first difference at line $($i + 1):"
                        Write-Host "    committed: $x"
                        Write-Host "    generated: $y"
                        break
                    }
                }
            }
            else { [IO.File]::WriteAllText($t.Path, $t.Text, $utf8); Write-Host "wrote $(Split-Path -Leaf $t.Path)" }
        } else {
            Write-Host "up to date: $(Split-Path -Leaf $t.Path)"
        }
    }
    Write-Host "$($crates.Count) crates, $($order.Count) distinct licence texts, $($notices.Count) notice files, $($noFile.Count) crates without a licence file"
}
if ($Check -and $stale -gt 0) { Write-Host 'Run scripts/update-third-party.ps1 and commit the result.'; exit 1 }
exit 0
