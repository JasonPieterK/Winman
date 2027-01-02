; Conn's installer. One flat, borderless window drawn to match the app.
; Installs for all users into Program Files, as administrator, to the same
; place and the same registry entries the app's own Install button uses.
;
;   makensis -DVERSION=0.2.0 -DAPP=<folder with conn.exe> packaging/conn.nsi
;
; /S installs or removes without a window.
; /S /UPDATE is Conn's own update: it waits for Conn to end and starts it again.

; Only so that the window can be checked under Wine on a build machine.
!ifdef TARGET
  Target ${TARGET}
!else
  Unicode true
!endif
ManifestDPIAware true
SetCompressor /SOLID lzma

!include "LogicLib.nsh"
!include "WinMessages.nsh"
!include "nsDialogs.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef APP
  !define APP "..\app"
!endif
!ifndef OUT
  !define OUT "conn-setup.exe"
!endif

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Conn"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define BG 0x15100d
!define TEXT 0xfbf5ef
!define MUTED 0xb8a797
; The window at 96 dots per inch.
!define WIDTH 560
!define HEIGHT 420

Name "Conn"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\Conn"
RequestExecutionLevel admin
Icon "..\crates\conn-app\assets\conn.ico"
UninstallIcon "..\crates\conn-app\assets\conn.ico"
BrandingText " "
ShowInstDetails nevershow
ShowUninstDetails nevershow
AutoCloseWindow true

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Conn"
VIAddVersionKey "FileDescription" "Conn setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT licence"

Var Dpi
Var Dialog
Var TitleFont
Var BodyFont
Var SmallFont
Var AtSignIn
Var WantDesktop
Var SwitchSignIn
Var SwitchDesktop
Var SwitchData
Var DeleteData
Var Image
Var Updating
Var Motion
Var Msg
Var Dc
Var Pen
Var Btn
Var BtnUp
Var BtnDown
Var BtnState
Var BtnHold

; A length in the window, grown with the screen's scaling.
!macro Scale VAR VALUE
  IntOp ${VAR} ${VALUE} * $Dpi
  IntOp ${VAR} ${VAR} / 96
!macroend

!macro Common UN
Function ${UN}Setup
  System::Call "user32::GetDpiForSystem() i .r0"
  StrCpy $Dpi $0
  ${If} $Dpi < 96
    StrCpy $Dpi 96
  ${EndIf}
  InitPluginsDir
  SetOutPath $PLUGINSDIR
  File "art\*.bmp"
  File "..\crates\conn-app\assets\fonts\Figtree-Regular.ttf"
  File "..\crates\conn-app\assets\fonts\Figtree-SemiBold.ttf"
  System::Call 'gdi32::AddFontResourceW(w "$PLUGINSDIR\Figtree-Regular.ttf")'
  System::Call 'gdi32::AddFontResourceW(w "$PLUGINSDIR\Figtree-SemiBold.ttf")'
  CreateFont $TitleFont "Figtree SemiBold" 22 600
  CreateFont $BodyFont "Figtree" 11 400
  CreateFont $SmallFont "Figtree" 9 400
FunctionEnd

