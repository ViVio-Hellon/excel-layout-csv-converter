#!/usr/bin/env python3
r"""**同じ入力で、同じものが出るか**を1バイトずつ見る(Rust移行の土台)

Rust へ移すと、同じ数を出す道が2本になります。**ずれても数は出てしまう**
ので、気づけません(`VENDOR.md`)。だから移す前に、この道具を作ります。

    ① いまの Python 版で控えを取る
       python scripts/突き合わせ.py 控える <ブックの入ったフォルダ> <控え先>

    ② 移したあと、Rust 版の出力とくらべる
       python scripts/突き合わせ.py くらべる <控え先> <Rust版の出力>

違いがあれば**最初に違うところ**(何本目の行・何バイト目)まで出して、
終了コード 1 で終わります。CI で回すためです。

**実物のブックとCSVはリポジトリに入れません。** 端末のローカルフォルダを
指して使ってください(控えも同じです)。
"""
from __future__ import annotations

import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
    sys.path.insert(0, str(ROOT / "vendor"))


@dataclass
class Difference:
    """1本ぶんの違い。"""

    name: str
    reason: str
    at: str = ""

    def line(self) -> str:
        return f"× {self.name}  {self.reason}{('  ' + self.at) if self.at else ''}"


@dataclass
class Report:
    same: list[str] = field(default_factory=list)
    differences: list[Difference] = field(default_factory=list)

    @property
    def ok(self) -> bool:
        return not self.differences

    def text(self) -> str:
        lines = [d.line() for d in self.differences]
        lines += [f"○ {name}" for name in self.same]
        lines.append("")
        if self.ok:
            lines.append(f"同じ: {len(self.same)}本 ── **1バイトも違いません**")
        else:
            lines.append(f"違い: {len(self.differences)}本 / 同じ: {len(self.same)}本")
        return "\n".join(lines)


def _files(root: Path) -> dict[str, Path]:
    """下にあるファイルを「根からの道」で引けるようにします。"""
    return {
        str(path.relative_to(root)).replace("\\", "/"): path
        for path in sorted(root.rglob("*"))
        if path.is_file()
    }


def _where(old: bytes, new: bytes) -> str:
    """**最初に違うところ**を、人が探せる形で。"""
    at = next((i for i, (a, b) in enumerate(zip(old, new)) if a != b), min(len(old), len(new)))
    row = old[:at].count(b"\n") + 1
    column = at - (old[:at].rfind(b"\n") + 1) + 1
    def 近く(data: bytes) -> str:
        piece = data[at - column + 1:at - column + 1 + 120]
        return piece.decode("utf-8", "replace").rstrip("\r\n")
    return (f"{row}行目の{column}文字目から違います\n"
            f"     控え: {近く(old)}\n"
            f"     いま: {近く(new)}")


def compare(kept: Path, fresh: Path) -> Report:
    """2つのフォルダを**1バイトずつ**くらべます。"""
    report = Report()
    left, right = _files(kept), _files(fresh)
    for name in sorted(set(left) | set(right)):
        if name not in right:
            report.differences.append(Difference(name, "控えにしかありません"))
            continue
        if name not in left:
            report.differences.append(Difference(name, "控えにありません(増えています)"))
            continue
        old, new = left[name].read_bytes(), right[name].read_bytes()
        if old == new:
            report.same.append(name)
        elif len(old) != len(new):
            report.differences.append(
                Difference(name, f"大きさが違います({len(old)} → {len(new)}バイト)",
                           _where(old, new)))
        else:
            report.differences.append(Difference(name, "中身が違います", _where(old, new)))
    return report


def 控える(books: Path, into: Path) -> int:
    """いまの Python 版を通して、出たCSVを控えにします。"""
    from converter import run

    into.mkdir(parents=True, exist_ok=True)
    result = run.convert([books], into)
    wrote = len(_files(into))
    print(f"読めたブック: {len(result.read_ok)}冊 / 書いたCSV: {wrote}本 → {into}")
    for found in result.suspect:
        print(f"  ! 数がシートと合いません: {found.name}")
    return 0 if wrote else 1


def くらべる(kept: Path, fresh: Path) -> int:
    report = compare(kept, fresh)
    print(report.text())
    return 0 if report.ok else 1


def main(argv: list[str]) -> int:
    if len(argv) != 3 or argv[0] not in ("控える", "くらべる"):
        print(__doc__)
        return 2
    first, second = Path(argv[1]), Path(argv[2])
    if not first.exists():
        print(f"ありません: {first}")
        return 2
    return 控える(first, second) if argv[0] == "控える" else くらべる(first, second)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
