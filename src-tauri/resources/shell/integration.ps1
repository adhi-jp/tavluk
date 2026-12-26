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
        $editTavlukCodexLine = {
            param($line)
            $resolved = Get-Command codex -ErrorAction Stop
            $type = $resolved.CommandType
            if ($type -notin 'Application','ExternalScript') { return $line }
            $extension = [IO.Path]::GetExtension($resolved.Path)
            $batchFile = $type -eq 'Application' -and $extension -in '.cmd','.bat'
            $direct = $type -eq 'ExternalScript' -or $extension -eq '.exe'
            $quoteMetacharacters = if (!$direct) { '%&|<>^' }
            $simpleQuotes = '\A(?:[^"]|"[^"\s' + $quoteMetacharacters + ']+")*\z'
            $metacharacter = '[&|<>^\r\n]'
            $noninteractive = '\A(?:exec|e|review)\z'
            $daemonCommand = '\A(?:queue|remote-control)\z'
            $daemonFlag = '\A(?:--no-daemon\z|--remote)'
            $daemonException = $daemonCommand + '|' + $daemonFlag
            $oldQuoting = $PSVersionTable.PSVersion.Major -le 5 -or !(Test-Path Variable:PSNativeCommandArgumentPassing)
            $stringAst = [System.Management.Automation.Language.StringConstantExpressionAst]
            $expandableAst = [System.Management.Automation.Language.ExpandableStringExpressionAst]
            $errors = $null
            $ast = [System.Management.Automation.Language.Parser]::ParseInput($line, [ref]$null, [ref]$errors)
            if ($errors) { return $line }
            $commands = $ast.FindAll({
                param($node)
                $node -is [System.Management.Automation.Language.CommandAst] -and $node.GetCommandName() -eq 'codex'
            }, $true) | Sort-Object { $_.Extent.StartOffset } -Descending
            foreach ($command in $commands) {
                $messages = $env:TAVLUK_MESSAGES
                $daemonExcepted = $ambiguousDaemon = $hasDaemonWord = $hasDaemonFlag = $false
                $afterOptions = $stopParsing = $false
                $hasQuote = $hasComplexQuote = $hasSpecial = $hasVerbWord = $unstableArguments = $false
                $batchArguments = ''
                for ($index = 1; $index -lt $command.CommandElements.Count; $index++) {
                    $arg = $command.CommandElements[$index]
                    $text = $arg.Extent.Text
                    if ($text -ceq '--') { $afterOptions = $true }
                    if ($text -cmatch '\A--%(?:\s|\z)') {
                        $stopParsing = $true
                        $messages = $null
                    }
                    $parameter = ''
                    $value = $arg
                    $commandParameter = $arg -is [System.Management.Automation.Language.CommandParameterAst]
                    if ($commandParameter) {
                        $value = $arg.Argument
                        if ($batchFile -and $messages) {
                            if ($arg.ParameterName -match $metacharacter) { $messages = $null }
                            $parameter = '-' + $arg.ParameterName
                            if ($null -ne $value) { $parameter += ':' }
                        }
                    }
                    $array = $value -is [System.Management.Automation.Language.ArrayLiteralAst]
                    $values = if ($array) { $value.Elements } else { $value }
                    if ($array) {
                        # PowerShell can expose separate words from an array's source text.
                        $arrayText = $value.Extent.Text
                        $arrayWords = ($arrayText -split '\s+') -replace '["\\]',''
                        if ($arrayWords -ccontains '--') { $afterOptions = $true }
                        $ambiguousDaemon = $ambiguousDaemon -or ($arrayWords -cmatch $daemonException)
                        if (($batchFile -and $arrayText -match $metacharacter) -or ($arrayWords -cmatch $noninteractive)) {
                            $messages = $null
                        }
                    }
                    $batchValues = @()
                    foreach ($element in $values) {
                        if ($element -is $stringAst -or $element -is $expandableAst) {
                            $literal = $element.Value
                            if ($literal -ceq '--%') { $stopParsing = $true }
                            $words = $literal -split '\s+'
                            $unquoted = $literal.Replace('"','')
                            if ($unquoted -cmatch $daemonException) {
                                if ($array -or $commandParameter -or $afterOptions -or $stopParsing -or
                                    $literal -cnotmatch $daemonException -or ($index -ne 1 -and $literal -cmatch $daemonCommand)) {
                                    $ambiguousDaemon = $true
                                } else {
                                    $daemonExcepted = $true
                                }
                            }
                            $unquotedWords = $words -replace '"',''
                            $daemonWord = $unquotedWords -cmatch $daemonException
                            $hasDaemonWord = $hasDaemonWord -or $daemonWord
                            $hasDaemonFlag = $hasDaemonFlag -or ($unquotedWords -cmatch $daemonFlag)
                            if ($stopParsing -and $daemonWord) { $ambiguousDaemon = $true }
                            $quoted = $literal.Contains('"')
                            $complexQuote = $quoted -and ($literal.Contains('\"') -or $literal -cnotmatch $simpleQuotes)
                            if ($unquoted -ceq '--' -or ($complexQuote -and $unquotedWords -ccontains '--')) {
                                $afterOptions = $true
                            }
                            $special = $literal -match $metacharacter
                            $trailingSlash = $oldQuoting -and $literal.EndsWith('\') -and $literal -match '\s'
                            $hasQuote = $hasQuote -or $quoted
                            $hasComplexQuote = $hasComplexQuote -or $complexQuote
                            # Backslash pairs and escaped quotes leave native quote balance unchanged.
                            $unstableArguments = $unstableArguments -or $trailingSlash -or ($quoted -and
                                (($literal -replace '\\\\|\\"|[^"]','').Length % 2 -ne 0))
                            if (!$messages) { continue }
                            $hasSpecial = $hasSpecial -or (!$direct -and $special)
                            $verbWord = ($words -replace '["\\]','') -cmatch $noninteractive
                            $hasVerbWord = $hasVerbWord -or $verbWord
                            $batchSpecial = $batchFile -and ($literal -match '[\r\n]' -or ($special -and $literal -notmatch '\s'))
                            if ($element -is $expandableAst -or $literal -cin '','--%' -or $unquoted -cmatch $noninteractive -or
                                $literal.Contains("`0") -or $batchSpecial -or $trailingSlash -or ($array -and $verbWord)) {
                                $messages = $null
                            }
                        } elseif ($element -isnot [System.Management.Automation.Language.ConstantExpressionAst]) {
                            $messages = $null
                        }
                        if ($messages -and $batchFile) { $batchValues += [string]$element.Value }
                    }
                    if ($messages -and $batchFile) { $batchArguments += ' ' + $parameter + ($batchValues -join ',') }
                }
                if (($unstableArguments -and ($daemonExcepted -or $ambiguousDaemon -or $hasDaemonWord)) -or
                    (!$daemonExcepted -and ($ambiguousDaemon -or ($hasComplexQuote -and $hasDaemonFlag)))) {
                    continue
                }
                # Batch expansion can span decoded arguments, and quotes can expose their words.
                if (($batchFile -and $batchArguments -match '%[^\s%][^%]*%') -or
                    ($hasQuote -and ($hasSpecial -or ($hasComplexQuote -and $hasVerbWord)))) {
                    $messages = $null
                }
                # On the shared server Codex would run with the environment of another tab.
                $options = ''
                if (!$daemonExcepted -and ($env:TAVLUK_AGENT_TEXT -or $messages)) { $options += ' --no-daemon' }
                if ($env:TAVLUK_AGENT_TEXT) { $options += ' -c tui.notification_method=osc9' }
                if ($messages) {
                    $options += ' -c "mcp_servers.tavluk={command=''tavluk-agent.exe'',args=[''mcp'',''codex''],env_vars=[''TAVLUK_MESSAGES'',''TAVLUK_LANGUAGE'',''CODEX_HOME'',''CODEX_SQLITE_HOME''],tool_timeout_sec=120,tools={read_tab_messages={output_token_limit=10000}}}"'
                }
                $line = $line.Insert($command.CommandElements[0].Extent.EndOffset, $options)
            }
            $line
        }

        # A function named codex would lose "--", split "a,b" and pass no piped input.
        if (($env:TAVLUK_AGENT_TEXT -or $env:TAVLUK_MESSAGES) -and $line -like '*codex*') {
            try { $line = & $editTavlukCodexLine $line } catch {}
        }
        if (-not [string]::IsNullOrWhiteSpace($line)) {
            [Console]::Write("$([char]27)]133;C$([char]27)\")
        }
        $line
    }
}
