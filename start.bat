@echo off
rem  --- keep this file in CP932 (Shift-JIS) with CRLF line endings ---
rem  Everything above the chcp line must stay ASCII. cmd.exe parses a .bat
rem  with the *console* code page, so the page has to be set before the
rem  first non-ASCII byte - including the bytes in these comments.
rem  tests/test_launch_files.py enforces the encoding and this ordering.
chcp 932 >nul 2>&1
rem ===================================================================
rem  エクセル → CSV 変換器 診断起動
rem
rem  普段は Start.vbs を使ってください。こちらは「起動しないとき」に
rem  原因を見るためのもので、コンソールを開いたまま経過を表示します。
rem
rem      start.bat              コンソールを開いたまま起動する(ブラウザ版)
rem      start.bat --no-browser ブラウザを開かずに待ち受けだけ始める
rem
rem  引数はそのまま exe へ渡します。
rem ===================================================================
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
title エクセル → CSV 変換器 - 診断起動 (この窓は閉じないでください)
echo ==========================================================
echo   エクセル → CSV 変換器 ── 診断起動
echo ==========================================================
"%EXE%" --version
echo.
"%EXE%" --browser --console %*
set "CODE=%errorlevel%"
echo.
echo ----------------------------------------------------------
echo 終了コード: %CODE%
if "%CODE%"=="2" echo   2 = 別のモード(窓)がもう動いています
if "%CODE%"=="1" echo   1 = 待ち受けを始められませんでした(記録を見てください)
echo ----------------------------------------------------------
popd
pause
exit /b %CODE%
