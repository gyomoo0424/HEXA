$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $checks = @(
        ,@('fmt', '--all', '--', '--check')
        ,@('check', '--all-targets', '--locked')
        ,@('clippy', '--all-targets', '--locked', '--', '-D', 'warnings')
        ,@('test', '--locked', '--no-fail-fast')
        ,@('test', '--locked', '--', '--ignored', '--test-threads=1')
        ,@('build', '--release', '--locked')
    )
    foreach ($check in $checks) {
        & cargo @check
        if ($LASTEXITCODE -ne 0) {throw "cargo $check failed ($LASTEXITCODE)"}
    }
} finally {
    Pop-Location
}
