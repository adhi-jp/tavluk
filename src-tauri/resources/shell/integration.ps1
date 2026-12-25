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
        # A function named codex would lose "--", split "a,b" and pass no piped input.
        if (($env:TAVLUK_AGENT_TEXT -or $env:TAVLUK_MESSAGES) -and $line -like '*codex*') {
            try {
                $type = (Get-Command codex -ErrorAction Stop).CommandType
                if ($type -in 'Application','ExternalScript') {
                    $errors = $null
                    $ast = [System.Management.Automation.Language.Parser]::ParseInput($line, [ref]$null, [ref]$errors)
                    if (!$errors) {
                        $commands = $ast.FindAll({
                            param($node)
                            $node -is [System.Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'codex'
                        }, $true) | Sort-Object { $_.Extent.StartOffset } -Descending
                        $edited = $line
                        foreach ($command in $commands) {
                            $options = ''
                            $messages = $env:TAVLUK_MESSAGES
                            $noDaemon = $true
                            foreach ($arg in $command.CommandElements) {
                                if ($arg -isnot [System.Management.Automation.Language.StringConstantExpressionAst] -and
                                    $arg -isnot [System.Management.Automation.Language.ExpandableStringExpressionAst]) { continue }
                                if ($arg.Value -cin 'exec','e','review') { $messages = $null }
                                if ($arg.Value -cin 'queue','remote-control','--no-daemon' -or $arg.Value -clike '--remote*') {
                                    $noDaemon = $false
                                }
                            }
                            # On the shared server Codex would run with the environment of another tab.
                            if ($noDaemon -and ($env:TAVLUK_AGENT_TEXT -or $messages)) {
                                $options += ' --no-daemon'
                            }
                            if ($env:TAVLUK_AGENT_TEXT) {
                                $options += ' -c tui.notification_method=osc9'
                            }
                            if ($messages) {
                                $options += ' -c "mcp_servers.tavluk={command=''tavluk-agent.exe'',args=[''mcp'',''codex''],env_vars=[''TAVLUK_MESSAGES'',''CODEX_HOME'',''CODEX_SQLITE_HOME''],tool_timeout_sec=120}"'
                            }
                            $end = $command.CommandElements[0].Extent.EndOffset
                            $edited = $edited.Insert($end, $options)
                        }
                        $line = $edited
                    }
                }
            } catch {}
        }
        if (-not [string]::IsNullOrWhiteSpace($line)) {
            [Console]::Write("$([char]27)]133;C$([char]27)\")
        }
        $line
    }
}
