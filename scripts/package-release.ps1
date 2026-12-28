[CmdletBinding()]
param(
    [string]$Version = '',
    [string]$Channel = 'stable',
    [string]$Notes = '',
    [string]$BaseUrl = '',
    [string]$TdlibBin = '',
    [Parameter(Mandatory = $true)]
    [string]$SigningKey,
    [string]$OutputDir = '',
    [switch]$SkipBuild,
    [switch]$SelfSign,
    [string]$CertificateThumbprint = '',
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot

function Resolve-ProjectPath {
    param([string]$Value)
    if ([System.IO.Path]::IsPathRooted($Value)) { return $Value }
    return (Join-Path $projectRoot $Value)
}

function Write-Utf8File {
    param([string]$Path, [string]$Content)
    $encoding = [System.Text.UTF8Encoding]::new($false)
    [System.IO.File]::WriteAllText($Path, $Content, $encoding)
}

$configPath = Join-Path $projectRoot 'src-tauri/tauri.conf.json'
$packagePath = Join-Path $projectRoot 'package.json'
$cargoPath = Join-Path $projectRoot 'Cargo.toml'
$config = Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json
$package = Get-Content -LiteralPath $packagePath -Raw | ConvertFrom-Json
$cargo = Get-Content -LiteralPath $cargoPath -Raw
if (-not $Version) { $Version = [string]$config.version }
if ($Version -notmatch '^\d+\.\d+\.\d+([+-][0-9A-Za-z.-]+)?$') {
    throw "Version '$Version' is not a semantic version (for example 0.2.0)."
}
if ([string]$config.version -ne $Version) {
    throw "src-tauri/tauri.conf.json version '$($config.version)' does not match requested version '$Version'."
}
if ([string]$package.version -ne $Version) {
    throw "package.json version '$($package.version)' does not match requested version '$Version'."
}
$workspaceMatch = [regex]::Match($cargo, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"')
if (-not $workspaceMatch.Success -or $workspaceMatch.Groups[1].Value -ne $Version) {
    throw "Cargo.toml workspace.package.version does not match requested version '$Version'."
}

$SigningKey = Resolve-ProjectPath $SigningKey
if (-not (Test-Path -LiteralPath $SigningKey -PathType Leaf)) {
    throw "Signing key file not found: $SigningKey. Generate one with 'tele-drive release-keygen --private-key <path> --public-key <path>'."
}
if (-not $TdlibBin) { $TdlibBin = Join-Path $projectRoot '.local/tdlib/extracted/tdlib/bin' }
$TdlibBin = Resolve-ProjectPath $TdlibBin
$dllNames = @('tdjson.dll', 'legacy.dll', 'libcrypto-3-x64.dll', 'libssl-3-x64.dll', 'zlib1.dll')
foreach ($dll in $dllNames) {
    $candidate = Join-Path $TdlibBin $dll
    if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
        throw "Missing TDLib runtime DLL: $candidate. Run scripts/setup-native.ps1 or pass -TdlibBin."
    }
}
$licenseDeliverables = @(
    [pscustomobject]@{ Name = 'LICENSE'; Source = (Join-Path $projectRoot 'LICENSE') },
    [pscustomobject]@{ Name = 'THIRD-PARTY-NOTICES.md'; Source = (Join-Path $projectRoot 'docs/THIRD-PARTY-NOTICES.md') }
)
foreach ($item in $licenseDeliverables) {
    if (-not (Test-Path -LiteralPath $item.Source -PathType Leaf)) {
        throw "Missing license deliverable: $($item.Source)."
    }
}

if (-not $OutputDir) { $OutputDir = Join-Path $projectRoot "release/v$Version" }
$OutputDir = Resolve-ProjectPath $OutputDir
New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path
$stagedDlls = @()
$previousClangPath = $env:LIBCLANG_PATH
$signScript = Join-Path $projectRoot 'scripts/code-sign.ps1'
$selfSignedCertScript = Join-Path $projectRoot 'scripts/self-signed-cert.ps1'
$signConfigPath = ''
$signingThumbprint = ''
$signingKind = 'none'

if ($SelfSign -and $CertificateThumbprint) {
    throw 'Use either -SelfSign or -CertificateThumbprint, not both.'
}
if ($SelfSign) {
    $signingThumbprint = ((& $selfSignedCertScript -Quiet) | Select-Object -Last 1).ToString().Trim().ToUpperInvariant()
    if ($signingThumbprint -notmatch '^[0-9A-F]{40}$') {
        throw 'Could not determine the self-signed code signing certificate thumbprint.'
    }
    $signingKind = 'self-signed'
    Write-Host "[package] self-signed Authenticode certificate: $signingThumbprint"
} elseif ($CertificateThumbprint) {
    $signingThumbprint = ($CertificateThumbprint -replace '\s', '').ToUpperInvariant()
    if ($signingThumbprint -notmatch '^[0-9A-F]{40}$') {
        throw "CertificateThumbprint is not a SHA-1 thumbprint: $CertificateThumbprint"
    }
    $signingKind = 'certificate-store'
}

if ($signingThumbprint) {
    $signCommandArgs = @(
        '-NoProfile',
        '-ExecutionPolicy', 'Bypass',
        '-File', $signScript,
        '-Path', '%1',
        '-CertificateThumbprint', $signingThumbprint,
        '-SkipThirdParty'
    )
    if ($TimestampUrl) {
        $signCommandArgs += @('-TimestampUrl', $TimestampUrl)
    } else {
        $signCommandArgs += '-NoTimestamp'
    }
    $signConfig = [ordered]@{
        bundle = [ordered]@{
            windows = [ordered]@{
                signCommand = [ordered]@{
                    cmd = (Get-Process -Id $PID).Path
                    args = $signCommandArgs
                }
            }
        }
    } | ConvertTo-Json -Depth 8
    $signConfigPath = Join-Path $env:TEMP "tele-drive-sign-config-$PID.json"
    Write-Utf8File -Path $signConfigPath -Content ($signConfig + "`n")
}

function Sign-IfNeeded {
    param([string]$File)
    if (-not $signingThumbprint) { return }
    $signature = Get-AuthenticodeSignature -FilePath $File
    if ($signature.SignerCertificate -and $signature.SignerCertificate.Thumbprint -eq $signingThumbprint) {
        if ($signature.Status -in @('HashMismatch', 'NotSigned', 'NotSupportedFileFormat')) {
            throw "Existing Authenticode signature is invalid on $File ($($signature.Status))."
        }
        return
    }
    $parameters = @{
        Path = $File
        CertificateThumbprint = $signingThumbprint
    }
    if ($TimestampUrl) {
        $parameters.TimestampUrl = $TimestampUrl
    } else {
        $parameters.NoTimestamp = $true
    }
    & $signScript @parameters
    $signed = Get-AuthenticodeSignature -FilePath $File
    if (-not $signed.SignerCertificate -or $signed.SignerCertificate.Thumbprint -ne $signingThumbprint) {
        throw "Authenticode signing failed verification for $File."
    }
}

try {
    if (-not $SkipBuild) {
        $resourceDir = Join-Path $projectRoot 'src-tauri/resources/tdlib'
        New-Item -ItemType Directory -Path $resourceDir -Force | Out-Null
        foreach ($dll in $dllNames) {
            $source = Join-Path $TdlibBin $dll
            $destination = Join-Path $resourceDir $dll
            Copy-Item -LiteralPath $source -Destination $destination -Force
            $stagedDlls += $destination
        }
        if (-not $env:LIBCLANG_PATH) {
            $clangDirectory = Join-Path $projectRoot '.local/libclang/libclang-18.1.1.data/platlib/clang/native'
            if (Test-Path -LiteralPath (Join-Path $clangDirectory 'libclang.dll')) {
                $env:LIBCLANG_PATH = $clangDirectory
            }
        }
        Push-Location -LiteralPath $projectRoot
        try {
            $tauriArguments = @('run', 'tauri', '--', 'build', '--bundles', 'nsis')
            if ($signConfigPath) {
                $tauriArguments += @('--config', $signConfigPath)
            }
            & npm.cmd @tauriArguments
            if ($LASTEXITCODE -ne 0) { throw "Tauri NSIS build failed with exit code $LASTEXITCODE." }
            & cargo build --release -p tele-drive-cli --bin tele-drive
            if ($LASTEXITCODE -ne 0) { throw "CLI release build failed with exit code $LASTEXITCODE." }
        } finally {
            Pop-Location
        }
    }

    $installer = Get-ChildItem -LiteralPath (Join-Path $projectRoot 'target/release/bundle/nsis') -Filter '*-setup.exe' -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if (-not $installer) {
        throw 'NSIS installer was not found under target/release/bundle/nsis. Run without -SkipBuild first.'
    }
    $desktopExe = Join-Path $projectRoot 'target/release/tele-drive-desktop.exe'
    $cliExe = Join-Path $projectRoot 'target/release/tele-drive.exe'
    if (-not (Test-Path -LiteralPath $desktopExe -PathType Leaf)) {
        throw "Desktop executable not found: $desktopExe"
    }
    if (-not (Test-Path -LiteralPath $cliExe -PathType Leaf)) {
        throw "CLI executable not found: $cliExe"
    }
    function Get-PeSubsystem {
        param([string]$Path)
        $stream = [System.IO.File]::OpenRead($Path)
        try {
            $reader = [System.IO.BinaryReader]::new($stream)
            try {
                $stream.Position = 0x3c
                $peOffset = $reader.ReadInt32()
                $stream.Position = $peOffset + 24
                $magic = $reader.ReadUInt16()
                if ($magic -ne 0x10b -and $magic -ne 0x20b) {
                    throw "Unsupported PE optional header magic for $Path"
                }
                $stream.Position = $peOffset + 24 + 68
                return $reader.ReadUInt16()
            } finally {
                $reader.Dispose()
            }
        } finally {
            $stream.Dispose()
        }
    }
    $desktopSubsystem = Get-PeSubsystem $desktopExe
    if ($desktopSubsystem -ne 2) {
        throw "Desktop executable must use the Windows GUI subsystem (2), found $desktopSubsystem. Add #![cfg_attr(not(debug_assertions), windows_subsystem = `"windows`")] to src-tauri/src/main.rs."
    }

    $probe = & $cliExe doctor --tdlib (Join-Path $TdlibBin 'tdjson.dll') | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $probe.telegram.status -ne 'loaded') {
        throw 'TDLib probe failed for the staged runtime DLL.'
    }

    $installerName = "Tele-Drive_${Version}_x64-setup.exe"
    $installerOut = Join-Path $OutputDir $installerName
    Copy-Item -LiteralPath $installer.FullName -Destination $installerOut -Force
    Sign-IfNeeded -File $installerOut

    $portableStage = Join-Path $OutputDir "Tele-Drive_${Version}_x64-portable"
    if (Test-Path -LiteralPath $portableStage) { Remove-Item -LiteralPath $portableStage -Recurse -Force }
    New-Item -ItemType Directory -Path $portableStage | Out-Null
    Copy-Item -LiteralPath $desktopExe -Destination (Join-Path $portableStage 'Tele-Drive.exe')
    Sign-IfNeeded -File (Join-Path $portableStage 'Tele-Drive.exe')
    foreach ($dll in $dllNames) {
        Copy-Item -LiteralPath (Join-Path $TdlibBin $dll) -Destination (Join-Path $portableStage $dll)
    }
    foreach ($item in $licenseDeliverables) {
        Copy-Item -LiteralPath $item.Source -Destination (Join-Path $portableStage $item.Name) -Force
        if (-not (Test-Path -LiteralPath (Join-Path $portableStage $item.Name) -PathType Leaf)) {
            throw "Portable staging is missing required license file: $($item.Name)."
        }
    }
    $portableReadme = @"
Tele-Drive $Version portable package (Windows x64)

Run Tele-Drive.exe directly. tdjson.dll and its OpenSSL/zlib siblings are in
this folder; the desktop app detects tdjson.dll next to the executable.

Data and user files are stored outside this folder in the per-user app data
directory (%APPDATA%\com.teledrive.desktop). Updating or replacing the
portable folder keeps repository data, pending upload staging, sync state and
vault files. Deleting the folder does not delete user data.

Prerequisites:
- Windows 10/11 x64 and Microsoft Edge WebView2 Runtime.
- Microsoft Visual C++ 2015-2022 Redistributable (x64) is required by TDLib and
  is not bundled. Install it separately if missing:
  https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist
- Drive-letter mounting requires WinFsp, which is not bundled. If it is missing,
  Tele-Drive shows a reminder and opens the official download page:
  https://winfsp.dev/ (source: https://github.com/winfsp/winfsp).
- WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos
  (https://github.com/winfsp/winfsp), licensed under GPLv3 with the FLOSS
  exception; install and license it separately from the official project.
- A Telegram api_id/api_hash and the bundled TDLib 1.8.61 runtime are required
  for login.

Verify this package against tele-drive-update.json and release-public-key.json
before use. SHA-256 values are listed in SHA256SUMS.txt.

Tele-Drive is licensed under the GNU General Public License v3.0
(GPL-3.0-only); see LICENSE. Third-party notices, including the LGPL-3.0-only
winfsp-rs notice and full license texts, are in THIRD-PARTY-NOTICES.md.

Source code for Tele-Drive and rebuild instructions:
https://github.com/one-ea/Tele-Drive
"@
    Write-Utf8File -Path (Join-Path $portableStage 'README.txt') -Content $portableReadme
    $portableZip = Join-Path $OutputDir "Tele-Drive_${Version}_x64-portable.zip"
    if (Test-Path -LiteralPath $portableZip) { Remove-Item -LiteralPath $portableZip -Force }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $portableStage,
        $portableZip,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $true)
    Remove-Item -LiteralPath $portableStage -Recurse -Force

    $cliOut = Join-Path $OutputDir "tele-drive-$Version-x64-cli.exe"
    Copy-Item -LiteralPath $cliExe -Destination $cliOut -Force
    Sign-IfNeeded -File $cliOut
    if ($SelfSign) {
        $publicCertificate = Join-Path $projectRoot '.local/code-signing/tele-drive-self-signed.cer'
        if (-not (Test-Path -LiteralPath $publicCertificate -PathType Leaf)) {
            throw "Self-signed public certificate not found: $publicCertificate"
        }
        Copy-Item -LiteralPath $publicCertificate -Destination (Join-Path $OutputDir 'tele-drive-self-signed.cer') -Force
    }

    $licensesDir = Join-Path $OutputDir 'licenses'
    if (Test-Path -LiteralPath $licensesDir) { Remove-Item -LiteralPath $licensesDir -Recurse -Force }
    New-Item -ItemType Directory -Path $licensesDir | Out-Null
    foreach ($item in $licenseDeliverables) {
        Copy-Item -LiteralPath $item.Source -Destination (Join-Path $licensesDir $item.Name) -Force
        if (-not (Test-Path -LiteralPath (Join-Path $licensesDir $item.Name) -PathType Leaf)) {
            throw "CLI license sidecar is missing required file: $($item.Name)."
        }
    }

    $cliBundleStage = Join-Path $OutputDir "tele-drive-$Version-x64-cli-with-licenses"
    if (Test-Path -LiteralPath $cliBundleStage) { Remove-Item -LiteralPath $cliBundleStage -Recurse -Force }
    New-Item -ItemType Directory -Path $cliBundleStage | Out-Null
    Copy-Item -LiteralPath $cliOut -Destination (Join-Path $cliBundleStage "tele-drive-$Version-x64-cli.exe") -Force
    foreach ($item in $licenseDeliverables) {
        Copy-Item -LiteralPath $item.Source -Destination (Join-Path $cliBundleStage $item.Name) -Force
        if (-not (Test-Path -LiteralPath (Join-Path $cliBundleStage $item.Name) -PathType Leaf)) {
            throw "CLI companion bundle is missing required license file: $($item.Name)."
        }
    }
    $cliReadme = @"
tele-drive $Version standalone CLI for Windows x64

Run tele-drive-$Version-x64-cli.exe directly. The CLI loads TDLib from a path
passed with --tdlib <path to tdjson.dll>; TDLib, OpenSSL and zlib DLLs are not
included in this archive.

Tele-Drive is licensed under the GNU General Public License v3.0
(GPL-3.0-only); see LICENSE. Third-party notices with full license texts and
copyright notices are in THIRD-PARTY-NOTICES.md. This standalone CLI does not
link the winfsp-rs (LGPL-3.0-only) crates; those are statically linked only
into the desktop Tele-Drive.exe documented in the same notices file.

Source code for Tele-Drive and rebuild instructions:
https://github.com/one-ea/Tele-Drive
"@
    Write-Utf8File -Path (Join-Path $cliBundleStage 'README.txt') -Content $cliReadme
    $cliWithLicensesZip = Join-Path $OutputDir "tele-drive-$Version-x64-cli-with-licenses.zip"
    if (Test-Path -LiteralPath $cliWithLicensesZip) { Remove-Item -LiteralPath $cliWithLicensesZip -Force }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $cliBundleStage,
        $cliWithLicensesZip,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $true)
    Remove-Item -LiteralPath $cliBundleStage -Recurse -Force

    # The licenses/ folder and companion CLI zip are supplementary deliverables.
    # The signed update manifest and SHA256SUMS.txt intentionally list only the
    # three update artifacts (installer, portable zip, standalone CLI exe) below.
    $artifactFiles = @($installerOut, $portableZip, $cliOut)
    $checksumLines = foreach ($file in $artifactFiles) {
        $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $([System.IO.Path]::GetFileName($file))"
    }
    Write-Utf8File -Path (Join-Path $OutputDir 'SHA256SUMS.txt') -Content (($checksumLines -join "`n") + "`n")

    $manifestOut = Join-Path $OutputDir 'tele-drive-update.json'
    $manifestArgs = @(
        'release-manifest',
        '--version', $Version,
        '--channel', $Channel,
        '--platform', 'windows-x86_64',
        '--artifact', "installer=$installerOut",
        '--artifact', "portable=$portableZip",
        '--artifact', "cli=$cliOut",
        '--private-key', $SigningKey,
        '--output', $manifestOut
    )
    if ($Notes) { $manifestArgs += @('--notes', $Notes) }
    if ($BaseUrl) { $manifestArgs += @('--base-url', $BaseUrl) }
    $signed = & $cliExe @manifestArgs
    if ($LASTEXITCODE -ne 0) { throw "Release manifest signing failed with exit code $LASTEXITCODE." }
    $null = $signed | ConvertFrom-Json

    $keyJson = Get-Content -LiteralPath $SigningKey -Raw | ConvertFrom-Json
    if ($keyJson.schema -ne 'tele-drive-release-private-key-v1' -or -not $keyJson.public_key) {
        throw 'Signing key file is not a Tele-Drive Ed25519 release private key.'
    }
    $publicOut = Join-Path $OutputDir 'release-public-key.json'
    $publicDocument = [ordered]@{
        schema = 'tele-drive-release-public-key-v1'
        algorithm = 'ed25519'
        public_key = [string]$keyJson.public_key
    } | ConvertTo-Json
    Write-Utf8File -Path $publicOut -Content ($publicDocument + "`n")

    $verify = & $cliExe update-check --manifest $manifestOut --public-key $publicOut --current-version $Version --artifact-dir $OutputDir | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $verify.signature_valid -ne $true -or $verify.status -ne 'up_to_date' -or [int]$verify.artifacts_verified -ne 3) {
        throw 'Self-check failed after packaging: manifest signature or artifact verification did not pass.'
    }

    $summary = [ordered]@{
        status = 'packaged'
        version = $Version
        channel = $Channel
        output_dir = $OutputDir
        installer = $installerOut
        portable = $portableZip
        cli = $cliOut
        manifest = $manifestOut
        public_key = $publicOut
        checksums = (Join-Path $OutputDir 'SHA256SUMS.txt')
        licenses_dir = $licensesDir
        cli_with_licenses = $cliWithLicensesZip
        tdlib_version = $probe.telegram.version
        code_signing = $signingKind
    }
    if ($signingThumbprint) {
        $summary.certificate_thumbprint = $signingThumbprint
    }
    if ($SelfSign) {
        $summary.certificate = Join-Path $OutputDir 'tele-drive-self-signed.cer'
    }
    $summary | ConvertTo-Json -Depth 4
} finally {
    $env:LIBCLANG_PATH = $previousClangPath
    if ($signConfigPath -and (Test-Path -LiteralPath $signConfigPath)) {
        Remove-Item -LiteralPath $signConfigPath -Force -ErrorAction SilentlyContinue
    }
    foreach ($dll in $stagedDlls) {
        if (Test-Path -LiteralPath $dll) { Remove-Item -LiteralPath $dll -Force -ErrorAction SilentlyContinue }
    }
}
