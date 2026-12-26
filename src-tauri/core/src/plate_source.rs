//! 板データ参照パスを**見る**(日付の読み方・ラインの一覧・日フォルダ)
//!
//! Python 側(`converter/plate_source.py`)の読み取りのところを移したものです。
//! 読むのは**フォルダの名前だけ**で、CSV は開きません ── ひと月を指しても
//! 1年ぶんのCSVを読まないための形です。
//!
//! ```text
//! <参照パス>\<ライン>\集計\2026.11\17\集計_2026-11-17_LS.csv
//!                     └種類  └年.月 └日
//! ```

use std::path::{Path, PathBuf};

use std::collections::BTreeMap;

use jiff::civil::Date;

/// CSVの1行(見出し → 値)
pub type Row = BTreeMap<String, String>;

/// ラインフォルダの下の種類(日報管理ツールの `KIND_AGGREGATE` と同じ字)
pub const KIND_AGGREGATE: &str = "集計";

/// 一度に読める日数の上限
pub const MAX_DAYS: usize = 400;

/// `2026-11-17` / `2026/11/17` / `2026.11.17` / `2026年11月17日` を受けます。
///
/// CSVの中の「日付」列は書き手によって区切りが違います ── **読めない1行で
/// 日が飛ぶ**より受けます。
pub fn parse_date(text: &str) -> Option<Date> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let trimmed = trimmed.strip_suffix('日').unwrap_or(trimmed);
    let parts: Vec<&str> = trimmed.split(['-', '/', '.', '年', '月']).collect();
    if parts.len() != 3 {
        return None;
    }
    let year: i16 = parts[0].trim().parse().ok()?;
    let month: i8 = parts[1].trim().parse().ok()?;
    let day: i8 = parts[2].trim().parse().ok()?;
    Date::new(year, month, day).ok()
}

/// 画面と出力で使う書き方(`2026-11-17`)
pub fn date_text(value: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        value.year(),
        value.month(),
        value.day()
    )
}

/// 日付の列を**日付として**並べるための鍵。
///
/// 字の順だと `1日` が `19日` の後ろへ行きます(実際にグラフの横軸が
/// 10日 → 19日 → 1日 → 20日 の順になりました)。読めない字は**いちばん
/// 後ろ**に、元の字の順で置きます(捨てません)。
pub fn sort_key(text: &str) -> (u8, Date, String) {
    match parse_date(text) {
        Some(found) => (0, found, String::new()),
        None => (1, Date::MAX, text.to_string()),
    }
}

/// ラインフォルダ1つぶん。**画面の一覧に出すもの。**
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineFound {
    pub name: String,
    /// 集計フォルダがあるか(無ければ読む相手が無い ── 紙だけのライン)
    pub has_aggregate: bool,
    pub days: usize,
    pub first: String,
    pub last: String,
}

impl LineFound {
    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name,
            "has_aggregate": self.has_aggregate,
            "days": self.days,
            "first": self.first,
            "last": self.last,
        })
    }
}

/// `2026.11` のような月フォルダか。そうなら `(年, 月)`
pub fn month_of(name: &str) -> Option<(i16, i8)> {
    let (year, month) = name.split_once('.')?;
    if year.len() != 4 || month.len() != 2 {
        return None;
    }
    if !year.bytes().all(|b| b.is_ascii_digit()) || !month.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((year.parse().ok()?, month.parse().ok()?))
}

/// `17` / `7` のような日フォルダか
pub fn day_of(name: &str) -> Option<i8> {
    if name.is_empty() || name.len() > 2 || !name.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    name.parse().ok()
}

fn folders(base: &Path) -> Vec<PathBuf> {
    let Ok(found) = std::fs::read_dir(base) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = found
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    out.sort();
    out
}

/// そのラインの日フォルダを**日付順**に並べる。
pub fn days(base: &Path, line: &str) -> Vec<(Date, PathBuf)> {
    let root = base.join(line).join(KIND_AGGREGATE);
    let mut found: Vec<(Date, PathBuf)> = Vec::new();
    if !root.is_dir() {
        return found;
    }
    for month in folders(&root) {
        let name = month
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let Some((year, mon)) = month_of(&name) else {
            continue;
        };
        for folder in folders(&month) {
            let day_name = folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let Some(day) = day_of(&day_name) else {
                continue;
            };
            // 2月30日のようなフォルダ名は飛ばします
            if let Ok(when) = Date::new(year, mon, day) {
                found.push((when, folder));
            }
        }
    }
    found.sort_by_key(|(day, _)| *day);
    found
}

/// 参照パス直下のラインフォルダを並べる(`L-1` `LS` …)。
///
/// **中を見ないと分かりません。** フォルダ名からはラインかどうか決められない
/// ので(`配布設定` のような持ちものも並びます)、`集計` フォルダを持っているか
/// で見分けます ── 無いものも一覧には出して「集計がありません」と言います。
pub fn lines(base: &Path) -> Vec<LineFound> {
    let mut out = Vec::new();
    if std::fs::read_dir(base).is_err() {
        crate::log::warn(format!("板データ参照パスを開けません: {}", base.display()));
        return out;
    }
    for child in folders(base) {
        let name = child
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let mut one = LineFound {
            has_aggregate: child.join(KIND_AGGREGATE).is_dir(),
            name,
            ..LineFound::default()
        };
        if one.has_aggregate {
            let dates = days(base, &one.name);
            one.days = dates.len();
            if let (Some((first, _)), Some((last, _))) = (dates.first(), dates.last()) {
                one.first = date_text(*first);
                one.last = date_text(*last);
            }
        }
        out.push(one);
    }
    out
}

/// 期間を指していないときに見せる既定(**直近1か月**)
const DEFAULT_SPAN_DAYS: i32 = 30;

/// 一覧から、**既定で見せる期間**を決める。
///
/// データがあるのに「0件」と出る画面にしないため、**いちばん新しい日**を
/// 末尾にして、そこから1か月ぶんを初期値にします。
pub fn span(found: &[LineFound]) -> (String, String) {
    let today = jiff::Zoned::now().date();
    let back = |day: jiff::civil::Date| {
        day.checked_sub(jiff::Span::new().days(DEFAULT_SPAN_DAYS))
            .unwrap_or(day)
    };
    let last = found
        .iter()
        .filter(|one| !one.last.is_empty())
        .map(|one| one.last.clone())
        .max();
    let Some(last) = last else {
        return (date_text(back(today)), date_text(today));
    };
    let end = parse_date(&last).unwrap_or(today);
    let first = found
        .iter()
        .filter(|one| !one.first.is_empty())
        .map(|one| one.first.clone())
        .min();
    let mut start = back(end);
    if let Some(earliest) = first.as_deref().and_then(parse_date) {
        if earliest > start {
            start = earliest;
        }
    }
    (date_text(start), date_text(end))
}

/// CSVの数の欄を数にする。**空欄と読めない字は 0** にします。
///
/// グラフと合計のためのものです ── 1つ読めない欄があるだけでその日が
/// 消えるより、0 として足すほうが見える形になります。
pub fn number(text: &str) -> f64 {
    let trimmed = text.trim().replace(',', "");
    if trimmed.is_empty() {
        return 0.0;
    }
    trimmed.parse().unwrap_or(0.0)
}

/// 日フォルダの中から、頭の字で1本選ぶ。
///
/// 同じ日に2本あることはありませんが、**名前順でいちばん後ろ**を取ります
/// ── 書き直したものが残っていたら新しいほうです。
pub fn find_csv(folder: &Path, prefix: &str) -> Option<PathBuf> {
    let found = std::fs::read_dir(folder).ok()?;
    let mut files: Vec<PathBuf> = found
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .map(|n| n.to_string_lossy().starts_with(prefix))
                    .unwrap_or(false)
                && path
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase() == "csv")
                    .unwrap_or(false)
        })
        .collect();
    files.sort();
    files.pop()
}

/// 1本読む。`(行, 見出し, うまくいかなかった理由)`。
///
/// **BOM付きUTF-8で書かれています**(Excelでそのまま開けるように)。
/// 文字が壊れている1字でCSV全体を落とさないよう、読めない字は置き換えます
/// ── 数字と日付が読めれば集計はできます。
pub fn read_csv(path: &Path) -> (Vec<Row>, Vec<String>, String) {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(reason) if reason.kind() == std::io::ErrorKind::NotFound => {
            return (Vec::new(), Vec::new(), "ありません".into())
        }
        Err(reason) => return (Vec::new(), Vec::new(), format!("読めません({reason})")),
    };
    let text = String::from_utf8_lossy(&raw);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(text.as_bytes());
    let header: Vec<String> = match reader.headers() {
        Ok(found) => found
            .iter()
            .map(str::to_string)
            .filter(|name| !name.is_empty())
            .collect(),
        Err(reason) => return (Vec::new(), Vec::new(), format!("読めません({reason})")),
    };
    // 見出しの並び(空欄も数に入れます ── 値と位置を合わせるため)
    let names: Vec<String> = reader
        .headers()
        .map(|found| found.iter().map(str::to_string).collect())
        .unwrap_or_default();
    let mut rows = Vec::new();
    for record in reader.records().flatten() {
        let mut row = Row::new();
        for (at, name) in names.iter().enumerate() {
            if name.is_empty() {
                continue;
            }
            row.insert(name.clone(), record.get(at).unwrap_or("").to_string());
        }
        rows.push(row);
    }
    (rows, header, String::new())
}

/// 集計CSVの列(出すときの並び。知らない列は見つけた順で後ろへ)
pub const AGGREGATE_COLUMNS: [&str; 15] = [
    "日付",
    "ライン",
    "直",
    "合計枚数",
    "合計重量(t)",
    "作業時間合計(分)",
    "稼働時間合計(分)",
    "操業時間(分)",
    "管理ロス設備停止(分)",
    "段取り・突発停止(分)",
    "ハンドリング停止(分)",
    "その他(分)",
    "停止合計(分)",
    "稼働率(%)",
    "生産性(t/h)",
];

/// 停止内訳CSVの列(同じ考え方)
pub const STOP_COLUMNS: [&str; 15] = [
    "日付",
    "ライン",
    "直",
    "区分",
    "分類",
    "記号",
    "内訳",
    "ページ",
    "行",
    "LOTNO",
    "停止の位置",
    "回数",
    "停止時間(分)",
    "その直の停止に占める割合(%)",
    "休憩の時刻",
];

/// これが無ければ集計CSVとみなしません(**別のCSVを読み込まないため**)
pub const AGGREGATE_REQUIRED: [&str; 3] = ["日付", "ライン", "直"];

/// 集計CSVの頭
pub const PREFIX_AGGREGATE: &str = "集計_";

/// 停止内訳CSVの頭
pub const PREFIX_STOP: &str = "停止内訳_";

/// まとめた結果。**何を読んで、何を読めなかったかまで持ちます。**
#[derive(Debug, Default, Clone)]
pub struct Collected {
    /// 集計CSVの行(期間ぶん縦に連結。日付 → ライン → 直 の順)
    pub rows: Vec<Row>,
    /// 出すときの列の並び(既知の列 → 見つかった知らない列)
    pub columns: Vec<String>,
    /// 停止内訳の行(グラフの材料)
    pub stops: Vec<Row>,
    pub stop_columns: Vec<String>,
    /// 読めた日(日付の字)と、読んだライン
    pub dates: Vec<String>,
    pub lines: Vec<String>,
    /// 読めなかったもの(ライン・日付・理由)。**画面に出します**
    pub skipped: Vec<(String, String, String)>,
    pub files: usize,
}

impl Collected {
    pub fn empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "rows": self.rows.len(),
            "stops": self.stops.len(),
            "dates": self.dates,
            "lines": self.lines,
            "files": self.files,
            "skipped": self.skipped.iter().map(|(line, date, reason)| serde_json::json!({
                "line": line, "date": date, "reason": reason,
            })).collect::<Vec<_>>(),
        })
    }
}

/// 既知の列を決めた並びで、知らない列は**見つけた順で後ろへ**
fn order_columns(known: &[&str], seen: &[String]) -> Vec<String> {
    let mut out: Vec<String> = known
        .iter()
        .filter(|name| seen.iter().any(|one| one == *name))
        .map(|name| name.to_string())
        .collect();
    out.extend(
        seen.iter()
            .filter(|name| !known.contains(&name.as_str()))
            .cloned(),
    );
    out
}

/// 期間とラインを決めて、集計CSVを1つにまとめる。
///
/// **読む順は日付 → ライン**です。`start` > `end` でも受けます(入れ替えます)
/// ── 打ち間違いで「0件でした」とだけ出るより、意図どおりに動くほうが親切です。
pub fn collect(
    base: &Path,
    chosen: &[String],
    start: Date,
    end: Date,
    with_stops: bool,
) -> Result<Collected, String> {
    let (start, end) = if start > end {
        (end, start)
    } else {
        (start, end)
    };
    let mut result = Collected::default();
    let mut seen_cols: Vec<String> = Vec::new();
    let mut seen_stop_cols: Vec<String> = Vec::new();
    let mut dates: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for line in chosen {
        let picked: Vec<(Date, PathBuf)> = days(base, line)
            .into_iter()
            .filter(|(day, _)| *day >= start && *day <= end)
            .collect();
        if picked.is_empty() {
            result.skipped.push((
                line.clone(),
                String::new(),
                "その期間の日フォルダがありません".into(),
            ));
            continue;
        }
        if picked.len() > MAX_DAYS {
            return Err(format!(
                "{line}: 期間が広すぎます({} 日。一度に {MAX_DAYS} 日までです)",
                picked.len()
            ));
        }
        result.lines.push(line.clone());
        for (day, folder) in picked {
            let stamp = date_text(day);
            let Some(path) = find_csv(&folder, PREFIX_AGGREGATE) else {
                result
                    .skipped
                    .push((line.clone(), stamp.clone(), "集計CSVがありません".into()));
                continue;
            };
            let (rows, header, problem) = read_csv(&path);
            result.files += 1;
            if !problem.is_empty() {
                result
                    .skipped
                    .push((line.clone(), stamp.clone(), format!("集計CSVが{problem}")));
                continue;
            }
            if !AGGREGATE_REQUIRED
                .iter()
                .all(|name| header.iter().any(|one| one == name))
            {
                result.skipped.push((
                    line.clone(),
                    stamp.clone(),
                    format!(
                        "集計CSVの見出しが違います({} がありません)",
                        AGGREGATE_REQUIRED.join("・")
                    ),
                ));
                continue;
            }
            for name in &header {
                if !seen_cols.contains(name) {
                    seen_cols.push(name.clone());
                }
            }
            let mut kept = 0;
            for mut row in rows {
                // **フォルダの日付を信じます。** 行の日付が空でも、
                // どの日のものかはフォルダで決まっています
                if row.get("日付").map(String::is_empty).unwrap_or(true) {
                    row.insert("日付".into(), stamp.clone());
                }
                if row.get("ライン").map(String::is_empty).unwrap_or(true) {
                    row.insert("ライン".into(), line.clone());
                }
                result.rows.push(row);
                kept += 1;
            }
            if kept > 0 {
                dates.insert(stamp.clone());
            } else {
                result.skipped.push((
                    line.clone(),
                    stamp.clone(),
                    "集計CSVに行がありません".into(),
                ));
            }

            if !with_stops {
                continue;
            }
            let Some(stop_path) = find_csv(&folder, PREFIX_STOP) else {
                continue; // 停止が無い日もあります(止めていない)
            };
            let (stop_rows, stop_header, stop_problem) = read_csv(&stop_path);
            result.files += 1;
            if !stop_problem.is_empty() {
                result.skipped.push((
                    line.clone(),
                    stamp.clone(),
                    format!("停止内訳CSVが{stop_problem}"),
                ));
                continue;
            }
            for name in &stop_header {
                if !seen_stop_cols.contains(name) {
                    seen_stop_cols.push(name.clone());
                }
            }
            for mut row in stop_rows {
                if row.get("日付").map(String::is_empty).unwrap_or(true) {
                    row.insert("日付".into(), stamp.clone());
                }
                if row.get("ライン").map(String::is_empty).unwrap_or(true) {
                    row.insert("ライン".into(), line.clone());
                }
                result.stops.push(row);
            }
        }
    }

    let key = |row: &Row| {
        (
            sort_key(row.get("日付").map(String::as_str).unwrap_or("")),
            row.get("ライン").cloned().unwrap_or_default(),
            row.get("直").cloned().unwrap_or_default(),
        )
    };
    result.rows.sort_by_key(&key);
    result.stops.sort_by_key(&key);
    result.columns = order_columns(&AGGREGATE_COLUMNS, &seen_cols);
    result.stop_columns = order_columns(&STOP_COLUMNS, &seen_stop_cols);
    let mut found: Vec<String> = dates.into_iter().collect();
    found.sort_by_key(|text| sort_key(text));
    result.dates = found;
    crate::log::info(format!(
        "板集計: ライン={} 期間={}〜{} 日数={} 行={} 停止={} 読めず={}",
        if chosen.is_empty() {
            "(なし)".into()
        } else {
            chosen.join("／")
        },
        date_text(start),
        date_text(end),
        result.dates.len(),
        result.rows.len(),
        result.stops.len(),
        result.skipped.len()
    ));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 参照パス(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_plate_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn 日を置く(base: &Path, line: &str, month: &str, day: &str) {
        let dir = base.join(line).join(KIND_AGGREGATE).join(month).join(day);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("集計_x.csv"), "日付\n").unwrap();
    }

    #[test]
    fn 日付はどの区切りでも読む() {
        let want = Date::new(2026, 11, 17).unwrap();
        for text in [
            "2026-11-17",
            "2026/11/17",
            "2026.11.17",
            "2026年11月17日",
            " 2026-11-17 ",
        ] {
            assert_eq!(parse_date(text), Some(want), "{text}");
        }
        for text in ["", "きのう", "2026-11", "2026-13-01", "2026-02-30"] {
            assert_eq!(parse_date(text), None, "{text}");
        }
        assert_eq!(date_text(want), "2026-11-17");
    }

    #[test]
    fn 日付の並びは字の順ではない() {
        let mut texts = vec![
            "2026年11月19日",
            "2026年11月1日",
            "2026年11月10日",
            "よめない",
        ];
        texts.sort_by_key(|t| sort_key(t));
        assert_eq!(
            texts,
            [
                "2026年11月1日",
                "2026年11月10日",
                "2026年11月19日",
                "よめない"
            ]
        );
    }

    #[test]
    fn ラインの一覧は集計フォルダで見分ける() {
        let base = 参照パス("lines");
        日を置く(&base, "L-1", "2026.11", "1");
        日を置く(&base, "L-1", "2026.11", "17");
        日を置く(&base, "L-1", "2026.12", "3");
        // 集計が無いもの(紙だけのライン)も一覧には出します
        std::fs::create_dir_all(base.join("L-2").join("印刷")).unwrap();
        // 持ちもののフォルダも出ますが、集計はありません
        std::fs::create_dir_all(base.join("配布設定")).unwrap();

        let found = lines(&base);
        assert_eq!(
            found
                .iter()
                .map(|one| one.name.as_str())
                .collect::<Vec<_>>(),
            ["L-1", "L-2", "配布設定"]
        );
        let first = &found[0];
        assert!(first.has_aggregate);
        assert_eq!(first.days, 3);
        assert_eq!(first.first, "2026-11-01", "いちばん古い日");
        assert_eq!(first.last, "2026-12-03", "いちばん新しい日(字の順ではない)");
        assert!(!found[1].has_aggregate);
        assert_eq!(found[1].days, 0);
    }

    #[test]
    fn 月や日に見えないフォルダは数えない() {
        let base = 参照パス("odd");
        日を置く(&base, "L-1", "2026.11", "17");
        for bad in ["2026.13", "202611", "メモ"] {
            std::fs::create_dir_all(base.join("L-1").join(KIND_AGGREGATE).join(bad).join("17"))
                .unwrap();
        }
        for bad in ["2月30日", "x", "100"] {
            std::fs::create_dir_all(
                base.join("L-1")
                    .join(KIND_AGGREGATE)
                    .join("2026.11")
                    .join(bad),
            )
            .unwrap();
        }
        // 2026.13 は月として読めません(13月は無い)
        assert_eq!(days(&base, "L-1").len(), 1);
    }

    #[test]
    fn 参照パスが無くても落ちない() {
        assert!(lines(Path::new("/そんなフォルダはありません")).is_empty());
        assert!(days(Path::new("/そんなフォルダはありません"), "L-1").is_empty());
    }
}
