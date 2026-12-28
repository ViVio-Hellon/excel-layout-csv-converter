@echo off
rem  --- keep this file in CP932 (Shift-JIS) with CRLF line endings ---
rem  Everything above the chcp line must stay ASCII. cmd.exe parses a .bat
rem  with the *console* code page, so the page has to be set before the
rem  first non-ASCII byte - including the bytes in these comments.
rem  tests/test_launch_files.py enforces the encoding and this ordering.
chcp 932 >nul 2>&1
rem  エクセル → CSV 変換器  起動確認の入口(ランチャー用)
rem  0 = 使える / 2 = 準備中 / 1 = 動いていない(連携契約 v1 §5・§8)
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
start "" /b /wait "%EXE%" --status --text
set "CODE=%errorlevel%"
popd
exit /b %CODE%
