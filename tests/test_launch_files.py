r"""起動ファイル(.vbs / .bat)の作りを固定する

**Linux上で編集して、Windowsで実行する**という組み合わせなので、文字
コードと改行はここで機械的に押さえておかないと静かに壊れます。壊れたこと
は現場で「ダブルクリックしても何も起きない」として現れ、原因にたどり着く
までに時間がかかります。

【なぜ CP932 なのか】
- `.bat` は **cmd.exe がコンソールのコードページで解釈します**。
  日本語Windowsの既定は932なので、ファイルもCP932でなければなりません。
- `.vbs` は **WSH がシステムANSIコードページで読みます**。同じく932です。

【CP932 で特に危ないもの】
CP932の2バイト目には `\`(0x5C)や `@`(0x40)がそのまま現れます。
コードページがずれた状態で読まれると、`表`(0x95 5C)や `ソ`(0x83 5C)が
化けて、表示だけでなく**解釈まで変わります**。だから `chcp 932` は、
非ASCIIが出てくるより前に置きます。
"""
from __future__ import annotations

import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

# 起動ファイルは、役割が違うものだけを残しています:
#
#   Start.vbs … 通常起動。**利用者がダブルクリックするのはこれ1つ**
#   start.bat … 診断起動(コンソールを開いたまま経過を出す)
#   stop.bat  … 停止
#   比べる.bat … いまの版と新しい版の出力をくらべる(**移行のあいだだけ**。
#                 ふだんの起動には使いません。比べ終わったら消します
#                 ── `docs/実物のブックで比べる.md`)
#
# ランチャー用の2本は**人が押すものではありません**(連携契約 v1 §8。
# いまの Python 版ランチャーが、最後の1行を画面に出すために呼びます):
#
#   launcher_check.bat … --status --text(0 = 使える / 2 = 準備中 / 1 = 動いていない)
#   launcher_stop.bat  … --stop %*(0 = 止めた / 3 = 処理中 / 1 = 失敗)
LAUNCH_FILES = ("Start.vbs", "start.bat", "stop.bat", "比べる.bat",
                "launcher_check.bat", "launcher_stop.bat")

#: ランチャーが呼ぶもの(人の入口ではない)
LAUNCHER_FILES = ("launcher_check.bat", "launcher_stop.bat")


