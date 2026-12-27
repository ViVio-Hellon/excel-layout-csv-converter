//! 機側データ集計の拾いを JSON で出す ── **突き合わせ試験のため**だけのもの
//!
//! Python 側(`converter/tally.py`)と同じ入力で同じものが出るかをくらべます
//! (`tests/test_tally_equivalence.py`)。配る exe には入りません。
//!
//! ```text
//! cargo run -p xlcsv-core --bin tally-dump -- 点検 <ブック> [any]
//! cargo run -p xlcsv-core --bin tally-dump -- 拾う <出力先> <ブック…>
//!     (`XLCSV_ANY=1` を付けると、機側以外のシートも読みます)
//! ```

use std::path::{Path, PathBuf};

use xlcsv_core::tally;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = std::env::var("XLCSV_ROOT").unwrap_or_else(|_| ".".into());
    let coil = tally::coil_lines(Path::new(&root));
    let out = match args.first().map(String::as_str) {
        Some("点検") => {
            let any = args.get(2).map(|one| one == "any").unwrap_or(false);
            serde_json::Value::Array(tally::check_book(Path::new(&args[1]), any))
        }
        Some("拾う") => {
            let books: Vec<PathBuf> = args[2..].iter().map(PathBuf::from).collect();
            // 機側以外のシートも読むか(`XLCSV_ANY=1`)
            let any = std::env::var("XLCSV_ANY")
                .map(|one| one == "1")
                .unwrap_or(false);
            // ブックも CSV も、同じ道(`build`)で積みます
            let found = tally::build(&books, any, &coil, &xlcsv_core::tally_csv::StopNames::new());
            let made = tally::write_csvs(&found.rows, &found.lines, Path::new(&args[1]), &coil)
                .expect("書けません");
            serde_json::json!({
                "rows": found.rows,
                "lines": found.lines,
                "sheets": found.sheets.iter().map(|one| serde_json::json!({
                    "file": one.file, "sheet": one.sheet, "date": one.date,
                    "line": one.line, "rows": one.rows, "last_row": one.last_row,
                    "skipped": one.skipped, "note": one.note, "taken": one.taken(),
                })).collect::<Vec<_>>(),
                "errors": found.errors.iter().map(|(name, why)| serde_json::json!([name, why]))
                    .collect::<Vec<_>>(),
                "made": made.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            })
        }
        _ => {
            eprintln!("使い方: tally-dump 点検|拾う …");
            std::process::exit(2);
        }
    };
    println!("{}", serde_json::to_string(&out).expect("出せません"));
}
