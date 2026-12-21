[CmdletBinding()]
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$Path,
    [string]$CertificateThumbprint = '',
    [string]$TimestampUrl = 'http://timestamp.digicert.com',
    [switch]$NoTimestamp,
    [switch]$SkipThirdParty
)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot

if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
    throw "File to sign was not found: $Path"
}
$resolvedPath = (Resolve-Path -LiteralPath $Path).Path

if ($SkipThirdParty) {
    $projectPrefix = ([System.IO.Path]::GetFullPath($projectRoot)).TrimEnd('\') + '\'
    $fullPath = [System.IO.Path]::GetFullPath($resolvedPath)
    $isBundledTdlib = $fullPath.StartsWith(
        (Join-Path $projectPrefix 'src-tauri\resources\tdlib\'),
        [System.StringComparison]::OrdinalIgnoreCase
    )
    $isNsisPlugin = $fullPath.StartsWith(
        (Join-Path $projectPrefix 'target\release\nsis\'),
        [System.StringComparison]::OrdinalIgnoreCase
    ) -and $fullPath -match '\\Plugins\\'
    if ($isBundledTdlib -or $isNsisPlugin) {
        Write-Host "[sign] skip third-party binary: $resolvedPath"
        exit 0
    }
}

function Find-SignTool {
    if ($env:TELE_DRIVE_SIGNTOOL) {
        if (Test-Path -LiteralPath $env:TELE_DRIVE_SIGNTOOL -PathType Leaf) {
            return $env:TELE_DRIVE_SIGNTOOL
        }
        throw "TELE_DRIVE_SIGNTOOL does not point to a file: $env:TELE_DRIVE_SIGNTOOL"
    }
    $command = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($command) {
        return $command.Source
    }
    $kitsRoot = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    if (Test-Path -LiteralPath $kitsRoot -PathType Container) {
        $candidate = Get-ChildItem -LiteralPath $kitsRoot -Directory |
            Sort-Object { try { [version]$_.Name } catch { [version]'0.0' } } -Descending |
            ForEach-Object { Join-Path $_.FullName 'x64/signtool.exe' } |
            Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
            Select-Object -First 1
        if ($candidate) {
            return $candidate
        }
    }
    throw 'signtool.exe was not found. Install the Windows SDK or set TELE_DRIVE_SIGNTOOL.'
}

function Resolve-SigningCertificate {
    param([string]$RequestedThumbprint)
    $thumbprint = $RequestedThumbprint
    if (-not $thumbprint) {
        $thumbprint = $env:TELE_DRIVE_SIGN_CERT_THUMBPRINT
    }
    if (-not $thumbprint) {
        $certificate = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
            Where-Object {
                $_.Subject -eq 'CN=Tele-Drive Self-Signed' -and
                $_.HasPrivateKey -and
                $_.NotAfter -gt (Get-Date) -and
                $_.EnhancedKeyUsageList.ObjectId -contains '1.3.6.1.5.5.7.3.3'
            } |
            Sort-Object NotAfter -Descending |
            Select-Object -First 1
        if (-not $certificate) {
            throw 'No self-signed code signing certificate was found. Run scripts/self-signed-cert.ps1 first.'
        }
        return $certificate
    }
    $normalized = ($thumbprint -replace '\s', '').ToUpperInvariant()
    $certificate = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
        Where-Object { $_.Thumbprint -eq $normalized } |
        Select-Object -First 1
    if (-not $certificate) {
        throw "Code signing certificate $normalized was not found in Cert:\CurrentUser\My."
    }
    if (-not $certificate.HasPrivateKey) {
        throw "Code signing certificate $normalized has no private key in Cert:\CurrentUser\My."
    }
    return $certificate
}

$certificate = Resolve-SigningCertificate -RequestedThumbprint $CertificateThumbprint
$signtool = Find-SignTool
$signArguments = @(
    'sign',
    '/fd', 'SHA256',
    '/sha1', $certificate.Thumbprint
)
if (-not $NoTimestamp) {
    if (-not $TimestampUrl) {
        throw 'TimestampUrl is empty. Pass -NoTimestamp explicitly to sign without a timestamp.'
    }
    $signArguments += @('/tr', $TimestampUrl, '/td', 'SHA256')
}
$signArguments += $resolvedPath

& $signtool @signArguments
if ($LASTEXITCODE -ne 0) {
    throw "signtool failed for $resolvedPath with exit code $LASTEXITCODE."
}

$signature = Get-AuthenticodeSignature -FilePath $resolvedPath
if (-not $signature.SignerCertificate) {
    throw "Signature verification failed: $resolvedPath has no signer certificate."
}
if ($signature.SignerCertificate.Thumbprint -ne $certificate.Thumbprint) {
    throw "Signature verification failed: unexpected signer certificate on $resolvedPath."
}
if ($signature.Status -in @('HashMismatch', 'NotSigned', 'NotSupportedFileFormat')) {
    throw "Signature verification failed for ${resolvedPath}: $($signature.Status)."
}
Write-Host "[sign] $resolvedPath -> $($certificate.Thumbprint) ($($signature.Status))"
