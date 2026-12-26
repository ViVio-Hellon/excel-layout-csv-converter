r"""ライン速報を読む(日報管理ツールが書いたものを、そのまま出す)

    all-tools に速報の仕組みが追加されました
    本ツールでも速報を表示させてください

向こう(`nippou/services/flash_report.py` v4.54.0)は**直を保存するたび**に
`<置き場所>\<ライン>.json` を上書きします。こちらは**読むだけ**なので、
試験も「向こうが書く形のファイルを置いて、読めるか」で確かめます。
"""
from __future__ import annotations

import json
import sys
import unittest
from datetime import datetime, timedelta
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from converter import flash_report, user_settings      # noqa: E402
from tests._web import WebCase                         # noqa: E402

#: 向こうが書く形そのまま(README v4.54.0 の例)
SAMPLE = {
    "line": "L-1",
    "date": "2026-11-26",
    "date_label": "2026年11月26日",
    "shift": "2直",
    "shift_count": 120.0,
    "shifts": {"1直": 140.0, "2直": 120.0},
    "day_total": 260.0,
    "target": 140.0,
    "diff": 120.0,
    "updated_at": "2026-11-26T16:05:12",
}


def put(folder: Path, name: str, body: dict) -> Path:
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / f"{name}.json"
    path.write_text(json.dumps(body, ensure_ascii=False), encoding="utf-8")
    return path


class ReadTests(WebCase):
    def setUp(self) -> None:
        super().setUp()
        self.base = self.tmp / "速報"
        self.base.mkdir()
        self.now = datetime(2026, 11, 26, 16, 20, 0)

    def test_向こうが書いた形をそのまま読める(self) -> None:
        put(self.base, "L-1", SAMPLE)
        found, problem = flash_report.read(self.base, now=self.now)
        self.assertEqual(problem, "")
        self.assertEqual(len(found), 1)
        one = found[0]
        self.assertEqual(one.line, "L-1")
        self.assertEqual(one.shift, "2直")
        self.assertEqual(one.day_total, 260.0)
        self.assertEqual(one.shifts, {"1直": 140.0, "2直": 120.0})
        self.assertEqual(one.diff, 120.0)
        self.assertEqual(one.age_minutes, 14)      # 16:05:12 → 16:20
        self.assertFalse(one.stale)
        self.assertEqual(one.as_dict()["age_text"], "14分前")

    def test_ライン順に並べる(self) -> None:
        for name in ("L-3", "L-1", "L-2"):
            put(self.base, name, dict(SAMPLE, line=name))
        found, _problem = flash_report.read(self.base, now=self.now)
        self.assertEqual([one.line for one in found], ["L-1", "L-2", "L-3"])

    def test_古いものには印を付ける(self) -> None:
        """速報は**止まっていても同じ顔**をしています。"""
        old = self.now - timedelta(minutes=flash_report.STALE_MINUTES + 5)
        put(self.base, "L-1",
            dict(SAMPLE, updated_at=old.isoformat(timespec="seconds")))
        found, _problem = flash_report.read(self.base, now=self.now)
        self.assertTrue(found[0].stale)
        self.assertEqual(found[0].as_dict()["age_text"], "1時間35分前")

    def test_壊れた1つで全部を見えなくしない(self) -> None:
        put(self.base, "L-1", SAMPLE)
        (self.base / "L-2.json").write_text("{壊れ", encoding="utf-8")
        (self.base / "L-3.json").write_text("[1, 2]", encoding="utf-8")
        found, problem = flash_report.read(self.base, now=self.now)
        self.assertEqual(problem, "")
        self.assertEqual([one.line for one in found], ["L-1"])

    def test_無い欄は無いまま(self) -> None:
        """版が違う速報でも、**出せるところまで**出します。"""
        put(self.base, "L-9", {"line": "L-9", "day_total": 10})
        found, _problem = flash_report.read(self.base, now=self.now)
        one = found[0]
        self.assertEqual(one.day_total, 10.0)
        self.assertIsNone(one.target)
        self.assertIsNone(one.diff)                # 目標が無ければ差も出さない
        self.assertIsNone(one.age_minutes)
        self.assertEqual(one.as_dict()["age_text"], "")
        self.assertFalse(one.stale)                # 時刻が読めないだけ

    def test_目標との差は書かれていなければこちらで出す(self) -> None:
        body = dict(SAMPLE)
        body.pop("diff")
        put(self.base, "L-1", body)
        found, _problem = flash_report.read(self.base, now=self.now)
        self.assertEqual(found[0].diff, 120.0)

    def test_0と無いは違う(self) -> None:
        put(self.base, "L-1", dict(SAMPLE, day_total=0, target=None))
        found, _problem = flash_report.read(self.base, now=self.now)
        self.assertEqual(found[0].day_total, 0.0)
        self.assertIsNone(found[0].target)

    def test_置き場所が無ければそう言う(self) -> None:
        found, problem = flash_report.read(self.tmp / "まだ無い")
        self.assertEqual(found, [])
        self.assertIn("見つかりません", problem)

    def test_空ならあちらの設定を合わせてもらう(self) -> None:
        found, problem = flash_report.read(self.base)
        self.assertEqual(found, [])
        self.assertIn("ライン速報の置き場所", problem)

    def test_読むだけで何も書かない(self) -> None:
        put(self.base, "L-1", SAMPLE)
        before = sorted(p.name for p in self.base.iterdir())
        flash_report.read(self.base, now=self.now)
        self.assertEqual(sorted(p.name for p in self.base.iterdir()), before)


