param(
    [Parameter(Mandatory = $true)][string]$Installer
)

$ErrorActionPreference = 'Stop'
$messages = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\i18n\windows.en.json') -Raw -Encoding UTF8 | ConvertFrom-Json
if ($Installer -notmatch '^(?:[a-z]:[\\/]|\\\\)' -or -not (Test-Path -LiteralPath $Installer -PathType Leaf)) {
    throw $messages.installerPathRequired
}
$sevenZip = Join-Path $env:ProgramFiles '7-Zip\7z.exe'
if (-not (Test-Path -LiteralPath $sevenZip -PathType Leaf)) { $sevenZip = '7z.exe' }

$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..\..\src-tauri')).FullName
# installer.nsh replaces tavluk.exe only after writing tavluk.exe.new.
$required = @('tavluk.exe.new', 'tavluk-agent.exe', 'tavluk-notify.exe', 'uninstall.exe')
$required += Get-ChildItem -LiteralPath (Join-Path $root 'resources') -File -Recurse -Force |
    ForEach-Object { $_.FullName.Substring($root.Length + 1) }

$work = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
New-Item -ItemType Directory $work | Out-Null
try {
    & $sevenZip x -tNSIS -y "-o$work" $Installer | Out-Null
    if ($LASTEXITCODE -ne 0) { throw $messages.unpackFailed }
    foreach ($path in $required) {
        $file = Get-Item -LiteralPath (Join-Path $work $path) -Force
        if ($file.PSIsContainer -or $file.Length -eq 0) { throw ($messages.missingInstallerFile -f $path) }
    }
    foreach ($path in 'resources\conpty\conpty.dll', 'resources\conpty\OpenConsole.exe') {
        $source = Get-FileHash -LiteralPath (Join-Path $root $path) -Algorithm SHA256
        $unpacked = Get-FileHash -LiteralPath (Join-Path $work $path) -Algorithm SHA256
        if ($source.Hash -ne $unpacked.Hash) { throw ($messages.installerFileHashMismatch -f $path) }
    }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