class LaunchFileTests(unittest.TestCase):
    def test_この3本だけ(self) -> None:
        """**押せるものを増やさない**(基盤仕様書 2.1)。"""
        found = sorted(p.name for p in ROOT.iterdir()
                       if p.suffix.lower() in (".bat", ".vbs", ".cmd"))
        self.assertEqual(found, sorted(LAUNCH_FILES))

    def test_CP932で保存されている(self) -> None:
        for name in LAUNCH_FILES:
            raw = (ROOT / name).read_bytes()
            with self.subTest(name=name):
                raw.decode("cp932")               # 読めなければここで落ちる
                self.assertFalse(raw.startswith(b"\xef\xbb\xbf"),
                                 "BOM付きUTF-8で保存されています")
                if any(b > 0x7F for b in raw):
                    with self.assertRaises(UnicodeDecodeError,
                                           msg=f"{name} がUTF-8で保存されています"):
                        raw.decode("utf-8")

    def test_改行はCRLF(self) -> None:
        for name in LAUNCH_FILES:
            raw = (ROOT / name).read_bytes()
            with self.subTest(name=name):
                self.assertNotIn(b"\r\n", raw.replace(b"\r\n", b""))
                self.assertEqual(raw.count(b"\n"), raw.count(b"\r\n"),
                                 "LFだけの行があります")

    def test_gitattributesが改行を固定している(self) -> None:
        """`core.autocrlf` の既定に左右されないようにする。"""
        text = (ROOT / ".gitattributes").read_text(encoding="utf-8")
        self.assertIn("*.bat text eol=crlf", text)
        self.assertIn("*.vbs text eol=crlf", text)

    def test_batはchcpより前をASCIIに保つ(self) -> None:
        """コードページを変える前の非ASCIIは、その時点で化けます。"""
        for name in ("start.bat", "stop.bat", "比べる.bat"):
            raw = (ROOT / name).read_bytes()
            with self.subTest(name=name):
                index = raw.find(b"chcp 932")
                self.assertGreater(index, -1, "chcp 932 がありません")
                self.assertTrue(all(b <= 0x7F for b in raw[:index]),
                                "chcp より前に非ASCIIがあります")

    def test_batは共有フォルダでも動く(self) -> None:
        """`\\\\サーバ\\...` は現在地にできないので `pushd` を使う。"""
        for name in ("start.bat", "stop.bat", "比べる.bat"):
            text = (ROOT / name).read_text(encoding="cp932")
            with self.subTest(name=name):
                self.assertIn('pushd "%~dp0"', text)
                self.assertNotIn('cd /d "%~dp0"', text)

    def test_batは引数をそのまま渡す(self) -> None:
        """`start.bat --no-browser` / `stop.bat --force` が効くように。"""
        start = (ROOT / "start.bat").read_text(encoding="cp932")
        stop = (ROOT / "stop.bat").read_text(encoding="cp932")
        self.assertIn("--browser --console %*", start)
        self.assertIn("--stop %*", stop)

    def test_vbsは本体の在り処を確かめてから起動する(self) -> None:
        """無いまま起こすと、コンソールが出ないぶん「何も起きない」。"""
        text = (ROOT / "Start.vbs").read_text(encoding="cp932")
        self.assertIn("Option Explicit", text)
        self.assertIn("ExcelCsvConverter.exe", text)
        self.assertIn("FileExists", text)
        self.assertIn("--browser", text)
        self.assertIn("MsgBox", text)

    def test_入口はexeを呼ぶだけ(self) -> None:
        """連携契約 v1 §2: 中身は EXE の呼び出しだけにする。

        ランチャーは EXE を直接起こします(bat や vbs を挟むと標準出力が
        届きません)。人の入口として残すこれらは、**Python を呼びません**。
        """
        for name in ("Start.vbs", "start.bat", "stop.bat",
                     "launcher_check.bat", "launcher_stop.bat"):
            text = (ROOT / name).read_text(encoding="cp932")
            with self.subTest(name=name):
                self.assertIn("ExcelCsvConverter.exe", text)
                for gone in ("python", "pythonw", "start_app.py", "process_manager.py"):
                    self.assertNotIn(gone, text, f"{name} がまだ {gone} を呼んでいます")

    def test_ランチャー用はexeの終了コードを返す(self) -> None:
        """連携契約 v1 §8: `start "" /b /wait` で待ち、pause は置かない。"""
        for name in LAUNCHER_FILES:
            text = (ROOT / name).read_text(encoding="cp932")
            with self.subTest(name=name):
                self.assertIn('start "" /b /wait', text)
                self.assertIn("exit /b %CODE%", text)
                stops = [l for l in text.splitlines() if l.strip().lower() == "pause"]
                self.assertEqual(stops, [], "ランチャーは待てません(pause を置かない)")

    def test_停止は3のとき訊く(self) -> None:
        """ほかのツールと操作をそろえる(3 → 理由 →「強制終了しますか」)。

        **既定は N**、キーを押せないときは訊かずに 3 を返します
        (`choice` は標準入力が無いと 255 を返して待ちません)。
        ランチャー用は `XLCSV_NO_ASK=1` ではじめから訊きません。
        """
        stop = (ROOT / "stop.bat").read_text(encoding="cp932")
        self.assertIn('if not "%CODE%"=="3" goto :done', stop)
        self.assertIn("choice /C YN /N /D N /T 30", stop, "既定は N・待ちすぎない")
        self.assertIn('if "%ASKED%"=="255" goto :done', stop, "キーが無ければ訊かない")
        self.assertIn("--stop --force", stop)
        self.assertIn("if defined XLCSV_NO_ASK goto :done", stop)

        launcher = (ROOT / "launcher_stop.bat").read_text(encoding="cp932")
        self.assertIn('set "XLCSV_NO_ASK=1"', launcher, "ランチャーには訊かない")
        self.assertNotIn("choice", launcher)

    def test_起動確認と停止の中身(self) -> None:
        check = (ROOT / "launcher_check.bat").read_text(encoding="cp932")
        stop = (ROOT / "launcher_stop.bat").read_text(encoding="cp932")
        self.assertIn("--status --text", check)
        self.assertIn("--stop %*", stop)


class DistributionListTests(unittest.TestCase):
    r"""配るもの(Actions の「フォルダまるごと」)に**取りこぼしが無いか**

    1.28.0 で Python を外したので、配るのは

        ExcelCsvConverter.exe   窓・ブラウザ版・変換・集計・画面(ぜんぶ)
        config\app.json         アプリID・上限・ラインの決まり
        入口(Start.vbs / start.bat / stop.bat / launcher_*.bat / 比べる.bat)
        docs\                   手引き

    だけです。**exe だけを古いフォルダへ入れない**ように、設定と入口が
    一覧に入っているかをここで見ます。
    """

    ROOT = Path(__file__).resolve().parent.parent
    WORKFLOW = ROOT / ".github" / "workflows" / "デスクトップ版をつくる.yml"

    #: 配るもの(名前が一覧に出てくること)
    SHIPPED = ("config", "docs", "Start.vbs", "start.bat", "stop.bat",
               "launcher_check.bat", "launcher_stop.bat", "比べる.bat",
               "README.md")

    def test_配るものが一覧に入っている(self) -> None:
        text = self.WORKFLOW.read_text(encoding="utf-8")
        missing = [name for name in self.SHIPPED if f'"{name}"' not in text]
        self.assertEqual(missing, [],
                         "配るものの一覧に入っていません"
                         "(.github/workflows/デスクトップ版をつくる.yml)")

    def test_pythonはもう配らない(self) -> None:
        """**Python は外しました**(1.28.0)。残っていれば気づけるように。"""
        text = self.WORKFLOW.read_text(encoding="utf-8")
        for gone in ("start_app.py", "bridge.py", "converter", "vendor",
                     "requirements.txt", "process_manager.py"):
            self.assertNotIn(f'"{gone}"', text, f"{gone} がまだ配る一覧にあります")
        self.assertEqual(sorted(p.name for p in self.ROOT.glob("*.py")), [],
                         "根に Python が残っています")


if __name__ == "__main__":
    unittest.main()
