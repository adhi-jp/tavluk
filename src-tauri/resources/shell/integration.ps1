$global:TavlukPrompt = $function:prompt
function global:prompt {
    # Calling the original first in each branch preserves its incoming success flag.
    if ($?) {
        $text = & $global:TavlukPrompt
        $code = 0
    } else {
        $text = & $global:TavlukPrompt
        $code = 1
    }
    $esc = [char]27
    [Console]::Write("$esc]133;D;$code$esc\$esc]133;A$esc\")
    if ($PWD.Provider.Name -eq 'FileSystem') {
        [Console]::Write("$esc]9;9;""$($PWD.ProviderPath)""$esc\")
    }
    $text
}

if (-not (Test-Path Function:PSConsoleHostReadLine)) {
    Import-Module PSReadLine -ErrorAction SilentlyContinue
}
if (Test-Path Function:PSConsoleHostReadLine) {
    $global:TavlukReadLine = $function:PSConsoleHostReadLine
    function global:PSConsoleHostReadLine {
        $line = & $global:TavlukReadLine @args
        if (-not [string]::IsNullOrWhiteSpace($line)) {
            [Console]::Write("$([char]27)]133;C$([char]27)\")
        }
        $line
    }
}
