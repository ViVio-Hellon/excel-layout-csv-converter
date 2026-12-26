//! 板集計の読み取りを JSON で出す ── **突き合わせ試験のため**だけのもの
//!
//! Python 側(`app/routes/plate.py` の `/api/plate`)と同じものが出るかを
//! くらべます(`tests/test_plate_equivalence.py`)。配る exe には入りません。
//!
//! ```text
//! cargo run -p xlcsv-core --bin plate-dump -- 一覧 <参照パス> [共有DB]
//! cargo run -p xlcsv-core --bin plate-dump -- 紙   <参照パス> <ライン> <日付> <直> <頁>
//! ```

use std::path::{Path, PathBuf};

use xlcsv_core::{plate_paper, plate_source, report_db};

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
        _ => {
            eprintln!("使い方: plate-dump 一覧|紙 …");
            std::process::exit(2);
        }
    };
    println!("{}", serde_json::to_string(&out).expect("出せません"));
}
