; Exo Browser's install engine (NSIS), the same as Exo Cinema's. Exo Browser Setup (crate exo-browser-setup, Exo's
; shared setup window) runs it silently and shows its steps in its own window; if the window cannot start, the engine
; runs on its own with NSIS's plain progress screen. It installs per user, no admin: %LOCALAPPDATA%\ExoBrowser\app,
; staged beside it, checked against the payload's manifest and swapped in whole (the old one put back if that fails),
; registered with Windows as a browser (Default apps offers it; only you make it the default), a Start menu shortcut,
; an optional desktop one, an uninstaller. Your history, sign-ins and settings live beside app\, never inside it, so
; updates never touch them. An install from before (tools\install.ps1, %LOCALAPPDATA%\Programs\Exo Browser) is
; closed, replaced and removed.
;   makensis /DPAYLOAD_DIR=<folder> [/DSETUP_SHELL=ExoSetup.exe] [/DOUTFILE=engine.exe] [/DEXO_TEST_ROOT=<folder>] ExoBrowser.nsi
;   /DPAYLOAD_MANIFEST_READY: the payload already carries its payload-manifest.json (a test that changes a file after
;   it was recorded, to see the engine refuse it); otherwise the build records it (installer\New-PayloadManifest.ps1).
; From Setup's window: /S /NOLAUNCH /DESKTOP=0|1 /STATUSFILE=<file>. /S alone (an update) opens Exo Browser after.
!ifndef PRODUCT_VERSION
  !error "PRODUCT_VERSION required (tools\Build-Setup.ps1 passes the workspace version)"
!endif
!ifndef PAYLOAD_DIR
  !error "PAYLOAD_DIR required"
!endif
!ifndef OUTFILE
  !define OUTFILE "ExoBrowser-Engine.exe"
!endif
!define ICON "${__FILEDIR__}\..\crates\exo-browser\assets\exo-browser.ico"

!ifndef PAYLOAD_MANIFEST_READY
  ; Every file the engine carries, with its size and SHA-256, for the check after it is unpacked.
  !system 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "${__FILEDIR__}\installer\New-PayloadManifest.ps1" -PayloadRoot "${PAYLOAD_DIR}" -Version "${PRODUCT_VERSION}"' = 0
!endif

!define PRODUCT_NAME "Exo Browser"
; Who made it, as all three Exo apps say it in Installed apps: the family publishes, the owner holds the copyright.
!define PRODUCT_PUBLISHER "Exo"
!define PRODUCT_COPYRIGHT "Copyright (c) 2026 Erix (UhhErix)"
!define PRODUCT_WEB "https://getexo.app/browser"
!define PRODUCT_HELP "https://getexo.app/help"
!ifdef EXO_TEST_ROOT
  ; A walk-through build (/DEXO_TEST_ROOT=<folder>): installs under that folder with its own registry entries and
  ; shortcut names, never over the real Exo Browser. It leaves Windows' browser registration (and an install from
  ; before) alone: links you click keep going to the browser you use.
  !define ROOT "${EXO_TEST_ROOT}"
  !define LINK_NAME "Exo Browser (test)"
  !define REG_NAME "ExoBrowserTest"
!else
  !define ROOT "$LOCALAPPDATA\ExoBrowser"
  !define LINK_NAME "Exo Browser"
  !define REG_NAME "ExoBrowser"
  ; Where tools\install.ps1 put it before Setup existed.
  !define OLD_DIR "$LOCALAPPDATA\Programs\Exo Browser"
!endif
!define PRODUCT_DIR_REGKEY "Software\Microsoft\Windows\CurrentVersion\App Paths\${REG_NAME}.exe"
!define PRODUCT_UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${REG_NAME}"

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 64
CRCCheck on
XPStyle on

Name "${PRODUCT_NAME}"
Caption "${PRODUCT_NAME} Setup"
UninstallCaption "Uninstall ${PRODUCT_NAME}"
OutFile "${OUTFILE}"
InstallDir "${ROOT}\app"
ShowInstDetails nevershow
ShowUnInstDetails nevershow
AutoCloseWindow true
BrandingText " "
Icon "${ICON}"
UninstallIcon "${ICON}"

VIProductVersion "${PRODUCT_VERSION}.0"
VIAddVersionKey /LANG=1033 "ProductName" "${PRODUCT_NAME}"
VIAddVersionKey /LANG=1033 "CompanyName" "${PRODUCT_PUBLISHER}"
VIAddVersionKey /LANG=1033 "FileDescription" "${PRODUCT_NAME} install engine"
VIAddVersionKey /LANG=1033 "FileVersion" "${PRODUCT_VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${PRODUCT_VERSION}"
VIAddVersionKey /LANG=1033 "LegalCopyright" "${PRODUCT_COPYRIGHT}"

!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!include "WinMessages.nsh"

