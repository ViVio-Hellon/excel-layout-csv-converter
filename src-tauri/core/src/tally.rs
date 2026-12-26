//! 機側データ集計 ── ブックのシートから**VBAと同じ**行を拾う
//!
//! Python 側(`converter/tally.py`)の拾うところを移したものです。
//! 転記する列も、拾う条件も、埋める順番も **VBA のマクロそのまま**です
//! (`docs/機側データ集計.md`)。
//!
//! ここにあるのは「ブックから拾う」ところまでです。前に出したCSVを材料に
//! 積み増すところ(`build`)は、まだ Python 側にあります。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::xlsx_read::{self, NotXlsx, Sheet};

/// 拾い始める行。上は見出し(1〜7行目)
pub const FIRST_ROW: u32 = 8;

/// 最終行を決める列。**VBAと同じ**(終了時刻の「時」)
pub const LAST_ROW_COLUMN: &str = "L";

/// 対象シートの条件。**VBAと同じ**
pub const MARK_CELL: &str = "A1";
pub const MARK_VALUE: &str = "集計";
pub const NAME_MARK: &str = "_機側";

/// 出すCSVの頭
pub const FILE_HEAD: &str = "機側データ集計";

/// どのラインでも同じ19項目。**並び順がそのままCSVの列順**です(停止3枠)
pub const SHARED_COLUMNS: [(&str, &str); 19] = [
    ("ロット№", "D"),
    ("材・調質", "E"),
    ("サイズ", "F"),
    ("検入", "I"),
    ("用途コード", "AE"),
    ("用途名", "AF"),
    ("納入先", "AG"),
    ("梱包数", "P"),
    ("包数", "Q"),
    ("作業時間（分）", "AC"),
    ("作業停止内訳-1", "S"),
    ("時間（分）", "T"),
    ("作業停止内訳-2", "U"),
    ("時間（分）", "V"),
    ("作業停止内訳-3", "W"),
    ("時間（分）", "X"),
    ("etc", "AI"),
    ("包装仕様NO", "AH"),
    ("作業人数", "N"),
];

/// コイルだけが使う欄(**VBAの転記列はここまで**)
pub const COIL_COLUMNS: [(&str, &str); 3] =
    [("縦割", "AQ"), ("横割", "AR"), ("係数処理ﾛｯﾄ数", "B")];

/// 板だけが使う欄(**VBAには入っていません**)
pub const PLATE_COLUMNS: [(&str, &str); 2] = [("合紙", "O"), ("ＶＣ種別", "R")];

/// コイルのライン(`config/app.json` の `lines.coil`)。既定は `LS`
pub const DEFAULT_COIL_LINES: [&str; 1] = ["LS"];

/// 見出しの確かめ。**ここがずれていたら別テンプレート**なので読みません
pub const CHECK_CELLS: [(&str, &str); 11] = [
    ("S7", "内容"),
    ("T7", "時間"),
    ("U7", "内容"),
    ("V7", "時間"),
    ("W7", "内容"),
    ("X7", "時間"),
    ("AC7", "作業時間"),
    ("AE7", "用途コード"),
    ("AF7", "用途名"),
    ("AG7", "納入先"),
    ("AH7", "包装仕様NO"),
];

/// 停止2枠のブックの目印(右の列が3枠より2つ左へずれます)
pub const TWO_SLOT_CELLS: [(&str, &str); 6] = [
    ("S7", "内容"),
    ("T7", "時間"),
    ("U7", "内容"),
    ("V7", "時間"),
    ("AA7", "作業時間"),
    ("AC7", "用途コード"),
];

pub const FRAME_THREE: &str = "3枠";
pub const FRAME_TWO: &str = "2枠";

/// 拾わなかった訳の種類
pub const WHY_NAME: &str = "name";
pub const WHY_MARK: &str = "mark";
pub const WHY_FRAME: &str = "frame";
pub const WHY_LAYOUT: &str = "layout";

/// 読めるのに1行も拾えないときの言い分。**0行も「読めない」のうち**です
pub const EMPTY_NOTE: &str = "拾える行がありません(終了時刻のL列が空なので、VBAも1行も拾いません)";

// 表の中の位置(0始まり)
const LOT: usize = 1;
const FILL_DOWN: [usize; 6] = [1, 2, 3, 4, 5, 6];
const FILL_DOWN_WORKERS: usize = 19;
const FILL_BY_LOT_TO: usize = 7;
const FILL_BY_LOT: [usize; 5] = [17, 18, 20, 21, 22];
const FILL_BY_LOT_SHEET: [usize; 4] = [17, 18, 20, 21];

