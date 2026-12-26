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
                $resolved = Get-Command codex -ErrorAction Stop
                $type = $resolved.CommandType
                if ($type -in 'Application','ExternalScript') {
                    $batchFile = $type -eq 'Application' -and [IO.Path]::GetExtension($resolved.Path) -in '.cmd','.bat'
                    $batchVariable = '%[^\s%][^%]*%'
                    $metacharacter = '[&|<>^\r\n]'
                    $noninteractive = '\A(?:exec|e|review)\z'
                    $oldQuoting = $PSVersionTable.PSVersion.Major -le 5 -or
                        !(Test-Path Variable:PSNativeCommandArgumentPassing)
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
                            # Batch variable names can span multiple PowerShell arguments.
                            if ($messages -and $batchFile -and $command.Extent.Text -match $batchVariable) {
                                $messages = $null
                            }
                            $noDaemon = $true
                            $hasQuote = $false
                            $unsafeWithQuotes = $false
                            foreach ($arg in $command.CommandElements) {
                                if (($arg -is [System.Management.Automation.Language.StringConstantExpressionAst] -or
                                    $arg -is [System.Management.Automation.Language.ExpandableStringExpressionAst]) -and
                                    ($arg.Value -cin 'queue','remote-control','--no-daemon' -or $arg.Value -clike '--remote*')) {
                                    $noDaemon = $false
                                }
                                # Add messages only when the arguments can be checked without evaluating the line.
                                if (!$messages) { continue }
                                if ($arg.Extent.Text -ceq '--%') {
                                    $messages = $null
                                    continue
                                }
                                $value = $arg
                                if ($arg -is [System.Management.Automation.Language.CommandParameterAst]) {
                                    if ($batchFile -and $arg.ParameterName -match $metacharacter) {
                                        $messages = $null
                                        continue
                                    }
                                    $value = $arg.Argument
                                    if ($null -eq $value) { continue }
                                }
                                $values = if ($value -is [System.Management.Automation.Language.ArrayLiteralAst]) {
                                    $value.Elements
                                } else {
                                    $value
                                }
                                foreach ($element in $values) {
                                    if ($element -is [System.Management.Automation.Language.StringConstantExpressionAst]) {
                                        # Batch expansion and older native quoting can change what Codex sees.
                                        $literal = $element.Value
                                        $special = $literal -match $metacharacter
                                        $batchExpansion = $batchFile -and ($literal -match $batchVariable -or
                                            $literal -match '[\r\n]' -or ($special -and $literal -notmatch '\s'))
                                        $trailingSlash = $oldQuoting -and $literal.EndsWith('\') -and $literal -match '\s'
                                        if ($literal -cnotin '','--%' -and $literal -cnotmatch $noninteractive -and
                                            !$literal.Contains("`0") -and !$batchExpansion -and !$trailingSlash) {
                                            $hasQuote = $hasQuote -or $literal.Contains('"')
                                            $unsafeWithQuotes = $unsafeWithQuotes -or $special -or
                                                ((($literal -split '\s+') -replace '["\\]','') -cmatch $noninteractive)
                                            continue
                                        }
                                    } elseif ($element -is [System.Management.Automation.Language.ConstantExpressionAst]) {
                                        continue
                                    }
                                    $messages = $null
                                    break
                                }
                            }
                            # A literal quote can change the boundaries of other arguments too.
                            if ($hasQuote -and $unsafeWithQuotes) { $messages = $null }
                            # On the shared server Codex would run with the environment of another tab.
                            if ($noDaemon -and ($env:TAVLUK_AGENT_TEXT -or $messages)) {
                                $options += ' --no-daemon'
                            }
                            if ($env:TAVLUK_AGENT_TEXT) {
                                $options += ' -c tui.notification_method=osc9'
                            }
                            if ($messages) {
                                $options += ' -c "mcp_servers.tavluk={command=''tavluk-agent.exe'',args=[''mcp'',''codex''],env_vars=[''TAVLUK_MESSAGES'',''CODEX_HOME'',''CODEX_SQLITE_HOME''],tool_timeout_sec=120,tools={read_tab_messages={output_token_limit=10000}}}"'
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
