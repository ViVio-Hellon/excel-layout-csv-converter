//! 正解データで毎回確かめる ── **Python を外したあとの突き合わせ**
//!
//! `tests/golden/` に、作り物のブック(入力)と、
//!
//! ```text
//! 前の版/    Python 版が出していたCSV(1.27.0 まで)
//! 今の版/    いまの版が出すCSV(これと1バイトでも違えば落ちます)
//! ```
//!
//! の2つを置いてあります。ここでは、
//!
//! 1. いまの版の出力が **`今の版/` と1バイトも違わない**こと
//! 2. `前の版/` との違いが **分かっているものだけ**(`cli::compare`)
//!
//! の2つを見ます。②は「日報 4.54.5 で変わったところ」以外の違いが
//! 紛れ込んでいないかの見張りです。
//!
//! 正解を作り直すときは `XLCSV_BLESS=1 cargo test -p xlcsv-core --test golden`
//! (**中身を見てからコミットしてください**)。

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn golden() -> PathBuf {
    root().join("tests").join("golden")
}

fn work(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xlcsv_golden_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// フォルダの中身(道 → 中身)。**並びは道の順**
fn files_in(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    fn walk(base: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else if let Ok(raw) = std::fs::read(&path) {
                let name = path
                    .strip_prefix(base)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(name, raw);
            }
        }
    }
    walk(dir, dir, &mut out);
    out
}

/// 正解と見くらべる(`XLCSV_BLESS=1` のときは書き直します)
fn compare_with_golden(made: &Path, want: &Path, what: &str) {
    if std::env::var("XLCSV_BLESS").as_deref() == Ok("1") {
        let _ = std::fs::remove_dir_all(want);
        std::fs::create_dir_all(want).unwrap();
        for (name, body) in files_in(made) {
            let target = want.join(&name);
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).unwrap();
            }
            std::fs::write(target, body).unwrap();
        }
        eprintln!("正解を書き直しました({what}): {}", want.display());
        return;
    }
    let theirs = files_in(want);
    assert!(
        !theirs.is_empty(),
        "正解がありません({what}): {} ── XLCSV_BLESS=1 で作れます",
        want.display()
    );
    let mine = files_in(made);
    let names: Vec<&String> = mine.keys().collect();
    let want_names: Vec<&String> = theirs.keys().collect();
    assert_eq!(
        names, want_names,
        "{what}: 出したファイルの顔ぶれが違います"
    );
    for (name, body) in &mine {
        assert_eq!(
            body,
            theirs.get(name).unwrap(),
            "{what}: {name} の中身が違います"
        );
    }
}

#[test]
fn 変換は正解と1バイトも違わない() {
    let books = golden().join("books");
    let out = work("convert");
    let coil = xlcsv_core::tally::coil_lines(&root());
    let found = xlcsv_core::run::convert(
        std::slice::from_ref(&books),
        &out,
        "HVC",
        false,
        None,
        &coil,
        |_one, _at, _all| {},
    );
    assert_eq!(found.read_ok().len(), 2, "2冊とも読めます");
    assert_eq!(found.verified().len(), 2, "数もシートと合います");
    compare_with_golden(&out, &golden().join("今の版").join("変換"), "変換");
}

#[test]
fn 機側データ集計は正解と1バイトも違わない() {
    let books = golden().join("機側のブック");
    let paths = xlcsv_core::run::gather(std::slice::from_ref(&books));
    assert_eq!(paths.len(), 1);
    let coil = xlcsv_core::tally::coil_lines(&root());
    let names = xlcsv_core::tally_csv::StopNames::new();
    let built = xlcsv_core::tally::build(&paths, false, &coil, &names);
    assert!(
        !built.rows.is_empty(),
        "拾えていません: {}",
        built.summary()
    );
    let out = work("tally");
    if !built.rows.is_empty() {
        xlcsv_core::tally::write_csvs(&built.rows, &built.lines, &out, &coil).unwrap();
    }
    compare_with_golden(
        &out,
        &golden().join("今の版").join("機側データ集計"),
        "機側データ集計",
    );
}

/// 前の版との違いは、**分かっているものだけ**(日報 4.54.5 で変わったところ)
#[test]
fn 前の版との違いは分かっているものだけ() {
    let books = golden().join("books");
    let out = work("compare");
    let coil = xlcsv_core::tally::coil_lines(&root());
    xlcsv_core::run::convert(
        std::slice::from_ref(&books),
        &out,
        "HVC",
        false,
        None,
        &coil,
        |_one, _at, _all| {},
    );
    let mut report = xlcsv_core::cli::Report::default();
    let code =
        xlcsv_core::cli::compare_into(&mut report, &golden().join("前の版").join("変換"), &out);
    assert_eq!(
        code,
        0,
        "**分かっていない違い**があります:\n{}",
        report.text()
    );
}
