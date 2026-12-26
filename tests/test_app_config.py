"""アプリ固有値(`config/app.json`)の読み取り

**ここが唯一の出どころ**なので、既定へ落ちたときに黙らないことまで見ます
(基盤仕様書 5.2)。
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from tests._isolation import ensure_isolated       # noqa: E402

ensure_isolated()

from converter import app_config                   # noqa: E402


class AppConfigTests(unittest.TestCase):
    def setUp(self) -> None:
        app_config.load(force=True)
        self.addCleanup(app_config.load, force=True)

    def test_配るときに決める値が読める(self) -> None:
        self.assertTrue(app_config.app_id())
        self.assertTrue(app_config.display_name())
        self.assertEqual(app_config.monitor_level(), 2)
        self.assertEqual(app_config.max_files(), 100)
        self.assertTrue(app_config.base_url().startswith("http://127.0.0.1:"))

    def test_版の書き方がおかしければ言う(self) -> None:
        """起動は止めません。**版が読めなくても業務はできます。**"""
        self.assertEqual(app_config.version_problem(), "")
        app_config.load()["version"] = "2026春"
        self.assertIn("数字3つ", app_config.version_problem())

    def test_設定が壊れていても起動はできる(self) -> None:
        """**起動して画面に理由を出す**ほうが、起動しないより調べやすい。"""
        broken = Path(tempfile.mkdtemp()) / "app.json"
        broken.write_text("{壊れています", encoding="utf-8")
        before = app_config.CONFIG_PATH
        app_config.CONFIG_PATH = broken
        self.addCleanup(setattr, app_config, "CONFIG_PATH", before)
        app_config.load(force=True)
        self.assertTrue(app_config.app_id())        # 既定で動く
        self.assertIn("読めませんでした", app_config.load_error())

    def test_設定が無くても起動はできる(self) -> None:
        missing = Path(tempfile.mkdtemp()) / "ない.json"
        before = app_config.CONFIG_PATH
        app_config.CONFIG_PATH = missing
        self.addCleanup(setattr, app_config, "CONFIG_PATH", before)
        app_config.load(force=True)
        self.assertIn("ありません", app_config.load_error())

    def test_書き忘れたキーは既定で埋まる(self) -> None:
        partial = Path(tempfile.mkdtemp()) / "app.json"
        partial.write_text(json.dumps({"display_name": "試験"}), encoding="utf-8")
        before = app_config.CONFIG_PATH
        app_config.CONFIG_PATH = partial
        self.addCleanup(setattr, app_config, "CONFIG_PATH", before)
        app_config.load(force=True)
        self.assertEqual(app_config.display_name(), "試験")
        self.assertEqual(app_config.max_files(), 100)

    def test_ローカル領域は名前で取る(self) -> None:
        self.assertTrue(str(app_config.local_dir("logs")).endswith("logs"))
        with self.assertRaises(ValueError):
            app_config.local_dir("どこか")

    def test_診断の1枚に要るものが出る(self) -> None:
        text = app_config.describe()
        for word in ("アプリID", "待ち受け", "ローカル領域", "受け入れ上限"):
            self.assertIn(word, text)


class VersionAgreementTests(unittest.TestCase):
    """**版は3か所に書いてあります。** 食い違ったままにしません

        config/app.json          画面の帯と診断に出る版
        src-tauri/tauri.conf.json 窓(デスクトップ版)の版
        src-tauri/Cargo.toml     exe の版(Windowsのプロパティに出る)
        src-tauri/Cargo.lock     ↑を書き写したもの(**忘れると CI が止まります**)
        src-tauri/core/Cargo.toml 口(Axum)のクレート

    どれか1つを上げ忘れると、「画面は 1.12.0 なのに exe は 1.11.3」に
    なり、どちらが配られているのか分からなくなります。
    """

    ROOT = Path(__file__).resolve().parent.parent

    def _json_version(self, name: str) -> str:
        return json.loads((self.ROOT / name).read_text(encoding="utf-8"))["version"]

    def _cargo_version(self, where: str = "src-tauri/Cargo.toml") -> str:
        for line in (self.ROOT / where) \
                .read_text(encoding="utf-8").splitlines():
            if line.startswith("version"):
                return line.split("=", 1)[1].strip().strip('"')
        return ""

    def _lock_version(self, package: str = "excel-csv-converter-desktop") -> str:
        """`Cargo.lock` に書かれた、このツール自身の版。

        `cargo` は `Cargo.toml` の版を lock にも写します。上げ忘れると
        **`cargo test --locked` が「lock を更新できません」で止まります**
        (CI が1度これで赤くなりました)。
        """
        text = (self.ROOT / "src-tauri" / "Cargo.lock").read_text(
            encoding="utf-8")
        at = text.index(f'name = "{package}"')
        for line in text[at:].splitlines()[1:4]:
            if line.startswith("version"):
                return line.split("=", 1)[1].strip().strip('"')
        return ""

    def test_版がそろっている(self) -> None:
        app = self._json_version("config/app.json")
        self.assertRegex(app, r"^\d+\.\d+\.\d+$")
        self.assertEqual(self._json_version("src-tauri/tauri.conf.json"), app)
        self.assertEqual(self._cargo_version(), app)
        self.assertEqual(self._lock_version(), app)
        # 口(Axum)のクレートも同じ版にします
        self.assertEqual(self._cargo_version("src-tauri/core/Cargo.toml"), app)
        self.assertEqual(self._lock_version("xlcsv-core"), app)


class ExeVersionTests(unittest.TestCase):
    r"""**exe と中身の版が違えば言います**

    配るのはフォルダまるごとですが、exe だけを古いフォルダへ入れることが
    できてしまいます。そのとき画面に出るのは中身の版なので、「exe が
    古い」に見えます ── 本当は中身が古いのです。気づけるように言います。
    """

    def setUp(self) -> None:
        app_config.load(force=True)
        self.addCleanup(app_config.load, force=True)
        self._before = os.environ.get("XLCSV_EXE_VERSION")
        self.addCleanup(self._restore)
        self.addCleanup(os.environ.pop, "XLCSV_INSIDE_FROM", None)

    def _restore(self) -> None:
        if self._before is None:
            os.environ.pop("XLCSV_EXE_VERSION", None)
        else:
            os.environ["XLCSV_EXE_VERSION"] = self._before

    def test_ブラウザ版では何も言わない(self) -> None:
        os.environ.pop("XLCSV_EXE_VERSION", None)
        self.assertEqual(app_config.exe_version(), "")
        self.assertEqual(app_config.version_note(), "")

    def test_同じ版なら何も言わない(self) -> None:
        os.environ["XLCSV_EXE_VERSION"] = app_config.version()
        self.assertEqual(app_config.version_note(), "")

    def test_違えば両方の版を出す(self) -> None:
        os.environ["XLCSV_EXE_VERSION"] = "9.9.9"
        note = app_config.version_note()
        self.assertIn("VER9.9.9", note)
        self.assertIn(f"VER{app_config.version()}", note)
        self.assertIn("まるごと", note)            # どうすればよいかまで
        # 診断情報にも出します
        self.assertIn("窓(exe)", app_config.describe())

    def test_入れ子になっていたら場所まで言う(self) -> None:
        r"""「展開し直したのに直らない」のほとんどがこれです。

        Windows の「すべて展開」は、既にあるフォルダへ展開すると
        `…\main\main\` のように**入れ子**になることがあります。exe は
        自分と同じ階層の `bridge.py` を使うので、新しい中身が1つ下に
        入ったまま、古い中身で動きます。
        """
        import json
        import tempfile

        root = Path(tempfile.mkdtemp())
        self.addCleanup(__import__("shutil").rmtree, root, True)
        (root / "config").mkdir()
        (root / "config" / "app.json").write_text(
            json.dumps({"version": "1.12.0"}), encoding="utf-8")
        nest = root / "excel-layout-csv-converter-main" / "config"
        nest.mkdir(parents=True)
        (nest / "app.json").write_text(json.dumps({"version": "1.15.1"}),
                                       encoding="utf-8")

        before = (app_config.APP_ROOT, app_config.CONFIG_PATH)
        app_config.APP_ROOT = root
        app_config.CONFIG_PATH = root / "config" / "app.json"
        self.addCleanup(lambda: setattr(app_config, "APP_ROOT", before[0]))
        self.addCleanup(lambda: setattr(app_config, "CONFIG_PATH", before[1]))
        app_config.load(force=True)
        os.environ["XLCSV_EXE_VERSION"] = "1.15.1"

        found = app_config.newer_inside()
        self.assertIsNotNone(found)
        self.assertEqual(found[1], "1.15.1")
        note = app_config.version_note()
        self.assertIn("excel-layout-csv-converter-main", note)
        self.assertIn("1つ上へ移す", note)
        # 置いた日も出します(古いままだと目で分かるように)
        self.assertIn("置いたのは", note)

    def test_入れ子が無ければフォルダごと入れ替えてと言う(self) -> None:
        os.environ["XLCSV_EXE_VERSION"] = "9.9.9"
        note = app_config.version_note()
        self.assertIn("まるごと入れ替えて", note)
        self.assertIn("置き換える", note)

    def test_1つ下の新しい中身で動いているときは移った元を言う(self) -> None:
        r"""窓(exe)が入れ子の中身を見つけて、そちらで動かしているとき。

        版は揃うので「古いまま」ではありません ── ただし **exe とは別の
        フォルダの中身**で動いているので、黙っていると分かりません。
        """
        os.environ["XLCSV_EXE_VERSION"] = app_config.version()
        os.environ["XLCSV_INSIDE_FROM"] = r"C:\Desktop\配布\変換器"
        note = app_config.version_note()
        self.assertIn("1つ下に入っていた", note)
        self.assertIn(r"C:\Desktop\配布\変換器", note)
        self.assertIn("そのままで使えます", note)
        self.assertIn(r"(exe は C:\Desktop\配布\変換器)", app_config.describe())
        # 移っていなければ何も言いません(版が揃っているので)
        os.environ.pop("XLCSV_INSIDE_FROM")
        self.assertEqual(app_config.version_note(), "")

    def test_窓が渡す版はexeの版そのもの(self) -> None:
        """Rust 側が `CARGO_PKG_VERSION` を渡しています。"""
        rust = (Path(__file__).resolve().parent.parent / "src-tauri" / "core"
                / "src" / "bridge.rs").read_text(encoding="utf-8")
        self.assertIn('.env("XLCSV_EXE_VERSION", env!("CARGO_PKG_VERSION"))',
                      rust)

    def test_窓は1つ下の新しい中身を自分で選ぶ(self) -> None:
        r"""手でフォルダを動かさなくても済むように、窓(Rust)が探します。

        **上げる方向にしか動きません** ── 古い／同じ版／版が読めない
        フォルダは選びません(わざと脇に置いた古いコピーを巻き込まない)。
        """
        main = (Path(__file__).resolve().parent.parent / "src-tauri" / "src"
                / "main.rs").read_text(encoding="utf-8")
        self.assertIn("fn newer_inside(", main)
        self.assertIn("fn version_of(", main)
        self.assertIn('std::env::set_var("XLCSV_INSIDE_FROM"', main)
        self.assertIn("if version > best {", main)
