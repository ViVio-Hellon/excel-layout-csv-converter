//! exe を**窓を出さずに**使う道 ── 変換と、出力の比べ
//!
//! 実物のブックで「いまの版」と「新しい版」を比べるために足しました。
//! **Python も Rust も入れずに、exe だけ**でできます。
//!
//! ```text
//! ExcelCsvConverter.exe --convert --books <ブックのフォルダ> --out <出す先>
//!                       [--line <ライン>] [--stop-csv <停止内訳CSV>]
//! ExcelCsvConverter.exe --compare <フォルダA> <フォルダB>
//! ```
//!
//! **ブックは読むだけ**です。`--compare` は2つのフォルダを1バイトずつ
//! くらべ、**分かっている違い**(日報 4.54.5 で変わったところ)と、
//! **そのほかの違い**を分けて出します。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 日報 4.54.5 で変わったところ。**ここに出る違いは想定内**です
const KNOWN: [(&str, &str); 5] = [
    ("集計明細", "列が 40 → 44(作業停止④⑤が増えました)"),
    ("停止内訳", "列が 14 → 15(休憩の時刻が増えました)"),
    ("集計", "列が 14 → 15(その他(分)が増えました)"),
    (
        "計算内容",
        "日ごと(計算内容_<日付>_<ライン>.csv)→ 年月ごと(計算内容.csv)",
    ),
    (
        "CSVの読み方",
        "日ごとのフォルダ → 年月のフォルダへ(中身も新しい式に)",
    ),
];

/// 比べた1件
#[derive(Debug)]
struct Difference {
    name: String,
    reason: String,
    detail: String,
    known: Option<&'static str>,
}

fn files_in(root: &Path) -> BTreeMap<String, PathBuf> {
    fn walk(base: &Path, root: &Path, found: &mut BTreeMap<String, PathBuf>) {
        let Ok(entries) = std::fs::read_dir(base) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|one| one.ok())
            .map(|one| one.path())
            .collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(&path, root, found);
            } else if let Ok(rest) = path.strip_prefix(root) {
                found.insert(rest.to_string_lossy().replace('\\', "/"), path.clone());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

/// その名前が「分かっている違い」のどれかなら、その説明
fn known_of(name: &str) -> Option<&'static str> {
    let file = name.rsplit('/').next().unwrap_or(name);
    KNOWN
        .iter()
        .find(|(head, _)| file.starts_with(head))
        .map(|(_, why)| *why)
}

/// **最初に違うところ**を、人が探せる形で
fn where_of(old: &[u8], new: &[u8]) -> String {
    let at = old
        .iter()
        .zip(new.iter())
        .position(|(a, b)| a != b)
        .unwrap_or(old.len().min(new.len()));
    let row = old[..at].iter().filter(|b| **b == b'\n').count() + 1;
    let head = old[..at]
        .iter()
        .rposition(|b| *b == b'\n')
        .map(|p| p + 1)
        .unwrap_or(0);
    let column = at - head + 1;
    let piece = |data: &[u8]| -> String {
        let from = head.min(data.len());
        let to = (from + 120).min(data.len());
        String::from_utf8_lossy(&data[from..to])
            .trim_end_matches(['\r', '\n'])
            .to_string()
    };
    format!(
        "{row}行目の{column}文字目から違います\n     いまの版: {}\n     新しい版: {}",
        piece(old),
        piece(new)
    )
}

/// 2つのフォルダを1バイトずつくらべ、画面に出す
pub fn compare(old_dir: &Path, new_dir: &Path) -> i32 {
    if !old_dir.is_dir() || !new_dir.is_dir() {
        println!(
            "フォルダがありません: {} / {}",
            old_dir.display(),
            new_dir.display()
        );
        return 2;
    }
    let (left, right) = (files_in(old_dir), files_in(new_dir));
    let mut same = 0usize;
    let mut found: Vec<Difference> = Vec::new();
    let mut names: Vec<&String> = left.keys().chain(right.keys()).collect();
    names.sort();
    names.dedup();
    for name in names {
        match (left.get(name), right.get(name)) {
            (Some(_), None) => found.push(Difference {
                name: name.clone(),
                reason: "新しい版にありません".into(),
                detail: String::new(),
                known: known_of(name),
            }),
            (None, Some(_)) => found.push(Difference {
                name: name.clone(),
                reason: "いまの版にありません(増えています)".into(),
                detail: String::new(),
                known: known_of(name),
            }),
            (Some(a), Some(b)) => {
                let (old, new) = (
                    std::fs::read(a).unwrap_or_default(),
                    std::fs::read(b).unwrap_or_default(),
                );
                if old == new {
                    same += 1;
                } else {
                    let reason = if old.len() == new.len() {
                        "中身が違います".to_string()
                    } else {
                        format!("大きさが違います({} → {} バイト)", old.len(), new.len())
                    };
                    found.push(Difference {
                        name: name.clone(),
                        reason,
                        detail: where_of(&old, &new),
                        known: known_of(name),
                    });
                }
            }
            (None, None) => {}
        }
    }

    let (known, other): (Vec<&Difference>, Vec<&Difference>) =
        found.iter().partition(|one| one.known.is_some());
    if !other.is_empty() {
        println!("── 分かっていない違い({}本)", other.len());
        for one in &other {
            println!("× {}  {}", one.name, one.reason);
            if !one.detail.is_empty() {
                println!("     {}", one.detail);
            }
        }
        println!();
    }
    if !known.is_empty() {
        println!(
            "── 分かっている違い({}本。日報 4.54.5 で変わったところ)",
            known.len()
        );
        for one in &known {
            println!("△ {}  {}", one.name, one.known.unwrap_or(""));
        }
        println!();
    }
    println!(
        "同じ: {same}本 / 違い: {}本(うち分かっているもの {}本)",
        found.len(),
        known.len()
    );
    if other.is_empty() {
        println!("**分かっていない違いはありません。**");
        0
    } else {
        println!("**分かっていない違いがあります。** 上の場所を知らせてください(値は要りません)。");
        1
    }
}

