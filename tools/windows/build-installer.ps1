$ErrorActionPreference = 'Stop'
$messages = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\i18n\windows.en.json') -Raw -Encoding UTF8 | ConvertFrom-Json

$metadata = cargo metadata --offline --locked --no-deps --format-version 1 --manifest-path src-tauri/Cargo.toml
if ($LASTEXITCODE) { throw $messages.cannotReadCargo }
$manifest = $metadata | ConvertFrom-Json
$package = $manifest.packages | Where-Object { $_.name -eq 'tavluk' }
$version = $package.version
if (-not $version) { throw $messages.missingVersion }

pnpm.cmd tauri build --ci -- --locked | Out-Host
if ($LASTEXITCODE) { throw $messages.installerBuildFailed }

$nsis = Join-Path $manifest.target_directory 'release\bundle\nsis'
$installer = Join-Path $nsis "Tavluk_${version}_x64-setup.exe"
Move-Item -LiteralPath $installer -Destination (Join-Path $nsis "tavluk-$version-windows-x64.exe") -Force -PassThru
