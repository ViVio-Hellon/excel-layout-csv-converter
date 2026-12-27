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


#: **ラインの呼び名は日報 4.54.5 で変わりました**(いまの版 → 新しい版)。
#: 共通部品(`nippou_core::lines`)が返すのは日報の正規の呼び名です
NEW_LINE_NAME = {"LS": "機側", "L1": "L-1", "TOT": "トット", "BALA": "バランサー",
                 "MARU": "中板"}


def _new_line(name: str) -> str:
    return NEW_LINE_NAME.get(name, name)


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
                # ラインの呼び名だけ、新しい版の字に直してから比べます
                a = dict(a, line=_new_line(a["line"]))
                self.assertEqual(a, b, f"{book.name} の点検")

    def test_拾った行と埋め方が同じ(self) -> None:
        books = [self.coil, self.plate, self.two]
        mine = tally.build([str(one) for one in books])
        theirs = self._rust("拾う", str(self.dir / "rust出力"), *[str(b) for b in books])
        self.assertEqual(mine.rows, theirs["rows"], "拾った行(埋めたあと)")
        self.assertEqual([_new_line(one) for one in mine.lines], theirs["lines"],
                         "行ごとのライン(呼び名は新しい版の字)")
        self.assertEqual(
            [(s.sheet, _new_line(s.line), s.rows, s.last_row, s.skipped, s.note)
             for s in mine.sheets],
            [(s["sheet"], s["line"], s["rows"], s["last_row"], s["skipped"], s["note"])
             for s in theirs["sheets"]],
            "1枚ずつの結果")

    def test_集計明細CSVを材料にしたときも同じ(self) -> None:
        """変換が出した**集計明細CSVと停止内訳CSV**を材料にして比べます。

        新しい版の集計明細は44列、いまの版は40列ですが、**どちらを入れても
        同じ行が出る**ことを見ます(列が増えても素通りする読み方)。
        """
        import csv as csv_mod

        folder = self.dir / "材料"
        folder.mkdir()
        detail = folder / "集計明細_2026-08-26_HVC.csv"
        stops = folder / "停止内訳_2026-08-26_HVC.csv"
        head = ["日付", "ライン", "直", "ページ", "行", "係数処理ﾛｯﾄ数", "ロット№",
                "材・調質", "製品寸法 厚×幅×丈", "検入枚数", "梱包作業時間 開始 時",
                "梱包作業時間 開始 分", "梱包作業時間 終了 時", "梱包作業時間 終了 分",
                "作業人数", "合紙", "梱包数量 個装単位 枚数", "梱包数量 梱包単位 包数",
                "ＶＣ種別 両面・片面", "etc 反転・EX etc", "作業停止① 記号",
                "作業停止① 時間(分)", "作業停止② 記号", "作業停止② 時間(分)",
                "作業停止③ 記号", "作業停止③ 時間(分)", "実績合計 枚数", "実績合計 重量",
                "作業時間(分)", "単重", "用途コード", "用途名", "納入先", "包装仕様書No",
                "コイル縦割", "コイル横縦割", "作業者", "昼稼働", "作業コメント", "引当番号"]
        at = {name: index for index, name in enumerate(head)}
        def row(**values):
            line = [""] * len(head)
            for name, value in values.items():
                line[at[name.replace("_", " ")]] = value
            return line
        with detail.open("w", encoding="utf-8-sig", newline="") as handle:
            writer = csv_mod.writer(handle)
            writer.writerow(head)
            writer.writerow(row(**{"日付": "2026年8月26日", "ライン": "HVC", "直": "1直",
                                   "ページ": "1", "行": "1", "ロット№": "A111111",
                                   "梱包作業時間 終了 時": "9", "作業停止① 記号": "0",
                                   "作業停止① 時間(分)": "30", "作業停止② 記号": "タ",
                                   "作業停止② 時間(分)": "20", "実績合計 枚数": "10"}))
            writer.writerow(row(**{"日付": "2026年8月26日", "ライン": "HVC", "直": "1直",
                                   "ページ": "1", "行": "2", "ロット№": "A222222",
                                   "梱包作業時間 終了 時": "10", "実績合計 枚数": "20"}))
        with stops.open("w", encoding="utf-8-sig", newline="") as handle:
            writer = csv_mod.writer(handle)
            writer.writerow(["日付", "ライン", "直", "区分", "分類", "記号", "内訳",
                             "ページ", "行", "LOTNO", "停止の位置", "回数",
                             "停止時間(分)", "その直の停止に占める割合(%)"])
            writer.writerow(["2026年8月26日", "HVC", "1直", "1件ずつ", "設備停止", "0",
                             "朝礼", "1", "1", "A111111", "作業停止①", "1", "30", "60"])

        from converter import tally as py_tally

        mine = py_tally.build([str(detail), str(stops)])
        theirs = self._rust("拾う", str(self.dir / "rs材料"), str(detail), str(stops))
        self.assertEqual(mine.rows, theirs["rows"], "拾った行")
        self.assertEqual([_new_line(one) for one in mine.lines], theirs["lines"])
        self.assertEqual(
            [(s.kind, s.rows, s.skipped, s.note) for s in mine.sheets],
            [(k, s["rows"], s["skipped"], s["note"])
             for s, k in zip(theirs["sheets"], [s.kind for s in mine.sheets])],
            "1本ずつの結果(行数・飛ばした理由・知らせ)")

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
        # ファイル名にラインが入るので、いまの版のほうを新しい呼び名へ直します
        # (**中身は同じ**で、名前だけが 機側データ集計_LS_… → _機側_… に変わります)
        for path in list(mine_dir.glob("*.csv")):
            parts = path.name.split("_")
            if len(parts) >= 3:
                parts[1] = _new_line(parts[1])
                path.rename(path.with_name("_".join(parts)))
        report = 突き合わせ.compare(mine_dir, theirs_dir)
        self.assertTrue(report.ok, report.text())
