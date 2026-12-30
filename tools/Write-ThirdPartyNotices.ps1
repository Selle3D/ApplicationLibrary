#Requires -Version 5.1
<#
.SYNOPSIS
    Writes THIRD-PARTY-NOTICES.txt: the licences of everything compiled into Application Library.

.DESCRIPTION
    Lists the crates in applib.exe, the window and its front end as `cargo tree` resolves
    them, and copies each crate's own licence files from the cargo registry; equal texts are
    written once. A crate published without its licence text gets the text of a crate from the
    same repository, the MIT text with the crate's authors, or the MPL-2.0 text of another
    crate. Anything else stops the script. The Rust standard library and the WebView2 loader are
    added by hand below; SQLite, inside libsqlite3-sys, is in the public domain.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$licenses = Join-Path $PSScriptRoot 'licenses'
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$registries = @(Get-ChildItem (Join-Path $cargoHome 'registry\src') -Directory)
$windows = 'x86_64-pc-windows-msvc'
$gui = Join-Path $root 'apps\applib-gui\Cargo.toml'

function Read-Text([string]$Path) {
    ([System.IO.File]::ReadAllText($Path) -replace "`r", '').Trim("`n", ' ', [char]0xFEFF)
}

$crates = @{}
foreach ($t in @(
        @((Join-Path $root 'Cargo.toml'), 'applib-cli', $windows),
        @($gui, 'applib-gui', $windows),
        @($gui, 'applib-ui', 'wasm32-unknown-unknown'))) {
    $tree = cargo tree --locked --manifest-path $t[0] -p $t[1] --target $t[2] -e normal --prefix none --format '{p}|{l}|{r}|'
    if ($LASTEXITCODE -ne 0) { throw "cargo tree failed for $($t[1])" }
    foreach ($line in $tree) {
        $p, $license, $repository, $null = $line -split '\|'
        # Our own crates carry their path; "(proc-macro)" is not one.
        if (-not $p -or $p -match '\([A-Za-z]:\\') { continue }
        $name, $version, $null = $p -split ' '
        $id = "$name $($version.TrimStart('v'))"
        if ($crates.ContainsKey($id)) { continue }
        $dir = $registries | ForEach-Object { Join-Path $_.FullName ($id -replace ' ', '-') } |
            Where-Object { Test-Path $_ } | Select-Object -First 1
        if (-not $dir) { throw "$id is not in the cargo registry" }
        $texts = @(Get-ChildItem $dir -File |
                Where-Object Name -Match '^(licen[cs]e|copying|notice|unlicense|copyright)' |
                Sort-Object Name | ForEach-Object { Read-Text $_.FullName } | Where-Object { $_ })
        $crates[$id] = [pscustomobject]@{
            Id = $id; License = $license; Dir = $dir; Texts = $texts
            Repository = $repository -replace '(\.git)?/?$', '' -replace '/tree/.*$', ''
        }
    }
}

$mit = Read-Text (Join-Path $licenses 'MIT.txt')
$own = @($crates.Values | Where-Object { $_.Texts.Count } | Sort-Object Id)
foreach ($c in @($crates.Values | Where-Object { -not $_.Texts.Count })) {
    $same = $own | Where-Object { $_.Repository -and $_.Repository -eq $c.Repository -and $_.License -eq $c.License } |
        Select-Object -First 1
    if ($same) { $c.Texts = $same.Texts }
    elseif ($c.License -match '\bMIT\b' -and $c.License -notmatch '\bAND\b') {
        $toml = Read-Text (Join-Path $c.Dir 'Cargo.toml')
        $authors = if ($toml -match '(?s)\nauthors = \[(.*?)\]') {
            @([regex]::Matches($Matches[1], '"([^"]+)"') | ForEach-Object { $_.Groups[1].Value -replace '\s*<.*?>', '' }) -join ', '
        }
        if (-not $authors) { $authors = "the authors of $($c.Id)" }
        $c.Texts = @("MIT License`n`nCopyright (c) $authors`n`n$mit")
    }
    elseif ($c.License -eq 'MPL-2.0') {
        $c.Texts = @(($own | Where-Object License -EQ 'MPL-2.0' | Select-Object -First 1).Texts)
    }
    if (-not $c.Texts.Count) { throw "$($c.Id) ($($c.License)) has no licence text" }
}

$rule = '=' * 80
$out = New-Object System.Text.StringBuilder
function Add-Section([string]$Head, [string]$Text) {
    [void]$out.Append("$rule`n$Head`n$rule`n`n$Text`n`n")
}

[void]$out.Append(@"
Third-party software in Application Library

Application Library itself is licensed under the GNU General Public License v3.0 only; see
LICENSE. It contains the software below, each part under its own licence, and SQLite
(https://sqlite.org), which is in the public domain.

$($crates.Count) Rust crates:


"@.Replace("`r", ''))
foreach ($c in ($crates.Values | Sort-Object Id)) {
    [void]$out.Append("  $($c.Id)  ($($c.License))  $($c.Repository)`n")
}
[void]$out.Append("`n")

Add-Section 'Microsoft Edge WebView2 loader' (Read-Text (Join-Path $licenses 'WebView2.txt'))
Add-Section 'The Rust standard library' (
    "Copyright (c) The Rust Project Contributors. https://github.com/rust-lang/rust`n" +
    "Licensed under Apache-2.0 or MIT; used here under MIT.`n`n$mit")

$groups = @{}
foreach ($c in ($crates.Values | Sort-Object Id)) {
    foreach ($text in $c.Texts) {
        $key = $text -replace '\s+', ' '
        if (-not $groups.ContainsKey($key)) {
            $groups[$key] = [pscustomobject]@{ Text = $text; Ids = New-Object System.Collections.Generic.List[string] }
        }
        if (-not $groups[$key].Ids.Contains($c.Id)) { $groups[$key].Ids.Add($c.Id) }
    }
}
foreach ($g in ($groups.Values | Sort-Object { $_.Ids[0] }, { $_.Text.Length })) {
    Add-Section ($g.Ids -join "`n") $g.Text
}

$full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
[System.IO.File]::WriteAllText($full, $out.ToString(), (New-Object System.Text.UTF8Encoding $false))
Write-Host "$($crates.Count) crates, $($groups.Count) licence texts -> $full"
