!macro NSIS_HOOK_PREINSTALL
  ${If} $UpdateMode <> 1
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${EndIf}

  ; Leave the installed program intact until the replacement is on disk.
  ClearErrors
  File "/oname=${MAINBINARYNAME}.exe.new" "${MAINBINARYSRCPATH}"
  IfErrors replace_failed

  ; A virus scanner may still read the new file, and a further start may still be exiting.
  StrCpy $1 100
  ${Do}
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\${MAINBINARYNAME}.exe.new", i 0x40000000, i 7, p 0, i 3, i 0, p 0) p .r0'
    ${If} $0 <> -1
      System::Call 'kernel32::FlushFileBuffers(p r0) i .r2'
      System::Call 'kernel32::CloseHandle(p r0)'
      ${If} $2 <> 0
        ; Replace existing and write through.
        System::Call 'kernel32::MoveFileExW(w "$INSTDIR\${MAINBINARYNAME}.exe.new", w "$INSTDIR\${MAINBINARYNAME}.exe", i 0x9) i .r0'
        ${If} $0 <> 0
          Goto replaced
        ${EndIf}
      ${EndIf}
    ${EndIf}
    ${If} $1 = 0
      Goto replace_failed
    ${EndIf}
    Sleep 100
    IntOp $1 $1 - 1
  ${Loop}

  replace_failed:
    Delete "$INSTDIR\${MAINBINARYNAME}.exe.new"
    Abort "tavluk.exe を置き換えられないため、中止しました。使用中のプログラムと空き容量を確認し、この画面を閉じてから Tavluk を起動し直してください。"
  replaced:
  ; The template's next File must not open tavluk.exe again. Nor may it write a file that is installed later: a virus
  ; scanner would still read it then. So it writes an empty file, which goes with the temporary folder.
  InitPluginsDir
  !tempfile EMPTY
  !define /redef MAINBINARYSRCPATH '/oname=$PLUGINSDIR\unused" "${EMPTY}'
  ; A virus scanner reads the new tavluk.exe at once. The template's check that follows would take it for a
  ; running Tavluk that cannot be ended, and abort. RmGetList never returns -1, so that check finds nothing.
  !if "${ERROR_MORE_DATA}" != "234"
    !error "CheckIfAppIsRunning no longer compares with ERROR_MORE_DATA = 234"
  !endif
  !define /redef ERROR_MORE_DATA -1
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !delfile "${EMPTY}"
  !define /redef ERROR_MORE_DATA 234
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; The uninstaller still needs its check.
  !if "${ERROR_MORE_DATA}" != "234"
    !error "NSIS_HOOK_POSTINSTALL did not run before the uninstaller"
  !endif
!macroend
