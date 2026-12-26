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

    def test_紙の中身の読み方が同じ(self) -> None:
        """**本物の形の紙**(all-tools が出したもの)を両方に読ませます。"""
        from tests._paper_sample import SAMPLE

        path = self.tmp / "印刷_2026年11月17日_L-1_1直_1.html"
        path.write_text(SAMPLE, encoding="utf-8")

        from converter import plate_paper

        mine = plate_paper.read(path)
        theirs = self._rust("紙読み", str(path))
        self.assertIsNotNone(mine)
        self.assertEqual(mine.columns, theirs["columns"], "見出しの組み立てが違います")
        self.assertEqual(mine.worker, theirs["worker"])
        self.assertEqual(mine.stamp, theirs["stamp"])
        self.assertEqual(mine.excluded, theirs["excluded"], "集計から除く印")
        self.assertEqual(len(mine.rows), len(theirs["rows"]), "打ってある行の数")
        for a, b in zip(mine.rows, theirs["rows"]):
            self.assertEqual(a, b)

    def test_ロットを探した結果が同じ(self) -> None:
        """共有DB・集計明細CSV・紙の3つから集めた結果をくらべます。"""
        from datetime import date

        from converter import plate_lot

        self._lot_fixtures()
        start, end = date(2026, 11, 1), date(2026, 11, 30)
        for lot, line in (("X71", "*"), ("ｘ７１", "*"), ("X7101", "*"),
                          ("X71", "L-1"), ("Z999", "*")):
            mine = plate_lot.search(self.base, [] if line == "*" else [line],
                                    start, end, lot, shared=self.db).as_dict()
            theirs = self._rust("ロット", str(self.base), line,
                                "2026-11-01", "2026-11-30", lot, str(self.db))
            for key in ("lot", "columns", "numeric", "rows", "keys", "total",
                        "shown", "summary", "warnings", "note", "scope",
                        "skipped", "files", "limit"):
                self.assertEqual(mine[key], theirs[key], f"{lot}/{line} の {key}")

    def test_ロット番号の直し方が同じ(self) -> None:
        """**全角・記号・丸数字まで同じに直るか。** ここがずれると当たりません。"""
        from converter import plate_lot

        for text in ("ｎ７１", " n71 ", "N7131T0123", "n-71", "①", "ｱ", "",
                     "Ⅳ7", "ｘ７１ｔ", "ﾊﾝｶｸ1", "ａ１２３４５６７８"):
            self.assertEqual(plate_lot.tidy_lot(text),
                             self._rust("ロット番号", text)["tidy"],
                             f"{text!r} の直し方が違います")

    def test_CSVに出すと1バイトも違わない(self) -> None:
        """画面と同じ行を書きます。**BOM・改行・並びまで**くらべます。"""
        import importlib.util
        from datetime import date

        from converter import plate_lot

        spec = importlib.util.spec_from_file_location(
            "突き合わせ", ROOT / "scripts" / "突き合わせ.py")
        突き合わせ = importlib.util.module_from_spec(spec)
        sys.modules["突き合わせ"] = 突き合わせ
        spec.loader.exec_module(突き合わせ)

        self._lot_fixtures()
        start, end = date(2026, 11, 1), date(2026, 11, 30)
        mine_dir, theirs_dir = self.tmp / "python版", self.tmp / "rust版"
        found = plate_lot.search(self.base, [], start, end, "X71", shared=self.db)
        plate_lot.write_csv(found, mine_dir, start=start, end=end)
        self._rust("ロットCSV", str(self.base), "*", "2026-11-01", "2026-11-30",
                   "X71", str(theirs_dir), str(self.db))
        report = 突き合わせ.compare(mine_dir, theirs_dir)
        self.assertTrue(report.ok, report.text())

    def _lot_fixtures(self) -> None:
        """集計明細CSV・紙・共有DBに、同じ日の別ページを置きます。"""
        import contextlib
        import csv
        import sqlite3

        from tests._paper_sample import SAMPLE

        # 集計明細CSV(1ページ目)
        folder = self.base / "L-1" / "集計" / "2026.11" / "17"
        folder.mkdir(parents=True, exist_ok=True)
        with (folder / "集計明細_2026-11-17_L-1.csv").open(
                "w", encoding="utf-8-sig", newline="") as handle:
            writer = csv.writer(handle)
            head = ["日付", "ライン", "直", "ページ", "行", "ロット№", "材・調質",
                    "製品寸法 厚×幅×丈", "検入枚数", "梱包作業時間 開始 時",
                    "梱包作業時間 開始 分", "梱包作業時間 終了 時",
                    "梱包作業時間 終了 分", "実績合計 枚数", "実績合計 重量",
                    "作業時間(分)", "作業者", "用途名", "納入先"]
            writer.writerow(head)
            writer.writerow(["2026-11-17", "L-1", "1直", "1", "1", "X7100",
                             "SS400", "3.2×1219×2438", "40", "08", "15", "09",
                             "40", "40", "2.40", "85", "山田", "用途A", "得意先A"])
            writer.writerow(["2026-11-17", "L-1", "1直", "1", "2", "Y1000",
                             "SS400", "3.2×1219×2438", "40", "", "", "", "",
                             "40", "2.40", "85", "山田", "", ""])
        # 紙(2ページ目 ── 集計に無いページ。「自動」の印つき)
        paper = self.base / "L-1" / "印刷" / "2026.11" / "17"
        paper.mkdir(parents=True, exist_ok=True)
        (paper / "印刷_2026年11月17日_L-1_1直_1.html").write_text(SAMPLE, encoding="utf-8")
        (paper / "印刷_2026年11月17日_L-1_2直_1.html").write_text(SAMPLE, encoding="utf-8")

        # 共有の日報データ(3直ぶん。集計にも紙にも無いページ)
        with contextlib.closing(sqlite3.connect(self.db)) as conn:
            conn.execute('DROP TABLE IF EXISTS "T_日報ヘッダー_L-1"')
            conn.execute('DROP TABLE IF EXISTS "T_日報明細_L-1"')
            conn.execute('CREATE TABLE "T_日報ヘッダー_L-1"'
                         ' (報告日 TEXT, ライン TEXT, 直 TEXT, 頁 TEXT,'
                         '  担当者 TEXT, 昼勤 TEXT, 理由 TEXT)')
            conn.execute('INSERT INTO "T_日報ヘッダー_L-1" VALUES'
                         ' ("2026年11月17日", "L-1", "3直", "1", "佐藤", "有", "")')
            conn.execute('CREATE TABLE "T_日報明細_L-1"'
                         ' (報告日 TEXT, ライン TEXT, 直 TEXT, 頁 TEXT, 行番号 REAL,'
                         '  LOT TEXT, ZAI TEXT, KEN REAL, CON REAL, WEI REAL,'
                         '  TIM REAL, Others2 TEXT, Others3 TEXT)')
            conn.execute('INSERT INTO "T_日報明細_L-1" VALUES'
                         ' ("2026年11月17日", "L-1", "3直", "1", 1.0, "X7199",'
                         '  "SS400", 40.0, 40.0, 2.4, 85.0, "用途B", "得意先B")')
            conn.commit()

    def test_紙探しはpython版と同じ答え(self) -> None:
        from datetime import date

        from converter import plate_paper

        for shift, page in (("1直", "2"), ("1直", "02"), ("3直", "2"), ("1直", "9")):
            mine = plate_paper.find_page(self.base, "L-1", date(2026, 11, 17), shift, page)
            theirs = self._rust("紙", str(self.base), "L-1", "2026-11-17", shift, page)
            self.assertEqual(str(mine or ""), theirs["path"], f"{shift} {page}")
