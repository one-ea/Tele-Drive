!macro NSIS_HOOK_PREINSTALL
  StrCpy $R0 $INSTDIR
  Call NormalizeTeleDriveInstallDir
  StrCpy $INSTDIR $R0
  SetOverwrite on
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; The Microsoft Visual C++ runtime is installed separately, not bundled.
  ; Remind interactive users only when one of the TDLib runtime DLLs is missing.
  IfFileExists "$WINDIR\System32\msvcp140.dll" 0 vc_runtime_missing
  IfFileExists "$WINDIR\System32\vcruntime140.dll" 0 vc_runtime_missing
  IfFileExists "$WINDIR\System32\vcruntime140_1.dll" 0 vc_runtime_missing
  Goto vc_runtime_check_done
vc_runtime_missing:
  IfSilent vc_runtime_check_done
  ${If} $PassiveMode = 1
    Goto vc_runtime_check_done
  ${EndIf}
  MessageBox MB_OK|MB_ICONINFORMATION "$(vcRuntimeRequirement)"
vc_runtime_check_done:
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
