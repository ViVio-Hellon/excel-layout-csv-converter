//! 速報の読み取りを JSON で出す ── **突き合わせ試験のため**だけのもの
//!
//! Python 側(`converter/flash_report.py`)と同じ入力で同じものが出るかを
//! くらべます(`tests/test_flash_equivalence.py`)。配る exe には入りません。
//!
//! ```text
//! cargo run -p xlcsv-core --bin flash-dump -- <置き場所> <いまの時刻>
//! ```

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let base = PathBuf::from(args.next().expect("置き場所を渡してください"));
    let now: jiff::Zoned = args
        .next()
        .expect("いまの時刻を渡してください(例 2026-11-26T17:00:00[Asia/Tokyo])")
        .parse()
        .expect("時刻を読めません");
    let (found, problem) = xlcsv_core::flash::read(&base, &now);
    let out = serde_json::json!({
        "problem": problem,
        "stale_minutes": xlcsv_core::flash::STALE_MINUTES,
        "lines": found.iter().map(|one| one.as_json()).collect::<Vec<_>>(),
    });
    println!("{}", serde_json::to_string(&out).expect("出せません"));
}