/// コイルのライン名。読めなければ既定(`LS`)
pub fn coil_lines(root: &Path) -> Vec<String> {
    std::fs::read_to_string(root.join("config").join("app.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|conf| {
            conf["lines"]["coil"].as_array().map(|found| {
                found
                    .iter()
                    .filter_map(|one| one.as_str().map(str::to_string))
                    .collect::<Vec<String>>()
            })
        })
        .filter(|found| !found.is_empty())
        .unwrap_or_else(|| {
            DEFAULT_COIL_LINES
                .iter()
                .map(|one| one.to_string())
                .collect()
        })
}

/// そのラインはコイルか。**空(ラインが分からない)はコイルあつかい**
pub fn is_coil(line: &str, coil: &[String]) -> bool {
    line.is_empty() || coil.iter().any(|one| one == line)
}

/// その並びの列(コイル 22 / 板 21。先頭19項目は同じ位置)
pub fn columns_for(line: &str, coil: &[String]) -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&str, &str)> = SHARED_COLUMNS.to_vec();
    if is_coil(line, coil) {
        out.extend(COIL_COLUMNS);
    } else {
        out.extend(PLATE_COLUMNS);
    }
    out
}

/// CSVの見出し。1列目は日付(シート名から採る)
pub fn headers_for(line: &str, coil: &[String]) -> Vec<String> {
    let mut out = vec!["日付".to_string()];
    out.extend(
        columns_for(line, coil)
            .iter()
            .map(|(name, _)| name.to_string()),
    );
    out
}

/// ライン名を突き合わせる形に(全角・大文字・区切り記号を落とす)
fn normalize_line(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    text.nfkc()
        .flat_map(|ch| ch.to_uppercase())
        .filter(|ch| !matches!(ch, '-' | '_' | ' ' | '　' | '．' | '.'))
        .collect::<String>()
        .trim()
        .to_string()
}

/// ツールのライン名(`nippou.constants.LINE_NAMES` の写し)
const LINE_NAMES: [&str; 9] = [
    "L1", "LVC", "HVC", "TOT", "BALA", "AIM", "LS", "NS1", "MARU",
];

/// 呼び名の当て方(`nippou.services.targets.MASTER_ALIASES` の写し)
const MASTER_ALIASES: [(&str, &str); 5] = [
    ("機側", "LS"),
    ("ﾄｯﾄ", "TOT"),
    ("トット", "TOT"),
    ("ﾊﾞﾗﾝｻｰ", "BALA"),
    ("バランサー", "BALA"),
];

/// 現場の呼び名 → ツールのライン名(`機側` → `LS`)。**当たらなければそのまま**
pub fn line_name(text: &str) -> String {
    let folded = text.trim();
    if folded.is_empty() {
        return String::new();
    }
    let key = normalize_line(folded);
    for (alias, name) in MASTER_ALIASES {
        if normalize_line(alias) == key {
            return name.to_string();
        }
    }
    for name in LINE_NAMES {
        if normalize_line(name) == key {
            return name.to_string();
        }
    }
    folded.to_string()
}

/// 日付。**シート名の「_」より前**(VBA: `Split(ws.Name, "_")(0)`)
pub fn sheet_date(sheet_name: &str) -> String {
    sheet_name.split('_').next().unwrap_or("").to_string()
}

/// ラインの呼び名。**シート名の「_」より後**(`2026年8月23日_機側` → `機側`)
pub fn sheet_line(sheet_name: &str) -> String {
    match sheet_name.split_once('_') {
        Some((_, rest)) => rest.trim().to_string(),
        None => String::new(),
    }
}

type Rows = BTreeMap<u32, BTreeMap<String, String>>;

fn at(values: &BTreeMap<String, String>, column: &str) -> String {
    values.get(column).cloned().unwrap_or_default()
}

/// この行を拾うか。**VBAの条件そのまま**
///
/// 作業の行(終了時刻が入っている)に加えて、**停止の対だけが書かれた行**も
/// 拾います ── 「内径カット 30分」のように、作業時間の欄が空で停止だけが
/// 書かれる行が実際にあります。
pub fn wanted(values: &BTreeMap<String, String>) -> bool {
    !at(values, LAST_ROW_COLUMN).is_empty()
        || (!at(values, "S").is_empty() && !at(values, "T").is_empty())
        || (!at(values, "U").is_empty() && !at(values, "V").is_empty())
        || (!at(values, "W").is_empty() && !at(values, "X").is_empty())
}

