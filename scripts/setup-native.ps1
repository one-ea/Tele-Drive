[CmdletBinding()]
param([switch]$Tdlib, [switch]$Libclang)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
if (-not $Tdlib -and -not $Libclang) { $Tdlib = $true; $Libclang = $true }

function Install-VerifiedFile {
    param([string]$Url, [string]$Sha256, [string]$File)
    New-Item -ItemType Directory -Path (Split-Path -Parent $File) -Force | Out-Null
    if (-not (Test-Path -LiteralPath $File) -or
        (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash -ne $Sha256) {
        Invoke-WebRequest -Uri $Url -OutFile $File
    }
    if ((Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash -ne $Sha256) {
        throw "File checksum mismatch for $File"
    }
}

function Install-VerifiedArchive {
    param([string]$Url, [string]$Sha256, [string]$Archive, [string]$Destination)
    Install-VerifiedFile -Url $Url -Sha256 $Sha256 -File $Archive
    Expand-Archive -LiteralPath $Archive -DestinationPath $Destination -Force
}

if ($Tdlib) {
    $directory = Join-Path $projectRoot '.local/tdlib'
    Install-VerifiedArchive `
        -Url 'https://github.com/FedericoBruzzone/tdlib-rs/releases/download/v1.4.0/tdlib-1.8.61-windows-x86_64.zip' `
        -Sha256 '20f226518578b040028556bb862668f6802d16d3a5726df3dccb867dca4e9de1' `
        -Archive (Join-Path $directory 'tdlib-1.8.61-windows-x86_64.zip') `
        -Destination (Join-Path $directory 'extracted')
    Write-Output (Join-Path $directory 'extracted/tdlib/bin/tdjson.dll')
}

if ($Libclang) {
    $directory = Join-Path $projectRoot '.local/libclang'
    $release = Invoke-RestMethod -Uri 'https://pypi.org/pypi/libclang/18.1.1/json'
    $asset = $release.urls | Where-Object { $_.filename -eq 'libclang-18.1.1-py2.py3-none-win_amd64.whl' } | Select-Object -First 1
    if (-not $asset) { throw 'Pinned Windows libclang package was not found' }
    Install-VerifiedArchive `
        -Url $asset.url `
        -Sha256 '4dd2d3b82fab35e2bf9ca717d7b63ac990a3519c7e312f19fa8e86dcc712f7fb' `
        -Archive (Join-Path $directory 'libclang-18.1.1.zip') `
        -Destination $directory
    Write-Output (Join-Path $directory 'libclang-18.1.1.data/platlib/clang/native/libclang.dll')
}