class RouteTests(WebCase):
    def setUp(self) -> None:
        super().setUp()
        self.base = self.tmp / "速報"
        self.base.mkdir()

    def ask(self):
        return self.request("GET", "/api/flash", screen_id=self.claim())

    def test_設定していなければ断らずに言うだけ(self) -> None:
        """**無くても板集計は使えます** ── 困りごとを返して終わります。"""
        status, data = self.ask()
        self.assertEqual(status, 200)
        self.assertFalse(data["ok"])
        self.assertIn("未設定", data["problem"])
        self.assertEqual(data["lines"], [])

    def test_読める(self) -> None:
        put(self.base, "L-1", SAMPLE)
        user_settings.save({"flash_dir": str(self.base)})
        status, data = self.ask()
        self.assertEqual(status, 200)
        self.assertTrue(data["ok"])
        self.assertEqual(data["dir"], str(self.base))
        self.assertEqual(data["lines"][0]["line"], "L-1")
        self.assertEqual(data["lines"][0]["day_total"], 260.0)
        self.assertIn("age_text", data["lines"][0])
        self.assertEqual(data["stale_minutes"], flash_report.STALE_MINUTES)

    def test_配布設定で配れる(self) -> None:
        """1台で決めて配るもの ── 端末ごとに打つと必ず打ち漏れが出ます。"""
        from converter import distribution
        self.assertIn("flash_dir", distribution.ITEMS)
        self.assertIn("flash_dir", distribution.DEFAULT_ITEMS)


if __name__ == "__main__":
    unittest.main()


class GateTests(WebCase):
    r"""移行中の門番(`/api/gate`)── **守りは1か所**のまま

    口を1つずつ Rust へ移していますが、合言葉・画面の錠・心拍は Python 側
    ただ1つに置いています。Rust が答える口は、答える前にここを通します。
    """

    def test_画面を持っていれば通る(self) -> None:
        screen = self.claim()
        status, data = self.request("GET", "/api/gate", screen_id=screen)
        self.assertEqual(status, 200)
        self.assertTrue(data["ok"])

    def test_画面を持っていなければ断る(self) -> None:
        """**Rust 側はこの断りをそのまま画面へ返します**(言い回しも同じ)。"""
        status, data = self.request("GET", "/api/gate")
        self.assertEqual(status, 409)
        self.assertTrue(data.get("screen_lost"))

    def test_合言葉が違えば断る(self) -> None:
        status, data = self.request("GET", "/api/gate", token="ちがいます")
        self.assertEqual(status, 401)
        self.assertFalse(data["ok"])

    def test_通ると心拍になる(self) -> None:
        """門番を通った操作は**生存確認を兼ねます**(画面が締め出されません)。"""
        from converter import screen_lock

        screen = self.claim()
        screen_lock.LOCK.beat(screen)
        self.request("GET", "/api/gate", screen_id=screen)
        # 門番を通ったあとも、同じ画面がそのまま使えます
        status, _ = self.request("GET", "/api/gate", screen_id=screen)
        self.assertEqual(status, 200)