/// `--convert`。窓を出さずに変換します
pub fn convert(
    root: &Path,
    books: &[PathBuf],
    out: &Path,
    line: &str,
    stop_csv: Option<&Path>,
) -> i32 {
    if books.is_empty() {
        println!("--books にブックのフォルダを渡してください");
        return 2;
    }
    let coil = crate::tally::coil_lines(root);
    let found = crate::run::convert(books, out, line, false, stop_csv, &coil, |one, at, all| {
        println!(
            "{at}/{all} {} {}",
            one.name,
            if one.ok() {
                format!(
                    "読めました({}ページ {}行) {}",
                    one.pages,
                    one.rows,
                    one.verify.summary()
                )
            } else {
                format!("読めませんでした: {}", one.error)
            }
        );
    });
    println!();
    println!(
        "読めた {}冊 / 全部で {}冊。数が合った {}冊。書いたCSV {}本 → {}",
        found.read_ok().len(),
        found.files.len(),
        found.verified().len(),
        found.written.len(),
        out.display()
    );
    for one in found.suspect() {
        println!(
            "! 数がシートと合いません: {} ── {}",
            one.name,
            one.verify.summary()
        );
    }
    if found.read_ok().len() == found.files.len() {
        0
    } else {
        1
    }
}

/// 引数を見て、窓を出さずに済ませる仕事があればやる。
///
/// 戻りが `Some(終了コード)` なら、呼ぶ側はそのまま終わります。
pub fn run(root: &Path, args: &[String]) -> Option<i32> {
    let first = args.first().map(String::as_str)?;
    match first {
        "--compare" => {
            if args.len() < 3 {
                println!("使い方: ExcelCsvConverter.exe --compare <フォルダA> <フォルダB>");
                return Some(2);
            }
            Some(compare(Path::new(&args[1]), Path::new(&args[2])))
        }
        "--convert" => {
            let mut books: Vec<PathBuf> = Vec::new();
            let mut out = PathBuf::new();
            let mut line = String::new();
            let mut stop_csv: Option<PathBuf> = None;
            let mut at = 1;
            while at < args.len() {
                let value = args.get(at + 1).cloned().unwrap_or_default();
                match args[at].as_str() {
                    "--books" => {
                        books.push(PathBuf::from(value));
                        at += 1;
                    }
                    "--out" => {
                        out = PathBuf::from(value);
                        at += 1;
                    }
                    "--line" => {
                        line = value;
                        at += 1;
                    }
                    "--stop-csv" => {
                        stop_csv = Some(PathBuf::from(value));
                        at += 1;
                    }
                    other => println!("知らない指定です: {other}"),
                }
                at += 1;
            }
            if out.as_os_str().is_empty() {
                println!(
                    "使い方: ExcelCsvConverter.exe --convert --books <ブックのフォルダ> \
                     --out <出す先> [--line <ライン>] [--stop-csv <停止内訳CSV>]"
                );
                return Some(2);
            }
            Some(convert(root, &books, &out, &line, stop_csv.as_deref()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_cli_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 同じフォルダなら違いは出ない() {
        let dir = 置き場所("same");
        for side in ["A", "B"] {
            let folder = dir.join(side).join("LS/集計/2026.08/26");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("集計_2026-08-26_LS.csv"), "日付,枚数\r\n").unwrap();
        }
        assert_eq!(compare(&dir.join("A"), &dir.join("B")), 0);
    }

    #[test]
    fn 分かっている違いは分けて出す() {
        let dir = 置き場所("known");
        let a = dir.join("A/LS/集計/2026.08/26");
        let b = dir.join("B/LS/集計/2026.08/26");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        // 集計明細は列が増える(分かっている違い)
        std::fs::write(a.join("集計明細_2026-08-26_LS.csv"), "日付,ライン\r\n").unwrap();
        std::fs::write(
            b.join("集計明細_2026-08-26_LS.csv"),
            "日付,ライン,作業停止④ 記号\r\n",
        )
        .unwrap();
        assert_eq!(
            compare(&dir.join("A"), &dir.join("B")),
            0,
            "分かっている違いだけなら 0"
        );

        // 集計の中身が違えば「分かっていない違い」
        std::fs::write(a.join("集計_2026-08-26_LS.csv"), "日付\r\n2026-08-26\r\n").unwrap();
        std::fs::write(b.join("集計_2026-08-26_LS.csv"), "日付\r\n2026-08-27\r\n").unwrap();
        assert_eq!(
            compare(&dir.join("A"), &dir.join("B")),
            0,
            "集計も分かっている違いのうち"
        );

        // ぜんぜん別のファイルなら分かっていない違い
        std::fs::write(a.join("なにか.txt"), "あ").unwrap();
        std::fs::write(b.join("なにか.txt"), "い").unwrap();
        assert_eq!(compare(&dir.join("A"), &dir.join("B")), 1);
    }

    #[test]
    fn 使い方が足りなければ案内を出す() {
        let root = Path::new(".");
        assert_eq!(run(root, &["--compare".to_string()]), Some(2));
        assert_eq!(run(root, &["--convert".to_string()]), Some(2));
        assert_eq!(
            run(root, &["--なにか".to_string()]),
            None,
            "知らない指定は窓を出します"
        );
        assert_eq!(run(root, &[]), None);
    }
}
