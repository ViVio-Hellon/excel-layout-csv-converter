r"""**Python版と Rust版が同じものを出すか** ── 速報(第1段のいちばん最初)

移植は「動いた」では足りません。**同じ入力に同じ出力**を、口ごとに確かめます
(`docs/Rust移行_設計.md` §2)。ここでは速報の読み取りを、

    同じフォルダ・同じ時刻 ─┬→ converter/flash_report.py  ─→ JSON(A)
                            └→ src-tauri/core/src/flash.rs ─→ JSON(B)

と通して **A と B をくらべます**(JSON なので、並びではなく中身でくらべます
── CSV のようにバイトで比べるものは `scripts/突き合わせ.py` のほうです)。

Rust を組み立てる必要があるので、**ふだんは飛ばします**。CI の「Rust の試験」
(Linux)で `XLCSV_EQUIV=1` を付けて走ります。手元で回すときは:

    XLCSV_EQUIV=1 python -m unittest tests.test_flash_equivalence -v
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from converter import flash_report                     # noqa: E402
#: 突き合わせの基準になる時刻。**両方に同じものを渡します**
NOW = "2026-11-26T17:00:00"
ZONE = f"{NOW}[Asia/Tokyo]"

SAMPLES = {
    # ふつうのもの
    "L-1.json": {"line": "L-1", "date": "2026-11-26",
                 "date_label": "2026年11月26日", "shift": "2直",
                 "shift_count": 120.0, "shifts": {"1直": 140.0, "2直": 120.0},
                 "day_total": 260.0, "target": 140.0,
                 "updated_at": "2026-11-26T16:55:12"},
    # 目標が 0(差を出さない)・0 と null の違い
    "L-2.json": {"line": "L-2", "day_total": 0, "target": 0,
                 "shift_count": None, "updated_at": "2026-11-26T16:00:00"},
    # 止まっているもの(90分以上)
    "L-3.json": {"line": "L-3", "day_total": 12.34, "target": 10,
                 "updated_at": "2026-11-26T12:00:00"},
    # 名前が無い(ファイル名がラインになる)
    "L-4.json": {"day_total": 7},
    # 時計が読めない
    "L-5.json": {"line": "L-5", "updated_at": "きのう"},
    # 数字が文字で入っている
    "L-6.json": {"line": "L-6", "day_total": "88.26", "target": "40"},
}


@unittest.skipUnless(os.environ.get("XLCSV_EQUIV") == "1",
                     "Rust を組み立てるので、ふだんは飛ばします(XLCSV_EQUIV=1 で走ります)")
class FlashEquivalenceTests(unittest.TestCase):
    """速報の読み取りが、**1項目も違わない**ことを見ます。"""

    @classmethod
    def setUpClass(cls) -> None:
        built = subprocess.run(
            ["cargo", "build", "-q", "-p", "xlcsv-core", "--bin", "flash-dump"],
            cwd=ROOT / "src-tauri", capture_output=True, text=True, timeout=900)
        if built.returncode:
            raise unittest.SkipTest(f"Rust を組み立てられません: {built.stderr[-400:]}")
        cls.exe = ROOT / "src-tauri" / "target" / "debug" / "flash-dump"

    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp())
        for name, body in SAMPLES.items():
            (self.dir / name).write_text(json.dumps(body, ensure_ascii=False),
                                         encoding="utf-8")
        # 壊れたものと json でないもの(両方とも飛ばされるはず)
        (self.dir / "L-7.json").write_text("{ こわれて", encoding="utf-8")
        (self.dir / "めも.txt").write_text("json ではありません", encoding="utf-8")

    def _python(self) -> dict:
        found, problem = flash_report.read(self.dir,
                                           now=datetime.fromisoformat(NOW))
        return {"problem": problem,
                "stale_minutes": flash_report.STALE_MINUTES,
                "lines": [one.as_dict() for one in found]}

    def _rust(self) -> dict:
        done = subprocess.run([str(self.exe), str(self.dir), ZONE],
                              capture_output=True, text=True, timeout=120)
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def test_同じものが出る(self) -> None:
        mine, theirs = self._python(), self._rust()
        # `file` は絶対パスなので、形だけ見て中身の比較からは外します
        for side in (mine, theirs):
            for one in side["lines"]:
                self.assertTrue(one.pop("file").endswith(".json"))
        self.assertEqual(mine["problem"], theirs["problem"])
        self.assertEqual(mine["stale_minutes"], theirs["stale_minutes"])
        self.assertEqual([one["line"] for one in mine["lines"]],
                         [one["line"] for one in theirs["lines"]],
                         "ラインの並びが違います")
        for a, b in zip(mine["lines"], theirs["lines"]):
            self.assertEqual(a, b, f"{a['line']} の中身が違います")

    def test_置き場所が無いときの言い方も同じ(self) -> None:
        empty = self.dir / "ありません"
        found, problem = flash_report.read(empty,
                                           now=datetime.fromisoformat(NOW))
        self.assertFalse(found)
        done = subprocess.run([str(self.exe), str(empty), ZONE],
                              capture_output=True, text=True, timeout=120)
        self.assertEqual(json.loads(done.stdout)["problem"], problem)
