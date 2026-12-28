@echo off
rem  --- keep this file in CP932 (Shift-JIS) with CRLF line endings ---
rem  Everything above the chcp line must stay ASCII. cmd.exe parses a .bat
rem  with the *console* code page, so the page has to be set before the
rem  first non-ASCII byte - including the bytes in these comments.
rem  tests/test_launch_files.py enforces the encoding and this ordering.
chcp 932 >nul 2>&1
rem ===================================================================
rem  エクセル → CSV 変換器 停止
rem
rem  このアプリだけを止めます。同じPCの他のアプリは影響を受けません。
rem
rem      stop.bat            止める(変換中・未保存なら止めずに理由を出す)
rem      stop.bat --status   状態を見るだけ
rem      stop.bat --force    変換中でも止める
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
if "%~1"=="--status" (
    start "" /b /wait "%EXE%" --status --text
    set "CODE=%errorlevel%"
    goto :done
)
start "" /b /wait "%EXE%" --stop %*
set "CODE=%errorlevel%"
if "%CODE%"=="3" (
    echo.
    echo 中断してよければ、次を実行してください:
    echo     stop.bat --force
)

:done
popd
exit /b %CODE%