/// 最終行。**L列に何か入っている一番下の行**(VBAの `End(xlUp)`)
pub fn last_row_of(rows: &Rows) -> u32 {
    rows.iter()
        .filter(|(_, values)| !at(values, LAST_ROW_COLUMN).is_empty())
        .map(|(number, _)| *number)
        .max()
        .unwrap_or(1)
}

/// 見出しが停止3枠の並びか。違えば理由(空なら合っている)
pub fn layout_problem(sheet: &Sheet) -> String {
    for (reference, expected) in CHECK_CELLS {
        let text = sheet.cell(reference).replace('\n', "");
        if !text.contains(expected) {
            return format!(
                "見出しが違います({reference} は「{expected}」のはずが 「{}」)。\
                 停止3枠のブックだけ読めます",
                if text.is_empty() { "空" } else { &text }
            );
        }
    }
    String::new()
}

/// 停止の枠がいくつのテンプレートか。`3枠` / `2枠` / `""`(分からない)
pub fn stop_frame(sheet: &Sheet) -> &'static str {
    if layout_problem(sheet).is_empty() {
        return FRAME_THREE;
    }
    if TWO_SLOT_CELLS
        .iter()
        .all(|(reference, expected)| sheet.cell(reference).replace('\n', "").contains(expected))
    {
        return FRAME_TWO;
    }
    ""
}

/// `why_skipped` の理由を、**種類**で返す(空なら拾えます)
pub fn why_kind(sheet: &Sheet, any_sheet: bool) -> &'static str {
    if !any_sheet && !sheet.name.contains(NAME_MARK) {
        return WHY_NAME;
    }
    if sheet.cell(MARK_CELL) != MARK_VALUE {
        return WHY_MARK;
    }
    if stop_frame(sheet) == FRAME_TWO {
        return WHY_FRAME;
    }
    if layout_problem(sheet).is_empty() {
        ""
    } else {
        WHY_LAYOUT
    }
}

/// このシートを拾わない理由。**空なら拾えます**
///
/// 条件を1つずつ見て、**どれで外れたのかと、実際の値**を言います ──
/// 「対象外」とだけ出ていると、直しようがありません。
pub fn why_skipped(sheet: &Sheet, any_sheet: bool) -> String {
    if !any_sheet && !sheet.name.contains(NAME_MARK) {
        return format!(
            "シート名に「{NAME_MARK}」がありません(名前: 「{}」)。\
             VBAも同じ条件でシートを選びます(ほかのラインも読むなら「機側以外のシートも読む」)",
            sheet.name
        );
    }
    let mark = sheet.cell(MARK_CELL);
    if mark != MARK_VALUE {
        return format!(
            "{MARK_CELL}が「{MARK_VALUE}」ではありません(いまは「{}」)。\
             VBAも同じ条件でシートを選びます",
            if mark.is_empty() { "空" } else { mark }
        );
    }
    if stop_frame(sheet) == FRAME_TWO {
        return "停止2枠のブックです(作業時間が AA 列 ── 3枠より2つ左にずれています)。\
                読めるのは停止3枠だけです"
            .into();
    }
    layout_problem(sheet)
}

/// このシートから拾える行数(VBAと同じ条件・同じ範囲)
pub fn count_rows(rows: &Rows) -> usize {
    let last = last_row_of(rows);
    (FIRST_ROW..=last)
        .filter(|number| rows.get(number).map(wanted).unwrap_or(false))
        .count()
}

/// 入力1つぶん(シート1枚)の結果
#[derive(Debug, Clone, Default)]
pub struct SheetResult {
    pub file: String,
    pub sheet: String,
    pub date: String,
    pub line: String,
    pub rows: usize,
    pub last_row: u32,
    pub skipped: String,
    pub note: String,
}

impl SheetResult {
    pub fn taken(&self) -> bool {
        self.skipped.is_empty()
    }
}

