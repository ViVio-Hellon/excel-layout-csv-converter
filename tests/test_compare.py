"""突き合わせ(Python版 と Rust版 の出力を1バイトずつ見る)の試験

**この道具が間違っていると、ずれに気づけません。** だから道具のほうを
先に試験します(`docs/Rust移行_設計.md` §2)。
"""
from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
_spec = importlib.util.spec_from_file_location("突き合わせ", ROOT / "scripts" / "突き合わせ.py")
突き合わせ = importlib.util.module_from_spec(_spec)
# dataclass は sys.modules から自分の居場所を引きます(登録しないと落ちます)
sys.modules["突き合わせ"] = 突き合わせ
assert _spec.loader
_spec.loader.exec_module(突き合わせ)


class CompareTests(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp())
        self.kept = self.dir / "控え"
        self.fresh = self.dir / "いま"
        for place in (self.kept, self.fresh):
            (place / "LS" / "集計" / "2026.08").mkdir(parents=True)

    def _write(self, where: Path, name: str, text: str) -> None:
        (where / name).write_text(text, encoding="utf-8-sig", newline="\r\n")

    def test_同じなら同じと言う(self) -> None:
        for place in (self.kept, self.fresh):
            self._write(place, "LS/集計/2026.08/集計_2026-08-23_LS.csv", "日付,枚数\n2026-08-23,120\n")
        report = 突き合わせ.compare(self.kept, self.fresh)
        self.assertTrue(report.ok)
        self.assertEqual(len(report.same), 1)

    def test_1バイト違えば違うと言う(self) -> None:
        self._write(self.kept, "a.csv", "日付,枚数\n2026-08-23,120\n")
        self._write(self.fresh, "a.csv", "日付,枚数\n2026-08-23,121\n")
        report = 突き合わせ.compare(self.kept, self.fresh)
        self.assertFalse(report.ok)
        self.assertIn("2行目", report.differences[0].at)
        self.assertIn("120", report.differences[0].at)
        self.assertIn("121", report.differences[0].at)

    def test_BOMの有無も違いとして出す(self) -> None:
        """**BOM が落ちると Excel で文字化けします。** 見逃しません。"""
        (self.kept / "a.csv").write_bytes("日付\n".encode("utf-8-sig"))
        (self.fresh / "a.csv").write_bytes("日付\n".encode("utf-8"))
        self.assertFalse(突き合わせ.compare(self.kept, self.fresh).ok)

    def test_改行が変わっても違いとして出す(self) -> None:
        (self.kept / "a.csv").write_bytes(b"x\r\n")
        (self.fresh / "a.csv").write_bytes(b"x\n")
        report = 突き合わせ.compare(self.kept, self.fresh)
        self.assertFalse(report.ok)
        self.assertIn("大きさが違います", report.differences[0].reason)

    def test_本数が違えば片方にしかないと言う(self) -> None:
        (self.kept / "a.csv").write_bytes(b"x")
        (self.fresh / "a.csv").write_bytes(b"x")
        (self.fresh / "b.csv").write_bytes(b"y")
        report = 突き合わせ.compare(self.kept, self.fresh)
        self.assertFalse(report.ok)
        self.assertEqual(report.differences[0].name, "b.csv")
        self.assertIn("増えています", report.differences[0].reason)

    def test_使い方を間違えたら案内を出す(self) -> None:
        self.assertEqual(突き合わせ.main(["くらべる"]), 2)
        self.assertEqual(突き合わせ.main(["なにか", "a", "b"]), 2)
