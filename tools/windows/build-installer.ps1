$ErrorActionPreference = 'Stop'

$metadata = cargo metadata --offline --locked --no-deps --format-version 1 --manifest-path src-tauri/Cargo.toml
if ($LASTEXITCODE) { throw 'Cannot read Cargo.toml and Cargo.lock.' }
$manifest = $metadata | ConvertFrom-Json
$package = $manifest.packages | Where-Object { $_.name -eq 'tavluk' }
$version = $package.version
if (-not $version) { throw 'Cannot find the Tavluk version.' }

pnpm.cmd tauri build --ci -- --locked | Out-Host
if ($LASTEXITCODE) { throw 'The installer build failed.' }

$nsis = Join-Path $manifest.target_directory 'release\bundle\nsis'
$installer = Join-Path $nsis "Tavluk_${version}_x64-setup.exe"
Move-Item -LiteralPath $installer -Destination (Join-Path $nsis "tavluk-$version-windows-x64.exe") -Force -PassThru
