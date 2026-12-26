//! 板集計の読み取りを JSON で出す ── **突き合わせ試験のため**だけのもの
//!
//! Python 側(`app/routes/plate.py` の `/api/plate`)と同じものが出るかを
//! くらべます(`tests/test_plate_equivalence.py`)。配る exe には入りません。
//!
//! ```text
//! cargo run -p xlcsv-core --bin plate-dump -- 一覧 <参照パス> [共有DB]
//! cargo run -p xlcsv-core --bin plate-dump -- 紙   <参照パス> <ライン> <日付> <直> <頁>
//! cargo run -p xlcsv-core --bin plate-dump -- 紙読み <紙の道>
//! cargo run -p xlcsv-core --bin plate-dump -- グラフ <参照パス> <ライン…> <開始> <終了> <覚え書き>
//! cargo run -p xlcsv-core --bin plate-dump -- 書き出し <参照パス> <ライン…> <開始> <終了> csv|xlsx <出力先>
//! cargo run -p xlcsv-core --bin plate-dump -- ロット <参照パス> <ライン|*> <開始> <終了> <ロット> [共有DB]
//! ```

use std::path::{Path, PathBuf};

use xlcsv_core::{plate_graph, plate_lot, plate_out, plate_paper, plate_source, report_db};

/// `/api/plate` が返すものと同じ形(`ok` `base` `problem` は呼ぶ側で足します)
fn 一覧(base: &Path, db: Option<PathBuf>) -> serde_json::Value {
    let found = plate_source::lines(base);
    let shared = match db {
        None => serde_json::Value::Null,
        Some(path) => {
            let state = report_db::state(&path, report_db::PEEK_SECONDS);
            serde_json::json!({
                "path": path.display().to_string(),
                "ok": state.ok(),
                "reason": state.reason(),
                "lines": state.lines,
            })
        }
    };
    let (start, end) = plate_source::span(&found);
    serde_json::json!({
        "lines": found.iter().map(|one| one.as_json()).collect::<Vec<_>>(),
        "span": {"start": start, "end": end},
        "max_days": plate_source::MAX_DAYS,
        "shared": shared,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = match args.first().map(String::as_str) {
        Some("一覧") => 一覧(
            Path::new(&args[1]),
            args.get(2).filter(|s| !s.is_empty()).map(PathBuf::from),
        ),
        Some("紙") => {
            let day = plate_source::parse_date(&args[3]).expect("日付を読めません");
            let found =
                plate_paper::find_page(Path::new(&args[1]), &args[2], day, &args[4], &args[5]);
            serde_json::json!({
                "path": found.map(|p| p.display().to_string()).unwrap_or_default()
            })
        }
        Some("紙読み") => {
            let sheet = plate_paper::read(Path::new(&args[1]));
            match sheet {
                None => serde_json::Value::Null,
                Some(sheet) => serde_json::json!({
                    "line": sheet.line, "shift": sheet.shift, "page": sheet.page,
                    "worker": sheet.worker, "stamp": sheet.stamp,
                    "excluded": sheet.excluded(),
                    "columns": sheet.columns,
                    "rows": sheet.rows,
                }),
            }
        }
        Some("ロット") => {
            let lines: Vec<String> = if args[2] == "*" {
                Vec::new()
            } else {
                vec![args[2].clone()]
            };
            let start = plate_source::parse_date(&args[3]).expect("開始日を読めません");
            let end = plate_source::parse_date(&args[4]).expect("終了日を読めません");
            let shared = args.get(6).filter(|s| !s.is_empty()).map(PathBuf::from);
            match plate_lot::search(
                Path::new(&args[1]),
                &lines,
                start,
                end,
                &args[5],
                shared.as_deref(),
            ) {
                Ok(found) => found.as_json(),
                Err(bad) => serde_json::json!({"bad": bad.message, "field": bad.field}),
            }
        }
        Some("グラフ") => {
            let lines: Vec<String> = args[2].split('／').map(str::to_string).collect();
            let start = plate_source::parse_date(&args[3]).expect("開始日を読めません");
            let end = plate_source::parse_date(&args[4]).expect("終了日を読めません");
            let collected = plate_source::collect(Path::new(&args[1]), &lines, start, end, true)
                .expect("まとめられません");
            let mut board = plate_graph::build(&collected, &args[5]);
            board["summary"] = collected.as_json();
            board
        }
        Some("書き出し") => {
            let lines: Vec<String> = args[2].split('／').map(str::to_string).collect();
            let start = plate_source::parse_date(&args[3]).expect("開始日を読めません");
            let end = plate_source::parse_date(&args[4]).expect("終了日を読めません");
            let collected = plate_source::collect(Path::new(&args[1]), &lines, start, end, true)
                .expect("まとめられません");
            let written = plate_out::write(
                &collected,
                Path::new(&args[6]),
                &args[5],
                &plate_source::date_text(start),
                &plate_source::date_text(end),
            )
            .expect("書けません");
            plate_out::written_json(&written, &collected)
        }
        Some("ロット番号") => serde_json::json!({"tidy": plate_lot::tidy_lot(&args[1])}),
        Some("ロットCSV") => {
            // 探して、そのまま CSV に書きます(Python 版とバイトでくらべるため)
            let lines: Vec<String> = if args[2] == "*" {
                Vec::new()
            } else {
                vec![args[2].clone()]
            };
            let start = plate_source::parse_date(&args[3]).expect("開始日を読めません");
            let end = plate_source::parse_date(&args[4]).expect("終了日を読めません");
            let shared = args.get(7).filter(|s| !s.is_empty()).map(PathBuf::from);
            let found = plate_lot::search(
                Path::new(&args[1]),
                &lines,
                start,
                end,
                &args[5],
                shared.as_deref(),
            )
            .expect("探せません");
            let (path, rows) =
                plate_lot::write_csv(&found, Path::new(&args[6]), start, end).expect("書けません");
            serde_json::json!({"path": path.display().to_string(), "rows": rows})
        }
        _ => {
            eprintln!("使い方: plate-dump 一覧|紙|紙読み|ロット|ロット番号|ロットCSV …");
            std::process::exit(2);
        }
    };
    println!("{}", serde_json::to_string(&out).expect("出せません"));
}
