$env:Path = $PWD.Path
$env:TAVLUK_TEST_LOG = "$PWD\probes"
$env:TAVLUK_TEST_ARGUMENTS = "$PWD\arguments"
$env:TAVLUK_AGENT_TEXT = $null
$env:TAVLUK_REQUESTS = $null
$env:TAVLUK_CODEX_SCROLL = $null
$env:TAVLUK_TEST_VERSION = $null
[IO.File]::WriteAllText($env:TAVLUK_TEST_LOG, '')
function global:PSConsoleHostReadLine { $global:TavlukTestLine }
. ([scriptblock]::Create($env:TAVLUK_TEST_INTEGRATION))

if ((Get-Command codex).Path -ne "$PWD\codex.exe") { throw $labels.executable }
# The test double loads .NET on first launch. Measure the version probe separately.
$null = & "$PWD\codex.exe" warmup
if ($LASTEXITCODE -ne 37) { throw ($labels.warmup + ' [' + $LASTEXITCODE + ']') }

$env:TAVLUK_MESSAGES = $null
foreach ($speed in '2','3','5') {
    $env:TAVLUK_CODEX_SCROLL = $speed
    $typed = 'codex resume --last -s read-only'
    $edited = Read-TavlukTestLine $typed 1
    if ($edited -cne "codex -c tui.mouse_scroll_speed=$speed.0 resume --last -s read-only") {
        throw $edited
    }
    . ([scriptblock]::Create($edited))
    $actual = [IO.File]::ReadAllText($env:TAVLUK_TEST_ARGUMENTS).Split([char]0)
    if (($actual -join '|') -cne "-c|tui.mouse_scroll_speed=$speed.0|resume|--last|-s|read-only") {
        throw ($labels.user + ' [' + ($actual -join '][') + ']')
    }
}
foreach ($line in (
    'codex -c tui.mouse_scroll_speed=2.0',
    'codex --config tui.mouse_scroll_speed=2.0',
    'codex "$prompt"',
    'codex "prompt"',
    'codex -m model',
    'codex -s workspace-write',
    'codex resume --last $extra',
    'codex exec',
    'codex e',
    'codex review',
    'codex queue',
    'codex --remote=host',
    'codex | Out-Null',
    'codex > output',
    'codex @arguments'
)) {
    if ((Read-TavlukTestLine $line 0) -cne $line) { throw $line }
}
Set-Alias codex codex.exe
if ((Read-TavlukTestLine 'codex' 0) -cne 'codex') { throw $labels.user }
Remove-Item Alias:codex
foreach ($speed in '0','4','3; Get-Date', "3`n") {
    $env:TAVLUK_CODEX_SCROLL = $speed
    if ((Read-TavlukTestLine 'codex' 0) -cne 'codex') { throw $speed }
}
$env:TAVLUK_CODEX_SCROLL = '3'
$env:TAVLUK_TEST_VERSION = 'old'
if ((Read-TavlukTestLine 'codex' 1) -cne 'codex') { throw $labels.disabled }
$env:TAVLUK_TEST_VERSION = $null
$env:TAVLUK_MESSAGES = '1'
$edited = Read-TavlukTestLine 'codex' 1
if ([regex]::Matches($edited, 'tui\.mouse_scroll_speed=3\.0').Count -ne 1) { throw $edited }

Rename-Item codex.exe fixture.exe
foreach ($extension in 'cmd','ps1') {
    $name = "codex.$extension"
    [IO.File]::WriteAllText("$PWD\$name", 'exit 99')
    if ((Get-Command codex).Path -ne "$PWD\$name") { throw ($labels.shim + ' [' + $extension + ']') }
    $null = Read-TavlukTestLine 'codex' 0
    Remove-Item $name
}
