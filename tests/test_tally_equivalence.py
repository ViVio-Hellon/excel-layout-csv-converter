r"""**Python版と Rust版が同じものを出すか** ── 機側データ集計(第3段)

同じブックを両方に通して、

    ・点検(どのシートを拾う/拾わない・その理由・行数)
    ・拾った行そのもの(空欄の埋め方まで)
    ・出したCSV(**1バイトずつ**)

をくらべます。Rust を組み立てるので、ふだんは飛ばします(CI の
「Rust の試験」で `XLCSV_EQUIV=1` を付けて走ります)。

    XLCSV_EQUIV=1 python -m unittest tests.test_tally_equivalence -v
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from converter import tally                                # noqa: E402
from tests._fixture import tally_sheet, write_xlsx         # noqa: E402


def _book(path: Path, name: str, body: dict, **head) -> Path:
    write_xlsx(path, tally_sheet(body, **head), name=name)
    return path


@unittest.skipUnless(os.environ.get("XLCSV_EQUIV") == "1",
                     "Rust を組み立てるので、ふだんは飛ばします(XLCSV_EQUIV=1 で走ります)")
class TallyEquivalenceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        built = subprocess.run(
            ["cargo", "build", "-q", "-p", "xlcsv-core", "--bin", "tally-dump"],
            cwd=ROOT / "src-tauri", capture_output=True, text=True, timeout=1800)
        if built.returncode:
            raise unittest.SkipTest(f"Rust を組み立てられません: {built.stderr[-400:]}")
        cls.exe = ROOT / "src-tauri" / "target" / "debug" / "tally-dump"

    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp())
        # 機側(コイル)のブック。ロット・材・納入先・作業人数は飛び飛び
        self.coil = _book(self.dir / "機側.xlsx", "2026年8月23日_機側", {
            8:  {"D": "A111111", "E": "SS400", "F": "3.2x1219", "I": "40",
                 "L": "9", "N": "2", "P": "10", "Q": "2", "AC": "85",
                 "AE": "U1", "AF": "用途A", "AG": "得意先A", "AH": "仕様1",
                 "AI": "めも", "AQ": "縦", "AR": "横", "B": "1"},
            9:  {"L": "10", "S": "0", "T": "30"},
            10: {"D": "A222222", "L": "11", "AG": "得意先B", "AC": "60"},
            11: {"S": "タ", "T": "20"},            # 停止の対だけの行
            12: {"D": "A222222", "L": "12"},
        })
        # 板(機側以外)のブック ── 既定では名前で外れます
        self.plate = _book(self.dir / "板.xlsx", "2026年8月24日_HVC", {
            8: {"D": "B111111", "L": "9", "O": "有", "R": "両面"},
        })
        # 停止2枠のブック(読めない)
        two = tally_sheet({8: {"D": "C111111", "L": "9"}})
        for ref in ("W7", "X7", "AC7", "AE7"):
            two.pop(ref, None)
        two["AA7"], two["AC7"] = "作業時間", "用途コード"
        write_xlsx(self.dir / "2枠.xlsx", two, name="2026年8月25日_機側")
        self.two = self.dir / "2枠.xlsx"

    def _rust(self, *args: str) -> object:
        done = subprocess.run([str(self.exe), *args], capture_output=True,
                              text=True, timeout=300,
                              env={**os.environ, "XLCSV_ROOT": str(ROOT)})
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def test_点検の答えが同じ(self) -> None:
        for book in (self.coil, self.plate, self.two):
            mine = tally.check_book(book)
            theirs = self._rust("点検", str(book))
            self.assertEqual(len(mine), len(theirs), book.name)
            for a, b in zip(mine, theirs):
                self.assertEqual(a, b, f"{book.name} の点検")

    def test_拾った行と埋め方が同じ(self) -> None:
        books = [self.coil, self.plate, self.two]
        mine = tally.build([str(one) for one in books])
        theirs = self._rust("拾う", str(self.dir / "rust出力"), *[str(b) for b in books])
        self.assertEqual(mine.rows, theirs["rows"], "拾った行(埋めたあと)")
        self.assertEqual(mine.lines, theirs["lines"], "行ごとのライン")
        self.assertEqual(
            [(s.sheet, s.line, s.rows, s.last_row, s.skipped, s.note) for s in mine.sheets],
            [(s["sheet"], s["line"], s["rows"], s["last_row"], s["skipped"], s["note"])
             for s in theirs["sheets"]],
            "1枚ずつの結果")

    def test_出したCSVが1バイトも違わない(self) -> None:
        import importlib.util

        spec = importlib.util.spec_from_file_location(
            "突き合わせ", ROOT / "scripts" / "突き合わせ.py")
        突き合わせ = importlib.util.module_from_spec(spec)
        sys.modules["突き合わせ"] = 突き合わせ
        spec.loader.exec_module(突き合わせ)

        books = [self.coil, self.plate]
        mine_dir, theirs_dir = self.dir / "py出力", self.dir / "rs出力"
        mine_dir.mkdir()
        # Python 版(機側以外も読む ── 板のCSVも出させて、並びの違いまで見ます)
        found = tally.build([str(one) for one in books], any_sheet=True)
        tally.write_csvs(found, mine_dir)
        os.environ["XLCSV_ANY"] = "1"
        self.addCleanup(os.environ.pop, "XLCSV_ANY", None)
        self._rust("拾う", str(theirs_dir), *[str(b) for b in books])
        report = 突き合わせ.compare(mine_dir, theirs_dir)
        self.assertTrue(report.ok, report.text())
