#Requires -Version 5.1
<#
.SYNOPSIS
    Builds the command line, the window and the MSI, which holds both.

.DESCRIPTION
    Needs Rust and trunk, tauri-cli and wasm-bindgen-cli in the versions of Get-BuildTools.ps1.
    The MSI and SHA256SUMS.txt are written to release\. The script stops if a program needs the
    Visual C++ Redistributable, holds a path of the computer that built it, or does not show the
    product name and version.

.PARAMETER NoBundle
    Builds the programs only, without the MSI.
#>
[CmdletBinding()]
param([switch]$NoBundle)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$gui = Join-Path $root 'apps\applib-gui'
$tauri = Join-Path $gui 'src-tauri'

function Invoke-Step([string]$Dir, [scriptblock]$Do) {
    Push-Location $Dir
    try { & $Do; if ($LASTEXITCODE -ne 0) { throw "Failed with exit code $LASTEXITCODE" } } finally { Pop-Location }
}

$version = (Select-String (Join-Path $root 'Cargo.toml') -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$bin = Join-Path $tauri 'bin'
New-Item -ItemType Directory -Force $bin | Out-Null

# Cargo adds these to the flags in .cargo\config.toml; RUSTFLAGS would replace them, and the
# static C runtime with them. Cargo splits the value at spaces.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
if ("$cargoHome$root" -match '\s') { throw "The paths '$cargoHome' and '$root' must not contain spaces." }
$remap = "--remap-path-prefix=$cargoHome=cargo --remap-path-prefix=$root=applib"
$flagNames = 'CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS', 'CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS'
# C code in a crate (the TLS library) writes its own path too, some of it with the short name
# CARGO~1; cutting the user's folder off covers both.
$cFlags = 'CFLAGS_x86_64_pc_windows_msvc'
$before = @{}
foreach ($name in $flagNames + $cFlags) {
    $before[$name] = [Environment]::GetEnvironmentVariable($name)
    $add = if ($name -eq $cFlags) { "/d1trimfile:$env:USERPROFILE\" } else { $remap }
    [Environment]::SetEnvironmentVariable($name, "$($before[$name]) $add".Trim())
}
$cli = Join-Path $root 'target\release\applib.exe'
try {
    Invoke-Step $root { cargo build --release --locked -p applib-cli }
    # Tauri takes a program that goes along with the window by the name of its target.
    Copy-Item $cli (Join-Path $bin 'applib-x86_64-pc-windows-msvc.exe') -Force
    # Trunk reads NO_COLOR as true/false and rejects the common NO_COLOR=1.
    if ($env:NO_COLOR) { $env:NO_COLOR = 'true' }
    if ($NoBundle) { Invoke-Step $tauri { cargo tauri build --no-bundle -- --locked } }
    else {
        & (Join-Path $PSScriptRoot 'Write-ThirdPartyNotices.ps1') -OutputPath (Join-Path $bin 'THIRD-PARTY-NOTICES.txt')
        Invoke-Step $tauri { cargo tauri build --config tauri.release.conf.json -- --locked }
    }
}
finally {
    foreach ($name in $flagNames + $cFlags) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
}

# The front end is compressed inside the window's program, so its own file is read.
$window = Join-Path $gui 'target\release\applib-gui.exe'
$latin1 = [Text.Encoding]::GetEncoding(28591)
foreach ($file in @($cli, $window) + @(Get-ChildItem (Join-Path $gui 'ui\dist\*.wasm')).FullName) {
    $text = $latin1.GetString([IO.File]::ReadAllBytes($file))
    if ($text -match '(?i)vcruntime\d+\w*\.dll') { throw "$file needs $($Matches[0]); see .cargo\config.toml" }
    foreach ($path in $cargoHome, $env:USERPROFILE, $root) {
        foreach ($form in $path, ($path -replace '\\', '/')) {
            if ($text.IndexOf($form, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "$file contains the path $form" }
        }
    }
}
foreach ($file in $cli, $window) {
    $info = (Get-Item $file).VersionInfo
    if ($info.ProductName -ne 'Application Library' -or $info.ProductVersion -ne $version) {
        throw "$file says it is '$($info.ProductName)' '$($info.ProductVersion)', not Application Library $version"
    }
}
if ($NoBundle) { return }

$release = Join-Path $root 'release'
New-Item -ItemType Directory -Force $release | Out-Null
# Without spaces, which GitHub would change in the name of a release's file.
$msi = Join-Path $release "ApplicationLibrary_${version}_x64_en-US.msi"
Copy-Item (Join-Path $gui "target\release\bundle\msi\Application Library_${version}_x64_en-US.msi") $msi -Force
# LF: sha256sum -c takes a CR as part of the file name.
$sum = '{0}  {1}' -f (Get-FileHash $msi -Algorithm SHA256).Hash.ToLowerInvariant(), (Split-Path -Leaf $msi)
Set-Content (Join-Path $release 'SHA256SUMS.txt') -Encoding ASCII -NoNewline -Value "$sum`n"
$sum