; No title bar, rounded corners, centred, and the stock controls hidden.
Function ${UN}Window
  !insertmacro Scale $R0 ${WIDTH}
  !insertmacro Scale $R1 ${HEIGHT}
  System::Call "user32::SetWindowLong(p $HWNDPARENT, i -16, i 0x80000000)"
  System::Call "user32::GetSystemMetrics(i 0) i .r0"
  System::Call "user32::GetSystemMetrics(i 1) i .r1"
  IntOp $0 $0 - $R0
  IntOp $0 $0 / 2
  IntOp $1 $1 - $R1
  IntOp $1 $1 / 2
  System::Call "user32::SetWindowPos(p $HWNDPARENT, p 0, i r0, i r1, i $R0, i $R1, i 0x24)"
  System::Call "*(i 2) p .r2"
  System::Call "dwmapi::DwmSetWindowAttribute(p $HWNDPARENT, i 33, p r2, i 4)"
  System::Free $2
  SetCtlColors $HWNDPARENT "" ${BG}
  ${ForEach} $2 1 3 + 1
    GetDlgItem $3 $HWNDPARENT $2
    ShowWindow $3 ${SW_HIDE}
  ${Next}
  GetDlgItem $3 $HWNDPARENT 1028
  ShowWindow $3 ${SW_HIDE}
  GetDlgItem $3 $HWNDPARENT 1256
  ShowWindow $3 ${SW_HIDE}
  GetDlgItem $3 $HWNDPARENT 1034
  ShowWindow $3 ${SW_HIDE}
  GetDlgItem $3 $HWNDPARENT 1035
  ShowWindow $3 ${SW_HIDE}
  GetDlgItem $3 $HWNDPARENT 1036
  ShowWindow $3 ${SW_HIDE}
  GetDlgItem $3 $HWNDPARENT 1037
  ShowWindow $3 ${SW_HIDE}
  GetDlgItem $3 $HWNDPARENT 1038
  ShowWindow $3 ${SW_HIDE}
  GetDlgItem $3 $HWNDPARENT 1039
  ShowWindow $3 ${SW_HIDE}
  GetDlgItem $3 $HWNDPARENT 1045
  ShowWindow $3 ${SW_HIDE}
  ; The page area fills the window.
  GetDlgItem $3 $HWNDPARENT 1018
  System::Call "user32::SetWindowPos(p r3, p 0, i 0, i 0, i $R0, i $R1, i 0x4)"
FunctionEnd

; The progress page: a flat bar in the accent colour and one line of words.
Function ${UN}Progress
  !insertmacro Scale $R0 ${WIDTH}
  !insertmacro Scale $R1 ${HEIGHT}
  FindWindow $0 "#32770" "" $HWNDPARENT
  System::Call "user32::SetWindowPos(p r0, p 0, i 0, i 0, i $R0, i $R1, i 0x4)"
  SetCtlColors $0 ${TEXT} ${BG}
  !insertmacro Scale $1 80
  !insertmacro Scale $2 190
  !insertmacro Scale $3 400
  !insertmacro Scale $4 24
  GetDlgItem $5 $0 1006
  System::Call "user32::SetWindowPos(p r5, p 0, i r1, i r2, i r3, i r4, i 0x4)"
  SetCtlColors $5 ${MUTED} ${BG}
  SendMessage $5 ${WM_SETFONT} $BodyFont 1
  !insertmacro Scale $2 226
  !insertmacro Scale $4 8
  GetDlgItem $5 $0 1004
  System::Call "uxtheme::SetWindowTheme(p r5, w ' ', w ' ')"
  System::Call "user32::SetWindowLong(p r5, i -16, i 0x50000001)"
  System::Call "user32::SetWindowLong(p r5, i -20, i 0)"
  System::Call "user32::SetWindowPos(p r5, p 0, i r1, i r2, i r3, i r4, i 0x24)"
  ; Colours are written blue first.
  SendMessage $5 0x409 0 0x4aa5ff
  SendMessage $5 0x2001 0 0x151a23
  GetDlgItem $5 $0 1027
  ShowWindow $5 ${SW_HIDE}
  GetDlgItem $5 $0 1016
  ShowWindow $5 ${SW_HIDE}
  StrCpy $Dialog $0
  Call ${UN}SlideIn
FunctionEnd

; Reduced motion: 0 from SPI_GETCLIENTAREAANIMATION means no motion at all.
Function ${UN}MotionCheck
  StrCpy $Motion 1
  System::Call "user32::SystemParametersInfoW(i 0x1042, i 0, *i .r0, i 0)"
  ${If} $0 == 0
    StrCpy $Motion 0
  ${EndIf}
  System::Alloc 48
  Pop $Msg
FunctionEnd

; Keeps the message queue moving while a step waits.
Function ${UN}PumpMessages
  System::Call "user32::PeekMessageW(p $Msg, p 0, i 0, i 0, i 1) i .r0"
  ${If} $0 <> 0
    System::Call "user32::TranslateMessage(p $Msg)"
    System::Call "user32::DispatchMessageW(p $Msg)"
  ${EndIf}
FunctionEnd

