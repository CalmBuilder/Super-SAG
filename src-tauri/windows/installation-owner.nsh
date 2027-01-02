; Tauri includes hooks before declaring its product constants. Only macros
; expanded in the install section may refer to the generated defines.
!define SAG_WIKI_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\SAG Wiki"
!define SAG_WIKI_LOCATION "Software\sag\SAG Wiki"
Var SagRetireWiki

LangString SagDirConflict 1033 "Cannot verify this installation folder. Choose an empty folder or the current Super-SAG folder."
LangString SagDirConflict 2052 "无法确认此目录属于 Super-SAG。请选择空目录或当前 Super-SAG 的安装目录。"
LangString SagDirConflict 1028 "無法確認此目錄屬於 Super-SAG。請選擇空目錄或目前 Super-SAG 的安裝目錄。"
LangString SagVerifyFailed 1033 "Could not verify the Super-SAG installation or its uninstall entry. Check the installation before uninstalling."
LangString SagVerifyFailed 2052 "无法核对 Super-SAG 安装文件或卸载入口。请先检查安装情况，暂勿卸载。"
LangString SagVerifyFailed 1028 "無法核對 Super-SAG 安裝檔案或解除安裝項目。請先檢查安裝情況，暫勿解除安裝。"

; Read the VERSIONINFO embedded by tauri-winres, without starting a file
; from the selected directory. Input: path on stack. Output: $6, $7, $8.
!macro SAG_VERSION_FIELD field output
  System::Call 'version::VerQueryValueW(p r2, w "\StringFileInfo\000004b0\${field}", *p .r4, *i .r5) i .r3'
  ${If} $3 <> 0
    System::Call 'kernel32::lstrcpynW(w .r${output}, p r4, i ${NSIS_MAX_STRLEN})'
  ${EndIf}
!macroend

Function SagReadProduct
  Pop $0
  StrCpy $6 ""
  StrCpy $7 ""
  StrCpy $8 ""
  System::Call 'version::GetFileVersionInfoSizeW(w r0, p 0) i .r1'
  ${If} $1 > 0
    System::Alloc $1
    Pop $2
    ${If} $2 P<> 0
      System::Call 'version::GetFileVersionInfoW(w r0, i 0, i r1, p r2) i .r3'
      ${If} $3 <> 0
        !insertmacro SAG_VERSION_FIELD ProductName 6
        !insertmacro SAG_VERSION_FIELD CompanyName 7
        !insertmacro SAG_VERSION_FIELD ProductVersion 8
      ${EndIf}
      System::Free $2
    ${EndIf}
  ${EndIf}
FunctionEnd

; Both registry values must agree. Never parse or execute an uninstall command.
!macro SAG_MATCH_OWNER key name publisher target
  ReadRegStr $0 HKCU "${key}" "DisplayName"
  ReadRegStr $1 HKCU "${key}" "Publisher"
  ReadRegStr $2 HKCU "${key}" "InstallLocation"
  ReadRegStr $3 HKCU "${key}" "UninstallString"
  ReadRegStr $4 HKCU "${key}" "MainBinaryName"
  ${If} $0 != "${name}"
  ${OrIf} $1 != "${publisher}"
  ${OrIf} $2 != '"$INSTDIR"'
  ${OrIf} $3 != '"$INSTDIR\uninstall.exe"'
    Goto ${target}
  ${EndIf}
!macroend

; Return 0 for an unrelated install, 1 for a matching entry, 2 for a
; partial/conflicting match. Only current-user NSIS records are repairable.
Function SagWikiState
  StrCpy $9 0
  ReadRegStr $0 HKCU "${SAG_WIKI_KEY}" "InstallLocation"
  ReadRegStr $1 HKCU "${SAG_WIKI_KEY}" "UninstallString"
  ${If} $0 == '"$INSTDIR"'
  ${OrIf} $0 == "$INSTDIR"
  ${OrIf} $1 == '"$INSTDIR\uninstall.exe"'
  ${OrIf} $1 == "$INSTDIR\uninstall.exe"
    StrCpy $9 2
    !insertmacro SAG_MATCH_OWNER "${SAG_WIKI_KEY}" "SAG Wiki" "sag" done
    ${If} $4 == "sag-desktop.exe"
      StrCpy $9 1
    ${EndIf}
  ${EndIf}
  done:
FunctionEnd

