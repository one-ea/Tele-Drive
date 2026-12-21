[CmdletBinding()]
param(
    [ValidateSet('check', 'test', 'clippy', 'build', 'release', 'doc')]
    [string]$Task = 'test',
    [switch]$WithMount
)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$previousLocation = Get-Location
$previousClangPath = $env:LIBCLANG_PATH
try {
    Set-Location -LiteralPath $projectRoot
    $cargoArguments = @()
    if ($Task -eq 'release') {
        $cargoArguments += @('build', '--release')
    } else {
        $cargoArguments += $Task
    }
    $cargoArguments += '--workspace'
    if ($WithMount) {
        $clangDirectory = Join-Path $projectRoot '.local/libclang/libclang-18.1.1.data/platlib/clang/native'
        if (-not $env:LIBCLANG_PATH -and (Test-Path -LiteralPath (Join-Path $clangDirectory 'libclang.dll'))) {
            $env:LIBCLANG_PATH = $clangDirectory
        }
        $cargoArguments += '--all-features'
    }
    if ($Task -eq 'clippy') { $cargoArguments += @('--all-targets', '--', '-D', 'warnings') }
    if ($Task -eq 'doc') { $cargoArguments += '--no-deps' }
    & cargo @cargoArguments
    if ($LASTEXITCODE -ne 0) { throw "cargo $Task failed with exit code $LASTEXITCODE" }
} finally {
    $env:LIBCLANG_PATH = $previousClangPath
    Set-Location -LiteralPath $previousLocation
}
