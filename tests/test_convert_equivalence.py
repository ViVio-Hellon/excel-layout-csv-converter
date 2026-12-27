r"""**いまの版(Python)と新しい版(Rust + 共通部品)の出力をくらべる**

第4段(変換の中核)の突き合わせです。同じブックを両方に通して、

    ・読めた冊数・ページ・行・検算の答え
    ・出したCSVの中身(**共通の列は1バイトまで同じ**)

をくらべ、**分かっている違いだけ**かを見ます。

分かっている違い(日報 4.54.5 で変わったところ):

    集計明細   40列 → 44列(作業停止④⑤)
    停止内訳   14列 → 15列(休憩の時刻)
    集計       14列 → 15列(その他(分))
    計算内容   日ごと → 年月ごと(CSVの読み方.txt も年月へ)
    ラインの呼び名  LS → 機側(シートの呼び名から当てたとき)

Rust を組み立てるので、ふだんは飛ばします(CI の「Rust の試験」で走ります)。

    XLCSV_EQUIV=1 python -m unittest tests.test_convert_equivalence -v
"""
from __future__ import annotations

import csv as csv_mod
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from tests._fixture import day_sheet, write_xlsx            # noqa: E402

#: 日報 4.54.5 で増えた列。**ここに出るものは想定内**
NEW_COLUMNS = {
    "集計": ["その他(分)"],
    "集計明細": ["作業停止④ 記号", "作業停止④ 時間(分)",
                 "作業停止⑤ 記号", "作業停止⑤ 時間(分)"],
    "停止内訳": ["休憩の時刻"],
}


def _read(path: Path) -> list[list[str]]:
    with path.open(encoding="utf-8-sig", newline="") as handle:
        return list(csv_mod.reader(handle))


@unittest.skipUnless(os.environ.get("XLCSV_EQUIV") == "1",
                     "Rust を組み立てるので、ふだんは飛ばします(XLCSV_EQUIV=1 で走ります)")
class ConvertEquivalenceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        built = subprocess.run(
            ["cargo", "build", "-q", "-p", "xlcsv-core", "--bin", "convert-dump"],
            cwd=ROOT / "src-tauri", capture_output=True, text=True, timeout=3600)
        if built.returncode:
            raise unittest.SkipTest(f"Rust を組み立てられません: {built.stderr[-400:]}")
        cls.exe = ROOT / "src-tauri" / "target" / "debug" / "convert-dump"

    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp())
        self.books = self.dir / "ブック"
        self.books.mkdir()
        # ラインを指して比べます(呼び名の違いを混ぜないため)
        write_xlsx(self.books / "1.xlsx", day_sheet("2026年8月26日", "HVC"),
                   name="2026年8月26日_HVC")
        write_xlsx(self.books / "2.xlsx", day_sheet("2026年8月27日", "HVC"),
                   name="2026年8月27日_HVC")

    def _python(self, out: Path, line: str = "HVC"):
        from converter import run

        return run.convert([self.books], out, line=line)

    def _rust(self, out: Path, line: str = "HVC") -> dict:
        done = subprocess.run(
            [str(self.exe), str(out), str(self.books), "--line", line],
            capture_output=True, text=True, timeout=600,
            env={**os.environ, "XLCSV_ROOT": str(ROOT)})
        self.assertEqual(done.returncode, 0, done.stderr[-500:])
        return json.loads(done.stdout)

    def test_読めた冊数とページと検算が同じ(self) -> None:
        mine = self._python(self.dir / "py")
        theirs = self._rust(self.dir / "rs")
        self.assertEqual(len(mine.files), len(theirs["files"]))
        self.assertEqual(len(mine.read_ok), theirs["read_ok"], "読めた冊数")
        self.assertEqual(len(mine.verified), theirs["verified"], "検算が合った冊数")
        for a, b in zip(mine.files, theirs["files"]):
            self.assertEqual(a.name, b["name"])
            self.assertEqual(a.report_date, b["report_date"], a.name)
            self.assertEqual(a.line, b["line"], a.name)
            self.assertEqual(a.pages, b["pages"], a.name)
            self.assertEqual(a.rows, b["rows"], a.name)
            self.assertEqual(a.verify.ok, b["verify"]["ok"], a.name)
            self.assertEqual(a.verify.summary(), b["verify"]["summary"], a.name)

    def test_出したCSVの違いは分かっているものだけ(self) -> None:
        py_dir, rs_dir = self.dir / "py", self.dir / "rs"
        self._python(py_dir)
        self._rust(rs_dir)
        mine = {str(p.relative_to(py_dir)).replace("\\", "/") for p in py_dir.rglob("*") if p.is_file()}
        theirs = {str(p.relative_to(rs_dir)).replace("\\", "/") for p in rs_dir.rglob("*") if p.is_file()}

        def kind(name: str) -> str:
            return Path(name).name.split("_")[0].split(".")[0]

        # 置き場所が変わるのは 計算内容 と CSVの読み方 だけ
        for name in mine - theirs:
            self.assertIn(kind(name), ("計算内容", "CSVの読み方"), f"消えたのは想定外: {name}")
        for name in theirs - mine:
            self.assertIn(kind(name), ("計算内容", "CSVの読み方"), f"増えたのは想定外: {name}")

        for name in sorted(mine & theirs):
            if not name.endswith(".csv"):
                continue
            a, b = _read(py_dir / name), _read(rs_dir / name)
            got = kind(name)
            extra = [c for c in b[0] if c not in a[0]]
            gone = [c for c in a[0] if c not in b[0]]
            self.assertEqual(gone, [], f"{name}: 消えた列")
            self.assertEqual(extra, NEW_COLUMNS.get(got, []), f"{name}: 増えた列")
            # **共通の列の中身は1つも変わらない**
            self.assertEqual(len(a), len(b), f"{name}: 行数")
            ia = {c: a[0].index(c) for c in a[0]}
            ib = {c: b[0].index(c) for c in a[0]}
            for number, (x, y) in enumerate(zip(a[1:], b[1:]), start=1):
                for column in a[0]:
                    self.assertEqual(x[ia[column]], y[ib[column]],
                                     f"{name}: {number}行目の「{column}」")

    def test_作業日の書き方を直してから渡す(self) -> None:
        """`2025/7/15` のブックも、両方が同じ日として読めること。"""
        odd = self.dir / "変な日付"
        odd.mkdir()
        cells = day_sheet("2026年8月26日", "HVC")
        cells["E1"] = "2026/8/26"
        write_xlsx(odd / "3.xlsx", cells, name="2026年8月26日_HVC")
        self.books = odd

        mine = self._python(self.dir / "py2")
        theirs = self._rust(self.dir / "rs2")
        self.assertEqual(mine.files[0].report_date, theirs["files"][0]["report_date"])
        self.assertEqual(mine.files[0].report_date, "2026年8月26日")
        self.assertIn("作業日を", mine.files[0].note)
        self.assertEqual(mine.files[0].note, theirs["files"][0]["note"])
