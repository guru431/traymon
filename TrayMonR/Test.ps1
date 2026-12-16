param([switch]$Full, [ValidatePattern('^[a-zA-Z0-9_:]+$')][string]$Filter)
$ErrorActionPreference = 'Stop'
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$build = cargo test --manifest-path $manifest --locked --no-run --message-format json-render-diagnostics
if ($LASTEXITCODE) { throw 'Test build failed' }
$binaries = $build | ConvertFrom-Json | Where-Object { $_.profile.test -and $_.executable }
if (-not $binaries) { throw 'No tests found' }
foreach ($binary in $binaries) {
    $start = [Diagnostics.ProcessStartInfo]::new($binary.executable)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    $start.StandardErrorEncoding = [Text.Encoding]::UTF8
    if ($Full) { $start.Arguments = '--include-ignored ' }
    if ($Filter) { $start.Arguments += $Filter }
    $process = [Diagnostics.Process]::Start($start)
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit(30000)) {
        $process.Kill()
        throw "30 s timeout for $($binary.target.name)"
    }
    Write-Output $stdout.Result
    if ($stderr.Result) { Write-Output $stderr.Result }
    if ($process.ExitCode) { throw "Tests failed for $($binary.target.name)" }
}
