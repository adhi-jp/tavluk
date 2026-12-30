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
        $requests = $env:TAVLUK_REQUESTS -cmatch ',(?:s|q|sr|sq|rq|srq)\z'
        $linkPaths = $env:TAVLUK_CODEX_PATHS -ceq '1'
        $scroll = $env:TAVLUK_CODEX_SCROLL
        if ($scroll -cnotmatch '\A[235]\z') { $scroll = $null }
        $simpleCodex = {
            param($ast, $command)
            $pipeline = $command.Parent
            if (!$ast.EndBlock.Unnamed -or $ast.EndBlock.Traps -or $ast.UsingStatements.Count -or
                $ast.EndBlock.Statements.Count -ne 1 -or
                $pipeline -isnot [System.Management.Automation.Language.PipelineAst] -or
                $ast.EndBlock.Statements[0] -ne $pipeline -or $pipeline.PipelineElements.Count -ne 1 -or
                ($PSVersionTable.PSVersion.Major -gt 5 -and $pipeline.Background) -or
                $command.Redirections.Count -or $command.InvocationOperator -ne 'Unknown') {
                return $false
            }
            $arguments = @(foreach ($arg in $command.CommandElements | Select-Object -Skip 1) {
                if ($arg -is [System.Management.Automation.Language.CommandParameterAst] -and !$arg.Argument) {
                    '-' + $arg.ParameterName
                } elseif ($arg -is $stringAst -and $arg.Value -cnotmatch '["\x00-\x1f\x7f]') {
                    $arg.Value
                } else {
                    return $false
                }
            })
            $resume = $target = $sandbox = $profile = $false
            for ($i = 0; $i -lt $arguments.Count; $i++) {
                $value = if ($i + 1 -lt $arguments.Count) { $arguments[$i + 1] }
                switch -Case -Regex ($arguments[$i]) {
                    '\Aresume\z' {
                        if ($resume) { return $false }
                        $resume = $true
                    }
                    '\A--last\z' {
                        if (!$resume -or $target) { return $false }
                        $target = $true
                    }
                    '\A(?:-s|--sandbox)\z' {
                        if ($sandbox -or $value -cne 'read-only') { return $false }
                        $sandbox = $true
                        $i++
                    }
                    '\A(?:-p|--profile)\z' {
                        if ($profile -or $value -cnotmatch '\A[a-zA-Z0-9_][a-zA-Z0-9_.-]*\z') { return $false }
                        $profile = $true
                        $i++
                    }
                    '\A(?:-c|--config)\z' {
                        if ($value -cne 'history.persistence=none' -and
                            ($value -cnotmatch '\Amcp_servers(?:\.[a-zA-Z0-9_-]+)+=.+\z' -or
                             $value -cmatch '\Amcp_servers\.tavluk[.=]')) { return $false }
                        $i++
                    }
                    default {
                        if (!$resume -or $target -or $arguments[$i] -cnotmatch '\A[a-fA-F0-9]{8}(?:-[a-fA-F0-9]{4}){3}-[a-fA-F0-9]{12}\z') {
                            return $false
                        }
                        $target = $true
                    }
                }
            }
            $true
        }
        $knownCodex = {
            param($path)
            $start = New-Object System.Diagnostics.ProcessStartInfo
            $start.FileName = $path
            $start.Arguments = '--version'
            $start.UseShellExecute = $false
            $start.CreateNoWindow = $true
            $start.RedirectStandardInput = $true
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            if ($PWD.Provider.Name -eq 'FileSystem') { $start.WorkingDirectory = $PWD.ProviderPath }
            $process = [System.Diagnostics.Process]::Start($start)
            try {
                $process.StandardInput.Close()
                $output = $process.StandardOutput.ReadToEndAsync()
                $process.BeginErrorReadLine()
                if ($process.WaitForExit(700) -and $process.ExitCode -eq 0 -and $output.Wait(100)) {
                    return $output.Result -cmatch '\Acodex-cli 0\.180\.0(?:\r?\n)?\z'
                }
                $false
            } finally {
                try { if (!$process.HasExited) { $process.Kill() } } catch {}
                $process.Dispose()
            }
        }
        $editCodex = {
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
                $integrations = $env:TAVLUK_MESSAGES -or $requests
                $useRequests = $requests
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
                        $integrations = $null
                    }
                    $parameter = ''
                    $value = $arg
                    $commandParameter = $arg -is [System.Management.Automation.Language.CommandParameterAst]
                    if ($commandParameter) {
                        $value = $arg.Argument
                        if ($batchFile -and $integrations) {
                            if ($arg.ParameterName -match $metacharacter) { $integrations = $null }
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
                            $integrations = $null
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
                            if (!$integrations) { continue }
                            if ($literal -cmatch '\Amcp_servers\.tavluk_requests[.=]') { $useRequests = $false }
                            $hasSpecial = $hasSpecial -or (!$direct -and $special)
                            $verbWord = ($words -replace '["\\]','') -cmatch $noninteractive
                            $hasVerbWord = $hasVerbWord -or $verbWord
                            $batchSpecial = $batchFile -and ($literal -match '[\r\n]' -or ($special -and $literal -notmatch '\s'))
                            if ($element -is $expandableAst -or $literal -cin '','--%' -or $unquoted -cmatch $noninteractive -or
                                $literal.Contains("`0") -or $batchSpecial -or $trailingSlash -or ($array -and $verbWord)) {
                                $integrations = $null
                            }
                        } elseif ($element -isnot [System.Management.Automation.Language.ConstantExpressionAst]) {
                            $integrations = $null
                        }
                        if ($integrations -and $batchFile) { $batchValues += [string]$element.Value }
                    }
                    if ($integrations -and $batchFile) { $batchArguments += ' ' + $parameter + ($batchValues -join ',') }
                }
                if (($unstableArguments -and ($daemonExcepted -or $ambiguousDaemon -or $hasDaemonWord)) -or
                    (!$daemonExcepted -and ($ambiguousDaemon -or ($hasComplexQuote -and $hasDaemonFlag)))) {
                    continue
                }
                # Batch expansion can span decoded arguments, and quotes can expose their words.
                if (($batchFile -and $batchArguments -match '%[^\s%][^%]*%') -or
                    ($hasQuote -and ($hasSpecial -or ($hasComplexQuote -and $hasVerbWord)))) {
                    $integrations = $null
                }
                # On the shared server Codex would run with the environment of another tab.
                $options = ''
                $noDaemon = !$daemonExcepted -and ($env:TAVLUK_AGENT_TEXT -or ($integrations -and $env:TAVLUK_MESSAGES))
                if ($noDaemon) { $options += ' --no-daemon' }
                # A question can arrive while Codex keeps working, without a state change.
                if ($env:TAVLUK_AGENT_TEXT) { $options += ' -c tui.notification_method=osc9 -c tui.notification_condition=always' }
                if ($integrations -and $env:TAVLUK_MESSAGES) {
                    $options += ' -c "mcp_servers.tavluk={command=''tavluk-agent.exe'',args=[''mcp'',''codex''],env_vars=[''TAVLUK_MESSAGES'',''TAVLUK_LANGUAGE'',''CODEX_HOME'',''CODEX_SQLITE_HOME''],tool_timeout_sec=120,tools={read_tab_messages={output_token_limit=10000}}}"'
                }
                $early = $integrations -and $env:TAVLUK_MESSAGES -and !$daemonExcepted -and $env:TAVLUK_EARLY_MESSAGES -ceq '1'
                $useRequests = $integrations -and $useRequests -and !$daemonExcepted
                if (($early -or $scroll -or $useRequests -or $linkPaths) -and $type -eq 'Application' -and $extension -eq '.exe') {
                    try {
                        if ((& $simpleCodex $ast $command) -and (& $knownCodex $resolved.Path)) {
                            if ($scroll) { $options += " -c tui.mouse_scroll_speed=$scroll.0" }
                            if ($linkPaths) { $options += ' --disable tui_workspace' }
                            if ($early) {
                                $hook = 'hooks.PostToolUse=[{matcher=''^(Bash|Edit|Write|exec_command|shell_command|apply_patch|mcp__.*)$'',hooks=[{type=''mcp_tool'',server=''tavluk'',tool=''check_tab_delivery'',statusMessage=''Tavluk: Check for priority messages'',input={session=''${session_id}'',turn=''${turn_id}'',name=''${tool_name}''},timeout=2}]}]'
                                $options += " -c '" + $hook.Replace("'", "''") + "'"
                            }
                            if ($useRequests) {
                                if (!$noDaemon) { $options = ' --no-daemon' + $options }
                                $options += ' -c "mcp_servers.tavluk_requests={command=''tavluk-agent.exe'',args=[''requests'',''codex''],env_vars=[''TAVLUK_REQUESTS'',''TAVLUK_LANGUAGE'',''CODEX_HOME''],tool_timeout_sec=135}"'
                                $hook = 'hooks.UserPromptSubmit=[{hooks=[{type=''mcp_tool'',server=''tavluk_requests'',tool=''confirm_tavluk_turn'',statusMessage=''Tavluk: Confirm current turn'',input={session=''${session_id}'',turn=''${turn_id}''},timeout=2}]}]'
                                $options += " -c '" + $hook.Replace("'", "''") + "'"
                            }
                        }
                    } catch {}
                }
                $line = $line.Insert($command.CommandElements[0].Extent.EndOffset, $options)
            }
            $line
        }

        # A function named codex would lose "--", split "a,b" and pass no piped input.
        if (($env:TAVLUK_AGENT_TEXT -or $env:TAVLUK_MESSAGES -or $requests -or $scroll -or $linkPaths) -and $line -like '*codex*') {
            try { $line = & $editCodex $line } catch {}
        }
        if (-not [string]::IsNullOrWhiteSpace($line)) {
            [Console]::Write("$([char]27)]133;C$([char]27)\")
        }
        $line
    }
}
