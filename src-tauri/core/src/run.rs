//! xlsx を読んで、日報管理ツールと**同じCSV**を書く
//!
//! Python 側(`converter/run.py`)を移したものです。**集計も CSV も共通部品
//! (`nippou-core`)が作ります** ── 同じ数を2通りの道で出さないためで、
//! 使い捨ての SQLite はもう要りません(向こうが明細から直に集計します)。
//!
//! ```text
//! xlsx ─→ 作業日の直し(ここ) ─→ 共通部品(明細 → 集計 → CSV)
//! ```
//!
//! このツールが自分でやることは3つだけです。
//!
//! 1. **作業日の書き方を直す**(`2025/7/15` → `2025年7月15日`)。日報は直さない
//! 2. **検算**(読んだ数とシートの合計欄を突き合わせる)
//! 3. **機側データ集計の材料**(5本目のCSV)をシートから拾って一緒に残す
//!
//! **「集計から除く人」は渡しません**(いままでと同じ)。そのため、除く人が
//! いる日は日報の CSV と数が合いません ── 不具合ではありません。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nippou_core::day::{Day, Options};
use nippou_core::sheet::{self, ShiftStarts};
use nippou_core::{csv as ncsv, lines, stops};

use crate::{check, tally, totals, workday, xlsx_read};

/// 読む拡張子。`.xls`(古い形式)は ZIP ではないので読めません
pub const SUFFIXES: [&str; 2] = ["xlsx", "xlsm"];

/// 1ファイルぶんの結果
#[derive(Debug, Clone, Default)]
pub struct FileResult {
    pub path: PathBuf,
    pub name: String,
    pub report_date: String,
    /// シートに書いてある呼び名
    pub line_text: String,
    /// 入れた先のライン
    pub line: String,
    pub pages: usize,
    pub rows: usize,
    pub error: String,
    /// 読むときに手を入れたこと(作業日の書き方を直した、など)
    pub note: String,
    /// 機側データ集計の材料として拾えた行数(5本目のCSVに出ます)
    pub tally_rows: usize,
    pub verify: check::Report,
}

impl FileResult {
    pub fn ok(&self) -> bool {
        self.error.is_empty()
    }

    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name,
            "path": self.path.display().to_string(),
            "report_date": self.report_date,
            "line_text": self.line_text,
            "line": self.line,
            "pages": self.pages,
            "rows": self.rows,
            "error": self.error,
            "note": self.note,
            "tally_rows": self.tally_rows,
            "ok": self.ok(),
            "verify": self.verify.as_json(),
        })
    }
}

#[derive(Debug, Default)]
pub struct RunResult {
    pub files: Vec<FileResult>,
    pub written: Vec<PathBuf>,
}

impl RunResult {
    pub fn read_ok(&self) -> Vec<&FileResult> {
        self.files.iter().filter(|one| one.ok()).collect()
    }

    pub fn verified(&self) -> Vec<&FileResult> {
        self.files
            .iter()
            .filter(|one| one.ok() && one.verify.ok())
            .collect()
    }

    /// 読めたが、数がシートと合わなかったもの。**黙って通さない**
    pub fn suspect(&self) -> Vec<&FileResult> {
        self.files
            .iter()
            .filter(|one| one.ok() && !one.verify.ok())
            .collect()
    }
}