; The page slides in from the right, 200 ms, ease-out. 20 steps of 10 ms.
; The page window fades in with it (layered alpha), then the style is restored.
Function ${UN}SlideIn
  ${If} $Motion != 1
    Return
  ${EndIf}
  !insertmacro Scale $R8 40
  System::Call "user32::GetWindowLongW(p $HWNDPARENT, i -20) i .r0"
  IntOp $0 $0 | 0x80000
  System::Call "user32::SetWindowLongW(p $HWNDPARENT, i -20, i r0)"
  ${For} $R9 1 20
    IntOp $R7 20 - $R9
    IntOp $R5 $R7 * $R7
    IntOp $R5 $R5 * 255
    IntOp $R5 $R5 / 400
    IntOp $R5 255 - $R5
    System::Call "user32::SetLayeredWindowAttributes(p $HWNDPARENT, i 0, i $R5, i 2)"
    IntOp $R6 $R7 * $R7
    IntOp $R6 $R6 * $R8
    IntOp $R6 $R6 / 400
    System::Call "user32::SetWindowPos(p $Dialog, p 0, i $R6, i 0, i 0, i 0, i 0x55)"
    Call ${UN}PumpMessages
    Sleep 10
  ${Next}
  System::Call "user32::SetLayeredWindowAttributes(p $HWNDPARENT, i 0, i 255, i 2)"
  System::Call "user32::GetWindowLongW(p $HWNDPARENT, i -20) i .r0"
  IntOp $0 $0 & 0xFFF7FFFF
  System::Call "user32::SetWindowLongW(p $HWNDPARENT, i -20, i r0)"
FunctionEnd

; The bar eases from where it is to full: 5 steps of 250 ms, ease-out.
Function ${UN}BarEase
  ${If} $Motion != 1
    Return
  ${EndIf}
  FindWindow $R0 "#32770" "" $HWNDPARENT
  GetDlgItem $R0 $R0 1004
  SendMessage $R0 0x408 0 0
  IntOp $R2 100 - $0
  ${For} $R3 1 5
    IntOp $R4 5 - $R3
    IntOp $R4 $R4 * $R4
    IntOp $R5 $R2 * $R4
    IntOp $R5 $R5 / 25
    IntOp $R5 100 - $R5
    SendMessage $R0 0x402 $R5 0
    ${For} $R6 1 25
      Call ${UN}PumpMessages
      Sleep 10
    ${Next}
  ${Next}
FunctionEnd
!macroend

!insertmacro Common ""
!insertmacro Common "un."

; ---- pieces of a page. Positions are at 96 dots per inch.

!macro Picture OUTVAR FILE X Y W H
  !insertmacro Scale $R0 ${X}
  !insertmacro Scale $R1 ${Y}
  !insertmacro Scale $R2 ${W}
  !insertmacro Scale $R3 ${H}
  ; A static picture that reports clicks.
  nsDialogs::CreateControl STATIC 0x5000010E 0 $R0 $R1 $R2 $R3 ""
  Pop ${OUTVAR}
  System::Call 'user32::LoadImage(p 0, w "$PLUGINSDIR\${FILE}.bmp", i 0, i $R2, i $R3, i 0x10) p .s'
  Pop $Image
  SendMessage ${OUTVAR} 0x172 0 $Image
!macroend

!macro Words TEXT_ FONT INK X Y W H STYLE
  !insertmacro Scale $R0 ${X}
  !insertmacro Scale $R1 ${Y}
  !insertmacro Scale $R2 ${W}
  !insertmacro Scale $R3 ${H}
  nsDialogs::CreateControl STATIC ${STYLE} 0 $R0 $R1 $R2 $R3 "${TEXT_}"
  Pop $R4
  SetCtlColors $R4 ${INK} ${BG}
  SendMessage $R4 ${WM_SETFONT} ${FONT} 1
!macroend

!define CENTRE 0x50000001
!define LEFT 0x50000000

!macro Page TITLE SUB
  nsDialogs::Create 1018
  Pop $Dialog
  ${If} $Dialog == error
    Abort
  ${EndIf}
  SetCtlColors $Dialog "" ${BG}
  !insertmacro Picture $0 "logo" 232 40 96 96
  !insertmacro Words "${TITLE}" $TitleFont ${TEXT} 20 148 520 44 ${CENTRE}
  !insertmacro Words "${SUB}" $BodyFont ${MUTED} 20 194 520 26 ${CENTRE}