Page instfiles
UninstPage instfiles

Var StatusFile  ; /STATUSFILE=: where each step is written for Setup's window
Var DesktopLink ; /DESKTOP=: "" leaves the desktop shortcut as it is, "0" or "1"
Var NoLaunch    ; /NOLAUNCH: opening Exo Browser is left to Setup's window (or to nobody)
Var Tries       ; the old app folder's rename, tried again while its last helpers exit

!macro Status TEXT
  DetailPrint "${TEXT}"
  ${If} $StatusFile != ""
    FileOpen $R4 "$StatusFile" a
    FileSeek $R4 0 END
    FileWrite $R4 "${TEXT}$\r$\n"
    FileClose $R4
  ${EndIf}
!macroend

; Asks Exo Browser (exo-browser.exe) running from this app folder, or from the install before it, to close, and
; waits for it and for exo-agent.exe to exit. A browser that doesn't close (a dialog is open) is never forced: $0 is
; "1" then, "0" once none is left. Copies running from anywhere else are left alone.
!macro CloseApp UN
Function ${UN}CloseApp
  System::Call 'kernel32::GetCurrentProcessId() i .r2'
  InitPluginsDir
  File "/oname=$PLUGINSDIR\Close-ExoBrowser.ps1" "${__FILEDIR__}\installer\Close-ExoBrowser.ps1"
  File "/oname=$PLUGINSDIR\browser-window.cs" "${__FILEDIR__}\browser-window.cs"
!ifdef OLD_DIR
  nsExec::ExecToLog 'powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "$PLUGINSDIR\Close-ExoBrowser.ps1" -AppDirectory "$INSTDIR" -OldDirectory "${OLD_DIR}" -SetupProcessId $2'
!else
  nsExec::ExecToLog 'powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "$PLUGINSDIR\Close-ExoBrowser.ps1" -AppDirectory "$INSTDIR" -SetupProcessId $2'
!endif
  Pop $1
  ${If} $1 == "0"
    StrCpy $0 0
  ${Else}
    StrCpy $0 1
  ${EndIf}
FunctionEnd
!macroend
!insertmacro CloseApp ""
!insertmacro CloseApp "un."

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "${PRODUCT_NAME} requires 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  ; One managed location, so updates always find it; setup never takes another destination.
  StrCpy $INSTDIR "${ROOT}\app"
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/STATUSFILE=" $StatusFile
  IfErrors 0 +2
    StrCpy $StatusFile ""
  ClearErrors
  ${GetOptions} $0 "/DESKTOP=" $1
  IfErrors +2 0
    StrCpy $DesktopLink $1
  ClearErrors
  ${GetOptions} $0 "/NOLAUNCH" $1
  IfErrors +2 0
    StrCpy $NoLaunch 1
  ; On its own screens (no Setup window), a first install gets the desktop shortcut, as Setup's switch defaults to.
  ${IfNot} ${Silent}
  ${AndIf} $DesktopLink == ""
  ${AndIfNot} ${FileExists} "$INSTDIR\exo-browser.exe"
    StrCpy $DesktopLink 1
  ${EndIf}
FunctionEnd

