# Windows Release Signing Policy

Tele-Drive currently publishes source snapshots and may publish Windows installer
and portable packages without a trusted Authenticode signature. A certificate is
not required to build, package or test the application.

## Current release status

The current Windows packages are **unsigned**. Windows may display an unknown
publisher warning or a SmartScreen warning when a user downloads or runs them.
This is expected for the current Beta distribution. It does not by itself prove
that a file is unsafe; users should download from the official GitHub Releases
page and verify the file against `SHA256SUMS.txt` before running it.

Local self-signed builds are for single-machine testing only. Do not install a
test certificate as a trusted root certificate. Current source releases do not
claim trusted Windows publisher status.

## Release verification

For every published package:

1. Download the artifact and `SHA256SUMS.txt` from the same GitHub Release.
2. Verify the SHA-256 digest before opening the installer or executable.
3. Check `THIRD-PARTY-NOTICES.md` and `LICENSE` included with the package.
4. Use isolated test data and keep an independent backup of important files.

PowerShell digest example:

```powershell
Get-FileHash .\Tele-Drive_<version>_x64-setup.exe -Algorithm SHA256
```

The Ed25519-signed `tele-drive-update.json` manifest is a separate integrity
mechanism. It verifies release artifact hashes and does not provide Authenticode
publisher identity.

## Package scope

The following files may be present in a future Windows package and are covered
by the SHA-256 manifest:

- the desktop executable and portable executable
- the CLI executable
- the NSIS installer and uninstaller
- the pinned TDLib, OpenSSL and zlib runtime DLLs, which remain under their own
  upstream licenses and signing status

The complete license and attribution information is in
`THIRD-PARTY-NOTICES.md`. The optional WinFsp driver is not bundled and must be
installed separately from <https://winfsp.dev/>.

## Future trusted signing

Trusted Authenticode signing may be added later if the project needs enterprise
deployment or a verified publisher identity. If that happens, the release notes,
this policy and the package verification instructions will be updated before
signed binaries are advertised as trusted. The signing certificate private key
must never be committed to the repository.

## Security reports

If a published artifact has a digest mismatch, an unexpected signature, or a
suspicious release change, report it privately using
[SECURITY.md](../SECURITY.md). Do not include API credentials, session files,
keys, passphrases or other sensitive material in a report.