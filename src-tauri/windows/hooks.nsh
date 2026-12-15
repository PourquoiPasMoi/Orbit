!macro NSIS_HOOK_PREUNINSTALL
  StrCmp $UpdateMode 1 orbit_keep
  ExecWait '"$INSTDIR\orbit.exe" --restore-integration'
  orbit_keep:
!macroend
