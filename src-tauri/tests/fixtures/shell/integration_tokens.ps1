$ErrorActionPreference = 'Stop'
$labels = ConvertFrom-Json $env:TAVLUK_TEST_LABELS
function Get-TavlukTokens([string]$source) {
    $tokens = $problems = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseInput(
        $source, [ref]$tokens, [ref]$problems)
    if ($problems -or $ast.ScriptRequirements) { throw $labels.parser }
    $newline = $false
    foreach ($token in $tokens) {
        if ($token.Kind -in 'EndOfInput','Comment') { continue }
        if ($token.Kind -eq 'NewLine') {
            $newline = $true
            continue
        }
        if ($newline) { 'NewLine' }
        $newline = $false
        "$($token.Kind):$($token.Text)"
    }
}
$before = @(Get-TavlukTokens $env:TAVLUK_TEST_SOURCE)
$after = @(Get-TavlukTokens $env:TAVLUK_TEST_INTEGRATION)
if (!$before.Count -or $before.Count -ne $after.Count) { throw $labels.count }
for ($i = 0; $i -lt $before.Count; $i++) {
    if ($before[$i] -cne $after[$i]) { throw "$($labels.token) [$i]" }
}
