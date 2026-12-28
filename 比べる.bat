@echo off
rem  --- keep this file in CP932 (Shift-JIS) with CRLF line endings ---
rem  Everything above the chcp line must stay ASCII. cmd.exe parses a .bat
rem  with the *console* code page, so the page has to be set before the
rem  first non-ASCII byte - including the bytes in these comments.
rem  tests/test_launch_files.py enforces the encoding and this ordering.
rem
rem  compare the output of the current version and the new one.
rem  double-click it; it tells you what to put where on the first run.
chcp 932 > nul
setlocal
pushd "%~dp0"
set "EXE=%~dp0ExcelCsvConverter.exe"
set "RESULT=%~dp0比べた結果.txt"

if not exist "%EXE%" (
  echo ExcelCsvConverter.exe が同じ場所にありません。
  echo この bat は、配るフォルダの中に置いてください。
  pause
  popd
  exit /b 2
)

rem ---- (1) 入れ物が無ければ作って、何を入れるかを出して終わる ----------
set "READY=1"
for %%D in (ブック いまの版) do (
  if not exist "%%D" (
    mkdir "%%D"
    set "READY=0"
  )
)
if not exist "新しい版" mkdir "新しい版"

if "%READY%"=="0" goto :guide
dir /b /a-d "ブック\*.xls*" > nul 2>&1 || set "READY=0"
if "%READY%"=="0" goto :guide
dir /b "いまの版\*" > nul 2>&1 || set "READY=0"
if "%READY%"=="0" goto :guide
goto :run

:guide
echo.
echo 入れるものがそろっていません。次の2つを入れてから、もう一度ダブルクリックしてください。
echo.
echo   %~dp0ブック\
echo       比べたい日の日報ブック(.xlsx)。**写しを置いてください**(読むだけです)
echo.
echo   %~dp0いまの版\
echo       いまの版で出したCSVを、出力先フォルダから**まるごと**写したもの
echo       (ライン名のフォルダごと。例 LS\集計\2026.08\26\集計_….csv)
echo.
echo   新しい版のぶんは、この bat が「新しい版」フォルダへ作ります。
echo.
pause
popd
exit /b 0

rem ---- (2)(3) 変換してからくらべる(exe を1回だけ呼びます) ----------
rem  **窓のアプリは start /wait でも待ってもらえません。**
rem  2回に分けると順番が狂うので、exe の中で最後までやらせ、
rem  終わりの印(比べた結果.done)が出るのを待ちます。
:run
echo.
echo 変換して、くらべます … (しばらくかかります)
if exist "%RESULT%" del "%RESULT%"
if exist "%~dp0比べた結果.done" del "%~dp0比べた結果.done"
if exist "新しい版" rmdir /s /q "新しい版"
mkdir "新しい版"
start "" "%EXE%" --compare-books "%~dp0ブック" "%~dp0いまの版" "%~dp0新しい版" --log "%RESULT%"

set /a WAITED=0
:waiting
if exist "%~dp0比べた結果.done" goto :done
if %WAITED% GEQ 600 goto :timeout
ping -n 2 127.0.0.1 > nul
set /a WAITED+=1
goto :waiting

:timeout
echo.
echo 10分たっても終わりませんでした。ブックの数が多いのかもしれません。
echo 結果のファイル(%RESULT%)ができていれば、途中まで書けています。
goto :show

:done
echo 終わりました。

:show
echo.
echo 結果: %RESULT%
echo   (ファイル名・行・列の名前だけです。値は書いていません)
rem  XLCSV_NO_OPEN is set when this runs in CI; do not open notepad there.
if not defined XLCSV_NO_OPEN if exist "%RESULT%" start "" notepad.exe "%RESULT%"
pause
popd
exit /b 0

rem ---- (2) 新しい版で変換する ------------------------------------------
:run
echo.
echo [1/2] 新しい版で変換します …
if exist "%RESULT%" del "%RESULT%"
if exist "新しい版" rmdir /s /q "新しい版"
mkdir "新しい版"
rem  **窓のアプリは待ってもらえません。** start "" /b /wait で終わるまで待ちます
rem  (/b を付けないと、窓のアプリでは待ちきれずに次へ進みます)
start "" /b /wait "%EXE%" --convert --books "%~dp0ブック" --out "%~dp0新しい版" --log "%RESULT%"

rem ---- (3) くらべて、結果をファイルに書いて、メモ帳で開く --------------
echo.
echo [2/2] くらべます …
start "" /b /wait "%EXE%" --compare "%~dp0いまの版" "%~dp0新しい版" --log-add "%RESULT%"

echo.
echo 結果: %RESULT%
echo   (ファイル名・行・列の名前だけです。値は書いていません)
rem  XLCSV_NO_OPEN is set when this runs in CI; do not open notepad there.
if not defined XLCSV_NO_OPEN if exist "%RESULT%" start "" notepad.exe "%RESULT%"
pause
popd
endlocal
