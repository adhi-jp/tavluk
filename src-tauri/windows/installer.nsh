; File write errors must abort before Tauri records the installed version.
AllowSkipFiles off

Var TavlukAutomaticUpdate

; The hook is included before Tauri loads the English and Japanese language files.
!define TAVLUK_LANG_ENGLISH 1033
!define TAVLUK_LANG_JAPANESE 1041
LangString tavlukReplaceFailed ${TAVLUK_LANG_ENGLISH} "Setup could not replace tavluk.exe. Close programs using it and check your free disk space. Close this window, then start Tavluk again."
LangString tavlukReplaceFailed ${TAVLUK_LANG_JAPANESE} "tavluk.exe を置き換えられないため、中止しました。使用中のプログラムと空き容量を確認し、この画面を閉じてから Tavluk を起動し直してください。"
LangString tavlukUpdateFailed ${TAVLUK_LANG_ENGLISH} "Tavluk could not finish updating. Close programs using Tavluk files and check your free disk space. Close this message, then open this installer manually:$\r$\n$\r$\n$EXEPATH"
LangString tavlukUpdateFailed ${TAVLUK_LANG_JAPANESE} "Tavluk を更新できませんでした。Tavluk のファイルを使用中のプログラムを閉じ、空き容量を確認してください。このメッセージを閉じてから、次のインストーラーを手動で開いてください。$\r$\n$\r$\n$EXEPATH"

!macro TavlukUseWindowsLanguage
  System::Call 'kernel32::GetUserDefaultUILanguage() i .r0'
  IntOp $0 $0 & 0x3ff
  StrCpy $LANGUAGE ${TAVLUK_LANG_ENGLISH}
  ${If} $0 = 17 ; Japanese primary language
    StrCpy $LANGUAGE ${TAVLUK_LANG_JAPANESE}
  ${EndIf}
!macroend

!macro TavlukShowLanguageSelector
  LangDLL::LangDialog "Installer language / 言語" "Select a language. / 言語を選択してください。" A ${MUI_LANGDLL_LANGUAGES} ""
  Pop $LANGUAGE
  ${If} $LANGUAGE == "cancel"
    Abort
  ${EndIf}
!macroend

; Tauri expands this in .onInit after parsing its flags, and MUI_UNGETLANGUAGE
; also expands it in un.onInit when no language was saved.
!macroundef MUI_LANGDLL_DISPLAY
!macro MUI_LANGDLL_DISPLAY
  !insertmacro TavlukUseWindowsLanguage
  !ifdef __UNINSTALL__
    ${IfNot} ${Silent}
      ${un.GetParameters} $0
      ${GetOptions} $0 "/P" $1
      ${If} ${Errors}
        !insertmacro TavlukShowLanguageSelector
      ${EndIf}
    ${EndIf}
  !else if "${__FUNCTION__}" == ".onInit"
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode = 1
    ${AndIf} $UpdateMode = 1
      ${GetOptions} $InstallerArgs "/R" $0
      ${IfNot} ${Errors}
        StrCpy $TavlukAutomaticUpdate 1
        SetSilent silent
      ${EndIf}
    ${EndIf}

    ${If} $TavlukAutomaticUpdate != 1
      !insertmacro MUI_LANGDLL_VARIABLES
      ReadRegStr $mui.LangDLL.RegistryLanguage "${MUI_LANGDLL_REGISTRY_ROOT}" "${MUI_LANGDLL_REGISTRY_KEY}" "${MUI_LANGDLL_REGISTRY_VALUENAME}"
      ${If} $mui.LangDLL.RegistryLanguage == ${LANG_ENGLISH}
      ${OrIf} $mui.LangDLL.RegistryLanguage == ${LANG_JAPANESE}
        StrCpy $LANGUAGE $mui.LangDLL.RegistryLanguage
      ${EndIf}
      ${IfNot} ${Silent}
      ${AndIf} $PassiveMode != 1
        !insertmacro TavlukShowLanguageSelector
      ${EndIf}
    ${EndIf}
  !else
    !error "MUI_LANGDLL_DISPLAY is expected in .onInit or un.onInit"
  !endif
!macroend

Function .onInstFailed
  ${If} $TavlukAutomaticUpdate = 1
    ; Explicitly show this message even though the update itself is silent.
    MessageBox MB_OK|MB_ICONSTOP|MB_SETFOREGROUND "$(tavlukUpdateFailed)"
  ${EndIf}
FunctionEnd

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
    Abort "$(tavlukReplaceFailed)"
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