!macroend

Function Close
  SendMessage $HWNDPARENT ${WM_COMMAND} 2 0
FunctionEnd
Function un.Close
  SendMessage $HWNDPARENT ${WM_COMMAND} 2 0
FunctionEnd
Function Next
  SendMessage $HWNDPARENT ${WM_COMMAND} 1 0
FunctionEnd
Function un.Next
  SendMessage $HWNDPARENT ${WM_COMMAND} 1 0
FunctionEnd

!macro Toggle HWND_ STATE
  ${If} ${STATE} == 1
    StrCpy ${STATE} 0
    StrCpy $R5 "off"
  ${Else}
    StrCpy ${STATE} 1
    StrCpy $R5 "on"
  ${EndIf}
  System::Call "user32::GetClientRect(p ${HWND_}, @ r0)"
  System::Call "*$0(i, i, i .r1, i .r2)"
  System::Call 'user32::LoadImage(p 0, w "$PLUGINSDIR\$R5.bmp", i 0, i r1, i r2, i 0x10) p .r3'
  SendMessage ${HWND_} 0x172 0 $3
!macroend

; ---- install

; The install of older versions, for one user only. Saved values stay.
Function RemoveOld
  SetShellVarContext current
  ReadRegStr $0 HKCU "${RUN}" "Conn"
  ${If} $0 != ""
    StrCpy $AtSignIn 1
    DeleteRegValue HKCU "${RUN}" "Conn"
  ${EndIf}
  StrCpy $1 "$LOCALAPPDATA\Programs\Conn"
  ; A link could point anywhere, and these rights reach everywhere.
  System::Call 'kernel32::GetFileAttributesW(w r1) i .r2'
  IntOp $2 $2 & 0x400
  ${If} ${FileExists} "$1\conn.exe"
  ${AndIf} $2 == 0
    ClearErrors
    Delete "$1\conn.exe"
    ${If} ${Errors}
      MessageBox MB_ICONEXCLAMATION "Quit Conn first, from the icon beside the clock. Then run this setup again." /SD IDOK
      SetErrorLevel 2
      Quit
    ${EndIf}
    Delete "$1\conn.old"
    Delete "$1\uninstall.exe"
    Delete "$1\*.bin"
    Delete "$1\PawnIO-modules-COPYING.txt"
    Delete "$1\LICENSE"
    RMDir "$1"
  ${EndIf}
  Delete "$SMPROGRAMS\Conn.lnk"
  ${If} ${FileExists} "$DESKTOP\Conn.lnk"
    StrCpy $WantDesktop 1
    Delete "$DESKTOP\Conn.lnk"
  ${EndIf}
  DeleteRegKey HKCU "${UNINSTALL}"
  SetShellVarContext all
FunctionEnd

Function ToggleSignIn
  !insertmacro Toggle $SwitchSignIn $AtSignIn
FunctionEnd
Function ToggleDesktop
  !insertmacro Toggle $SwitchDesktop $WantDesktop
FunctionEnd