!macro SAG_REQUIRE_OWNER
  ; This per-user package must never take over a system-wide install.
  ReadRegStr $0 HKLM "${SAG_WIKI_KEY}" "InstallLocation"
  ReadRegStr $1 HKLM "${SAG_WIKI_KEY}" "UninstallString"
  ReadRegStr $2 HKLM "${UNINSTKEY}" "InstallLocation"
  ${If} $0 == '"$INSTDIR"'
  ${OrIf} $0 == "$INSTDIR"
  ${OrIf} $1 == '"$INSTDIR\uninstall.exe"'
  ${OrIf} $2 == '"$INSTDIR"'
  ${OrIf} $2 == "$INSTDIR"
    Goto sag_conflict
  ${EndIf}
  Call SagWikiState
  StrCpy $SagRetireWiki $9
  ${If} $9 == 2
    Goto sag_conflict
  ${EndIf}
  ; Tauri uses MainBinaryName to remove a superseded binary. Accept only
  ; our two known names and require the old executable to belong to us.
  ReadRegStr $4 HKCU "${UNINSTKEY}" "MainBinaryName"
  ${If} $4 != ""
  ${AndIf} $4 != "sag-desktop.exe"
  ${AndIf} $4 != "${MAINBINARYNAME}.exe"
    Goto sag_conflict
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\sag-desktop.exe"
  ${OrIf} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
  ${OrIf} ${FileExists} "$INSTDIR\uninstall.exe"
  ${OrIf} ${FileExists} "$INSTDIR\bin\sag.exe"
  ${OrIf} $SagRetireWiki == 1
    !insertmacro SAG_MATCH_OWNER "${UNINSTKEY}" "${PRODUCTNAME}" "${MANUFACTURER}" sag_conflict
    ${If} $4 == ""
      Goto sag_conflict
    ${EndIf}
    ${If} $4 == "sag-desktop.exe"
      IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" sag_conflict
    ${Else}
      IfFileExists "$INSTDIR\sag-desktop.exe" sag_conflict
    ${EndIf}
    Push "$INSTDIR\$4"
    Call SagReadProduct
    ReadRegStr $0 HKCU "${UNINSTKEY}" "DisplayVersion"
    ${If} $6 != "${PRODUCTNAME}"
    ${OrIf} $7 != "${MANUFACTURER}"
    ${OrIf} $8 != $0
      Goto sag_conflict
    ${EndIf}
    ${If} ${FileExists} "$INSTDIR\sag-desktop.exe"
      !insertmacro CheckIfAppIsRunning "$INSTDIR\sag-desktop.exe" "${PRODUCTNAME}"
    ${EndIf}
  ${Else}
    ; No recognized installation. Reject occupied folders before touching
    ; any application files, including resources with shared filenames.
    FindFirst $0 $1 "$INSTDIR\*"
    ${DoWhile} $1 != ""
      ${If} $1 != "."
      ${AndIf} $1 != ".."
        FindClose $0
        Goto sag_conflict
      ${EndIf}
      FindNext $0 $1
    ${Loop}
    FindClose $0
    ClearErrors
  ${EndIf}
  Goto sag_ready
  sag_conflict:
    MessageBox MB_ICONSTOP|MB_OK "$(SagDirConflict)" /SD IDOK
    SetErrorLevel 2
    Abort
  sag_ready:
!macroend

!macro SAG_FORGET_OLD_SHORTCUT link
  !insertmacro IsShortcutTarget "${link}" "$INSTDIR\sag-desktop.exe"
  Pop $0
  ${If} $0 == 1
    Delete "${link}"
  ${EndIf}
!macroend

!macro SAG_VERIFY_UPGRADE
  Push "$INSTDIR\${MAINBINARYNAME}.exe"
  Call SagReadProduct
  ${If} $6 != "${PRODUCTNAME}"
  ${OrIf} $7 != "${MANUFACTURER}"
  ${OrIf} $8 != "${VERSION}"
  ${OrIfNot} ${FileExists} "$INSTDIR\uninstall.exe"
  ${OrIfNot} ${FileExists} "$INSTDIR\bin\sag.exe"
  ${OrIf} ${FileExists} "$INSTDIR\sag-desktop.exe"
    Goto sag_failed
  ${EndIf}
  !insertmacro SAG_MATCH_OWNER "${UNINSTKEY}" "${PRODUCTNAME}" "${MANUFACTURER}" sag_failed
  ReadRegStr $0 HKCU "${UNINSTKEY}" "DisplayVersion"
  ${If} $4 != "${MAINBINARYNAME}.exe"
  ${OrIf} $0 != "${VERSION}"
    Goto sag_failed
  ${EndIf}
  ${If} $SagRetireWiki == 1
    Call SagWikiState
    ${If} $9 != 1
      Goto sag_failed
    ${EndIf}
    ClearErrors
    DeleteRegKey HKCU "${SAG_WIKI_KEY}"
    IfErrors sag_failed
    ReadRegStr $0 HKCU "${SAG_WIKI_LOCATION}" ""
    ${If} $0 == "$INSTDIR"
      DeleteRegValue HKCU "${SAG_WIKI_LOCATION}" ""
      DeleteRegValue HKCU "${SAG_WIKI_LOCATION}" "Installer Language"
      DeleteRegKey /ifempty HKCU "${SAG_WIKI_LOCATION}"
    ${EndIf}
    !insertmacro SAG_FORGET_OLD_SHORTCUT "$DESKTOP\SAG Wiki.lnk"
    !insertmacro SAG_FORGET_OLD_SHORTCUT "$SMPROGRAMS\SAG Wiki.lnk"
  ${EndIf}
  Goto sag_verified
  sag_failed:
    MessageBox MB_ICONSTOP|MB_OK "$(SagVerifyFailed)" /SD IDOK
    SetErrorLevel 3
    Abort
  sag_verified:
!macroend
