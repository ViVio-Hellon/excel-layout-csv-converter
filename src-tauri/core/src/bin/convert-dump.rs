//! 変換を走らせて結果を JSON で出す ── **突き合わせ試験のため**だけのもの
//!
//! 配る exe には入りません(exe は `--convert` で同じ道を通ります)。
//!
//! ```text
//! convert-dump <出力先> <ブックかフォルダ…> [--line <ライン>] [--stop-csv <CSV>]
//! ```

use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // exe の `--convert` / `--compare` / `--compare-books` と**同じ道**を、
    // 手元でも通せるように
    if matches!(
        args.first().map(String::as_str),
        Some("--compare") | Some("--compare-books") | Some("--convert")
    ) {
        let root = std::env::var("XLCSV_ROOT").unwrap_or_else(|_| ".".into());
        let code = xlcsv_core::cli::run(Path::new(&root), &args).unwrap_or(2);
        std::process::exit(code);
    }
    let mut out: Option<PathBuf> = None;
    let mut books: Vec<PathBuf> = Vec::new();
    let mut line = String::new();
    let mut stop_csv: Option<PathBuf> = None;
    let mut at = 0;
    while at < args.len() {
        match args[at].as_str() {
            "--line" => {
                at += 1;
                line = args.get(at).cloned().unwrap_or_default();
            }
            "--stop-csv" => {
                at += 1;
                stop_csv = args.get(at).map(PathBuf::from);
            }
            other if out.is_none() => out = Some(PathBuf::from(other)),
            other => books.push(PathBuf::from(other)),
        }
        at += 1;
    }
    let out = out.expect("出力先を渡してください");
    let root = std::env::var("XLCSV_ROOT").unwrap_or_else(|_| ".".into());
    let coil = xlcsv_core::tally::coil_lines(Path::new(&root));

    let found = xlcsv_core::run::convert(
        &books,
        &out,
        &line,
        false,
        stop_csv.as_deref(),
        &coil,
        |_, _, _| {},
    );
    let report = serde_json::json!({
        "files": found.files.iter().map(|one| one.as_json()).collect::<Vec<_>>(),
        "written": found.written.iter().map(|one| one.display().to_string()).collect::<Vec<_>>(),
        "read_ok": found.read_ok().len(),
        "verified": found.verified().len(),
        "suspect": found.suspect().len(),
    });
    println!("{}", serde_json::to_string(&report).expect("出せません"));
}
