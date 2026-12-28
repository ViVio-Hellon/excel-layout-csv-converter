' ===================================================================
'  エクセル → CSV 変換器 起動(ブラウザ版)
'
'  **この1つだけがダブルクリックする入り口です。**
'  コンソールを出さずに起動するので、画面はブラウザだけになります。
'  起動しないときは start.bat を使うと原因が表示されます。
'
'  中身は exe の呼び出しだけです(連携契約 v1 §2)。
'  待ち受けは OS が選んだポートで、ブラウザは exe が開きます。
'
'  --- keep this file in CP932 (Shift-JIS) with CRLF line endings ---
'  WSH reads a .vbs with the system ANSI code page, which is 932 on the
'  Japanese Windows this tool runs on. tests/test_launch_files.py checks it.
' ===================================================================
Option Explicit

Const APP_NAME = "エクセル → CSV 変換器"

Dim shell, fso, here, exe, cmd
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
here = fso.GetParentFolderName(WScript.ScriptFullName)
exe = fso.BuildPath(here, "ExcelCsvConverter.exe")

' 本体が同じフォルダにあるか。無いまま起動すると、コンソールが出ないぶん
' 「何も起きない」ように見えてしまう(このファイルだけをデスクトップに
' コピーすると、この状態になる)
If Not fso.FileExists(exe) Then
    MsgBox "ExcelCsvConverter.exe が見つかりません。" & vbCrLf & vbCrLf & _
           "探した場所: " & exe & vbCrLf & vbCrLf & _
           "このファイルは、アプリ一式が入ったフォルダの中から" & vbCrLf & _
           "実行してください(ショートカットを作るのは大丈夫です)。", _
           vbCritical, APP_NAME
    WScript.Quit 1
End If

' 窓を出さずに起こす。待ち受けを始めてから exe がブラウザを開くので、
' ここでは待たない(False)
shell.CurrentDirectory = here
cmd = Chr(34) & exe & Chr(34) & " --browser"
shell.Run cmd, 0, False
