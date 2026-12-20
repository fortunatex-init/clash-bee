; 已安装时先显示只读的原目录确认页。首次安装跳过此页，沿用 Tauri 标准向导。
!define MUI_HEADERIMAGE_RIGHT
Var BeeInstallDir
Var BeeInteractiveUpgrade

PageEx directory
  PageCallbacks BeeDirectoryPre BeeDirectoryShow BeeDirectoryLeave
  Caption " "
PageExEnd

; Tauri 先载入钩子文件，再定义版本、注册表路径和 MUI 变量。函数在向导声明后展开。
!macro NSIS_HOOK_PREFINISHPAGE
  ; 和现有安装器保持一致，只认本产品的登记目录和固定卸载器，不执行注册表中的命令行。
  Function BeeReadInstallation
    ReadRegStr $ExistingVersion SHCTX "${UNINSTKEY}" "DisplayVersion"
    ReadRegStr $ExistingUninstallString SHCTX "${UNINSTKEY}" "UninstallString"
    ${If} "$ExistingVersion$ExistingUninstallString" == ""
    ${AndIf} $BeeInstallDir == ""
      Return
    ${EndIf}
    nsis_tauri_utils::SemverCompare "${VERSION}" $ExistingVersion
    Pop $VersionCompareResult
    ${If} $VersionCompareResult = -1
      ${If} $LANGUAGE = 2052
        MessageBox MB_ICONSTOP|MB_OK "已安装更高版本的 Clash Bee（$ExistingVersion）。如需安装 ${VERSION}，请先卸载当前版本。" /SD IDOK
      ${Else}
        MessageBox MB_ICONSTOP|MB_OK "Clash Bee $ExistingVersion is newer. Uninstall it before installing ${VERSION}." /SD IDOK
      ${EndIf}
      SetErrorLevel 1
      Quit
    ${EndIf}

    Call GetPreviousInstallLocation
    ReadRegStr $0 SHCTX "${UNINSTKEY}" "InstallLocation"
    ${If} $PreviousInstallDir == ""
    ${OrIf} $ExistingVersion == ""
    ${OrIf} $0 != '"$PreviousInstallDir"'
    ${OrIf} $ExistingUninstallString != '"$PreviousInstallDir\uninstall.exe"'
    ${OrIfNot} ${FileExists} "$PreviousInstallDir\uninstall.exe"
      Goto bee_invalid_install
    ${EndIf}
    ; 点击确认后再核对一次，避免窗口打开期间安装目录发生变化。
    ${If} $BeeInstallDir != ""
    ${AndIf} $BeeInstallDir != $PreviousInstallDir
      Goto bee_invalid_install
    ${EndIf}
    StrCpy $BeeInstallDir "$PreviousInstallDir"
    StrCpy $INSTDIR "$BeeInstallDir"
    StrCpy $UpdateMode 1
    Return
    bee_invalid_install:
      MessageBox MB_ICONSTOP|MB_OK "$(unableToUninstall)" /SD IDOK
      SetErrorLevel 1
      Quit
  FunctionEnd

  ; 旧版客户端以 /P /UPDATE /R /ARGS 启动安装器。先识别原始参数，
  ; 再读取安装记录（该操作也会设置 UpdateMode），保留手动 /P 的行为。
  Function BeeDirectoryPre
    ${If} $UpdateMode = 1
    ${AndIf} $PassiveMode = 1
      ClearErrors
      ${GetOptions} $InstallerArgs "/ARGS" $0
      ${IfNot} ${Errors}
        StrCpy $PassiveMode 0
      ${EndIf}
      ClearErrors
    ${EndIf}
    Call BeeReadInstallation
    ${If} $BeeInstallDir == ""
    ${OrIf} $PassiveMode = 1
      Abort
    ${EndIf}
    !insertmacro MUI_HEADER_TEXT "$(MUI_TEXT_DIRECTORY_TITLE)" "$(MUI_TEXT_DIRECTORY_SUBTITLE)"
  FunctionEnd

  ; 使用原生目录页保留空间提示，仅锁定输入框和浏览按钮。
  Function BeeDirectoryShow
    FindWindow $mui.DirectoryPage "#32770" "" $HWNDPARENT
    GetDlgItem $0 $mui.DirectoryPage 1019
    EnableWindow $0 0
    GetDlgItem $0 $mui.DirectoryPage 1001
    EnableWindow $0 0
    GetDlgItem $0 $mui.DirectoryPage 1006
    GetDlgItem $1 $HWNDPARENT 1
    ${If} $LANGUAGE = 2052
      SendMessage $0 ${WM_SETTEXT} 0 "STR:已安装 Clash Bee $ExistingVersion，安装目录无法更改。$\r$\n$\r$\n点击「覆盖安装」将自动卸载原版本并在原目录安装 ${VERSION}。订阅、设置和历史记录将保留。"
      SendMessage $1 ${WM_SETTEXT} 0 "STR:覆盖安装"
    ${Else}
      SendMessage $0 ${WM_SETTEXT} 0 "STR:Clash Bee $ExistingVersion is installed. The folder cannot be changed.$\r$\n$\r$\nReplace the existing version with ${VERSION} in this folder. Your profiles, settings and history will be kept."
      SendMessage $1 ${WM_SETTEXT} 0 "STR:Replace"
    ${EndIf}
  FunctionEnd

  ; 确认后跳过重复的欢迎、维护及选目录页，取消或关闭窗口不会触发卸载。
  Function BeeDirectoryLeave
    StrCpy $BeeInteractiveUpgrade 1
    StrCpy $PassiveMode 1
  FunctionEnd

  ; 静默安装不运行页面回调。写入文件前统一校验并锁定目录，包括传入 /D 的情况。
  Section -BeeCheckInstall
    Call BeeReadInstallation
  SectionEnd
!macroend

; 还原手动安装的关闭确认和完成页。卸载器以更新模式保留数据、自启动和快捷方式。
!macro NSIS_HOOK_PREINSTALL
  ${If} $BeeInteractiveUpgrade = 1
    StrCpy $PassiveMode 0
  ${EndIf}
  ${If} $BeeInstallDir != ""
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
    ; _?= 必须放在最后且不加引号，确保等待原卸载进程退出后再复制新文件。
    ClearErrors
    ExecWait '"$INSTDIR\uninstall.exe" /S /UPDATE _?=$INSTDIR' $UninstallExitCode
    ${If} ${Errors}
    ${OrIf} $UninstallExitCode <> 0
    ${OrIf} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
      SetErrorLevel 2
      Abort "$(unableToUninstall)"
    ${EndIf}
    ; 原卸载器原地运行，退出后由新安装包接管目录并生成新的卸载器。
    SetOutPath "$BeeInstallDir"
  ${EndIf}
!macroend
