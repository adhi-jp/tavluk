$ErrorActionPreference = 'Stop'

function Read-TavlukTestLine($typed, $expectedProbes) {
    $before = [IO.File]::ReadAllLines($env:TAVLUK_TEST_LOG).Length
    $global:TavlukTestLine = $typed
    $global:LASTEXITCODE = 19
    $previousError = $Error[0]
    $elapsed = [Diagnostics.Stopwatch]::StartNew()
    $edited = PSConsoleHostReadLine
    $elapsed.Stop()
    $probes = [IO.File]::ReadAllLines($env:TAVLUK_TEST_LOG).Length - $before
    $script:readLine = [ordered]@{
        Typed = $typed
        Edited = $edited
        ExpectedProbes = $expectedProbes
        ObservedProbes = $probes
        ElapsedMs = $elapsed.ElapsedMilliseconds
        LastExitCode = $global:LASTEXITCODE
        TestVersion = $env:TAVLUK_TEST_VERSION
    }
    $script:readLineError = if (![object]::ReferenceEquals($previousError, $Error[0])) { $Error[0] }
    if ($probes -ne $expectedProbes) { throw ($labels.probe + ' [' + $typed + ']') }
    $edited
}

try {
    # Closing the redirected version input can write the parent encoding's preamble.
    $env:TAVLUK_TEST_STDIN_PREAMBLE = [Convert]::ToBase64String([Console]::InputEncoding.GetPreamble())
    $labels = ConvertFrom-Json $env:TAVLUK_TEST_LABELS
    . ([scriptblock]::Create($env:TAVLUK_TEST_FIXTURE))
    exit 0
} catch {
    [Console]::Error.WriteLine($PSVersionTable.PSVersion.ToString())
    [Console]::Error.WriteLine($_.ToString())
    [Console]::Error.WriteLine([string]$_.ScriptStackTrace)
    if ($script:readLine) {
        [Console]::Error.WriteLine(($script:readLine | ConvertTo-Json -Compress))
    }
    if ($script:readLineError) {
        [Console]::Error.WriteLine($script:readLineError.ToString())
        [Console]::Error.WriteLine([string]$script:readLineError.ScriptStackTrace)
    }
    exit 1
}