; The check mark draws in along two strokes, 400 ms in total.
Function DrawCheck
  System::Call "user32::GetDC(p $Dialog) p .r0"
  StrCpy $Dc $0
  !insertmacro Scale $R8 3
  System::Call "gdi32::CreatePen(i 0, i $R8, i 0x4aa5ff) p .r0"
  StrCpy $Pen $0
  System::Call "gdi32::SelectObject(p $Dc, p $Pen)"
  !insertmacro Scale $R0 262
  !insertmacro Scale $R1 234
  !insertmacro Scale $R2 274
  !insertmacro Scale $R3 246
  !insertmacro Scale $R4 298
  !insertmacro Scale $R5 222
  System::Call "gdi32::MoveToEx(p $Dc, i $R0, i $R1, p 0)"
  ${If} $Motion != 1
    System::Call "gdi32::LineTo(p $Dc, i $R2, i $R3)"
    System::Call "gdi32::LineTo(p $Dc, i $R4, i $R5)"
  ${Else}
    ${For} $R9 1 10
      IntOp $R6 $R2 - $R0
      IntOp $R6 $R6 * $R9
      IntOp $R6 $R6 / 10
      IntOp $R6 $R6 + $R0
      IntOp $R7 $R3 - $R1
      IntOp $R7 $R7 * $R9
      IntOp $R7 $R7 / 10
      IntOp $R7 $R7 + $R1
      System::Call "gdi32::LineTo(p $Dc, i $R6, i $R7)"
      Call PumpMessages
      Sleep 20
    ${Next}
    ${For} $R9 1 10
      IntOp $R6 $R4 - $R2
      IntOp $R6 $R6 * $R9
      IntOp $R6 $R6 / 10
      IntOp $R6 $R6 + $R2
      IntOp $R7 $R5 - $R3
      IntOp $R7 $R7 * $R9
      IntOp $R7 $R7 / 10
      IntOp $R7 $R7 + $R3
      System::Call "gdi32::LineTo(p $Dc, i $R6, i $R7)"
      Call PumpMessages
      Sleep 20
    ${Next}
  ${EndIf}
  System::Call "user32::ReleaseDC(p $Dialog, p $Dc)"
  System::Call "gdi32::DeleteObject(p $Pen)"
FunctionEnd

; The button under the mouse shows its pressed bitmap while the button is down.
; Polled every 30 ms. The pressed state lasts at least 120 ms.
Function PressTick
  System::Call "user32::GetAsyncKeyState(i 1) s .r0"
  IntOp $0 $0 & 0x8000
  System::Call "*(i 0, i 0) p .r1"
  System::Call "user32::GetCursorPos(p r1)"
  System::Call "*$1(i .r2, i .r3)"
  System::Free $1
  System::Call "*(i 0, i 0, i 0, i 0) p .r4"
  System::Call "user32::GetWindowRect(p $Btn, p r4)"
  System::Call "*$4(i .r5, i .r6, i .r7, i .r8)"
  System::Free $4
  StrCpy $9 0
  ${If} $2 >= $5
  ${AndIf} $2 < $7
  ${AndIf} $3 >= $6
  ${AndIf} $3 < $8
    StrCpy $9 1
  ${EndIf}
  ${If} $BtnState == 0
    ${If} $0 <> 0
    ${AndIf} $9 == 1
      StrCpy $BtnState 1
      StrCpy $BtnHold 0
      SendMessage $Btn 0x172 0 $BtnDown
    ${EndIf}
  ${Else}
    IntOp $BtnHold $BtnHold + 1
    ${If} $0 == 0
    ${AndIf} $BtnHold >= 4
      StrCpy $BtnState 0
      SendMessage $Btn 0x172 0 $BtnUp
    ${EndIf}
  ${EndIf}
FunctionEnd

; Tracks the button just placed: the next PressTick calls use its pressed bitmap.
!macro TrackPress HWND FILE
  ${If} $Motion == 1
    StrCpy $Btn ${HWND}
    StrCpy $BtnUp $Image
    StrCpy $BtnState 0
    System::Call 'user32::LoadImage(p 0, w "$PLUGINSDIR\${FILE}-pressed.bmp", i 0, i $R2, i $R3, i 0x10) p .s'
    Pop $BtnDown
    ${NSD_CreateTimer} PressTick 30
  ${EndIf}
!macroend

Function Welcome
  !insertmacro Page "Conn" "A task manager with per-app controls"
  Call SlideIn
  !insertmacro Words "Open Conn when I sign in" $BodyFont ${TEXT} 160 238 200 26 ${LEFT}
  !insertmacro Picture $SwitchSignIn "off" 356 236 44 24
  ${NSD_OnClick} $SwitchSignIn ToggleSignIn
  !insertmacro Words "Shortcut on the desktop" $BodyFont ${TEXT} 160 272 200 26 ${LEFT}
  !insertmacro Picture $SwitchDesktop "off" 356 270 44 24
  ${NSD_OnClick} $SwitchDesktop ToggleDesktop
  !insertmacro Picture $0 "install" 160 318 240 44
  ${NSD_OnClick} $0 Next
  !insertmacro TrackPress $0 "install"
  !insertmacro Words "For all users. Conn runs with administrator rights." $SmallFont ${MUTED} 20 378 520 20 ${CENTRE}
  !insertmacro Picture $0 "close" 516 12 32 32
  ${NSD_OnClick} $0 Close
  nsDialogs::Show
  ${If} $Motion == 1
    ${NSD_KillTimer} PressTick
  ${EndIf}
