Bundled official WinFsp 2.2.26323 installer for Tele-Drive.

scripts/package-release.ps1 stages the unmodified winfsp-2.2.26323.msi and its
License.txt in this directory before release builds. The NSIS installer and the
portable package bundle them under winfsp/. The desktop app prompts for
administrator approval and runs the bundled MSI when mounting a drive letter on
a machine without WinFsp. Binaries and the upstream license text are ignored by
Git and removed from the source tree after packaging; this notice remains so
the resource directory always exists for development builds.
