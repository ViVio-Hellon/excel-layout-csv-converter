r"""**Python版と Rust版が同じものを出すか** ── 板集計の読み取り(第1段)

速報(`test_flash_equivalence.py`)と同じやり方で、

    同じ参照パス・同じ共有DB ─┬→ app/routes/plate.py(`/api/plate`)─→ JSON(A)
                              └→ core/src/{plate_source,report_db}.rs ─→ JSON(B)

をくらべます。「日報を見る」(紙探し)も、**同じ道が出るか**を見ます。

Rust を組み立てるので、ふだんは飛ばします(CI の「Rust の試験」で走ります)。

    XLCSV_EQUIV=1 python -m unittest tests.test_plate_equivalence -v
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

from tests._web import WebCase                         # noqa: E402


def _lines(base: Path, line: str, month: str, day: str) -> None:
    folder = base / line / "集計" / month / day
    folder.mkdir(parents=True, exist_ok=True)
    (folder / f"集計_{month.replace('.', '-')}-{day.zfill(2)}_{line}.csv").write_text(
        "日付,枚数\n", encoding="utf-8-sig")


def _paper(base: Path, line: str, month: str, day: str, name: str) -> Path:
    folder = base / line / "印刷" / month / day
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / name
    path.write_text("<html>日報</html>", encoding="utf-8")
    return path


@unittest.skipUnless(os.environ.get("XLCSV_EQUIV") == "1",
                     "Rust を組み立てるので、ふだんは飛ばします(XLCSV_EQUIV=1 で走ります)")
class PlateEquivalenceTests(WebCase):
    """ラインの一覧・期間の既定・共有DBの札・紙探しを突き合わせます。"""

    @classmethod
    def setUpClass(cls) -> None:
        built = subprocess.run(
            ["cargo", "build", "-q", "-p", "xlcsv-core", "--bin", "plate-dump"],
            cwd=ROOT / "src-tauri", capture_output=True, text=True, timeout=1800)
        if built.returncode:
            raise unittest.SkipTest(f"Rust を組み立てられません: {built.stderr[-400:]}")
        cls.exe = ROOT / "src-tauri" / "target" / "debug" / "plate-dump"

    def setUp(self) -> None:
        super().setUp()
        self.base = self.tmp / "板データ"
        # 集計があるライン(日付は月をまたぎ、1日と19日の並びも見ます)
        for month, day in (("2026.11", "1"), ("2026.11", "19"), ("2026.12", "3")):
            _lines(self.base, "L-1", month, day)
        _lines(self.base, "L_2_A", "2026.11", "17")
        # 集計が無いライン(紙だけ)と、持ちもののフォルダ
        (self.base / "L-9" / "印刷").mkdir(parents=True)
        (self.base / "配布設定").mkdir(parents=True)
        self.paper = _paper(self.base, "L-1", "2026.11", "17",
                            "印刷_2026年11月17日_L-1_1直_2.html")

        self.db = self.tmp / "日報データ.sqlite3"
        import contextlib
        import sqlite3
        with contextlib.closing(sqlite3.connect(self.db)) as conn:
            for line in ("L-1", "LS"):
                conn.execute(f'CREATE TABLE "T_日報ヘッダー_{line}" (報告日 TEXT)')
                conn.execute(f'CREATE TABLE "T_日報明細_{line}" (報告日 TEXT, LOT TEXT)')
            conn.commit()

    def _rust(self, *args: str) -> dict:
        done = subprocess.run([str(self.exe), *args], capture_output=True,
                              text=True, timeout=120)
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def test_一覧と期間と共有の札が同じ(self) -> None:
        screen = self.claim()
        self.settings(screen, plate_dir=str(self.base), report_db=str(self.db))
        status, mine = self.request("GET", "/api/plate", screen_id=screen)
        self.assertEqual(status, 200, mine)

        theirs = self._rust("一覧", str(self.base), str(self.db))
        self.assertEqual(mine["lines"], theirs["lines"], "ラインの一覧が違います")
        # **既定の期間**(いちばん新しい日から1か月ぶん。字の順ではない)
        self.assertEqual(mine["span"], theirs["span"], "既定の期間が違います")
        self.assertEqual(mine["max_days"], theirs["max_days"])
        self.assertEqual(mine["shared"]["ok"], theirs["shared"]["ok"])
        self.assertEqual(mine["shared"]["lines"], theirs["shared"]["lines"])
        self.assertEqual(mine["shared"]["reason"], theirs["shared"]["reason"])

    def test_共有DBが無いときの言い方も同じ(self) -> None:
        screen = self.claim()
        missing = self.tmp / "まだ無い.sqlite3"
        self.settings(screen, plate_dir=str(self.base), report_db=str(missing))
        _status, mine = self.request("GET", "/api/plate", screen_id=screen)
        theirs = self._rust("一覧", str(self.base), str(missing))
        self.assertFalse(theirs["shared"]["ok"])
        self.assertEqual(mine["shared"]["reason"], theirs["shared"]["reason"])

    def test_日報を見るで同じ紙に当たる(self) -> None:
        got = self._rust("紙", str(self.base), "L-1", "2026-11-17", "1直", "2")
        self.assertEqual(got["path"], str(self.paper))
        # 頁は `02` でも同じ紙、無い直は空
        self.assertEqual(
            self._rust("紙", str(self.base), "L-1", "2026-11-17", "1直", "02")["path"],
            str(self.paper))
        self.assertEqual(
            self._rust("紙", str(self.base), "L-1", "2026-11-17", "3直", "2")["path"], "")

    def test_紙探しはpython版と同じ答え(self) -> None:
        from datetime import date

        from converter import plate_paper

        for shift, page in (("1直", "2"), ("1直", "02"), ("3直", "2"), ("1直", "9")):
            mine = plate_paper.find_page(self.base, "L-1", date(2026, 11, 17), shift, page)
            theirs = self._rust("紙", str(self.base), "L-1", "2026-11-17", shift, page)
            self.assertEqual(str(mine or ""), theirs["path"], f"{shift} {page}")
