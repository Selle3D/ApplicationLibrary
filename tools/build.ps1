# Builds the command line, the window and the MSI, which holds both.
# Needs Rust, `cargo install tauri-cli trunk`; the MSI is written to apps\applib-gui\target\release\bundle\msi.
param([switch]$NoBundle)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$gui = Join-Path $root 'apps\applib-gui\src-tauri'

function Invoke-Step([string]$Dir, [scriptblock]$Do) {
    Push-Location $Dir
    try { & $Do; if ($LASTEXITCODE -ne 0) { throw "Failed with exit code $LASTEXITCODE" } } finally { Pop-Location }
}

Invoke-Step $root { cargo build --release --locked -p applib-cli }
# A program that needs the Visual C++ Redistributable does not start on a clean Windows.
$exe = [IO.File]::ReadAllBytes((Join-Path $root 'target\release\applib.exe'))
if ([Text.Encoding]::ASCII.GetString($exe) -match '(?i)vcruntime\d+\w*\.dll') { throw "applib.exe needs $($Matches[0]); see .cargo\config.toml" }
# Tauri takes a program that goes along with the window by the name of its target.
New-Item -ItemType Directory -Force (Join-Path $gui 'bin') | Out-Null
Copy-Item (Join-Path $root 'target\release\applib.exe') (Join-Path $gui 'bin\applib-x86_64-pc-windows-msvc.exe') -Force
if ($NoBundle) { Invoke-Step $gui { cargo tauri build --no-bundle } } else { Invoke-Step $gui { cargo tauri build } }
