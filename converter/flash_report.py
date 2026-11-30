r"""ライン速報 ── 日報管理ツールが書いた「今の枚数」を読んで出す

【何のためのものか】
日報管理ツール(all-tools v4.54.0)は、**直を保存するたび**に、その
ラインの今の様子を小さなJSONで書き出します。

    <置き場所>\L-1.json
    <置き場所>\L-2.json   …ラインごとに1つ、上書き

    「日報にて枚数入力時、リアルタイムでライン毎に枚数カウントを
      把握したい」

**本ツールは読むだけ**です。書くのはあちら、出すのはこちら ── 板集計の
頭に、いま流れている枚数を出します(集計CSVは直が終わってから出るので、
途中の様子はここでしか分かりません)。

【中身】あちらが書く形そのままです。**無い欄は無いまま**扱います
(版が違う速報でも、出せるところまで出します)。

    {
      "line": "L-1",            ライン
      "date": "2026-11-26",     報告日(3直は始まった日)
      "date_label": "2026年11月26日",
      "shift": "2直",           いま保存した直
      "shift_count": 120.0,     その直の枚数
      "shifts": {"1直": 140.0, "2直": 120.0},
      "day_total": 260.0,       その日の合計
      "target": 140.0,          1日の目標(無ければ null)
      "diff": 120.0,            合計 - 目標(無ければ null)
      "updated_at": "2026-11-26T16:05:12"
    }

【古さを必ず出す】
速報は**止まっていても同じ顔**をしています ── 共有が切れた・あちらが
落ちた・そのラインが今日は動いていない、のどれでも「最後に書かれた
数字」がそのまま残ります。数字だけ見せると、止まった数字を今の数字と
読み違えます。なので**何分前に書かれたか**を必ず添え、しばらく動いて
いないものには印を付けます。

【読めなくても困らせない】
壊れたファイル・知らない形は**その1つだけ**を飛ばして、残りを出します
(1台の端末が妙なものを置いたせいで、全ラインが見えなくなるのは困ります)。
"""
from __future__ import annotations

import json
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

from .logging_utils import get_logger

log = get_logger("flash")

#: 1回に読むファイルの数の上限。ラインの数だけのはずですが、同じ
#: フォルダに別のものが溜まっていても止まらないように歯止めを置きます
MAX_FILES = 60

#: これだけ経っていたら「止まっているかもしれない」印を付けます(分)
STALE_MINUTES = 90

#: 数字の欄(無いときは `None` のまま持ちます ── 0 と「無い」は違います)
_NUMBERS = ("shift_count", "day_total", "target", "diff")


@dataclass
class Flash:
    """1ラインぶんの速報。**画面はこれを写すだけ**です。"""

    line: str = ""
    date: str = ""
    date_label: str = ""
    shift: str = ""
    shift_count: float | None = None
    shifts: dict[str, float] = field(default_factory=dict)
    day_total: float | None = None
    target: float | None = None
    diff: float | None = None
    updated_at: str = ""
    #: 書かれてから何分経ったか(時計が読めなければ `None`)
    age_minutes: int | None = None
    stale: bool = False
    file: str = ""

    def as_dict(self) -> dict:
        return {"line": self.line, "date": self.date,
                "date_label": self.date_label, "shift": self.shift,
                "shift_count": self.shift_count, "shifts": self.shifts,
                "day_total": self.day_total, "target": self.target,
                "diff": self.diff, "updated_at": self.updated_at,
                "age_minutes": self.age_minutes, "stale": self.stale,
                "age_text": age_text(self.age_minutes), "file": self.file}


def age_text(minutes: int | None) -> str:
    """「3分前」「2時間10分前」。**数字だけ出さない**ための言葉。"""
    if minutes is None:
        return ""
    if minutes < 1:
        return "たった今"
    if minutes < 60:
        return f"{minutes}分前"
    hours, rest = divmod(minutes, 60)
    if hours < 24:
        return f"{hours}時間{rest}分前" if rest else f"{hours}時間前"
    days, hours = divmod(hours, 24)
    return f"{days}日前"


def _number(value) -> float | None:
    """数にする。**無い・空は `None`**(0 と区別します)。"""
    if value is None or value == "":
        return None
    try:
        found = float(value)
    except (TypeError, ValueError):
        return None
    return round(found, 1)


def _minutes_since(text: str, now: datetime | None = None) -> int | None:
    try:
        when = datetime.fromisoformat(str(text))
    except (TypeError, ValueError):
        return None
    gap = (now or datetime.now()) - when
    return max(0, int(gap.total_seconds() // 60))


def read_one(path: Path, *, now: datetime | None = None) -> Flash | None:
    """1つ読む。読めない・形が違うものは `None`(**捨てて続けます**)。"""
    try:
        raw = json.loads(path.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError) as exc:
        log.info("ライン速報を読めませんでした: %s (%s)", path, exc)
        return None
    if not isinstance(raw, dict):
        return None
    shifts: dict[str, float] = {}
    found = raw.get("shifts")
    if isinstance(found, dict):
        for name, value in found.items():
            number = _number(value)
            if number is not None:
                shifts[str(name)] = number
    one = Flash(
        line=str(raw.get("line") or path.stem),
        date=str(raw.get("date") or ""),
        date_label=str(raw.get("date_label") or raw.get("date") or ""),
        shift=str(raw.get("shift") or ""),
        shifts=shifts,
        updated_at=str(raw.get("updated_at") or ""),
        file=str(path),
    )
    for name in _NUMBERS:
        setattr(one, name, _number(raw.get(name)))
    # 目標との差は、あちらが書いていなければこちらで出します
    if one.diff is None and one.target and one.day_total is not None:
        one.diff = round(one.day_total - one.target, 1)
    one.age_minutes = _minutes_since(one.updated_at, now)
    one.stale = one.age_minutes is not None and one.age_minutes >= STALE_MINUTES
    return one


def read(base: Path, *, now: datetime | None = None) -> tuple[list[Flash], str]:
    """置き場所にあるぶん全部。`(ライン順の速報, 困っていること)`。

    **読むだけ**です。置き場所が無くても困りごとを返すだけで、何も
    作りません(作る側はあちらです)。
    """
    if not base.is_dir():
        return [], f"ライン速報の置き場所が見つかりません: {base}"
    try:
        files = sorted(p for p in base.iterdir()
                       if p.is_file() and p.suffix.lower() == ".json")
    except OSError as exc:
        return [], f"ライン速報の置き場所を読めません({exc})"
    if not files:
        return [], ("ライン速報がまだありません ── 日報管理ツール側の"
                    "「ライン速報の置き場所」を同じところに合わせてください")
    out: list[Flash] = []
    for path in files[:MAX_FILES]:
        one = read_one(path, now=now)
        if one is not None:
            out.append(one)
    out.sort(key=lambda one: one.line)
    if not out:
        return [], "ライン速報を読めませんでした(形が違うようです)"
    return out, ""
