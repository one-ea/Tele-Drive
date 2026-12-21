Bundled TDLib 1.8.61 runtime for Tele-Drive.

scripts/package-release.ps1 stages tdjson.dll, legacy.dll, the OpenSSL/zlib
DLLs and the Visual C++ runtime DLLs in this directory before release builds.
The NSIS installer bundles them under tdlib/. Binaries are ignored by Git and
removed from the source tree after packaging; this notice remains so the
resource directory always exists for development builds.
