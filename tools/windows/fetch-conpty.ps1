# Fetch the pinned redistributable ConPTY into src-tauri/resources/conpty.
$ErrorActionPreference = 'Stop'
$messages = Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\i18n\windows.en.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$version = '1.25.261218001'
$sha256 = '86E2D70F26646B6D717471D31D3C66651DE9C2D96FD3E893A798E1682C9054ED'
$target = Join-Path $PSScriptRoot '..\..\src-tauri\resources\conpty'
$work = Join-Path ([IO.Path]::GetTempPath()) ([IO.Path]::GetRandomFileName())
New-Item -ItemType Directory $work | Out-Null
try {
    $package = Join-Path $work 'conpty.zip'
    $name = 'microsoft.windows.console.conpty'
    Invoke-WebRequest -UseBasicParsing "https://api.nuget.org/v3-flatcontainer/$name/$version/$name.$version.nupkg" -OutFile $package
    if ((Get-FileHash $package -Algorithm SHA256).Hash -ne $sha256) { throw ($messages.conptyHashMismatch -f $version) }
    Expand-Archive $package (Join-Path $work 'package')
    Copy-Item (Join-Path $work 'package\runtimes\win-x64\native\conpty.dll') $target
    Copy-Item (Join-Path $work 'package\build\native\runtimes\x64\OpenConsole.exe') $target
} finally {
    Remove-Item -Recurse -Force $work
}