/// 1枚ぶんの**点検結果**(読む相手を探すときに使います。拾いません)
pub fn check_sheet(sheet: &Sheet, file_name: &str, any_sheet: bool) -> serde_json::Value {
    let why = why_skipped(sheet, any_sheet);
    let rows = sheet.rows();
    let found = count_rows(&rows);
    serde_json::json!({
        "file": file_name,
        "sheet": sheet.name,
        "mark": sheet.cell(MARK_CELL),
        "frame": stop_frame(sheet),
        "ok": why.is_empty(),
        "why": if !why.is_empty() { why } else if found == 0 { EMPTY_NOTE.to_string() } else { String::new() },
        "kind": why_kind(sheet, any_sheet),
        "line": line_name(&sheet_line(&sheet.name)),
        "empty": why_skipped(sheet, any_sheet).is_empty() && found == 0,
        "last_row": last_row_of(&rows),
        "rows": found,
    })
}

/// ブック1冊の全シートを点検する。読めなければ理由を1件返します
pub fn check_book(path: &Path, any_sheet: bool) -> Vec<serde_json::Value> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    match xlsx_read::read_sheets(path) {
        Err(NotXlsx(reason)) => vec![serde_json::json!({
            "file": name, "sheet": "", "mark": "", "frame": "",
            "ok": false, "why": reason, "kind": "broken", "line": "",
            "last_row": 0, "rows": 0,
        })],
        Ok(sheets) => sheets
            .iter()
            .map(|sheet| check_sheet(sheet, &name, any_sheet))
            .collect(),
    }
}

/// シート1枚から行を拾う。**VBAの転記そのまま**
pub fn take_sheet(
    sheet: &Sheet,
    file_name: &str,
    any_sheet: bool,
    line: &str,
    coil: &[String],
) -> (Vec<Vec<String>>, SheetResult) {
    let mut result = SheetResult {
        file: file_name.to_string(),
        sheet: sheet.name.clone(),
        date: sheet_date(&sheet.name),
        line: if line.is_empty() {
            line_name(&sheet_line(&sheet.name))
        } else {
            line.to_string()
        },
        ..SheetResult::default()
    };
    let why = why_skipped(sheet, any_sheet);
    if !why.is_empty() {
        result.skipped = why;
        return (Vec::new(), result);
    }
    let rows = sheet.rows();
    result.last_row = last_row_of(&rows);
    let columns = columns_for(&result.line, coil);
    let mut taken: Vec<Vec<String>> = Vec::new();
    let mut previous_lot = String::new(); // **シートごとに持ち直します**
    for number in FIRST_ROW..=result.last_row {
        let empty = BTreeMap::new();
        let values = rows.get(&number).unwrap_or(&empty);
        if !wanted(values) {
            continue;
        }
        let mut line_out = vec![result.date.clone()];
        line_out.extend(columns.iter().map(|(_, column)| at(values, column)));
        // A列のロット。実物では空ですが、VBA が見ているので同じに見ます
        let current = at(values, "A");
        if !current.is_empty() {
            previous_lot = current;
        }
        if line_out[LOT].is_empty() && !previous_lot.is_empty() {
            line_out[LOT] = previous_lot.clone();
        }
        taken.push(line_out);
    }
    result.rows = taken.len();
    if taken.is_empty() {
        // **0行も言っておきます**(「読めた」と「拾えた」は別)
        result.note = EMPTY_NOTE.to_string();
    }
    (taken, result)
}

/// 上の行の値で埋める(VBA: `空白を埋める汎用版`)
pub fn fill_down(rows: &mut [Vec<String>], index: usize) {
    // **先頭が空のときは、最初に見つかった値**で埋めます
    let seed = rows
        .iter()
        .find(|row| !row[index].is_empty())
        .map(|row| row[index].clone())
        .unwrap_or_default();
    let mut value = seed;
    for row in rows.iter_mut() {
        if !row[index].is_empty() {
            value = row[index].clone();
        } else {
            row[index] = value.clone();
        }
    }
}

/// 同じロットで**最初に現れた値**で埋める(VBA: `etc埋め`)
///
/// 上の行は見ません ── 納入先のように、ロットが変われば別の値になるものを
/// 上から引きずらないためです。
pub fn fill_by_lot(rows: &mut [Vec<String>], index: usize) {
    let mut first: BTreeMap<String, String> = BTreeMap::new();
    for row in rows.iter() {
        let lot = row[LOT].clone();
        if !row[index].is_empty() && !lot.is_empty() {
            first.entry(lot).or_insert_with(|| row[index].clone());
        }
    }
    for row in rows.iter_mut() {
        if row[index].is_empty() {
            if let Some(found) = first.get(&row[LOT]) {
                row[index] = found.clone();
            }
        }
    }
}

