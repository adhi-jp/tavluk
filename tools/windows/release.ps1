param(
    [Parameter(Mandatory = $true)][string]$BaseUrl,
    [string]$Notes = '',
    [string]$Config
)

$ErrorActionPreference = 'Stop'
$utf8 = [Text.UTF8Encoding]::new($false)

function Assert-HttpsAddress([string]$Address) {
    $uri = $null
    if (-not [Uri]::TryCreate($Address, [UriKind]::Absolute, [ref]$uri) -or
        $uri.Scheme -ne 'https' -or -not $uri.Host) {
        throw 'The update address and the download address must be https URLs.'
    }
}

function Get-MinisignKeyId([string]$Line, [int]$Length) {
    $bytes = [Convert]::FromBase64String($Line)
    if ($bytes.Length -ne $Length) {
        throw 'Check the format of the public key and the signature.'
    }
    # The eight bytes after the algorithm identify the signing key.
    [Convert]::ToBase64String($bytes, 2, 8)
}

Assert-HttpsAddress $BaseUrl
$settings = Get-Content -LiteralPath 'src-tauri\tauri.conf.json' -Raw -Encoding UTF8 | ConvertFrom-Json
$updater = $settings.plugins.updater
$metadata = cargo metadata --offline --locked --no-deps --format-version 1 --manifest-path 'src-tauri\Cargo.toml'
if ($LASTEXITCODE -ne 0) { throw 'Cannot read the package. Check Cargo.toml and Cargo.lock.' }
$package = ($metadata | ConvertFrom-Json).packages | Where-Object { $_.name -eq 'tavluk' }
$version = $package.version
$below = $package.metadata.update.important_below
# The application silently treats an unreadable threshold as "not important".
if ($below -cnotmatch '^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}$') { throw 'important_below must have the form 0.2.0.' }
$product = $settings.productName
$arguments = @()
if ($Config) {
    $Config = (Get-Item -LiteralPath $Config).FullName
    $extra = Get-Content -LiteralPath $Config -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($null -ne $extra.version) { $version = $extra.version }
    if ($null -ne $extra.productName) { $product = $extra.productName }
    if ($extra.plugins.updater) {
        foreach ($field in 'pubkey', 'endpoints', 'requireSignedVersion') {
            if ($extra.plugins.updater.PSObject.Properties[$field]) {
                $updater.$field = $extra.plugins.updater.$field
            }
        }
    }
    $arguments += @('--config', $Config)
}

if (-not $updater.endpoints -or [string]::IsNullOrWhiteSpace($updater.pubkey)) {
    throw 'Set the update address and the public key in plugins.updater.'
}
foreach ($endpoint in $updater.endpoints) { Assert-HttpsAddress $endpoint }
if (-not $updater.requireSignedVersion) { throw 'Set requireSignedVersion to true.' }
if ([string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY)) {
    throw 'Set TAURI_SIGNING_PRIVATE_KEY.'
}
$public = $utf8.GetString([Convert]::FromBase64String($updater.pubkey)) -split '\r?\n'
$publicId = Get-MinisignKeyId $public[1] 42

$bundle = Join-Path (Get-Location).Path 'src-tauri\target\release\bundle'
$output = Join-Path $bundle 'update'
New-Item -ItemType Directory -Path $output -Force | Out-Null
Get-ChildItem -LiteralPath $output -Force | Remove-Item -Recurse -Force
$installer = Join-Path $bundle "nsis\$($product)_$($version)_x64-setup.exe"
foreach ($path in $installer, "$installer.sig") {
    if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force }
}

# A file avoids the different treatment of JSON quotes in Windows PowerShell and pwsh.
$artifacts = Join-Path $bundle "$([Guid]::NewGuid()).json"
try {
    [IO.File]::WriteAllText($artifacts, '{"bundle":{"createUpdaterArtifacts":true}}', $utf8)
    pnpm tauri build @arguments --config $artifacts
    if ($LASTEXITCODE -ne 0) { throw 'The build failed. Check its output.' }
} finally {
    if (Test-Path -LiteralPath $artifacts) { Remove-Item -LiteralPath $artifacts -Force }
}

$file = Get-Item -LiteralPath $installer
$signature = (Get-Content -LiteralPath "$installer.sig" -Raw -Encoding UTF8).Trim()
$lines = $utf8.GetString([Convert]::FromBase64String($signature)) -split '\r?\n'
if ((Get-MinisignKeyId $lines[1] 74) -cne $publicId) {
    throw 'The signing key does not match the public key. Check the key pair.'
}
if ($lines[2] -cnotmatch '^trusted comment: (?:[^\t]*\t)*?version:([^\t]+)(?:\t|$)' -or
    $Matches[1] -cne $version) {
    throw 'The version in the signature does not match. Check the build settings.'
}

$setupName = "tavluk-$version-windows-x64.exe"
$manifest = [ordered]@{
    version = $version
    notes = $Notes
    important_below = $below
    platforms = @{
        'windows-x86_64' = @{
            url = $BaseUrl.TrimEnd('/') + '/' + [Uri]::EscapeDataString($setupName)
            signature = $signature
        }
    }
}
Copy-Item -LiteralPath $file.FullName -Destination (Join-Path $output $setupName)
[IO.File]::WriteAllText((Join-Path $output 'latest.json'), ($manifest | ConvertTo-Json -Depth 5), $utf8)
Write-Output $output
