Bundled TDLib 1.8.61 runtime for Tele-Drive.

scripts/package-release.ps1 stages tdjson.dll, legacy.dll and the OpenSSL/zlib DLLs
in this directory before release builds. Microsoft Visual C++ runtime DLLs are
not bundled.
The NSIS installer bundles them under tdlib/. Binaries are ignored by Git and
removed from the source tree after packaging; this notice remains so the
resource directory always exists for development builds.