/// VBA と同じ順番で埋める。**並べ替えないでください**
pub fn fill_all(rows: &mut [Vec<String>], line: &str, coil: &[String]) {
    for index in FILL_DOWN {
        fill_down(rows, index); // ①ロット№〜用途名を上詰め
    }
    fill_by_lot(rows, FILL_BY_LOT_TO); // ②納入先はロット単位
    fill_down(rows, FILL_DOWN_WORKERS); // ③作業人数は上詰め
    if is_coil(line, coil) {
        for index in FILL_BY_LOT {
            fill_by_lot(rows, index); // ④etc・包装仕様NO・(ラインの3列)
        }
    } else {
        for index in FILL_BY_LOT_SHEET {
            fill_by_lot(rows, index);
        }
    }
}

/// 日付の並べ替え用(`2026年8月23日` → `2026.08.23`)。読めない書き方は後ろへ
pub fn stamp_of(text: &str) -> Option<String> {
    let rest = text.strip_suffix('日')?;
    let (year, rest) = rest.split_once('年')?;
    let (month, day) = rest.split_once('月')?;
    let month: u32 = month.parse().ok()?;
    let day: u32 = day.parse().ok()?;
    Some(format!("{}.{month:02}.{day:02}", year.trim()))
}

/// 出すCSVの名前。**ラインと日付の幅が名前で分かる**ように
pub fn file_stem(dates: &[String], line: &str) -> String {
    let mut stamps: Vec<String> = dates.iter().filter_map(|one| stamp_of(one)).collect();
    stamps.sort();
    let mut parts = vec![FILE_HEAD.to_string()];
    if !line.is_empty() {
        parts.push(line.to_string());
    }
    if stamps.len() == 1 {
        parts.push(stamps[0].clone());
    } else if !stamps.is_empty() {
        parts.push(format!(
            "{}-{}",
            stamps.first().expect("あります"),
            stamps.last().expect("あります")
        ));
    }
    parts.join("_")
}

/// その行たちに出てくる日付を、出てきた順に(重複なし)
pub fn dates_of(rows: &[Vec<String>]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for row in rows {
        if let Some(date) = row.first() {
            if !date.is_empty() && !found.contains(date) {
                found.push(date.clone());
            }
        }
    }
    found
}

/// 1本書く。**いきなり本番のファイルへ書きません**(仮の名前で書いて置き換え)
fn write_one(rows: &[Vec<String>], path: &Path, headers: &[String]) -> std::io::Result<()> {
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    let mut body: Vec<u8> = Vec::new();
    body.extend_from_slice("\u{feff}".as_bytes());
    {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(&mut body);
        writer.write_record(headers)?;
        for row in rows {
            writer.write_record(row)?;
        }
        writer.flush()?;
    }
    std::fs::write(&tmp, body)?;
    // 置き換えは1回の操作で(途中の姿が見える隙を作らない)
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(reason) => {
            let _ = std::fs::remove_file(&tmp);
            Err(std::io::Error::other(format!(
                "{} を書けませんでした。Excelなどで開いたままになっていませんか\
                 (前に出したCSVはそのまま残っています): {reason}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )))
        }
    }
}

/// **ラインごとに1本**書いて、その道を順に返す
///
/// コイルには板に無い欄、板にはコイルに無い欄があります。1本にまとめると
/// どちらの行にも相手の空の列が並ぶので、**ラインで分けて、並びも変えます**
/// (先頭20列はどちらも同じ位置です)。
pub fn write_csvs(
    rows: &[Vec<String>],
    lines: &[String],
    out_dir: &Path,
    coil: &[String],
) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out_dir)?;
    // ライン → その行だけ(出てきた順)
    let mut order: Vec<String> = Vec::new();
    let mut groups: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for (at, row) in rows.iter().enumerate() {
        let line = lines.get(at).cloned().unwrap_or_default();
        if !order.contains(&line) {
            order.push(line.clone());
        }
        groups.entry(line).or_default().push(row.clone());
    }
    let mut made = Vec::new();
    for line in order {
        let rows = &groups[&line];
        let path = out_dir.join(format!("{}.csv", file_stem(&dates_of(rows), &line)));
        write_one(rows, &path, &headers_for(&line, coil))?;
        crate::log::info(format!("書きました {}", path.display()));
        made.push(path);
    }
    Ok(made)
}