FunctionEnd

Function Done
  !insertmacro Page "Conn is installed" "Find it in the Start menu"
  !insertmacro Picture $0 "open" 160 262 240 44
  ${NSD_OnClick} $0 OpenConn
  !insertmacro Picture $0 "done" 160 318 240 44
  ${NSD_OnClick} $0 Next
  !insertmacro TrackPress $0 "done"
  Call SlideIn
  Call DrawCheck
  nsDialogs::Show
  ${If} $Motion == 1
    ${NSD_KillTimer} PressTick
  ${EndIf}
FunctionEnd

Function OpenConn
  Exec '"$INSTDIR\conn.exe"'
  SendMessage $HWNDPARENT ${WM_COMMAND} 1 0
FunctionEnd

Page custom Welcome
Page instfiles "" Progress
Page custom Done

UninstPage custom un.Confirm
UninstPage instfiles "" un.Progress

Function .onInit
  SetRegView 64
  SetShellVarContext all
  StrCpy $AtSignIn 0
  StrCpy $WantDesktop 0
  StrCpy $Updating 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Updating 1
  ${EndIf}
  ${IfNot} ${Silent}
    Call Setup
    Call MotionCheck
  ${EndIf}
FunctionEnd

Function .onGUIInit
  Call Window
FunctionEnd

Function .onInstSuccess
  Call BarEase
FunctionEnd

Section "Conn"
  Call RemoveOld
  ; The background service holds the program file.
  nsExec::Exec '"$SYSDIR\sc.exe" stop ConnService'
  Pop $0
  ${If} $0 == 0
    Sleep 2000
  ${EndIf}
  SetOutPath $INSTDIR
  ${If} $Updating == 1
    ; The Conn that started this is on its way out.
    ${For} $1 1 50
      ClearErrors
      Delete "$INSTDIR\conn.exe"
      ${IfNot} ${Errors}
        ${ExitFor}
      ${EndIf}
      Sleep 200
    ${Next}
    ; Something else of Conn still runs: a running file may be renamed.
    ${If} ${FileExists} "$INSTDIR\conn.exe"
      Delete "$INSTDIR\conn.old"
      Rename "$INSTDIR\conn.exe" "$INSTDIR\conn.old"
    ${EndIf}
  ${EndIf}
  ; A running Conn keeps its file locked.
  ${If} ${FileExists} "$INSTDIR\conn.exe"
    ClearErrors
    Delete "$INSTDIR\conn.exe"
    ${If} ${Errors}
      MessageBox MB_ICONEXCLAMATION "Quit Conn first, from the icon beside the clock. Then run this setup again." /SD IDOK
      SetErrorLevel 2
      Quit
    ${EndIf}
  ${EndIf}
  DetailPrint "Installing Conn"
  ${If} ${IsNativeARM64}
    !if /FileExists "${APP}\conn-arm64.exe"
      File /oname=conn.exe "${APP}\conn-arm64.exe"
    !else
      File "${APP}\conn.exe"
    !endif
  ${Else}
    File "${APP}\conn.exe"
  ${EndIf}
  File /nonfatal "${APP}\IntelMSR.bin"
  File /nonfatal "${APP}\AMDFamily17.bin"
  File /nonfatal "${APP}\LpcIO.bin"
  File /nonfatal "${APP}\IntelMCHBAR.bin"
  File /nonfatal "${APP}\SmbusI801.bin"
  File /nonfatal "${APP}\SmbusPIIX4.bin"
  File /nonfatal "${APP}\PawnIO-modules-COPYING.txt"
  File "${APP}\LICENSE"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateShortcut "$SMPROGRAMS\Conn.lnk" "$INSTDIR\conn.exe"
  ${If} $WantDesktop == 1
    CreateShortcut "$DESKTOP\Conn.lnk" "$INSTDIR\conn.exe"
  ${EndIf}
  ${If} $AtSignIn == 1
    ; A task with the highest rights, so that signing in shows no prompt.
    ExecWait '"$INSTDIR\conn.exe" --sign-in'
  ${EndIf}
  WriteRegStr HKLM "${UNINSTALL}" "DisplayName" "Conn"
  WriteRegStr HKLM "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${UNINSTALL}" "Publisher" "Conn"
  WriteRegStr HKLM "${UNINSTALL}" "DisplayIcon" "$INSTDIR\conn.exe"
  WriteRegStr HKLM "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTALL}" "NoRepair" 1
  SectionGetSize 0 $0
  WriteRegDWORD HKLM "${UNINSTALL}" "EstimatedSize" $0
  nsExec::Exec '"$SYSDIR\sc.exe" start ConnService'
  Pop $0
  ${If} $Updating == 1
    Exec '"$INSTDIR\conn.exe" --again'
  ${EndIf}
