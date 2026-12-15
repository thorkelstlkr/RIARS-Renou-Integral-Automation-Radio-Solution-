; First page of the installer: full station or remote DJ. The answer is written to the
; file the app reads at start (MODE_FILE in src/dj_cmds.rs). Installers started with /S,
; /P or /KEEPMODE (updates from the app) do not ask and leave the file alone.

!include nsDialogs.nsh
!include LogicLib.nsh

; The data folder of the app: the bundle identifier of tauri.conf.json.
!ifndef RIARS_DATA
  !define RIARS_DATA "$APPDATA\com.riars.app"
!endif

Var RiarsMode ; "full", "dj" or empty: not asked
Var RiarsRadioFull
Var RiarsRadioDj

Page custom RiarsModePage RiarsModeLeave

Function RiarsModePage
  ClearErrors
  ${GetOptions} $CMDLINE "/KEEPMODE" $0
  ${IfNot} ${Errors}
    Abort
  ${EndIf}
  ClearErrors
  ${GetOptions} $CMDLINE "/P" $0
  ${IfNot} ${Errors}
    Abort
  ${EndIf}

  ; Start from the last answer.
  ${If} $RiarsMode == ""
    StrCpy $RiarsMode "full"
    ClearErrors
    FileOpen $0 "${RIARS_DATA}\riars_mode.txt" r
    ${IfNot} ${Errors}
      FileRead $0 $1 2
      FileClose $0
      ${If} $1 == "dj"
        StrCpy $RiarsMode "dj"
      ${EndIf}
    ${EndIf}
  ${EndIf}

  ${If} $LANGUAGE == 3082
    StrCpy $1 "¿Qué versión quieres instalar?"
    StrCpy $2 "Puedes cambiarla después en RIARS, en el menú Archivo."
    StrCpy $3 "Emisora completa"
    StrCpy $4 "Biblioteca, automatización, programación, publicidad y RDS: una emisora entera en este ordenador."
    StrCpy $5 "DJ remoto"
    StrCpy $6 "Para salir al aire en una emisora que está en otro sitio, con tu música y tu micrófono."
  ${Else}
    StrCpy $1 "Which version do you want to install?"
    StrCpy $2 "You can change it later in RIARS, in the File menu."
    StrCpy $3 "Full station"
    StrCpy $4 "Library, automation, schedule, ads and RDS: a whole radio station on this computer."
    StrCpy $5 "Remote DJ"
    StrCpy $6 "To go on air in a station that runs somewhere else, with your music and your microphone."
  ${EndIf}

  ; The header texts, as MUI_HEADER_TEXT sets them (its variables do not exist yet here).
  GetDlgItem $0 $HWNDPARENT 1037
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$1"
  GetDlgItem $0 $HWNDPARENT 1038
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$2"

  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 10u 10u -10u 12u "$3"
  Pop $RiarsRadioFull
  ${NSD_CreateLabel} 22u 24u -22u 24u "$4"
  Pop $0
  ${NSD_CreateRadioButton} 10u 60u -10u 12u "$5"
  Pop $RiarsRadioDj
  ${NSD_CreateLabel} 22u 74u -22u 24u "$6"
  Pop $0
  ${If} $RiarsMode == "dj"
    ${NSD_Check} $RiarsRadioDj
  ${Else}
    ${NSD_Check} $RiarsRadioFull
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function RiarsModeLeave
  ${NSD_GetState} $RiarsRadioDj $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $RiarsMode "dj"
  ${Else}
    StrCpy $RiarsMode "full"
  ${EndIf}
FunctionEnd

!macro NSIS_HOOK_POSTINSTALL
  ${If} $RiarsMode != ""
    CreateDirectory "${RIARS_DATA}"
    ClearErrors
    FileOpen $0 "${RIARS_DATA}\riars_mode.txt" w
    ${IfNot} ${Errors}
      FileWrite $0 $RiarsMode
      FileClose $0
    ${EndIf}
  ${EndIf}
!macroend
