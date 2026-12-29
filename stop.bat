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
rem      stop.bat            止める(変換中・未保存なら理由を出して訊く)
rem      stop.bat --status   状態を見るだけ
rem      stop.bat --force    訊かずに止める(変換中なら中断します)
rem
rem  ほかのツールと操作をそろえてあります(連携契約 v1 §6):
rem      0 = 止めた / 3 = 処理中・未保存なので止めなかった / 1 = 失敗
rem  3 のときは理由を見せて「強制終了しますか (Y/N)」と訊き、**Y のときだけ**
rem  --stop --force を呼びます。既定は N です。
rem  キーを押せない状態(ランチャー・自動の確かめ)で呼ばれたときは、
rem  訊かずに 3 を返します ── choice がキー入力を待てないためです。
rem  launcher_stop.bat は XLCSV_NO_ASK=1 を立てて、はじめから訊きません。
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
if not "%CODE%"=="3" goto :done

rem  処理中・未保存で止めなかった。**理由は上に出ています**
rem  訊かないとき: ランチャーから呼ばれた(XLCSV_NO_ASK)か、choice が無い
if defined XLCSV_NO_ASK goto :done
where choice >nul 2>&1 || goto :done

rem  choice は**キーを押せないときは待ちません**(標準入力が無いと失敗して
rem  errorlevel 255 を返します)。30秒たてば既定の N になります
echo.
choice /C YN /N /D N /T 30 /M "強制終了しますか (Y/N) [N]: "
set "ASKED=%errorlevel%"
if "%ASKED%"=="255" goto :done
if not "%ASKED%"=="1" (
    echo 止めませんでした。
    goto :done
)
echo.
echo 強制終了します(変換中なら中断します) …
start "" /b /wait "%EXE%" --stop --force
set "CODE=%errorlevel%"

:done
popd
exit /b %CODE%
