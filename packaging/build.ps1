# Builds dist\TankProTool.exe: one file, no Python needed on the machine that runs it.
# Run from anywhere:  powershell -File packaging\build.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$python = Join-Path $root '.venv\Scripts\python.exe'
if (-not (Test-Path $python)) { throw "No virtual environment at $root\.venv" }

$cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
if (-not $cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
if (-not (Test-Path $cargo)) { throw 'Install Rust to build the desktop editor.' }
$manifest = Join-Path $root 'desktop\Cargo.toml'
& $cargo build --locked --release --manifest-path $manifest
if ($LASTEXITCODE) { throw 'Desktop build failed' }
$metadata = & $cargo metadata --locked --no-deps --format-version 1 --manifest-path $manifest
if ($LASTEXITCODE) { throw 'Could not locate the desktop build' }
$gui = Join-Path ($metadata | ConvertFrom-Json).target_directory 'release\pedal-workbench.exe'

& $python -m pip install --quiet -e "$root[build]"
if ($LASTEXITCODE) { throw 'pip install failed' }

& $python -m PyInstaller --noconfirm --clean --onefile --windowed --name TankProTool `
    --distpath (Join-Path $root 'dist') `
    --workpath (Join-Path $root 'build') `
    --specpath (Join-Path $root 'build') `
    --add-data "$(Join-Path $root 'tankpro\effects.json');tankpro" `
    --add-data "$(Join-Path $root 'tankpro\web');tankpro\web" `
    --add-binary "$gui;." `
    (Join-Path $PSScriptRoot 'launcher.py')
if ($LASTEXITCODE) { throw 'PyInstaller failed' }

Write-Host "Built $(Join-Path $root 'dist\TankProTool.exe')"
