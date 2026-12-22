!macro NSIS_HOOK_PREINSTALL
  StrCpy $R0 $INSTDIR
  Call NormalizeTeleDriveInstallDir
  StrCpy $INSTDIR $R0
  SetOverwrite on
!macroend

!macro NSIS_HOOK_POSTINSTALL
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; The template removes individual packaged resources and empty directories.
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" ""
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" "Installer Language"
    DeleteRegKey /ifempty HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "TeleDriveDesktop"
  ${EndIf}
!macroend
