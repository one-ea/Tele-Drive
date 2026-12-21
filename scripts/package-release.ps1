[CmdletBinding()]
param(
    [string]$Version = '',
    [string]$Channel = 'stable',
    [string]$Notes = '',
    [string]$BaseUrl = '',
    [string]$TdlibBin = '',
    [string]$VcRuntimeDir = '',
    [string]$WinFspMsi = '',
    [Parameter(Mandatory = $true)]
    [string]$SigningKey,
    [string]$OutputDir = '',
    [switch]$SkipBuild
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
if (-not $VcRuntimeDir) { $VcRuntimeDir = Join-Path $env:SystemRoot 'System32' }
$VcRuntimeDir = Resolve-ProjectPath $VcRuntimeDir
$dllNames = @('tdjson.dll', 'legacy.dll', 'libcrypto-3-x64.dll', 'libssl-3-x64.dll', 'zlib1.dll')
$vcDllNames = @('msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll')
foreach ($dll in $dllNames) {
    $candidate = Join-Path $TdlibBin $dll
    if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
        throw "Missing TDLib runtime DLL: $candidate. Run scripts/setup-native.ps1 or pass -TdlibBin."
    }
}
foreach ($dll in $vcDllNames) {
    $candidate = Join-Path $VcRuntimeDir $dll
    if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
        throw "Missing Visual C++ runtime DLL: $candidate. Pass -VcRuntimeDir pointing at the x64 redistributable DLLs."
    }
}
if (-not $WinFspMsi) { $WinFspMsi = Join-Path $projectRoot '.local/winfsp/winfsp-2.2.26323.msi' }
$WinFspMsi = Resolve-ProjectPath $WinFspMsi
$winFspMsiName = 'winfsp-2.2.26323.msi'
$winFspVersion = '2.2.26323'
$winFspMsiSha256 = '36ce01f9eedbbe6842b7fb4bedc79d7d4f71983e8aceb6877b46a07b331c7e19'
$winFspLicenseSha256 = '68ae2fa9d8e6110ebdc9a236beecf118e279f8a26530daf09c9e682c231f7879'
if (-not (Test-Path -LiteralPath $WinFspMsi -PathType Leaf)) {
    throw "Missing WinFsp installer: $WinFspMsi. Run scripts/setup-native.ps1 -WinFsp or pass -WinFspMsi."
}
if ((Get-FileHash -LiteralPath $WinFspMsi -Algorithm SHA256).Hash.ToLowerInvariant() -ne $winFspMsiSha256) {
    throw "WinFsp installer checksum mismatch: $WinFspMsi must be the unmodified official v2.2 release."
}
$winFspLicense = Join-Path (Split-Path -Parent $WinFspMsi) 'License.txt'
if (-not (Test-Path -LiteralPath $winFspLicense -PathType Leaf)) {
    throw "Missing WinFsp License.txt next to $WinFspMsi. Run scripts/setup-native.ps1 -WinFsp."
}
if ((Get-FileHash -LiteralPath $winFspLicense -Algorithm SHA256).Hash.ToLowerInvariant() -ne $winFspLicenseSha256) {
    throw "WinFsp License.txt checksum mismatch: $winFspLicense must match the pinned v2.2 license."
}