Section "Exo Browser" SecApp
  SectionIn RO
  StrCpy $INSTDIR "${ROOT}\app"
  StrCpy $R8 "${ROOT}"
  StrCpy $R3 "0"
  System::Call 'kernel32::GetCurrentProcessId() i .r0'
  StrCpy $R9 "$R8\app.incoming-$0"
  StrCpy $R5 "$R8\app.previous-$0"

  ; Never take over a folder that isn't Exo Browser's: an exo-browser.exe marks ours, an empty folder is safe.
  ; ("dir\*.*" matches an empty folder too, its "." entry, so an empty one goes first: RMDir removes nothing else.)
  IfFileExists "$INSTDIR\exo-browser.exe" target_ok
  RMDir "$INSTDIR"
  IfFileExists "$INSTDIR\*.*" unmanaged_target target_ok
  unmanaged_target:
    StrCpy $R6 "Exo Browser's app folder holds files from another app. Setup left that folder unchanged."
    Goto install_fail
  target_ok:

  ; Stage the whole app beside the live one, check it, then swap: an update never leaves a half-copied app.
  IfFileExists "$R9\*.*" staging_collision
  IfFileExists "$R5\*.*" backup_collision
  RMDir "$R9"
  RMDir "$R5"
  CreateDirectory "$R9"
  StrCpy $R3 "1"
  SetOutPath "$R9"
  !insertmacro Status "Copying files"
  File /r "${PAYLOAD_DIR}\*.*"
  Goto staging_ready
  staging_collision:
    StrCpy $R6 "Setup couldn't make its own staging folder. Nothing installed was changed."
    Goto install_fail
  backup_collision:
    StrCpy $R6 "Setup found an unexpected rollback folder. Nothing installed was changed."
    Goto install_fail
  staging_ready:
  ; Leave the staged folder (setup's current folder would keep it open) before it is checked and renamed.
  SetOutPath "$TEMP"
  IfFileExists "$R9\exo-browser.exe" payload_host_present
    StrCpy $R6 "This copy of Setup is incomplete (exo-browser.exe is missing). Download it again."
    Goto install_fail
  payload_host_present:
  IfFileExists "$R9\exo-agent.exe" payload_present
    StrCpy $R6 "This copy of Setup is incomplete (exo-agent.exe is missing). Download it again."
    Goto install_fail
  payload_present:
  ; Every file as it was built: its size and SHA-256 against the manifest, nothing missing, nothing extra.
  !insertmacro Status "Checking files"
  InitPluginsDir
  File "/oname=$PLUGINSDIR\Verify-Payload.ps1" "${__FILEDIR__}\installer\Verify-Payload.ps1"
  nsExec::ExecToLog 'powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "$PLUGINSDIR\Verify-Payload.ps1" -PayloadRoot "$R9"'
  Pop $0
  ${If} $0 != "0"
    StrCpy $R6 "This copy of Setup is damaged: its files didn't match. Download it again. Nothing installed was changed."
    Goto install_fail
  ${EndIf}

  !insertmacro Status "Closing Exo Browser"
  Call CloseApp
  ${If} $0 != "0"
    StrCpy $R6 "Exo Browser is still open (a dialog or an agent may be waiting). Close it, then try again. Nothing installed was changed."
    Goto install_fail
  ${EndIf}
  !insertmacro Status "Installing"
  StrCpy $R7 "0"
  IfFileExists "$INSTDIR\exo-browser.exe" 0 no_old
    ; Child processes (WebView2) can hold handles for a moment after Exo Browser closes, and Windows won't rename a folder
    ; in use: try again for up to 20 s before calling it busy.
    StrCpy $Tries 0
    rename_old:
    ClearErrors
    Rename "$INSTDIR" "$R5"
    IfErrors 0 renamed_old
      IntOp $Tries $Tries + 1
      IntCmp $Tries 40 swap_prepare_fail
      Sleep 500
      Goto rename_old
    renamed_old:
    StrCpy $R7 "1"
  no_old:
  CreateDirectory "$R8"
  ClearErrors
  Rename "$R9" "$INSTDIR"
  IfErrors swap_commit_fail
  StrCpy $R3 "0"
  IfFileExists "$INSTDIR\exo-browser.exe" swap_host_ok swap_verify_fail
  swap_host_ok:
  IfFileExists "$INSTDIR\exo-agent.exe" swap_ok swap_verify_fail

  swap_prepare_fail:
    StrCpy $R6 "Exo Browser's folder is in use. Close anything opened from it (or restart Windows), then try again. Nothing installed was changed."
    Goto install_fail
  swap_commit_fail:
    ${If} $R7 == "1"
      ; Rename is same-volume and whole: remove only an empty failed target, never a tree setup didn't put there.
      RMDir "$INSTDIR"
      ClearErrors
      Rename "$R5" "$INSTDIR"
      IfErrors rollback_fail
    ${EndIf}
    StrCpy $R6 "The new version couldn't be installed. The one you had was put back."
    Goto install_fail
  swap_verify_fail:
    RMDir /r "$INSTDIR"
    ${If} $R7 == "1"
      ClearErrors
      Rename "$R5" "$INSTDIR"
      IfErrors rollback_fail
    ${EndIf}
    StrCpy $R6 "The new version failed its check. The one you had was put back."
    Goto install_fail
  rollback_fail:
    StrCpy $R6 "Setup couldn't put the previous version back by itself. It is kept in $R5."
    Goto install_fail

  install_fail:
    ${If} $R3 == "1"
      RMDir /r "$R9"
    ${EndIf}
    CreateDirectory "$R8"
    FileOpen $R4 "$R8\update-error.log" w
    FileWrite $R4 "$R6$\r$\n"
    FileClose $R4
    IfSilent silent_fail
      MessageBox MB_OK|MB_ICONSTOP "$R6"
      Goto fail_done
    silent_fail:
    ; An update closed Exo Browser for this: put the version that is still there back on screen.
    StrCmp $NoLaunch 1 fail_done
    IfFileExists "$INSTDIR\exo-browser.exe" 0 fail_done
      Exec '"$INSTDIR\exo-browser.exe"'
    fail_done:
    SetErrorLevel 1
    Abort

  swap_ok:
  Delete "$R8\update-error.log"
  ${If} $R7 == "1"
    RMDir /r "$R5"
  ${EndIf}

  !insertmacro Status "Finishing"
!ifdef OLD_DIR
  ; Windows' browser entry (Default apps, the http and https handlers) now points here; a default you chose stays.
  ExecWait '"$INSTDIR\exo-browser.exe" --register' $0
  ; The install from before: its two files, its uninstall scripts, its folder when that is empty. Its browsing data
  ; was always here, beside app\.
  ${If} ${FileExists} "${OLD_DIR}\exo-browser.exe"
    Delete "${OLD_DIR}\exo-browser.exe"
    Delete "${OLD_DIR}\exo-agent.exe"
    RMDir /r "${OLD_DIR}\Uninstall"
    RMDir "${OLD_DIR}"
  ${EndIf}
!endif
  ; Shortcuts start in the app folder, not setup's.
  SetOutPath "$INSTDIR"
  CreateDirectory "$SMPROGRAMS"
  CreateShortCut "$SMPROGRAMS\${LINK_NAME}.lnk" "$INSTDIR\exo-browser.exe" "" "$INSTDIR\exo-browser.exe" 0
  ${If} $DesktopLink == "1"
    CreateShortCut "$DESKTOP\${LINK_NAME}.lnk" "$INSTDIR\exo-browser.exe" "" "$INSTDIR\exo-browser.exe" 0
  ${ElseIf} $DesktopLink == "0"
    Delete "$DESKTOP\${LINK_NAME}.lnk"
  ${EndIf}
  ; Setup's current folder would hold the app folder open (a later update or uninstall would find it in use).
  SetOutPath "$TEMP"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "${PRODUCT_DIR_REGKEY}" "" "$INSTDIR\exo-browser.exe"
  WriteRegStr HKCU "${PRODUCT_DIR_REGKEY}" "Path" "$INSTDIR"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "DisplayName" "${LINK_NAME}"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "DisplayIcon" "$INSTDIR\exo-browser.exe"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "DisplayVersion" "${PRODUCT_VERSION}"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "Publisher" "${PRODUCT_PUBLISHER}"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "URLInfoAbout" "${PRODUCT_WEB}"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "URLUpdateInfo" "${PRODUCT_WEB}"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "HelpLink" "${PRODUCT_HELP}"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegDWORD HKCU "${PRODUCT_UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${PRODUCT_UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${PRODUCT_UNINST_KEY}" "EstimatedSize" "$0"
!ifdef SETUP_SHELL
  ; Setup's window stays with the app as its uninstaller, so removing Exo Browser looks like Exo too.
  File "/oname=$INSTDIR\ExoSetup.exe" "${SETUP_SHELL}"
  WriteRegStr HKCU "${PRODUCT_UNINST_KEY}" "UninstallString" '"$INSTDIR\ExoSetup.exe" --uninstall'
!endif
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'

  ; What earlier runs left behind: unfinished staging and rollback folders, and Setups an update downloaded (the one
  ; running now is in use and stays).
  !insertmacro Status "Cleaning up"
  FindFirst $0 $1 "$R8\app.incoming-*"
  ${DoWhile} $1 != ""
    RMDir /r "$R8\$1"
    FindNext $0 $1
  ${Loop}
  FindClose $0
  FindFirst $0 $1 "$R8\app.previous-*"
  ${DoWhile} $1 != ""
    RMDir /r "$R8\$1"
    FindNext $0 $1
  ${Loop}
  FindClose $0
  Delete "$R8\updates\ExoBrowser-Setup-*"

  ; Setup's window opens it itself; on the engine's own screens or /S (an update), Exo Browser opens now.
  StrCmp $NoLaunch 1 +2
    Exec '"$INSTDIR\exo-browser.exe"'
SectionEnd

Function un.onInit
  SetRegView 64
  StrCpy $INSTDIR "${ROOT}\app"
FunctionEnd

; Removes the app, its browser registration, its shortcuts and its keys. Your history, sign-ins and settings beside
; app\ stay (Setup's window can remove them too, when you ask it to).
Section "Uninstall"
  SetAutoClose true
  Call un.CloseApp
  ${If} $0 != "0"
    MessageBox MB_OK|MB_ICONSTOP "Exo Browser is still open. Close it and try again." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
!ifdef OLD_DIR
  ; Default apps stops offering it; Windows sends links to another browser.
  IfFileExists "$INSTDIR\exo-browser.exe" 0 +2
    ExecWait '"$INSTDIR\exo-browser.exe" --unregister' $1
!endif
  Delete "$SMPROGRAMS\${LINK_NAME}.lnk"
  Delete "$DESKTOP\${LINK_NAME}.lnk"
  ; Only ever the app folder itself, and only when it is Exo Browser's.
  IfFileExists "$INSTDIR\exo-browser.exe" 0 +2
    RMDir /r "$INSTDIR"
  DeleteRegKey HKCU "${PRODUCT_UNINST_KEY}"
  DeleteRegKey HKCU "${PRODUCT_DIR_REGKEY}"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd
