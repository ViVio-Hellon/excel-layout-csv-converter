//! ロットを探す ── 期間とロット№で、当たった行を出す
//!
//! Python 側(`converter/plate_lot.py`)を移したものです。**読むだけ**で、
//! 何も書きません(CSVに出すときだけ書きます)。
//!
//! 探す先は3つ、**上から順に強い**:
//!
//! 1. **共有の日報データ**(`日報データ.sqlite3`)── 全ライン・全端末。
//!    日報管理ツールの「集計から除く」で外したページも入っています
//! 2. **集計明細CSV** ── 共有が読めないとき、共有に無いページ
//! 3. **紙(印刷用HTML)** ── 1と2のどちらにも無いページだけ開きます
//!
//! 一致は**前方一致**で、打った字もCSVの字も同じ直し方をしてから比べます
//! (全角→半角・小文字→大文字・英数字以外を落とす・7桁まで)。

use std::collections::BTreeSet;
use std::path::Path;

use jiff::civil::Date;
use unicode_normalization::UnicodeNormalization;

use crate::plate_source::Row;
use crate::{plate_paper, plate_source, report_db};

/// 集計明細CSVの頭(`集計明細_2026-11-17_L-1.csv`)
pub const PREFIX_DETAIL: &str = "集計明細_";

/// 画面に出す行の上限。**1画面で目で追える数**です
pub const LIMIT: usize = 200;

/// ロット№の桁(日報入力の欄と同じ)
pub const LOT_DIGITS: usize = 7;

/// ラインの欄の「全ライン」
pub const ALL_LABEL: &str = "全ライン";

/// 直の並び。**紙に出る順**で、知らない直は後ろへ
pub const SHIFT_ORDER: [&str; 6] = ["1直", "2直", "3直", "日勤", "4直", "5直"];

/// どこから読んだ行か。**共有の日報データがいちばん確か**です
pub const FROM_SHARED: &str = "共有の日報";
pub const FROM_DETAIL: &str = "集計明細";
pub const FROM_PAPER: &str = "印刷(集計に無い)";
pub const FROM_PAPER_EXCLUDED: &str = "印刷(集計から除く)";

/// 表の列。`(CSVの見出し, 画面の見出し, 数字の列か)`
pub const COLUMNS: [(&str, &str, bool); 18] = [
    ("日付", "作業日", false),
    ("ライン", "ライン", false),
    ("直", "直", false),
    ("ページ", "ページ", true),
    ("行", "行", true),
    ("ロット№", "ロット№", false),
    ("材・調質", "材・調質", false),
    ("製品寸法 厚×幅×丈", "厚×幅×丈", false),
    ("検入枚数", "検入枚数", true),
    ("", "開始", false),
    ("", "終了", false),
    ("実績合計 枚数", "実績枚数", true),
    ("実績合計 重量", "実績重量", true),
    ("作業時間(分)", "作業時間(分)", true),
    ("作業者", "作業者", false),
    ("用途名", "用途名", false),
    ("納入先", "納入先", false),
    ("", "どこから", false),
];

/// ロット№を比べる形へ(全角→半角・大文字・英数字だけ・7桁まで)。
///
/// **捨てずに直します** ── IME が全角のままだった、貼り付けた元が全角
/// だった、はどちらも現場で起きます。弾くと「打てているのに当たらない」
/// になります。
pub fn tidy_lot(text: &str) -> String {
    text.nfkc()
        .flat_map(|ch| ch.to_uppercase())
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(LOT_DIGITS)
        .collect()
}

/// 直の並びの鍵(紙に出る順。知らない直は後ろへ五十音で)
pub fn shift_sort_key(name: &str) -> (usize, String) {
    match SHIFT_ORDER.iter().position(|one| *one == name) {
        Some(at) => (at, String::new()),
        None => (SHIFT_ORDER.len(), name.to_string()),
    }
}

/// 画面に返す断り。`field` は直してほしい欄
#[derive(Debug, Clone)]
pub struct BadRequest {
    pub message: String,
    pub field: &'static str,
}

/// 当たった1行
#[derive(Debug, Clone)]
pub struct Found {
    pub date: String,
    pub line: String,
    pub shift: String,
    pub row: Row,
    pub source: &'static str,
}

/// 探した結果。**画面はこれを写すだけ**です
#[derive(Debug, Default, Clone)]
pub struct Outcome {
    pub lot: String,
    pub columns: Vec<String>,
    pub numeric: Vec<bool>,
    pub rows: Vec<Vec<String>>,
    /// 行ごとの鍵(画面の「日報を見る」が使います。表にもCSVにも出しません)
    pub keys: Vec<(String, String, String, String)>,
    pub total: usize,
    pub shown: usize,
    pub summary: String,
    pub warnings: Vec<String>,
    pub note: String,
    pub scope: String,
    pub skipped: Vec<(String, String, String)>,
    pub files: usize,
}

impl Outcome {
    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "lot": self.lot,
            "columns": self.columns,
            "keys": self.keys.iter().map(|(date, line, shift, page)| serde_json::json!({
                "date": date, "line": line, "shift": shift, "page": page,
            })).collect::<Vec<_>>(),
            "numeric": self.numeric,
            "rows": self.rows,
            "total": self.total,
            "shown": self.shown,
            "summary": self.summary,
            "warnings": self.warnings,
            "note": self.note,
            "scope": self.scope,
            "skipped": self.skipped.iter().map(|(line, date, reason)| serde_json::json!({
                "line": line, "date": date, "reason": reason,
            })).collect::<Vec<_>>(),
            "files": self.files,
            "limit": LIMIT,
        })
    }
}

/// `08:15`。片方しか無ければそのまま、どちらも無ければ空
fn clock(row: &Row, which: &str) -> String {
    let (hour_name, minute_name) = if which == "開始" {
        ("梱包作業時間 開始 時", "梱包作業時間 開始 分")
    } else {
        ("梱包作業時間 終了 時", "梱包作業時間 終了 分")
    };
    let hour = row.get(hour_name).map(|t| t.trim()).unwrap_or("");
    let minute = row.get(minute_name).map(|t| t.trim()).unwrap_or("");
    if hour.is_empty() && minute.is_empty() {
        return String::new();
    }
    format!(
        "{}:{}",
        if hour.is_empty() { "--" } else { hour },
        if minute.is_empty() { "--" } else { minute }
    )
}

fn cell(found: &Found, key: &str, label: &str) -> String {
    if label == "どこから" {
        return found.source.to_string();
    }
    if key.is_empty() {
        return clock(&found.row, label);
    }
    found
        .row
        .get(key)
        .map(|t| t.trim().to_string())
        .unwrap_or_default()
}

/// 作業日 → ライン → 直 → ページ → 行(紙をめくる順)
fn sort_key(found: &Found) -> (u8, Date, String, String, (usize, String), i64, i64) {
    let number = |name: &str| -> i64 {
        (plate_source::number(found.row.get(name).map(String::as_str).unwrap_or("")) * 1000.0)
            as i64
    };
    let (rank, day, text) = plate_source::sort_key(&found.date);
    (
        rank,
        day,
        text,
        found.line.clone(),
        shift_sort_key(&found.shift),
        number("ページ"),
        number("行"),
    )
}

/// 「2026-11-01 〜 2026-11-30 ／ L-1」。画面にも CSV にも同じ字を出します
pub fn note_of(lines: &[String], start: Date, end: Date) -> String {
    let mut span = plate_source::date_text(start);
    if start != end {
        span.push_str(&format!(" 〜 {}", plate_source::date_text(end)));
    }
    let who = if lines.is_empty() {
        ALL_LABEL.to_string()
    } else {
        lines.join("・")
    };
    format!("{span} ／ {who}")
}

/// `ロット検索_N71_2026-11-01-2026-11-30`
pub fn file_stem(lot: &str, start: Date, end: Date) -> String {
    let mut span = plate_source::date_text(start);
    if start != end {
        span.push_str(&format!("-{}", plate_source::date_text(end)));
    }
    let raw = format!("ロット検索_{lot}_{span}");
    // ファイル名に使えない字はまとめて `_` に
    let mut out = String::new();
    let mut last_bad = false;
    for ch in raw.chars() {
        if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            if !last_bad {
                out.push('_');
            }
            last_bad = true;
        } else {
            out.push(ch);
            last_bad = false;
        }
    }
    let out = out.trim().chars().take(120).collect::<String>();
    if out.is_empty() {
        "ロット検索".into()
    } else {
        out
    }
}

/// 期間とロット№で探す。**読むだけ**で、何も書きません。
pub fn search(
    base: &Path,
    lines: &[String],
    start: Date,
    end: Date,
    lot: &str,
    shared: Option<&Path>,
) -> Result<Outcome, BadRequest> {
    let wanted = tidy_lot(lot);
    if wanted.is_empty() {
        return Err(BadRequest {
            message: "ロット№を入れてください(頭の数桁だけでも探せます)".into(),
            field: "lot",
        });
    }
    let (start, end) = if start > end {
        (end, start)
    } else {
        (start, end)
    };
    let mut lines: Vec<String> = lines.to_vec();
    if lines.is_empty() {
        lines = plate_source::lines(base)
            .into_iter()
            .filter(|one| one.has_aggregate)
            .map(|one| one.name)
            .collect();
    }
    if lines.is_empty() {
        return Err(BadRequest {
            message: "参照パスの下にラインのフォルダがありません".into(),
            field: "line",
        });
    }

    let mut result = Outcome {
        lot: wanted.clone(),
        ..Outcome::default()
    };
    let mut found: Vec<Found> = Vec::new();
    //: すでに出どころのあるページ。**上から順に強い**(共有 → 集計明細 → 紙)
    let mut covered: BTreeSet<(String, String, String, String)> = BTreeSet::new();

    // ① 共有の日報データ
    if let Some(shared) = shared {
        let (read, rows, truncated) = report_db::lot_rows(
            shared,
            &lines,
            start,
            end,
            &wanted,
            report_db::SECONDS,
            report_db::CAP,
        );
        result.files += 1;
        if read.ok() {
            result.scope = FROM_SHARED.into();
            if truncated {
                result.warnings.push(format!(
                    "共有の日報データで当たった行が {}行 を超えたので、そこで読むのを\
                     やめました。ロット№の桁を増やすか、期間を絞ってください",
                    report_db::CAP
                ));
            }
            for row in rows {
                let key = (
                    row.get("日付").cloned().unwrap_or_default(),
                    row.get("ライン").cloned().unwrap_or_default(),
                    row.get("直").cloned().unwrap_or_default(),
                    row.get("ページ").cloned().unwrap_or_default(),
                );
                covered.insert(key.clone());
                found.push(Found {
                    date: key.0,
                    line: key.1,
                    shift: key.2,
                    row,
                    source: FROM_SHARED,
                });
            }
        } else {
            result.warnings.push(format!(
                "{}、集計明細CSVと紙で探しました(集計から除いた作業者のページは、\
                 紙のあるぶんだけ出ます)",
                read.reason()
            ));
        }
    }
    let from_shared = covered.clone();

    // ② 集計明細CSV
    for line in &lines {
        let picked: Vec<(Date, std::path::PathBuf)> = plate_source::days(base, line)
            .into_iter()
            .filter(|(day, _)| *day >= start && *day <= end)
            .collect();
        if picked.len() > plate_source::MAX_DAYS {
            return Err(BadRequest {
                message: format!(
                    "{line}: 期間が広すぎます({} 日。一度に {} 日までです)",
                    picked.len(),
                    plate_source::MAX_DAYS
                ),
                field: "start",
            });
        }
        for (day, folder) in picked {
            let stamp = plate_source::date_text(day);
            let Some(path) = plate_source::find_csv(&folder, PREFIX_DETAIL) else {
                continue; // その日は明細が無い(集計だけの日もあります)
            };
            let (rows, header, problem) = plate_source::read_csv(&path);
            result.files += 1;
            if !problem.is_empty() {
                result.skipped.push((
                    line.clone(),
                    stamp.clone(),
                    format!("集計明細CSVが{problem}"),
                ));
                continue;
            }
            if !header.iter().any(|name| name == "ロット№") {
                result.skipped.push((
                    line.clone(),
                    stamp.clone(),
                    "集計明細CSVに「ロット№」の列がありません".into(),
                ));
                continue;
            }
            for row in rows {
                let key = (
                    stamp.clone(),
                    line.clone(),
                    row.get("直").cloned().unwrap_or_default(),
                    row.get("ページ")
                        .map(|t| t.trim().to_string())
                        .unwrap_or_default(),
                );
                if from_shared.contains(&key) {
                    continue; // 共有から読んだページ(二重に出さない)
                }
                // **当たらない行も、ページだけは覚えます**(紙を読むかどうかの判断に使います)
                covered.insert(key);
                let lot = row.get("ロット№").map(String::as_str).unwrap_or("");
                if !tidy_lot(lot).starts_with(&wanted) {
                    continue;
                }
                let date = row
                    .get("日付")
                    .filter(|t| !t.is_empty())
                    .cloned()
                    .unwrap_or_else(|| stamp.clone());
                let name = row
                    .get("ライン")
                    .filter(|t| !t.is_empty())
                    .cloned()
                    .unwrap_or_else(|| line.clone());
                let shift = row.get("直").cloned().unwrap_or_default();
                found.push(Found {
                    date,
                    line: name,
                    shift,
                    row,
                    source: FROM_DETAIL,
                });
            }
        }
    }

    // ③ 紙(集計に入っていないページだけ)
    found.extend(from_paper(
        base,
        &lines,
        start,
        end,
        &wanted,
        &covered,
        &mut result,
    ));

    found.sort_by_key(sort_key);
    let shown: Vec<&Found> = found.iter().take(LIMIT).collect();
    result.columns = COLUMNS
        .iter()
        .map(|(_, label, _)| label.to_string())
        .collect();
    result.numeric = COLUMNS.iter().map(|(_, _, numeric)| *numeric).collect();
    result.rows = shown
        .iter()
        .map(|one| {
            COLUMNS
                .iter()
                .map(|(key, label, _)| cell(one, key, label))
                .collect()
        })
        .collect();
    result.keys = shown
        .iter()
        .map(|one| {
            (
                one.date.clone(),
                one.line.clone(),
                one.shift.clone(),
                one.row
                    .get("ページ")
                    .map(|t| t.trim().to_string())
                    .unwrap_or_default(),
            )
        })
        .collect();
    result.total = found.len();
    result.shown = shown.len();
    result.note = note_of(&lines, start, end);
    result.scope = if result.scope.is_empty() {
        if shared.is_none() {
            "集計明細CSVと紙(印刷用HTML)".into()
        } else {
            "集計明細CSVと紙(印刷用HTML) ── 共有の日報データは読めませんでした".into()
        }
    } else {
        "共有の日報データ(全ライン・全端末) + 集計明細CSV + 紙(印刷用HTML)".into()
    };

    if result.total > 0 {
        let lots: BTreeSet<String> = found
            .iter()
            .map(|one| tidy_lot(one.row.get("ロット№").map(String::as_str).unwrap_or("")))
            .collect();
        let shifts: BTreeSet<(String, String, String)> = found
            .iter()
            .map(|one| (one.date.clone(), one.line.clone(), one.shift.clone()))
            .collect();
        let names: BTreeSet<String> = found.iter().map(|one| one.line.clone()).collect();
        let mut spread = format!("{}ロット・{}直", lots.len(), shifts.len());
        if names.len() > 1 {
            spread.push_str(&format!("・{}ライン", names.len()));
        }
        result.summary = format!("{wanted} で始まるロット: {}行({spread})", result.total);
    }
    if result.total > LIMIT {
        result.warnings.push(format!(
            "当たった行が {}行 あり、多すぎるので先の {LIMIT}行だけ出しています。\
             ロット№の桁を増やすか、期間を絞ってください",
            result.total
        ));
    } else if result.total == 0 {
        result.warnings.push(format!(
            "{wanted} で始まるロットの行は、{} にはありません(期間を広げるか、\
             ラインを「全ライン」に、またはロット№の桁を減らしてください)",
            result.note
        ));
    }
    if result.files == 0 {
        result.warnings.push(
            "集計明細CSVが1本もありませんでした ── 変換タブで出したぶんが参照パスに\
             入っているか確かめてください(ロットの行は集計明細CSVにしかありません)"
                .into(),
        );
    }
    crate::log::info(format!(
        "ロットを探す: {wanted} 期間={}〜{} ライン={} → {}行(読んだCSV {}本)",
        plate_source::date_text(start),
        plate_source::date_text(end),
        lines.join("／"),
        result.total,
        result.files
    ));
    Ok(result)
}

/// **集計に入っていないページ**を、紙(印刷用HTML)から拾う。
///
/// 「集計から除く」のページは集計明細CSVに出ません。紙は残っているので、
/// **集計明細に無かったページの紙だけ**を開きます ── ふだん(除外が無い日)は
/// 1枚も開きません。紙には用途名・納入先・作業時間の欄がありません
/// (紙の印刷範囲の外)。空欄のまま出します。
fn from_paper(
    base: &Path,
    lines: &[String],
    start: Date,
    end: Date,
    wanted: &str,
    covered: &BTreeSet<(String, String, String, String)>,
    result: &mut Outcome,
) -> Vec<Found> {
    let mut out = Vec::new();
    let mut opened = 0usize;
    for line in lines {
        for (stamp, name, shift, page, path) in plate_paper::pages(base, line, start, end) {
            if covered.contains(&(stamp.clone(), line.clone(), shift.clone(), page.clone())) {
                continue; // 集計明細にあるページ(開きません)
            }
            if opened >= plate_paper::MAX_FILES {
                result.warnings.push(format!(
                    "集計に無いページの紙が {} 枚を超えたので、そこで読むのをやめました\
                     (期間を絞ってください)",
                    plate_paper::MAX_FILES
                ));
                return out;
            }
            let sheet = plate_paper::read(&path);
            opened += 1;
            result.files += 1;
            let Some(sheet) = sheet else {
                let file = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                result.skipped.push((
                    line.clone(),
                    stamp.clone(),
                    format!("紙を読めません({file})"),
                ));
                continue;
            };
            let source = if sheet.excluded() {
                FROM_PAPER_EXCLUDED
            } else {
                FROM_PAPER
            };
            for row in &sheet.rows {
                let lot = row.get("ロット№").map(String::as_str).unwrap_or("");
                if !tidy_lot(lot).starts_with(wanted) {
                    continue;
                }
                let mut row = row.clone();
                row.entry("作業者".into())
                    .or_insert_with(|| sheet.worker.clone());
                // 紙の行には日付・ライン・直が入っていません(頭に1つだけ)。
                // **行ごとに入れ直します**
                row.insert("日付".into(), stamp.clone());
                let who = if name.is_empty() {
                    line.clone()
                } else {
                    name.clone()
                };
                row.insert("ライン".into(), who.clone());
                row.insert("直".into(), shift.clone());
                row.insert("ページ".into(), page.clone());
                out.push(Found {
                    date: stamp.clone(),
                    line: who,
                    shift: shift.clone(),
                    row,
                    source,
                });
            }
        }
    }
    if opened > 0 {
        crate::log::info(format!(
            "集計に無いページの紙を {opened} 枚読みました(当たり {} 行)",
            out.len()
        ));
    }
    out
}

