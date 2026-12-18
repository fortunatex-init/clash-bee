; 仅对已安装的 Clash Bee 使用原目录覆盖。首次安装仍走 Tauri 的标准向导。
; Tauri 在声明版本常量和安装变量之前加载此文件，函数体延迟至页面声明后展开。
!define MUI_CUSTOMFUNCTION_GUIINIT BeeCheckVersion
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE BeeWelcomeLeave
Var BeeInteractiveUpgrade

!macro NSIS_HOOK_PREFINISHPAGE
  ; 普通向导在显示维护选项前校验版本。静默、被动和 /UPDATE 由
  ; allowDowngrades=false 在 .onInit 中拦截，卸载后注册表项随之移除。
  Function BeeCheckVersion
    ReadRegStr $ExistingVersion SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${If} $ExistingVersion != ""
      nsis_tauri_utils::SemverCompare "${VERSION}" $ExistingVersion
      Pop $VersionCompareResult
      ${If} $VersionCompareResult = -1
        ; 语言文件在安装页面之后载入，此处使用简体中文的 Windows 语言 ID。
        ${If} $LANGUAGE = 2052
          MessageBox MB_ICONSTOP|MB_OK "已安装更高版本的 Clash Bee（$ExistingVersion）。如需安装 ${VERSION}，请先卸载当前版本。"
        ${Else}
          MessageBox MB_ICONSTOP|MB_OK "Clash Bee $ExistingVersion is newer. Uninstall it before installing ${VERSION}."
        ${EndIf}
        SetErrorLevel 1
        Quit
      ${EndIf}
      StrCpy $UpdateMode 1
    ${EndIf}
  FunctionEnd

  ; 用户在欢迎页确认后，复用 Tauri 更新模式，跳过卸载选择和目录选择。
  Function BeeWelcomeLeave
    ${If} $UpdateMode = 1
    ${AndIf} $PassiveMode != 1
      StrCpy $BeeInteractiveUpgrade 1
      StrCpy $PassiveMode 1
    ${EndIf}
  FunctionEnd
!macroend

; 恢复交互，保留正在运行时的关闭确认以及安装完成页。
!macro NSIS_HOOK_PREINSTALL
  ${If} $BeeInteractiveUpgrade = 1
    StrCpy $PassiveMode 0
  ${EndIf}
!macroend
