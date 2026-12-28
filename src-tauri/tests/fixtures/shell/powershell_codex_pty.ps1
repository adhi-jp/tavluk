$env:TEST_NODE = (Get-Command node.exe -ErrorAction Stop).Path
$env:Path = $PWD.Path
if ((Get-Command codex).Path -ne "$PWD\codex.cmd") { exit 1 }
$env:TAVLUK_AGENT_TEXT = '1'
$env:TAVLUK_MESSAGES = $null
function global:prompt { 'TEST> ' }
function global:PSConsoleHostReadLine { [Console]::ReadLine() }
function Test-TavlukReadLineStatus {
    $savedReadLine = $global:TavlukReadLine
    try {
        $global:TavlukReadLine = { $global:seenStatus = $?; 'fixture-line' }
        Write-Error $env:TAVLUK_TEST_ERROR -ErrorAction SilentlyContinue
        $value = PSConsoleHostReadLine
        [Console]::WriteLine("READLINE=$global:seenStatus,$value!")
        $value = PSConsoleHostReadLine
        [Console]::WriteLine("READLINE=$global:seenStatus,$value!")
    } finally {
        $global:TavlukReadLine = $savedReadLine
    }
}
function Test-CodexMessageOption($inputLine) {
    $savedReadLine = $global:TavlukReadLine
    try {
        $global:TavlukReadLine = { $inputLine }.GetNewClosure()
        $edited = PSConsoleHostReadLine
        [Console]::WriteLine("MCP=$($edited.Contains('mcp_servers.tavluk='))! SAME=$($edited -ceq $inputLine)!")
    } finally {
        $global:TavlukReadLine = $savedReadLine
    }
}