if (-not $OutputDir) { $OutputDir = Join-Path $projectRoot "release/v$Version" }
$OutputDir = Resolve-ProjectPath $OutputDir
New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path
$stagedDlls = @()
$previousClangPath = $env:LIBCLANG_PATH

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
        foreach ($dll in $vcDllNames) {
            $source = Join-Path $VcRuntimeDir $dll
            $destination = Join-Path $resourceDir $dll
            Copy-Item -LiteralPath $source -Destination $destination -Force
            $stagedDlls += $destination
        }
        $winFspResourceDir = Join-Path $projectRoot 'src-tauri/resources/winfsp'
        New-Item -ItemType Directory -Path $winFspResourceDir -Force | Out-Null
        $stagedWinFspMsi = Join-Path $winFspResourceDir $winFspMsiName
        Copy-Item -LiteralPath $WinFspMsi -Destination $stagedWinFspMsi -Force
        $stagedDlls += $stagedWinFspMsi
        $stagedWinFspLicense = Join-Path $winFspResourceDir 'License.txt'
        Copy-Item -LiteralPath $winFspLicense -Destination $stagedWinFspLicense -Force
        $stagedDlls += $stagedWinFspLicense
        if (-not $env:LIBCLANG_PATH) {
            $clangDirectory = Join-Path $projectRoot '.local/libclang/libclang-18.1.1.data/platlib/clang/native'
            if (Test-Path -LiteralPath (Join-Path $clangDirectory 'libclang.dll')) {
                $env:LIBCLANG_PATH = $clangDirectory
            }
        }
        Push-Location -LiteralPath $projectRoot
        try {
            & npm.cmd run tauri -- build --bundles nsis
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

    $portableStage = Join-Path $OutputDir "Tele-Drive_${Version}_x64-portable"
    if (Test-Path -LiteralPath $portableStage) { Remove-Item -LiteralPath $portableStage -Recurse -Force }
    New-Item -ItemType Directory -Path $portableStage | Out-Null
    Copy-Item -LiteralPath $desktopExe -Destination (Join-Path $portableStage 'Tele-Drive.exe')
    foreach ($dll in $dllNames) {
        Copy-Item -LiteralPath (Join-Path $TdlibBin $dll) -Destination (Join-Path $portableStage $dll)
    }
    foreach ($dll in $vcDllNames) {
        Copy-Item -LiteralPath (Join-Path $VcRuntimeDir $dll) -Destination (Join-Path $portableStage $dll)
    }
    $portableWinFsp = Join-Path $portableStage 'winfsp'
    New-Item -ItemType Directory -Path $portableWinFsp | Out-Null
    Copy-Item -LiteralPath $WinFspMsi -Destination (Join-Path $portableWinFsp $winFspMsiName)
    Copy-Item -LiteralPath $winFspLicense -Destination (Join-Path $portableWinFsp 'License.txt')
    Copy-Item -LiteralPath (Join-Path $projectRoot 'docs/THIRD-PARTY-NOTICES.md') -Destination (Join-Path $portableStage 'THIRD-PARTY-NOTICES.md')
    Copy-Item -LiteralPath (Join-Path $projectRoot 'LICENSE') -Destination (Join-Path $portableStage 'LICENSE')
    $portableReadme = @"
Tele-Drive $Version portable package (Windows x64)

Run Tele-Drive.exe directly. tdjson.dll, its OpenSSL/zlib siblings and the
Visual C++ runtime DLLs required by TDLib are in this folder; the desktop app
detects tdjson.dll next to the executable.

Data and user files are stored outside this folder in the per-user app data
directory (%APPDATA%\com.teledrive.desktop). Updating or replacing the
portable folder keeps repository data, pending upload staging, sync state and
vault files. Deleting the folder does not delete user data.

Prerequisites:
- Windows 10/11 x64 and Microsoft Edge WebView2 Runtime.
- Drive-letter mounting uses the bundled official WinFsp $winFspVersion installer
  under winfsp\; Tele-Drive prompts for administrator approval and installs it
  on first mount (or from Settings > Drive letter). WinFsp is not required until
  then; you may also install it separately from https://winfsp.dev/.
- WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos
  (https://github.com/winfsp/winfsp), distributed unmodified under GPLv3 with
  the FLOSS exception; see winfsp\License.txt.
- A Telegram api_id/api_hash and the bundled TDLib 1.8.61 runtime are required
  for login.

Verify this package against tele-drive-update.json and release-public-key.json
before use. SHA-256 values are listed in SHA256SUMS.txt.

Tele-Drive is licensed under the GNU General Public License v3.0
(GPL-3.0-only); see LICENSE. Third-party notices are in THIRD-PARTY-NOTICES.md.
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
        '--notes', $Notes,
        '--platform', 'windows-x86_64',
        '--artifact', "installer=$installerOut",
        '--artifact', "portable=$portableZip",
        '--artifact', "cli=$cliOut",
        '--private-key', $SigningKey,
        '--output', $manifestOut
    )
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
        tdlib_version = $probe.telegram.version
        winfsp_version = $winFspVersion
    }
    $summary | ConvertTo-Json -Depth 4
} finally {
    $env:LIBCLANG_PATH = $previousClangPath
    foreach ($dll in $stagedDlls) {
        if (Test-Path -LiteralPath $dll) { Remove-Item -LiteralPath $dll -Force -ErrorAction SilentlyContinue }
    }
}
