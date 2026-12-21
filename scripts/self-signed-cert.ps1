[CmdletBinding()]
param(
    [switch]$Trust,
    [switch]$Untrust,
    [switch]$Force,
    [switch]$Quiet,
    [string]$Subject = 'CN=Tele-Drive Self-Signed',
    [ValidateRange(1, 10)]
    [int]$ValidYears = 3
)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$certDirectory = Join-Path $projectRoot '.local/code-signing'
$cerPath = Join-Path $certDirectory 'tele-drive-self-signed.cer'

if ($Trust -and $Untrust) {
    throw 'Use either -Trust or -Untrust, not both.'
}

function Get-MatchingCertificates {
    Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert | Where-Object {
        $_.Subject -eq $Subject -and
        $_.HasPrivateKey -and
        $_.EnhancedKeyUsageList.ObjectId -contains '1.3.6.1.5.5.7.3.3'
    }
}

function Remove-CertificateFromStore {
    param([string]$Store, [string]$Thumbprint)
    $path = "Cert:\CurrentUser\$Store\$Thumbprint"
    if (Test-Path -LiteralPath $path) {
        Remove-Item -LiteralPath $path -Force
    }
}

function Get-UsableCertificate {
    $now = Get-Date
    Get-MatchingCertificates |
        Where-Object { $_.NotAfter -gt $now.AddDays(30) } |
        Sort-Object NotAfter -Descending |
        Select-Object -First 1
}

$certificate = Get-UsableCertificate
if ($Force) {
    Get-MatchingCertificates | ForEach-Object {
        Remove-CertificateFromStore -Store 'Root' -Thumbprint $_.Thumbprint
        Remove-CertificateFromStore -Store 'TrustedPublisher' -Thumbprint $_.Thumbprint
        Remove-Item -LiteralPath (Join-Path 'Cert:\CurrentUser\My' $_.Thumbprint) -Force
    }
    $certificate = $null
}

if (-not $certificate) {
    $certificate = New-SelfSignedCertificate `
        -Type CodeSigningCert `
        -Subject $Subject `
        -FriendlyName 'Tele-Drive Local Self-Signed Code Signing' `
        -CertStoreLocation 'Cert:\CurrentUser\My' `
        -KeyAlgorithm RSA `
        -KeyLength 3072 `
        -HashAlgorithm SHA256 `
        -KeyExportPolicy NonExportable `
        -KeyUsage DigitalSignature `
        -NotAfter (Get-Date).AddYears($ValidYears)
    if (-not $Quiet) {
        Write-Host "[self-sign] created certificate $($certificate.Thumbprint) (valid until $($certificate.NotAfter.ToString('yyyy-MM-dd')))"
    }
} elseif (-not $Quiet) {
    Write-Host "[self-sign] using certificate $($certificate.Thumbprint) (valid until $($certificate.NotAfter.ToString('yyyy-MM-dd')))"
}

New-Item -ItemType Directory -Path $certDirectory -Force | Out-Null
$null = Export-Certificate -Cert $certificate -FilePath $cerPath -Type CERT -Force

$trustedStores = @('Root', 'TrustedPublisher')
if ($Trust) {
    $needsImport = $false
    foreach ($store in $trustedStores) {
        if (-not (Test-Path -LiteralPath "Cert:\CurrentUser\$store\$($certificate.Thumbprint)")) {
            $needsImport = $true
        }
    }
    if ($needsImport -and -not $Quiet) {
        Write-Host '[self-sign] Windows will show a security warning dialog. Confirm it to trust this certificate for the current user.'
    }
    foreach ($store in $trustedStores) {
        $target = "Cert:\CurrentUser\$store\$($certificate.Thumbprint)"
        if (-not (Test-Path -LiteralPath $target)) {
            $null = Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\CurrentUser\$store"
        }
    }
    foreach ($store in $trustedStores) {
        if (-not (Test-Path -LiteralPath "Cert:\CurrentUser\$store\$($certificate.Thumbprint)")) {
            throw "Certificate trust was not added to Cert:\CurrentUser\$store. Run -Trust again and confirm the Windows security warning."
        }
    }
    if (-not $Quiet) {
        Write-Host '[self-sign] trusted this certificate for the current user (Root + TrustedPublisher).'
    }
} elseif ($Untrust) {
    foreach ($store in $trustedStores) {
        Remove-CertificateFromStore -Store $store -Thumbprint $certificate.Thumbprint
    }
    if (-not $Quiet) {
        Write-Host '[self-sign] removed current-user trust for this certificate. The signing certificate itself was kept.'
    }
} elseif (-not $Quiet) {
    $isTrusted = $true
    foreach ($store in $trustedStores) {
        if (-not (Test-Path -LiteralPath "Cert:\CurrentUser\$store\$($certificate.Thumbprint)")) {
            $isTrusted = $false
        }
    }
    if (-not $isTrusted) {
        Write-Host "[self-sign] public certificate exported to $cerPath"
        Write-Host '[self-sign] run this script with -Trust to trust it for the current user.'
    }
}

Write-Output $certificate.Thumbprint
