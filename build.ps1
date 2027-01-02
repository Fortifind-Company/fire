# Builds fire.exe the way it is given to others: bin\fire.exe, without the name of your user folder in it.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
# These replace the flags in .cargo\config.toml.
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-C', 'target-feature=+crt-static',
    '-C', 'link-arg=/PDBALTPATH:fire.pdb',
    "--remap-path-prefix=$env:USERPROFILE=~",
    "--remap-path-prefix=$PSScriptRoot=fire"
) -join [char]0x1f
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
New-Item -ItemType Directory -Force bin | Out-Null
Copy-Item "$target\release\fire.exe" bin\fire.exe -Force
Write-Output "made $PSScriptRoot\bin\fire.exe"
& bin\fire.exe run tools/extension.fire bin/fire.vsix
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