/// 渡されたファイル/フォルダから、読む相手を集める。**名前順**
pub fn gather(inputs: &[PathBuf]) -> Vec<PathBuf> {
    fn wanted(path: &Path) -> bool {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let suffix = path
            .extension()
            .map(|one| one.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        SUFFIXES.contains(&suffix.as_str()) && !name.starts_with("~$")
    }
    fn walk(base: &Path, found: &mut Vec<PathBuf>) {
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
                walk(&path, found);
            } else if wanted(&path) {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    for one in inputs {
        if one.is_dir() {
            walk(one, &mut found);
        } else if wanted(one) {
            found.push(one.clone());
        }
    }
    found
}

/// 停止内訳CSVがあれば、記号 → 内訳名を読む(**無くても変換は進みます**)
fn stop_labels(stop_csv: Option<&Path>) -> stops::Labels {
    let Some(path) = stop_csv else {
        return stops::Labels::new();
    };
    let Ok(raw) = std::fs::read(path) else {
        crate::log::warn(format!("停止内訳CSVを読めません: {}", path.display()));
        return stops::Labels::new();
    };
    if raw.is_empty() {
        // **0バイトのときは渡しません**(ほかの人が書いている最中かもしれない)
        crate::log::warn(format!(
            "停止内訳CSVが空です(書いている最中?): {}",
            path.display()
        ));
        return stops::Labels::new();
    }
    let found = stops::parse_csv(&raw);
    stops::pick(found.reasons, stops::Reasons::default()).labels()
}

/// 読んだ明細を、直ごとの(枚数, 重量)に畳む(**停止はここで数えません**)
fn totals_of(pages: &[sheet::Page]) -> BTreeMap<String, (f64, f64)> {
    let mut by_shift: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for page in pages {
        let found = by_shift.entry(page.shift.clone()).or_insert((0.0, 0.0));
        for row in &page.details {
            // `con`(枚数)と `wei`(重量)。名前は日報の明細と同じ
            found.0 += check::to_number(&row.con);
            found.1 += check::to_number(&row.wei);
        }
    }
    by_shift
}

/// 変換する。`line` を渡すと、シートの呼び名より優先します。
///
/// `dry_run` なら**CSVを1本も書きません** ── 読めるか・数が合うかだけ見ます。
pub fn convert(
    inputs: &[PathBuf],
    out_dir: &Path,
    line: &str,
    dry_run: bool,
    stop_csv: Option<&Path>,
    coil: &[String],
    mut on_file: impl FnMut(&FileResult, usize, usize),
) -> RunResult {
    let mut result = RunResult::default();
    let books = gather(inputs);
    crate::log::info(format!(
        "変換開始 本数={} ライン={} 出力先={} 確かめるだけ={dry_run}",
        books.len(),
        if line.is_empty() { "(自動)" } else { line },
        out_dir.display()
    ));

    //: (作業日, ライン) → 機側データ集計の材料(シートから直に拾った行)
    let mut material: BTreeMap<(String, String), Vec<Vec<String>>> = BTreeMap::new();
    let mut pages: Vec<sheet::Page> = Vec::new();

    for book in &books {
        let name = book
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let mut one = FileResult {
            path: book.clone(),
            name: name.clone(),
            ..FileResult::default()
        };
        let step = format!("{}/{} {name}", result.files.len() + 1, books.len());
        match read_one(book, line, coil, &mut material) {
            Ok((found, mut taken)) => {
                one = FileResult {
                    path: book.clone(),
                    name,
                    ..found
                };
                pages.append(&mut taken);
                crate::log::info(format!(
                    "{step} 読めました ページ={} 行={} 集計の材料={}行 検算={}",
                    one.pages,
                    one.rows,
                    one.tally_rows,
                    one.verify.summary()
                ));
                for bad in one.verify.bad() {
                    crate::log::warn(format!("{step} 検算が合いません {}", bad.text()));
                }
            }
            Err(reason) => {
                one.error = reason;
                crate::log::warn(format!("{step} 読めませんでした: {}", one.error));
            }
        }
        result.files.push(one);
        let at = result.files.len();
        on_file(&result.files[at - 1], at, books.len());
    }

    if !dry_run {
        // **集計と CSV は共通部品**(同じ日・ライン・直・ページは、あとの方が勝つ)
        let options = Options {
            stops: stop_labels(stop_csv),
            ..Options::default()
        };
        for day in Day::group(pages) {
            let summary = day.summarize(&options);
            match ncsv::write_day(out_dir, &summary) {
                Ok(paths) => {
                    let made = [
                        paths.aggregate,
                        paths.detail,
                        paths.stops,
                        paths.legend,
                        paths.guide,
                    ];
                    result.written.extend(made.iter().cloned());
                    let folder = made[0].parent().map(Path::to_path_buf).unwrap_or_default();
                    if let Some(extra) =
                        write_material(&material, &summary.date.iso(), &summary.line, &folder, coil)
                    {
                        result.written.push(extra);
                    }
                    crate::log::info(format!(
                        "書きました {} {} → {}",
                        summary.date.iso(),
                        summary.line,
                        made.iter()
                            .map(|one| one
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string())
                            .collect::<Vec<_>>()
                            .join("／")
                    ));
                }
                Err(reason) => {
                    crate::log::warn(format!("書けませんでした {}: {reason}", summary.line));
                }
            }
        }
    }
    crate::log::info(format!(
        "変換おわり 読めた={}/{} 数が合った={} 書いたCSV={}",
        result.read_ok().len(),
        result.files.len(),
        result.verified().len(),
        result.written.len()
    ));
    result
}

/// その日の材料を、4本組と同じ日付フォルダへ**5本目**として書く
fn write_material(
    material: &BTreeMap<(String, String), Vec<Vec<String>>>,
    report_date: &str,
    line: &str,
    folder: &Path,
    coil: &[String],
) -> Option<PathBuf> {
    let rows = material.get(&(report_date.to_string(), line.to_string()))?;
    if rows.is_empty() {
        return None;
    }
    let lines = vec![line.to_string(); rows.len()];
    tally::write_csvs(rows, &lines, folder, coil)
        .ok()?
        .into_iter()
        .next()
}

/// 1冊読む。ページは呼ぶ側が集めます
fn read_one(
    book: &Path,
    line: &str,
    coil: &[String],
    material: &mut BTreeMap<(String, String), Vec<Vec<String>>>,
) -> Result<(FileResult, Vec<sheet::Page>), String> {
    let mut one = FileResult::default();
    // **1冊につき1回だけ開きます**(共有フォルダでは往復が効く)
    let sheets = xlsx_read::read_sheets(book).map_err(|reason| reason.to_string())?;
    let Some(first) = sheets.first() else {
        return Err("シートが1枚もありません".into());
    };
    // 作業日が `2025/7/15` のような書き方のブックがあります。
    // **同じ日付**なので、読める形に直してから渡します
    let (fixed, note) = workday::fix_sheet(first);
    one.note = note;

    let head = sheet::read_head(&fixed);
    one.report_date = head.report_date.clone();
    one.line_text = head.line_text.clone();
    one.line = if line.is_empty() {
        lines::guess(&head.line_text).unwrap_or("").to_string()
    } else {
        line.to_string()
    };
    if one.line.is_empty() {
        return Err(format!(
            "ラインが決まりません(シートの呼び名: {})。ラインを指定してください",
            if head.line_text.is_empty() {
                "(空)"
            } else {
                &head.line_text
            }
        ));
    }

    let parsed = sheet::parse(&fixed, &one.line, &ShiftStarts::default());
    if !parsed.problems.is_empty() {
        // **理由をそのまま出します**
        return Err(parsed
            .problems
            .iter()
            .map(|one| {
                if one.row > 0 {
                    format!("{}({}行目)", one.reason, one.row)
                } else {
                    one.reason.clone()
                }
            })
            .collect::<Vec<_>>()
            .join("／"));
    }
    one.pages = parsed.pages.len();
    one.rows = parsed.pages.iter().map(|page| page.details.len()).sum();

    // **座標が合っていたかを、ここで確かめます**(空欄と0を分けて拾います)
    let rows = fixed.rows();
    one.verify = check::build(
        &book.file_name().unwrap_or_default().to_string_lossy(),
        &totals_of(&parsed.pages),
        totals::stop_minutes(&rows),
        &totals::read(&rows),
    );

    // **機側データ集計の材料も、同じシートから拾っておきます**
    // (4本組は日報が持っている欄だけなので、それだけを材料にすると
    //  「同じシートなのに集計の答えが変わる」が起きます)
    let (taken, found) = tally::take_sheet(&fixed, &fixed.name, true, &one.line, coil);
    if found.skipped.is_empty() && !taken.is_empty() {
        one.tally_rows = taken.len();
        material
            .entry((one.report_date.clone(), one.line.clone()))
            .or_default()
            .extend(taken);
    }
    Ok((one, parsed.pages))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 読む相手は名前順でブックだけ() {
        let dir = std::env::temp_dir().join(format!("xlcsv_run_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("下")).unwrap();
        for name in ["2.xlsx", "1.xlsx", "~$1.xlsx", "めも.txt", "古い.xls"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::write(dir.join("下").join("3.xlsm"), b"x").unwrap();
        let found = gather(std::slice::from_ref(&dir));
        let names: Vec<String> = found
            .iter()
            .map(|one| one.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(
            names,
            ["1.xlsx", "2.xlsx", "3.xlsm"],
            "~$ と .xls と .txt は外す"
        );
    }

    #[test]
    fn 読めないブックは理由を持って止まる() {
        let dir = std::env::temp_dir().join(format!("xlcsv_run2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("こわれ.xlsx");
        std::fs::write(&bad, "これは zip ではありません").unwrap();
        let found = convert(
            std::slice::from_ref(&bad),
            &dir.join("出力"),
            "",
            true,
            None,
            &[],
            |_, _, _| {},
        );
        assert_eq!(found.files.len(), 1);
        assert!(!found.files[0].ok());
        assert!(found.written.is_empty(), "確かめるだけなので書きません");
    }
}
