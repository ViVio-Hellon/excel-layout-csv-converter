@echo off
rem  --- keep this file in CP932 (Shift-JIS) with CRLF line endings ---
rem  Everything above the chcp line must stay ASCII. cmd.exe parses a .bat
rem  with the *console* code page, so the page has to be set before the
rem  first non-ASCII byte - including the bytes in these comments.
rem  tests/test_launch_files.py enforces the encoding and this ordering.
chcp 932 >nul 2>&1
rem  エクセル → CSV 変換器  終了の入口(ランチャー用)
rem  0 = 止めた / 3 = 処理中・未保存なので止めなかった / 1 = 失敗(連携契約 v1 §6・§8)
rem  強制は launcher_stop.bat --force。引数はそのまま exe へ渡す
rem  中身は exe の呼び出しだけ。exe の終了コードをそのまま返す(pause は置かない)
setlocal
pushd "%~dp0" || (
    echo [error] cannot enter this folder: %~dp0
    exit /b 1
)
set "EXE=%~dp0ExcelCsvConverter.exe"
if not exist "%EXE%" (
    echo ExcelCsvConverter.exe が見つかりません: %~dp0
    popd
    exit /b 1
)
rem  **訊きません**(ランチャーは答えられません)。stop.bat とはここが違います
set "XLCSV_NO_ASK=1"
start "" /b /wait "%EXE%" --stop %*
set "CODE=%errorlevel%"
popd
exit /b %CODE%