SectionEnd

; ---- remove

Function un.ToggleData
  !insertmacro Toggle $SwitchData $DeleteData
FunctionEnd

Function un.Confirm
  !insertmacro Page "Remove Conn?" "Anything it limited goes back first"
  !insertmacro Words "Also delete my settings and history" $BodyFont ${TEXT} 130 254 260 26 ${LEFT}
  !insertmacro Picture $SwitchData "off" 392 252 44 24
  ${NSD_OnClick} $SwitchData un.ToggleData
  !insertmacro Picture $0 "remove" 160 318 240 44
  ${NSD_OnClick} $0 un.Next
  !insertmacro Picture $0 "close" 516 12 32 32
  ${NSD_OnClick} $0 un.Close
  nsDialogs::Show
FunctionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext all
  StrCpy $DeleteData 0
  ${IfNot} ${Silent}
    Call un.Setup
    Call un.MotionCheck
  ${EndIf}
FunctionEnd

Function un.onGUIInit
  Call un.Window
FunctionEnd

Function un.onUninstSuccess
  Call un.BarEase
FunctionEnd

Section "un.Conn"
  nsExec::Exec '"$SYSDIR\sc.exe" stop ConnService'
  Pop $0
  ${If} $0 == 0
    Sleep 2000
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\conn.exe"
    ClearErrors
    Delete "$INSTDIR\conn.exe"
    ${If} ${Errors}
      MessageBox MB_ICONEXCLAMATION "Quit Conn first, from the icon beside the clock. Then remove it again." /SD IDOK
      SetErrorLevel 2
      Quit
    ${EndIf}
  ${EndIf}
  DetailPrint "Removing Conn"
  Delete "$INSTDIR\IntelMSR.bin"
  Delete "$INSTDIR\AMDFamily17.bin"
  Delete "$INSTDIR\LpcIO.bin"
  Delete "$INSTDIR\IntelMCHBAR.bin"
  Delete "$INSTDIR\SmbusI801.bin"
  Delete "$INSTDIR\SmbusPIIX4.bin"
  Delete "$INSTDIR\PawnIO-modules-COPYING.txt"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$INSTDIR\conn.old"
  RMDir /r "$INSTDIR\update"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Conn.lnk"
  Delete "$DESKTOP\Conn.lnk"
  DeleteRegValue HKCU "${RUN}" "Conn"
  nsExec::Exec '"$SYSDIR\schtasks.exe" /Query /TN Conn'
  Pop $0
  ${If} $0 == 0
    nsExec::Exec '"$SYSDIR\schtasks.exe" /Delete /TN Conn /F'
    Pop $0
  ${EndIf}
  DeleteRegKey HKLM "${UNINSTALL}"
  ${If} $DeleteData == 1
    SetShellVarContext current
    RMDir /r "$LOCALAPPDATA\Conn"
    SetShellVarContext all
  ${EndIf}
  ; Task Manager and the service may not point at a program that is gone.
  StrCpy $1 "SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe"
  ReadRegStr $0 HKLM "$1" "Debugger"
  ${If} $0 == '"$INSTDIR\conn.exe" --taskmgr'
    DeleteRegValue HKLM "$1" "Debugger"
  ${EndIf}
  nsExec::Exec '"$SYSDIR\sc.exe" delete ConnService'
  Pop $0
SectionEnd
