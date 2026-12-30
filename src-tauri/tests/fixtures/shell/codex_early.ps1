$env:Path = $PWD.Path
$env:TAVLUK_TEST_LOG = "$PWD\probes"
$env:TAVLUK_TEST_ARGUMENTS = "$PWD\arguments"
$env:TAVLUK_AGENT_TEXT = $null
$env:TAVLUK_REQUESTS = $null
$env:TAVLUK_MESSAGES = '1'
$env:TAVLUK_EARLY_MESSAGES = '1'
$env:TAVLUK_CODEX_SCROLL = $null
$env:TAVLUK_TEST_VERSION = $null
[IO.File]::WriteAllText($env:TAVLUK_TEST_LOG, '')
function global:PSConsoleHostReadLine { $global:TavlukTestLine }
. ([scriptblock]::Create($env:TAVLUK_TEST_INTEGRATION))

function Test-TavlukEarlyLine($typed, $probe, $hook) {
    $edited = Read-TavlukTestLine $typed $probe
    if ($edited.Contains('check_tab_delivery') -ne $hook) { throw ($labels.hook + ' [' + $typed + ']') }
    if ($global:LASTEXITCODE -ne 19) { throw ($labels.status + ' [' + $typed + ']') }
    $edited
}

function Test-TavlukNativeArgs($edited, $hook, [string[]]$expected) {
    . ([scriptblock]::Create($edited))
    if ($LASTEXITCODE -ne 37) { throw ($labels.exit + ' [' + $LASTEXITCODE + '] [' + $edited + ']') }
    $actual = [IO.File]::ReadAllText($env:TAVLUK_TEST_ARGUMENTS).Split([char]0)
    if ($actual[0] -cne '--no-daemon' -or $actual[1] -cne '-c' -or $actual[2] -cne $env:TAVLUK_TEST_MCP) {
        throw ($labels.launch + ' [' + ($actual -join '][') + ']')
    }
    $start = 3
    if ($hook) {
        if ($actual[3] -cne '-c' -or $actual[4] -cne $env:TAVLUK_TEST_HOOK) {
            throw ($labels.templates + ' [' + ($actual -join '][') + ']')
        }
        $start += 2
    }
    if ($actual.Count -ne $start + $expected.Count -or
        (($actual | Select-Object -Skip $start) -join ([char]0)) -cne ($expected -join ([char]0))) {
        throw ($labels.user + ' [' + ($actual -join '][') + ']')
    }
}

if ((Get-Command codex).Path -ne "$PWD\codex.exe") { throw $labels.executable }
# The test double loads .NET on first launch. Measure the version probe separately.
$null = & "$PWD\codex.exe" warmup
if ($LASTEXITCODE -ne 37) { throw ($labels.warmup + ' [' + $LASTEXITCODE + ']') }
Test-TavlukNativeArgs (Test-TavlukEarlyLine 'codex' 1 $true) $true @()
$typed = 'codex resume --last -s read-only -c history.persistence=none -c "mcp_servers.other={command=''probe''}" --profile probe'
Test-TavlukNativeArgs (Test-TavlukEarlyLine $typed 1 $true) $true @(
    'resume','--last','-s','read-only','-c','history.persistence=none',
    '-c','mcp_servers.other={command=''probe''}','--profile','probe'
)
foreach ($line in (
    'codex -c hooks.PostToolUse=[]',
    'codex --config "hooks.PostToolUse=[]"',
    'codex -c "mcp_servers.tavluk.command=''other''"',
    'codex --unknown',
    'codex -s read-only 123',
    $labels.mixedCase,
    'codex exec',
    'codex e',
    'codex review',
    'codex queue',
    'codex remote-control',
    'codex --remote=host',
    'codex --no-daemon',
    'codex | Out-Null',
    'codex > output',
    'codex; Get-Date',
    'codex && Get-Date',
    'codex &',
    'if ($true) { codex }',
    'end { codex }',
    'trap { break }; codex',
    '$(codex)',
    '& codex',
    'codex @arguments',
    'codex -s:$sandbox'
)) {
    $null = Test-TavlukEarlyLine $line 0 $false
}

$env:TAVLUK_EARLY_MESSAGES = 'true'
Test-TavlukNativeArgs (Test-TavlukEarlyLine 'codex' 0 $false) $false @()
$env:TAVLUK_EARLY_MESSAGES = '1'
$env:TAVLUK_MESSAGES = $null
if ((Test-TavlukEarlyLine 'codex' 0 $false) -cne 'codex') { throw $labels.disabled }
$env:TAVLUK_MESSAGES = '1'
foreach ($version in 'old','extra','fail','hang') {
    $env:TAVLUK_TEST_VERSION = $version
    Test-TavlukNativeArgs (Test-TavlukEarlyLine 'codex' 1 $false) $false @()
}
$env:TAVLUK_TEST_VERSION = $null
Test-TavlukNativeArgs (Test-TavlukEarlyLine 'codex' 1 $true) $true @()

$env:TAVLUK_MESSAGES = $null
$env:TAVLUK_CODEX_PATHS = '1'
if ((Test-TavlukEarlyLine 'codex' 1 $false) -cne 'codex --disable tui_workspace') { throw $labels.user }
foreach ($line in 'codex exec','codex --enable tui_workspace') {
    if ((Test-TavlukEarlyLine $line 0 $false) -cne $line) { throw $line }
}
$env:TAVLUK_CODEX_PATHS = $null
foreach ($speed in '2','3','5') {
    $env:TAVLUK_CODEX_SCROLL = $speed
    $typed = 'codex resume --last -s read-only'
    $edited = Test-TavlukEarlyLine $typed 1 $false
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
    if ((Test-TavlukEarlyLine $line 0 $false) -cne $line) { throw $line }
}
Set-Alias codex codex.exe
if ((Test-TavlukEarlyLine 'codex' 0 $false) -cne 'codex') { throw $labels.user }
Remove-Item Alias:codex
foreach ($speed in '0','4','3; Get-Date', "3`n") {
    $env:TAVLUK_CODEX_SCROLL = $speed
    if ((Test-TavlukEarlyLine 'codex' 0 $false) -cne 'codex') { throw $speed }
}
$env:TAVLUK_CODEX_SCROLL = '3'
$env:TAVLUK_TEST_VERSION = 'old'
if ((Test-TavlukEarlyLine 'codex' 1 $false) -cne 'codex') { throw $labels.disabled }
$env:TAVLUK_TEST_VERSION = $null
$env:TAVLUK_MESSAGES = '1'
$edited = Test-TavlukEarlyLine 'codex' 1 $true
if ([regex]::Matches($edited, 'tui\.mouse_scroll_speed=3\.0').Count -ne 1) { throw $edited }

Rename-Item codex.exe fixture.exe
foreach ($extension in 'cmd','ps1') {
    $name = "codex.$extension"
    [IO.File]::WriteAllText("$PWD\$name", 'exit 99')
    if ((Get-Command codex).Path -ne "$PWD\$name") { throw ($labels.shim + ' [' + $extension + ']') }
    $null = Test-TavlukEarlyLine 'codex' 0 $false
    Remove-Item $name
}