/// 積み上げた表(ブックぶんだけ)
#[derive(Debug, Default, Clone)]
pub struct Tally {
    pub rows: Vec<Vec<String>>,
    /// `rows` と同じ長さの、行ごとのライン。**CSVには出しません**
    pub lines: Vec<String>,
    pub sheets: Vec<SheetResult>,
    pub errors: Vec<(String, String)>,
    pub any_sheet: bool,
}

/// ブックを順に読み、1枚の表にする(**ブックだけ**。CSVの積み増しはまだ
/// Python 側です)。
///
/// `paths` の順がそのまま**積む順**です ── 上詰めの補完は並び順で結果が
/// 変わるので、呼ぶ側が名前順に並べてから渡します。
///
/// **ラインごとに埋めます。** 上詰めもロット単位も「上の行」を見るので、
/// 混ぜたまま埋めると板の行に機側の値が入ります。
pub fn build_books(paths: &[PathBuf], any_sheet: bool, coil: &[String]) -> Tally {
    let mut tally = Tally {
        any_sheet,
        ..Tally::default()
    };
    for path in paths {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        match xlsx_read::read_sheets(path) {
            Err(NotXlsx(reason)) => {
                tally.errors.push((name, reason));
                continue;
            }
            Ok(sheets) => {
                for sheet in sheets {
                    let (rows, result) = take_sheet(&sheet, &name, any_sheet, "", coil);
                    let line = result.line.clone();
                    tally.sheets.push(result);
                    tally.lines.extend(std::iter::repeat_n(line, rows.len()));
                    tally.rows.extend(rows);
                }
            }
        }
    }
    // ラインごとに埋めます(**混ぜたまま埋めません**)
    let mut order: Vec<String> = Vec::new();
    for line in &tally.lines {
        if !order.contains(line) {
            order.push(line.clone());
        }
    }
    for line in order {
        let mut picked: Vec<Vec<String>> = tally
            .rows
            .iter()
            .zip(tally.lines.iter())
            .filter(|(_, one)| **one == line)
            .map(|(row, _)| row.clone())
            .collect();
        fill_all(&mut picked, &line, coil);
        let mut at = 0;
        for (row, one) in tally.rows.iter_mut().zip(tally.lines.iter()) {
            if *one == line {
                *row = picked[at].clone();
                at += 1;
            }
        }
    }
    tally
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 試験シート(name: &str, cells: &[(&str, &str)]) -> Sheet {
        let mut found: BTreeMap<String, String> = [
            ("A1", MARK_VALUE),
            ("S7", "内容"),
            ("T7", "時間"),
            ("U7", "内容"),
            ("V7", "時間"),
            ("W7", "内容"),
            ("X7", "時間"),
            ("AC7", "作業時間"),
            ("AE7", "用途コード"),
            ("AF7", "用途名"),
            ("AG7", "納入先"),
            ("AH7", "包装仕様NO"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        for (k, v) in cells {
            found.insert(k.to_string(), v.to_string());
        }
        Sheet {
            name: name.into(),
            cells: found,
        }
    }

    fn コイル() -> Vec<String> {
        vec!["LS".to_string()]
    }

    #[test]
    fn 呼び名をラインに当てる() {
        assert_eq!(line_name("機側"), "LS");
        assert_eq!(line_name("ﾄｯﾄ"), "TOT");
        assert_eq!(line_name("トット"), "TOT");
        assert_eq!(line_name("l-1"), "L1", "書き方が揺れても当てます");
        assert_eq!(line_name("よその線"), "よその線", "当たらなければそのまま");
        assert_eq!(line_name("  "), "");
    }

    #[test]
    fn シート名から日付とラインを採る() {
        assert_eq!(sheet_date("2026年8月23日_機側"), "2026年8月23日");
        assert_eq!(sheet_line("2026年8月23日_機側"), "機側");
        assert_eq!(sheet_line("2026年8月23日"), "");
    }

    #[test]
    fn 拾う行の条件はvbaと同じ() {
        let row = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        assert!(wanted(&row(&[("L", "9")])), "終了時刻がある行");
        assert!(
            wanted(&row(&[("S", "内径カット"), ("T", "30")])),
            "停止の対だけの行"
        );
        assert!(
            !wanted(&row(&[("S", "内径カット")])),
            "対になっていなければ拾いません"
        );
        assert!(!wanted(&row(&[("D", "X7100")])));
    }

    #[test]
    fn 最終行はl列で決まる() {
        let mut rows: Rows = BTreeMap::new();
        rows.insert(
            8,
            [("L".to_string(), "9".to_string())].into_iter().collect(),
        );
        rows.insert(
            12,
            [("D".to_string(), "X".to_string())].into_iter().collect(),
        );
        assert_eq!(last_row_of(&rows), 8, "L列のいちばん下");
        assert_eq!(last_row_of(&BTreeMap::new()), 1, "1つも無ければ 1");
    }

    #[test]
    fn 名前と目印でシートを選ぶ() {
        let good = 試験シート("2026年8月23日_機側", &[]);
        assert_eq!(why_skipped(&good, false), "");
        assert_eq!(why_kind(&good, false), "");

        let other = 試験シート("2026年8月23日_HVC", &[]);
        assert!(
            why_skipped(&other, false).contains("_機側"),
            "名前で外れます"
        );
        assert_eq!(why_kind(&other, false), WHY_NAME);
        assert_eq!(
            why_skipped(&other, true),
            "",
            "頼まれたときは名前の縛りを外します"
        );

        let mark = 試験シート("2026年8月23日_機側", &[("A1", "日報")]);
        assert!(
            why_skipped(&mark, false).contains("A1"),
            "A1 の目印で外れます"
        );
        assert_eq!(why_kind(&mark, false), WHY_MARK);
    }

    #[test]
    fn 停止2枠のブックは読まない() {
        let mut two = 試験シート("2026年8月23日_機側", &[]);
        two.cells.remove("W7");
        two.cells.remove("X7");
        two.cells.remove("AC7");
        two.cells.remove("AE7");
        two.cells.insert("AA7".into(), "作業時間".into());
        two.cells.insert("AC7".into(), "用途コード".into());
        assert_eq!(stop_frame(&two), FRAME_TWO);
        assert!(why_skipped(&two, false).contains("停止2枠"));
        assert_eq!(why_kind(&two, false), WHY_FRAME);
    }

    #[test]
    fn 行を拾って空欄を埋める() {
        let sheet = 試験シート(
            "2026年8月23日_機側",
            &[
                ("D8", "X7100"),
                ("E8", "SS400"),
                ("L8", "9"),
                ("N8", "2"),
                ("AG8", "得意先A"),
                ("L9", "10"),
                ("D10", "X7200"),
                ("L10", "11"),
                ("AG10", "得意先B"),
            ],
        );
        let (mut rows, result) = take_sheet(&sheet, "試し.xlsx", false, "", &コイル());
        assert_eq!(result.line, "LS", "機側 → LS");
        assert_eq!(result.rows, 3);
        assert_eq!(result.last_row, 10);
        assert_eq!(rows[0][0], "2026年8月23日", "1列目は日付");
        assert_eq!(rows[0][1], "X7100");
        assert_eq!(rows[1][1], "", "埋める前は空");

        fill_all(&mut rows, &result.line, &コイル());
        assert_eq!(rows[1][1], "X7100", "ロットは上詰め");
        assert_eq!(rows[1][2], "SS400", "材・調質も上詰め");
        assert_eq!(rows[1][7], "得意先A", "納入先はロット単位");
        assert_eq!(rows[2][7], "得意先B", "ロットが変われば別の値");
        assert_eq!(rows[1][19], "2", "作業人数は上詰め");
    }

    #[test]
    fn 板とコイルで後ろの列が入れ替わる() {
        let coil = コイル();
        assert_eq!(columns_for("LS", &coil).len(), 22);
        assert_eq!(columns_for("HVC", &coil).len(), 21);
        assert_eq!(headers_for("LS", &coil).len(), 23);
        assert_eq!(headers_for("HVC", &coil).len(), 22);
        // **先頭20列は同じ位置**
        assert_eq!(
            headers_for("LS", &coil)[..20],
            headers_for("HVC", &coil)[..20]
        );
        assert_eq!(headers_for("HVC", &coil).last().unwrap(), "ＶＣ種別");
    }

    #[test]
    fn 名前に期間が入る() {
        assert_eq!(
            file_stem(&["2026年8月23日".into()], "LS"),
            "機側データ集計_LS_2026.08.23"
        );
        assert_eq!(
            file_stem(&["2026年8月27日".into(), "2026年8月23日".into()], "HVC"),
            "機側データ集計_HVC_2026.08.23-2026.08.27"
        );
        assert_eq!(file_stem(&[], ""), "機側データ集計");
    }
}
