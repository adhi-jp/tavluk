$env:Path = $PWD.Path
$env:TAVLUK_TEST_LOG = "$PWD\probes"
$env:TAVLUK_TEST_ARGUMENTS = "$PWD\arguments"
$env:TAVLUK_AGENT_TEXT = $null
$env:TAVLUK_MESSAGES = $null
$env:TAVLUK_EARLY_MESSAGES = $null
$env:TAVLUK_CODEX_SCROLL = $null
$env:TAVLUK_TEST_VERSION = $null
[IO.File]::WriteAllText($env:TAVLUK_TEST_LOG, '')
if ((Get-Command codex).Path -ne "$PWD\codex.exe") { throw $labels.executable }
& "$PWD\codex.exe" warmup
if ($LASTEXITCODE -ne 37) { throw ($labels.warmup + ' [' + $LASTEXITCODE + ']') }
function global:PSConsoleHostReadLine { $global:TavlukTestLine }
. ([scriptblock]::Create($env:TAVLUK_TEST_INTEGRATION))
function Test-TavlukLine($line, $probe, $enabled) {
    $edited = Read-TavlukTestLine $line $probe
    if ($edited.Contains('mcp_servers.tavluk_requests={') -ne $enabled -or
        $edited.Contains('confirm_tavluk_turn') -ne $enabled) { throw ($labels.requestOptions + ' [' + $edited + ']') }
    if ($global:LASTEXITCODE -ne 19) { throw ($labels.status + ' [' + $line + ']') }
    $edited
}
function Test-TavlukArgs($edited, [string[]]$userArgs) {
    . ([scriptblock]::Create($edited))
    if ($LASTEXITCODE -ne 37) { throw ($labels.exit + ' [' + $LASTEXITCODE + '] [' + $edited + ']') }
    $actual = [IO.File]::ReadAllText($env:TAVLUK_TEST_ARGUMENTS).Split([char]0)
    $expected = @('--no-daemon','-c',$env:TAVLUK_TEST_REQUEST_MCP,'-c',$env:TAVLUK_TEST_REQUEST_HOOK) + $userArgs
    if (($actual -join ([char]0)) -cne ($expected -join ([char]0))) {
        throw ($labels.launch + ' [' + ($actual -join '][') + ']')
    }
}

foreach ($flags in 's','r','q','sr','sq','rq','srq','Q') {
    $env:TAVLUK_REQUESTS = "$($labels.requestAddress),$flags"
    $typed = 'codex --profile test-profile-37'
    if ($flags -cin 'r','Q') {
        if ((Test-TavlukLine $typed 0 $false) -cne $typed) { throw $typed }
    } else {
        Test-TavlukArgs (Test-TavlukLine $typed 1 $true) @('--profile','test-profile-37')
    }
}
$env:TAVLUK_REQUESTS = "$($labels.requestAddress),q"
Test-TavlukArgs (Test-TavlukLine 'codex resume --last' 1 $true) @('resume','--last')
$id = '01234567-89ab-4def-8123-456789abcdef'
Test-TavlukArgs (Test-TavlukLine "codex resume $id" 1 $true) @('resume',$id)
foreach ($typed in (
    'echo INPUT | codex -i a.png,b.png "a b"',
    'codex -c hooks.UserPromptSubmit=[]',
    'codex --config "mcp_servers.tavluk_requests.command=''other''"',
    'codex -- --no-daemon',
    'codex --no-daemon',
    'codex --remote=host',
    'codex queue',
    'codex remote-control',
    'codex exec',
    'codex e',
    'codex review',
    'codex --unknown',
    'codex "prompt"',
    'codex "$prompt"',
    'codex | Out-Null',
    'codex > output',
    'codex; Get-Date',
    '& codex',
    'codex @arguments'
)) {
    if ((Test-TavlukLine $typed 0 $false) -cne $typed) { throw $typed }
}
$env:TAVLUK_TEST_VERSION = 'old'
if ((Test-TavlukLine 'codex' 1 $false) -cne 'codex') { throw $labels.unknownVersion }
$env:TAVLUK_TEST_VERSION = $null
$env:TAVLUK_MESSAGES = '1'
$env:TAVLUK_EARLY_MESSAGES = '1'
$env:TAVLUK_CODEX_SCROLL = '3'
$edited = Test-TavlukLine 'codex' 1 $true
if (!$edited.Contains('check_tab_delivery') -or !$edited.Contains('tui.mouse_scroll_speed=3.0')) { throw $edited }
$edited = Test-TavlukLine 'codex -c "mcp_servers.tavluk_requests.command=''other''"' 1 $false
if (!$edited.Contains('check_tab_delivery') -or !$edited.Contains('tui.mouse_scroll_speed=3.0')) { throw $edited }

$env:TAVLUK_MESSAGES = $null
$env:TAVLUK_EARLY_MESSAGES = $null
$env:TAVLUK_CODEX_SCROLL = $null
Set-Alias codex codex.exe
if ((Test-TavlukLine 'codex' 0 $false) -cne 'codex') { throw $labels.aliasChanged }
Remove-Item Alias:codex
Rename-Item codex.exe fixture.exe
foreach ($extension in 'cmd','ps1') {
    $name = "codex.$extension"
    [IO.File]::WriteAllText("$PWD\$name", 'exit 99')
    if ((Get-Command codex).Path -ne "$PWD\$name") { throw ($labels.shim + ' [' + $name + ']') }
    if ((Test-TavlukLine 'codex' 0 $false) -cne 'codex') { throw ($labels.shimChanged + ' [' + $name + ']') }
    Remove-Item $name
}
Rename-Item fixture.exe codex.exe
