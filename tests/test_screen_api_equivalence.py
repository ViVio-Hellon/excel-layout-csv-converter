r"""**Python版と Rust版が同じものを出すか** ── 画面の口(第5段(2))

移した口を1つずつ、同じ置き場所・同じ設定で呼び、**答えをくらべます**。

    同じ置き場所 ─┬→ app/routes/*.py(Python)      ─→ JSON(A)
                  └→ src-tauri/core/src/router.rs ─→ JSON(B)

Rust を組み立てる必要があるので、**ふだんは飛ばします**。CI の
「Rust の試験」(Linux)で `XLCSV_EQUIV=1` を付けて走ります。

    XLCSV_EQUIV=1 python -m unittest tests.test_screen_api_equivalence -v

**Python を外したあとは、この試験も外します** ── そのときは Rust 側の
試験(`cargo test`)と、画面を押して通す試験が受け持ちます。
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

from tests._isolation import ensure_isolated       # noqa: E402

ensure_isolated()

from tests._web import WebCase                     # noqa: E402

#: くらべない項目(置き場所や時刻など、同じになりようがないもの)
DROP = {"logs", "elapsed", "id", "started_at", "finished_at"}


def strip(found):
    """くらべる前に、**同じになりようがないもの**を落とします。"""
    if isinstance(found, dict):
        return {k: strip(v) for k, v in found.items() if k not in DROP}
    if isinstance(found, list):
        return [strip(one) for one in found]
    return found


@unittest.skipUnless(os.environ.get("XLCSV_EQUIV") == "1",
                     "Rust を組み立てるので、ふだんは飛ばします(XLCSV_EQUIV=1 で走ります)")
class ScreenApiEquivalenceTests(WebCase):
    """移した口が、**1項目も違わない**ことを見ます。"""

    @classmethod
    def setUpClass(cls) -> None:
        built = subprocess.run(
            ["cargo", "build", "-q", "-p", "xlcsv-core", "--bin", "api-dump"],
            cwd=ROOT / "src-tauri", capture_output=True, text=True, timeout=1800)
        if built.returncode:
            raise unittest.SkipTest(f"Rust を組み立てられません: {built.stderr[-400:]}")
        cls.exe = ROOT / "src-tauri" / "target" / "debug" / "api-dump"

    def setUp(self) -> None:
        super().setUp()
        self.screen = ""
        # Python 側は**画面を持っていないと断ります**(Rust 側は api-dump が
        # 自分で受け取ります)。同じ土俵に乗せるため、ここで1枚受け取ります
        self.screen = self.claim()

    def request(self, method, path, payload=None, **rest):  # type: ignore[override]
        if self.screen:
            rest.setdefault("screen_id", self.screen)
        return super().request(method, path, payload, **rest)

    def _rust(self, method: str, path: str, body: dict | None = None) -> dict:
        done = subprocess.run(
            [str(self.exe), method, path, json.dumps(body or {}, ensure_ascii=False)],
            capture_output=True, text=True, timeout=300,
            env={**os.environ, "XLCSV_ROOT": str(ROOT)})
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def test_設定は同じものを返す(self) -> None:
        status, mine = self.request("GET", "/api/settings")
        theirs = self._rust("GET", "/api/settings")
        self.assertEqual(status, 200)
        self.assertEqual(theirs["status"], 200)
        a, b = strip(mine), strip(theirs["body"])
        # 停止内訳の言い回しは、読めないときの文まで同じにします
        self.assertEqual(a["stop_reasons"]["ok"], b["stop_reasons"]["ok"])
        self.assertEqual(a["settings"], b["settings"])
        self.assertEqual(a["problems"], b["problems"])
        self.assertEqual([one["key"] for one in a["paths"]],
                         [one["key"] for one in b["paths"]])
        for x, y in zip(a["paths"], b["paths"]):
            self.assertEqual(x["label"], y["label"], x["key"])
            self.assertEqual(x["exists"], y["exists"], x["key"])
            self.assertEqual(x["note"], y["note"], x["key"])
        self.assertEqual(a["distribution"]["items"], b["distribution"]["items"])

    def test_受け取り置き場は同じものを返す(self) -> None:
        for kind in ("convert", "tally"):
            with self.subTest(kind=kind):
                status, mine = self.request("GET", f"/api/input?kind={kind}")
                theirs = self._rust("GET", f"/api/input?kind={kind}")
                self.assertEqual(status, 200)
                self.assertEqual(strip(mine), strip(theirs["body"]))

    def test_知らない受け取り先は同じ断り(self) -> None:
        status, mine = self.request("GET", "/api/input?kind=なにか")
        theirs = self._rust("GET", "/api/input?kind=なにか")
        self.assertEqual(status, 400)
        self.assertEqual(theirs["status"], 400)
        self.assertEqual(mine["reason"], theirs["body"]["reason"])
        self.assertEqual(mine["detail"], theirs["body"]["detail"])

    def test_仕事の様子は同じ形(self) -> None:
        status, mine = self.request("GET", "/api/job")
        theirs = self._rust("GET", "/api/job")
        self.assertEqual(status, 200)
        a, b = strip(mine["job"]), strip(theirs["body"]["job"])
        self.assertEqual(sorted(a), sorted(b), "項目の名前がそろっていません")
        self.assertEqual(a, b)

    def test_始められないときの断りも同じ(self) -> None:
        """出力先が未設定なら、**同じ理由で**断ります。"""
        status, mine = self.request("POST", "/api/job/start", {"source": "intake"})
        theirs = self._rust("POST", "/api/job/start", {"source": "intake"})
        self.assertEqual(status, 400)
        self.assertEqual(theirs["status"], 400)
        self.assertEqual(mine["reason"], theirs["body"]["reason"])
        self.assertEqual(mine["detail"], theirs["body"]["detail"])