/// 当たった行を CSV にする。**画面と同じ行**です。
///
/// 1行目に探した条件を書きます ── メールに添えた瞬間にフォルダから離れるので、
/// 何を探したぶんなのか分からないと使えません。
pub fn write_csv(
    result: &Outcome,
    out_dir: &Path,
    start: Date,
    end: Date,
) -> std::io::Result<(std::path::PathBuf, usize)> {
    std::fs::create_dir_all(out_dir)?;
    let path = out_dir.join(format!("{}.csv", file_stem(&result.lot, start, end)));
    let mut body: Vec<u8> = Vec::new();
    // **BOM付きUTF-8**(Excelでそのまま開けるように)
    body.extend_from_slice("\u{feff}".as_bytes());
    {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(&mut body);
        // 1行目に探した条件(メールに添えた瞬間にフォルダから離れるので)
        writer.write_record([
            format!("ロットを探す  {} で始まるロット", result.lot),
            result.note.clone(),
            if result.total <= LIMIT {
                format!("{}行", result.total)
            } else {
                format!("{}行のうち先の {LIMIT}行", result.total)
            },
        ])?;
        writer.flush()?;
    }
    // 空の行。**自分で書きます** ── csv に空の行を書かせると `""` が出ます
    body.extend_from_slice(b"\r\n");
    {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(&mut body);
        writer.write_record(&result.columns)?;
        for row in &result.rows {
            writer.write_record(row)?;
        }
        writer.flush()?;
    }
    std::fs::write(&path, body)?;
    crate::log::info(format!(
        "ロット検索のCSVを書きました: {} ({} 行)",
        path.display(),
        result.rows.len()
    ));
    Ok((path, result.rows.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 参照パス(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_lot_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 集計明細CSVを1本置きます(見出しは本物と同じ字)
    fn 明細を置く(base: &Path, line: &str, day: &str, rows: &[&[&str]]) {
        let (month, number) = day.split_at(7); // 2026-11-17 → 2026-11 / -17
        let folder = base
            .join(line)
            .join("集計")
            .join(month.replace('-', "."))
            .join(number.trim_start_matches('-').trim_start_matches('0'));
        std::fs::create_dir_all(&folder).unwrap();
        let mut text = String::from("\u{feff}");
        text.push_str(
            "日付,ライン,直,ページ,行,ロット№,材・調質,検入枚数,実績合計 枚数,作業者\r\n",
        );
        for row in rows {
            text.push_str(&row.join(","));
            text.push_str("\r\n");
        }
        std::fs::write(folder.join(format!("集計明細_{day}_{line}.csv")), text).unwrap();
    }

    #[test]
    fn ロット番号は打ち方が違っても当たる形に直る() {
        assert_eq!(tidy_lot("ｎ７１"), "N71");
        assert_eq!(tidy_lot(" n71 "), "N71");
        assert_eq!(tidy_lot("n-71"), "N71");
        assert_eq!(tidy_lot("N7131T0123"), "N7131T0", "7桁まで");
        assert_eq!(tidy_lot(""), "");
        assert_eq!(tidy_lot("ｱ"), "", "英数字でない字は落とします");
    }

    #[test]
    fn 時と分は1つにする() {
        let mut row = Row::new();
        row.insert("梱包作業時間 開始 時".into(), "08".into());
        row.insert("梱包作業時間 開始 分".into(), "15".into());
        assert_eq!(clock(&row, "開始"), "08:15");
        assert_eq!(clock(&row, "終了"), "", "どちらも無ければ空");
        row.insert("梱包作業時間 終了 時".into(), "09".into());
        assert_eq!(clock(&row, "終了"), "09:--", "片方しか無ければそのまま");
    }

    #[test]
    fn 直は紙に出る順に並ぶ() {
        let mut names = vec!["日勤", "3直", "よその直", "1直", "2直"];
        names.sort_by_key(|name| shift_sort_key(name));
        assert_eq!(names, ["1直", "2直", "3直", "日勤", "よその直"]);
    }

    #[test]
    fn 条件の書き方は画面も出力も同じ() {
        let (start, end) = (
            Date::new(2026, 11, 1).unwrap(),
            Date::new(2026, 11, 30).unwrap(),
        );
        assert_eq!(
            note_of(&[], start, end),
            "2026-11-01 〜 2026-11-30 ／ 全ライン"
        );
        assert_eq!(
            note_of(&["L-1".into(), "LS".into()], start, start),
            "2026-11-01 ／ L-1・LS"
        );
        assert_eq!(
            file_stem("N71", start, end),
            "ロット検索_N71_2026-11-01-2026-11-30"
        );
        // ファイル名に使えない字は `_` に
        assert_eq!(
            file_stem("A/B:C", start, start),
            "ロット検索_A_B_C_2026-11-01"
        );
    }

    #[test]
    fn 集計明細から当たった行を出す() {
        let base = 参照パス("find");
        明細を置く(
            &base,
            "L-1",
            "2026-11-17",
            &[
                &[
                    "2026-11-17",
                    "L-1",
                    "1直",
                    "1",
                    "1",
                    "X7100",
                    "SS400",
                    "40",
                    "40",
                    "山田",
                ],
                &[
                    "2026-11-17",
                    "L-1",
                    "1直",
                    "1",
                    "2",
                    "Y1000",
                    "SS400",
                    "40",
                    "40",
                    "山田",
                ],
                &[
                    "2026-11-17",
                    "L-1",
                    "2直",
                    "1",
                    "1",
                    "ｘ７１０１",
                    "SS400",
                    "40",
                    "40",
                    "佐藤",
                ],
            ],
        );
        let found = search(
            &base,
            &[],
            Date::new(2026, 11, 1).unwrap(),
            Date::new(2026, 11, 30).unwrap(),
            "x71",
            None,
        )
        .expect("探せます");
        assert_eq!(found.total, 2, "全角で打ってある行も当たります");
        assert_eq!(found.rows[0][5], "X7100");
        assert_eq!(found.rows[1][5], "ｘ７１０１", "**元の字のまま**出します");
        assert_eq!(found.rows[0][17], FROM_DETAIL, "どこから");
        assert!(found.summary.contains("2行"), "{}", found.summary);
        assert!(found.scope.contains("集計明細"), "{}", found.scope);
        // 画面の「日報を見る」が使う鍵
        assert_eq!(
            found.keys[0],
            ("2026-11-17".into(), "L-1".into(), "1直".into(), "1".into())
        );
    }

    #[test]
    fn 当たらなければ言葉で言う() {
        let base = 参照パス("none");
        明細を置く(
            &base,
            "L-1",
            "2026-11-17",
            &[&[
                "2026-11-17",
                "L-1",
                "1直",
                "1",
                "1",
                "Y1000",
                "SS400",
                "40",
                "40",
                "山田",
            ]],
        );
        let found = search(
            &base,
            &[],
            Date::new(2026, 11, 1).unwrap(),
            Date::new(2026, 11, 30).unwrap(),
            "X71",
            None,
        )
        .unwrap();
        assert_eq!(found.total, 0);
        assert!(
            found.warnings[0].contains("にはありません"),
            "{:?}",
            found.warnings
        );
    }

    #[test]
    fn ロット番号が空なら断る() {
        let base = 参照パス("empty");
        let bad = search(
            &base,
            &[],
            Date::new(2026, 11, 1).unwrap(),
            Date::new(2026, 11, 30).unwrap(),
            "  ",
            None,
        )
        .expect_err("断ります");
        assert_eq!(bad.field, "lot");
        assert!(bad.message.contains("ロット№を入れてください"));
    }

    #[test]
    fn ラインが1つも無ければ断る() {
        let base = 参照パス("noline");
        let bad = search(
            &base,
            &[],
            Date::new(2026, 11, 1).unwrap(),
            Date::new(2026, 11, 30).unwrap(),
            "X71",
            None,
        )
        .expect_err("断ります");
        assert_eq!(bad.field, "line");
    }
}
