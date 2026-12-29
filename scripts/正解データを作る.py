r"""突き合わせの**正解データ**を取り出す(Python を外す前に1度だけ)

Python 側で作っていた入力(組み立てたブック・CSV)と、その出力を
`tests/golden/` へ書き出します。**Python を外したあとは、Rust の試験
(`src-tauri/core/tests/golden.rs`)がこれと同じものを出すかを毎回見ます。**

    python scripts/正解データを作る.py

**実物は入れません。** 置くのは、ここで組み立てた作り物のブックと、
それを通して出たCSVだけです(作業者名も納入先も入っていません)。
"""
from __future__ import annotations

import json
import shutil
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))

GOLDEN = ROOT / "tests" / "golden"
#: 前の版(Python)が出したもの。**今の版との違いは `--compare` が見ます**
OLD = GOLDEN / "前の版"


def main() -> int:
    from tests._isolation import ensure_isolated
    ensure_isolated()
    from tests._fixture import day_sheet, tally_sheet, write_xlsx

    work = Path(tempfile.mkdtemp())
    books = GOLDEN / "books"
    out = OLD / "変換"
    OLD.mkdir(parents=True, exist_ok=True)
    for target in (books, out):
        if target.exists():
            shutil.rmtree(target)
        target.mkdir(parents=True)

    # ① 入力(作り物のブック2冊。突き合わせ試験と同じ組み立て)
    write_xlsx(books / "1.xlsx", day_sheet("2026年8月26日", "HVC"),
               name="2026年8月26日_HVC")
    write_xlsx(books / "2.xlsx", day_sheet("2026年8月27日", "HVC"),
               name="2026年8月27日_HVC")

    # ①の2: 機側データ集計の材料(**機側のシート**。突き合わせ試験と同じ中身)
    tally_books = GOLDEN / "機側のブック"
    if tally_books.exists():
        shutil.rmtree(tally_books)
    tally_books.mkdir(parents=True)
    write_xlsx(tally_books / "機側.xlsx", tally_sheet({
        8:  {"D": "A111111", "E": "SS400", "F": "3.2x1219", "I": "40",
             "L": "9", "N": "2", "P": "10", "Q": "2", "AC": "85",
             "AE": "U1", "AF": "用途A", "AG": "得意先A", "AH": "仕様1",
             "AI": "めも", "AQ": "縦", "AR": "横", "B": "1"},
        9:  {"L": "10", "S": "0", "T": "30"},
        10: {"D": "A222222", "L": "11", "AG": "得意先B", "AC": "60"},
        11: {"S": "タ", "T": "20"},
        12: {"D": "A222222", "L": "12"},
    }), name="2026年8月23日_機側")

    # ② 正解(Python 版の変換が出すCSV)
    from converter import run
    found = run.convert([str(books)], str(out), line="HVC")
    made = sorted(str(Path(one).relative_to(out)).replace("\\", "/")
                  for one in found.written)

    # ③ 読めぐあい(冊数・ページ・行・検算の文)
    report = {
        "read_ok": len(found.read_ok),
        "files": [
            {"name": one.name, "ok": one.ok, "pages": one.pages,
             "rows": one.rows, "report_date": one.report_date,
             "line": one.line, "note": one.note,
             "verify": one.verify.summary() if one.ok else ""}
            for one in found.files
        ],
        "written": made,
    }
    (OLD / "変換.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    # ④ 機側データ集計(同じブックから)
    from converter import tally
    built = tally.build([tally_books / "機側.xlsx"])
    tally_dir = OLD / "機側データ集計"
    if tally_dir.exists():
        shutil.rmtree(tally_dir)
    tally_dir.mkdir(parents=True)
    paths = tally.write_csvs(built, tally_dir) if built.rows else []
    (OLD / "機側データ集計.json").write_text(json.dumps({
        "summary": built.summary(),
        "rows": len(built.rows),
        "written": sorted(str(Path(one).relative_to(tally_dir)).replace("\\", "/")
                          for one in paths),
        "sheets": [{"file": one.file, "sheet": one.sheet, "date": one.date,
                    "line": one.line, "rows": one.rows, "kind": one.kind,
                    "skipped": one.skipped, "note": one.note}
                   for one in built.sheets],
    }, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    print(f"正解データを書きました: {GOLDEN}")
    print(f"  変換のCSV {len(made)} 本 / 機側データ集計 {len(paths)} 本")
    shutil.rmtree(work, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
