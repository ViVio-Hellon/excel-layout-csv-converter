//! 機側データ集計の材料に **CSV** を使う
//!
//! Python 側(`converter/tally.py` の CSV のところ)を移したものです。
//! 変換すると1日につき4本出ます ── 現場は**日付フォルダごとドラッグ**する
//! ので、4本とも入ってきます。
//!
//! | 入ってくるCSV | 扱い |
//! |---|---|
//! | 集計明細 | **行の出どころ。** 1行=1行で、シートの8行目以降と同じ中身 |
//! | 停止内訳 | 記号(リ・E…)の**内訳名**。集計明細には記号しか入っていません |
//! | 集計・計算内容 | 日ごとのまとめ。行の材料にならないので、理由を言って飛ばす |
//! | 前に出した機側データ集計 | そのまま積み増す(VBAの追記と同じ) |
//! | シートをCSVで保存したもの | ブックと同じに読む(A1が「集計」) |
//!
//! **見出しの名前は共通部品の定義から**取ります(`nippou_core::csv`)──
//! 書き写すと、向こうで名前を直したときにこちらだけ古くなり、黙って
//! 拾えなくなります。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use nippou_core::csv as ncsv;
use nippou_core::stops;

use crate::tally::{
    self, columns_for, headers_for, last_row_of, line_name, wanted, SheetResult, FIRST_ROW,
    MARK_VALUE, SHARED_COLUMNS,
};

/// CSVの種類の呼び名。**画面にそのまま出ます**
pub const DETAIL_CSV: &str = "集計明細";
pub const STOPS_CSV: &str = "停止内訳";
pub const DAY_CSV: &str = "日ごとの集計";
pub const FORMULA_CSV: &str = "計算内容";
pub const GUIDE_CSV: &str = "計算内容の説明";

/// 年月のフォルダに置かれる「計算内容.csv」の見出し(共通部品が出す形)
const GUIDE_FIELDS: [&str; 4] = ["対象", "項目", "式", "注記"];

/// 日ごとに置かれていた「計算内容_…csv」の見出し(**前の版が出したもの**)。
/// 入ってきたときに見分けるためだけに持ちます(出すのは共通部品です)
const OLD_FORMULA_FIELDS: [&str; 8] = [
    "報告日",
    "ライン",
    "直",
    "項目",
    "式",
    "数を入れた式",
    "答え",
    "注記",
];

/// シートの列 → 集計明細CSVの見出し。**見出しの字は共通部品のもの**
/// (`nippou_core::csv::DETAIL_FIELDS`)で、ここにあるのは「どのセルがどの
/// 見出しか」の対応だけです。向こうで見出しの名前が変わったら、下の試験
/// (`見出しは共通部品のものと合っている`)が落ちます。
const DETAIL_LABELS: [(&str, &str); 24] = [
    ("B", "係数処理ﾛｯﾄ数"),
    ("D", "ロット№"),
    ("E", "材・調質"),
    ("F", "製品寸法 厚×幅×丈"),
    ("I", "検入枚数"),
    ("J", "梱包作業時間 開始 時"),
    ("K", "梱包作業時間 開始 分"),
    ("L", "梱包作業時間 終了 時"),
    ("M", "梱包作業時間 終了 分"),
    ("N", "作業人数"),
    ("O", "合紙"),
    ("P", "梱包数量 個装単位 枚数"),
    ("Q", "梱包数量 梱包単位 包数"),
    ("R", "ＶＣ種別 両面・片面"),
    ("Y", "実績合計 枚数"),
    ("Z", "実績合計 重量"),
    ("AC", "作業時間(分)"),
    ("AD", "単重"),
    ("AE", "用途コード"),
    ("AF", "用途名"),
    ("AG", "納入先"),
    ("AH", "包装仕様書No"),
    ("AQ", "コイル縦割"),
    ("AR", "コイル横縦割"),
];

/// 停止3枠。シートは「内容(S/U/W)+時間(T/V/X)」ですが、集計明細CSVには
/// **記号+時間しかありません**。同じ枠として扱います
const STOP_SLOTS: [(&str, &str); 3] = [("S", "T"), ("U", "V"), ("W", "X")];

/// 作業停止の枠。**①〜⑤**まで見ます(④⑤の列が無い集計明細CSVもあります)
const SLOT_MARKS: [&str; 5] = ["①", "②", "③", "④", "⑤"];

/// 終了時刻の「時」。**拾う行かどうかはここで決めます**(シートのL列と同じ)
const END_HOUR_COLUMN: &str = "L";

/// 記号 → 内訳名。鍵は「記号だけ」か「その行の場所」
pub type StopNames = BTreeMap<(String, String, String, String, String), String>;

/// 記号だけで引くときの鍵
fn by_code(code: &str) -> (String, String, String, String, String) {
    (
        "記号".into(),
        code.into(),
        String::new(),
        String::new(),
        String::new(),
    )
}

/// 記号 → 内訳名の表を、**記号だけの鍵**で作ります(停止内訳CSV・参照用マスタから)
pub fn names_by_code(codes: &std::collections::BTreeMap<String, String>) -> StopNames {
    codes
        .iter()
        .map(|(code, label)| (by_code(code), label.clone()))
        .collect()
}

/// 名前(内訳)が空でよい記号か(分類1・内訳番号99)。全角の `９９` も同じに見ます
pub fn blank_name_ok(code: &str) -> bool {
    use unicode_normalization::UnicodeNormalization;
    code.nfkc().collect::<String>().trim() == "99"
}

/// 0 → A、25 → Z、26 → AA
fn column_name(index: usize) -> String {
    crate::xlsx::column_letter(index)
}

/// CSVを表として読む。**読めた文字コードで通します**
pub fn read_grid(path: &Path) -> Result<Vec<Vec<String>>, String> {
    let raw = std::fs::read(path).map_err(|reason| format!("読めません({reason})"))?;
    // utf-8-sig → cp932 → utf-8 の順(Excel の「CSV(コンマ区切り)」は cp932)
    let body = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw);
    let text = match std::str::from_utf8(body) {
        Ok(text) => text.to_string(),
        Err(_) => {
            match encoding_rs::SHIFT_JIS.decode_without_bom_handling_and_without_replacement(body) {
                Some(text) => text.into_owned(),
                None => return Err("文字コードが読めません".into()),
            }
        }
    };
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .has_headers(false)
        .from_reader(text.as_bytes());
    let mut grid = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|reason| format!("読めません({reason})"))?;
        grid.push(record.iter().map(|cell| cell.trim().to_string()).collect());
    }
    Ok(grid)
}

/// 表を `{行番号: {"D": "値"}}` にする(シートと同じ形)
pub fn grid_rows(grid: &[Vec<String>]) -> BTreeMap<u32, BTreeMap<String, String>> {
    let mut rows = BTreeMap::new();
    for (number, line) in grid.iter().enumerate() {
        let values: BTreeMap<String, String> = line
            .iter()
            .enumerate()
            .filter(|(_, cell)| !cell.is_empty())
            .map(|(at, cell)| (column_name(at), cell.clone()))
            .collect();
        if !values.is_empty() {
            rows.insert(number as u32 + 1, values);
        }
    }
    rows
}

/// 1行目から、変換が出したどのCSVかを決める。**分からなければ空**
pub fn csv_kind(head: &[String]) -> &'static str {
    let known: [(&'static str, Vec<&str>); 8] = [
        (DETAIL_CSV, ncsv::DETAIL_FIELDS.to_vec()),
        (STOPS_CSV, ncsv::STOP_FIELDS.to_vec()),
        (DAY_CSV, ncsv::AGGREGATE_FIELDS.to_vec()),
        (GUIDE_CSV, GUIDE_FIELDS.to_vec()),
        (FORMULA_CSV, OLD_FORMULA_FIELDS.to_vec()),
        // **前の版の列数**でも見分けます(集計明細40・停止内訳14・集計14)
        (DETAIL_CSV, ncsv::DETAIL_FIELDS[..40].to_vec()),
        (STOPS_CSV, ncsv::STOP_FIELDS[..14].to_vec()),
        (DAY_CSV, ncsv::AGGREGATE_FIELDS[..11].to_vec()),
    ];
    for (name, fields) in &known {
        if head.len() >= fields.len()
            && head[..fields.len()].iter().zip(fields).all(|(a, b)| a == b)
        {
            return name;
        }
    }
    // 列が増えた・減らされた版でも見分けられるように、**要る列がそろっているか**
    let inside: BTreeSet<&str> = head.iter().map(String::as_str).collect();
    for (name, fields) in &known {
        let mut needed: Vec<&str> = fields.iter().take(5).copied().collect();
        if let Some(last) = fields.last() {
            needed.push(last);
        }
        if !needed.is_empty() && needed.iter().all(|one| inside.contains(one)) {
            return name;
        }
    }
    ""
}

/// 停止内訳CSVから、記号→内訳名の対応を作る
///
/// **行ごとの対応(日付・直・ページ・行・停止の位置)を先に見ます** ──
/// 同じ記号でも、内訳名を付け替えた日があり得るので。内訳名が空の行は
/// 入れません ── **ただし名前の空でよい記号(99)は、空のまま入れます**。
pub fn stop_names(grid: &[Vec<String>]) -> StopNames {
    let mut found = StopNames::new();
    let Some(head) = grid.first() else {
        return found;
    };
    let at: BTreeMap<&str, usize> = head
        .iter()
        .enumerate()
        .map(|(index, name)| (name.as_str(), index))
        .collect();
    let needed = ["日付", "直", "ページ", "行", "停止の位置", "記号", "内訳"];
    if needed.iter().any(|name| !at.contains_key(name)) {
        return found;
    }
    let cell = |line: &Vec<String>, name: &str| -> String {
        at.get(name)
            .and_then(|index| line.get(*index))
            .map(|text| text.trim().to_string())
            .unwrap_or_default()
    };
    for line in grid.iter().skip(1) {
        let label = cell(line, "内訳");
        let code = cell(line, "記号");
        if code.is_empty() || (label.is_empty() && !blank_name_ok(&code)) {
            continue;
        }
        found.entry(by_code(&code)).or_insert_with(|| label.clone());
        let where_ = cell(line, "停止の位置");
        if !where_.is_empty() {
            found.insert(
                (
                    cell(line, "日付"),
                    cell(line, "直"),
                    cell(line, "ページ"),
                    cell(line, "行"),
                    where_,
                ),
                label,
            );
        }
    }
    found
}

/// 記号 → 内訳の枠(0/1/2)。**分けられなければ `None`**
///
/// 分け方は共通部品(`nippou_core::stops::classify`)です。内訳番号99 は
/// 向こうでは「その他」ですが、**機側データ集計の表には枠が3つしかない**
/// ので、これまでどおり内訳-1 に入れます(出すCSVの形を変えないため)。
pub fn stop_class(code: &str) -> Option<usize> {
    match stops::classify(code) {
        stops::Kind::Management | stops::Kind::Other => Some(0),
        stops::Kind::Sudden => Some(1),
        stops::Kind::Handling => Some(2),
        stops::Kind::Uncounted => None,
    }
}

fn minutes(text: &str) -> f64 {
    text.replace(',', "").trim().parse().unwrap_or(0.0)
}

fn minutes_text(value: f64) -> String {
    if value == value.trunc() {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// 集計明細CSVにある停止の枠を `(記号の列名, 時間の列名, 位置の呼び名)` で
fn slot_labels(head: &[String]) -> Vec<(String, String, String)> {
    let inside: BTreeSet<&str> = head.iter().map(String::as_str).collect();
    let mut found = Vec::new();
    for mark in SLOT_MARKS {
        let code = format!("作業停止{mark} 記号");
        let time = format!("作業停止{mark} 時間(分)");
        if inside.contains(code.as_str()) && inside.contains(time.as_str()) {
            found.push((code, time, format!("作業停止{mark}")));
        }
    }
    found
}

/// CSV1本から行を拾う。**中身(1行目)を見て種類を決めます**
pub fn take_csv(
    path: &Path,
    grid: Option<&Vec<Vec<String>>>,
    stop_names: &StopNames,
    coil: &[String],
) -> (Vec<Vec<String>>, SheetResult) {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let mut result = SheetResult {
        file: name.clone(),
        sheet: name,
        ..SheetResult::default()
    };
    let read;
    let grid = match grid {
        Some(grid) => grid,
        None => match read_grid(path) {
            Ok(found) => {
                read = found;
                &read
            }
            Err(reason) => {
                result.skipped = reason;
                return (Vec::new(), result);
            }
        },
    };
    let Some(head) = grid.first() else {
        result.skipped = "空のCSVです".into();
        return (Vec::new(), result);
    };

    // 前に出した機側データ集計(コイル23列 / 板22列)
    for line in ["LS", "HVC"] {
        let want = headers_for(line, coil);
        if head.len() >= want.len() && head[..want.len()] == want[..] {
            let mut result = result;
            result.kind = "CSV(集計)".into();
            return take_tallied(path, grid, result, coil);
        }
    }
    // シートをCSVで保存したもの
    if head.first().map(String::as_str) == Some(MARK_VALUE) {
        let mut result = result;
        result.kind = "CSV(シート)".into();
        return take_grid_sheet(path, grid, result, coil);
    }

    match csv_kind(head) {
        DETAIL_CSV => {
            result.kind = "CSV(集計明細)".into();
            take_detail_csv(grid, result, stop_names, coil)
        }
        STOPS_CSV => {
            result.kind = "CSV(停止内訳)".into();
            result.note = "停止の記号→内訳名として使いました\
                           (集計の行は集計明細CSVかブックから拾います)"
                .into();
            (Vec::new(), result)
        }
        GUIDE_CSV => {
            result.skipped = "計算内容の説明(式の控え)です。数は入っていないので材料に\
                              なりません ── 年月のフォルダに1つ置かれます"
                .into();
            (Vec::new(), result)
        }
        "" => {
            result.skipped = format!(
                "中身が分かりません。入れられるのは ①日報のブック ②変換が出した集計明細の\
                 CSV ③シートをCSVで保存したもの(A1が「{MARK_VALUE}」) \
                 ④前に出した機側データ集計のCSV です"
            );
            (Vec::new(), result)
        }
        kind => {
            result.skipped = format!(
                "{kind}のCSVです。機側データ集計の材料になるのは**集計明細**のCSVか\
                 ブックです(同じ日のフォルダに入っています)"
            );
            (Vec::new(), result)
        }
    }
}

/// **前に出した集計**。そのまま積み増します(VBAの追記と同じ)
fn take_tallied(
    path: &Path,
    grid: &[Vec<String>],
    mut result: SheetResult,
    coil: &[String],
) -> (Vec<Vec<String>>, SheetResult) {
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    result.line = line_name(&tally::line_of_name(&stem));
    let source = grid[0].clone();
    let target = headers_for(&result.line, coil);
    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in grid.iter().skip(1) {
        if line.iter().all(String::is_empty) {
            continue;
        }
        if line.len() > source.len() {
            result.skipped = format!(
                "列が多すぎます({} 列。集計は {} 列です)",
                line.len(),
                source.len()
            );
            return (Vec::new(), result);
        }
        let mut filled = line.clone();
        filled.resize(source.len(), String::new());
        rows.push(if source == target {
            filled
        } else {
            remap(&filled, &source, &target)
        });
    }
    result.rows = rows.len();
    result.date = rows
        .first()
        .and_then(|row| row.first())
        .cloned()
        .unwrap_or_default();
    (rows, result)
}

/// 行を、別のラインの並びへ移す
///
/// **先頭(日付＋共通19項目)は同じ位置**なのでそのまま、残りは見出しの名前で
/// 突き合わせます。相手に無い欄は空になります。
fn remap(row: &[String], source: &[String], target: &[String]) -> Vec<String> {
    let keep = SHARED_COLUMNS.len() + 1;
    let mut out = vec![String::new(); target.len()];
    for (at, cell) in out.iter_mut().take(keep).enumerate() {
        *cell = row.get(at).cloned().unwrap_or_default();
    }
    for at in keep..target.len() {
        if let Some(from) = source.iter().skip(keep).position(|one| *one == target[at]) {
            out[at] = row.get(keep + from).cloned().unwrap_or_default();
        }
    }
    out
}

/// **シートをCSVで保存したもの**。ブックと同じに読みます
fn take_grid_sheet(
    path: &Path,
    grid: &[Vec<String>],
    mut result: SheetResult,
    coil: &[String],
) -> (Vec<Vec<String>>, SheetResult) {
    let rows = grid_rows(grid);
    let cells: BTreeMap<String, String> = rows
        .iter()
        .flat_map(|(number, values)| {
            values
                .iter()
                .map(move |(column, text)| (format!("{column}{number}"), text.clone()))
        })
        .collect();
    let sheet = nippou_core::xlsx::Sheet {
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        cells,
    };
    // ラインは**梱包ラインの欄(E2)**から。シート名が無いので
    result.line = line_name(sheet.cell("E2"));
    let problem = tally::layout_problem(&sheet);
    if !problem.is_empty() {
        result.skipped = problem;
        return (Vec::new(), result);
    }
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    result.date = if sheet.cell("E1").is_empty() {
        stem
    } else {
        sheet.cell("E1").to_string()
    };
    let sheet_rows = sheet.rows();
    result.last_row = last_row_of(&sheet_rows);
    let columns = columns_for(&result.line, coil);
    let mut taken: Vec<Vec<String>> = Vec::new();
    let mut previous_lot = String::new();
    for number in FIRST_ROW..=result.last_row {
        let empty = BTreeMap::new();
        let values = sheet_rows.get(&number).unwrap_or(&empty);
        if !wanted(values) {
            continue;
        }
        let mut line = vec![result.date.clone()];
        line.extend(columns.iter().map(|(_, column)| {
            values
                .get(column)
                .map(|one| one.to_string())
                .unwrap_or_default()
        }));
        let current = values
            .get("A")
            .map(|one| one.to_string())
            .unwrap_or_default();
        if !current.is_empty() {
            previous_lot = current;
        }
        if line[1].is_empty() && !previous_lot.is_empty() {
            line[1] = previous_lot.clone();
        }
        taken.push(line);
    }
    result.rows = taken.len();
    (taken, result)
}

/// **変換が出した集計明細CSV**を、シートと同じに読む
///
/// 【停止は「位置」ではなく「記号の文字種」で振り分けます】
/// 集計明細CSVにあるのは**振り分け前の記号**なので、同じ振り分けをしてから
/// 入れます ── 位置のまま入れると分類がずれます。
///
/// **1行に同じ枠の停止が2つ**あることもあります。そのときは**行を増やします**。
fn take_detail_csv(
    grid: &[Vec<String>],
    mut result: SheetResult,
    stop_names: &StopNames,
    coil: &[String],
) -> (Vec<Vec<String>>, SheetResult) {
    let head = &grid[0];
    let at: BTreeMap<&str, usize> = head
        .iter()
        .enumerate()
        .map(|(index, name)| (name.as_str(), index))
        .collect();
    if let Some(where_) = at.get("ライン") {
        // 1本は1日・1ラインぶんなので、**先頭の行のライン**で足ります
        for line in grid.iter().skip(1) {
            if let Some(found) = line.get(*where_).filter(|one| !one.trim().is_empty()) {
                result.line = line_name(found.trim());
                break;
            }
        }
    }
    let columns = columns_for(&result.line, coil);
    // シートの列に当たるCSVの位置。**見出しの対応を先に見て**、無ければ
    // 同じ名前で引きます(「係数処理ﾛｯﾄ数」のように名前が同じもの)
    let source = |column: &str, name: &str| -> Option<usize> {
        let label = DETAIL_LABELS
            .iter()
            .find(|(one, _)| *one == column)
            .map(|(_, label)| *label)
            .unwrap_or("");
        at.get(label).copied().or_else(|| at.get(name).copied())
    };
    let places: BTreeMap<&str, Option<usize>> = columns
        .iter()
        .map(|(name, column)| (*column, source(column, name)))
        .collect();
    let end_hour = source(END_HOUR_COLUMN, "");
    let slots = slot_labels(head);

    let cell = |line: &Vec<String>, name: &str| -> String {
        at.get(name)
            .and_then(|index| line.get(*index))
            .map(|text| text.trim().to_string())
            .unwrap_or_default()
    };

    let mut taken: Vec<Vec<String>> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    let mut blank_count = 0usize;
    let mut blank_minutes = 0.0;
    let mut unclassed: Vec<String> = Vec::new();
    let mut placed = 0usize;
    let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();

    for line in grid.iter().skip(1) {
        if line.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let key: Vec<String> = ["ライン", "日付", "直", "ページ", "行"]
            .iter()
            .map(|name| cell(line, name))
            .collect();
        if key.iter().any(|one| !one.is_empty()) && !seen.insert(key) {
            continue; // 同じ行が2回(VBAと同じ)
        }

        let value = |column: &str| -> String {
            places
                .get(column)
                .copied()
                .flatten()
                .and_then(|place| line.get(place))
                .map(|text| text.trim().to_string())
                .unwrap_or_default()
        };
        let mut values: BTreeMap<&str, String> = columns
            .iter()
            .map(|(_, column)| (*column, value(column)))
            .collect();

        // --- 停止を文字種で振り分ける(①〜⑤) ------------------------
        let mut found: [Vec<(String, String)>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for (code_label, time_label, slot) in &slots {
            let code = cell(line, code_label);
            let span = cell(line, time_label);
            if code.is_empty() || span.is_empty() {
                continue;
            }
            let Some(place) = stop_class(&code) else {
                if !unclassed.contains(&code) {
                    unclassed.push(code);
                }
                continue;
            };
            let where_ = (
                cell(line, "日付"),
                cell(line, "直"),
                cell(line, "ページ"),
                cell(line, "行"),
                slot.clone(),
            );
            // 空の名前も「引けた」です(名前の空でよい記号)
            let name = stop_names
                .get(&where_)
                .or_else(|| stop_names.get(&by_code(&code)))
                .cloned()
                .or_else(|| blank_name_ok(&code).then(String::new))
                .unwrap_or_else(|| {
                    if !unknown.contains(&code) {
                        unknown.push(code.clone());
                    }
                    code.clone()
                });
            if name.is_empty() {
                // **隠しません。** 名前の欄が空になるだけで、時間は数えます
                blank_count += 1;
                blank_minutes += minutes(&span);
            }
            found[place].push((name, span));
            placed += 1;
        }

        let last_hour = end_hour
            .and_then(|place| line.get(place))
            .map(|text| text.trim().to_string())
            .unwrap_or_default();
        if last_hour.is_empty() && found.iter().all(Vec::is_empty) {
            continue;
        }

        // --- 同じ枠に2つ以上あれば、その数だけ行を増やす ------------
        let date = cell(line, "日付");
        let depth = found.iter().map(Vec::len).max().unwrap_or(0).max(1);
        for step in 0..depth {
            let mut row: BTreeMap<&str, String> = if step == 0 {
                let mut row = values.clone();
                // **CSVは0を空欄で出します。** 終了時刻があるなら 0分です
                if row.get("AC").map(String::is_empty).unwrap_or(true) && !last_hour.is_empty() {
                    row.insert("AC", "0".into());
                }
                values = row.clone();
                row
            } else {
                columns
                    .iter()
                    .map(|(_, column)| (*column, String::new()))
                    .collect()
            };
            for (place, (content, span)) in STOP_SLOTS.iter().enumerate() {
                match found[place].get(step) {
                    Some((name, text)) => {
                        row.insert(content, name.clone());
                        row.insert(span, text.clone());
                    }
                    None => {
                        row.insert(content, String::new());
                        row.insert(span, String::new());
                    }
                }
            }
            let mut out = vec![date.clone()];
            out.extend(
                columns
                    .iter()
                    .map(|(_, column)| row.get(column).cloned().unwrap_or_default()),
            );
            taken.push(out);
        }
    }

    result.rows = taken.len();
    result.date = taken
        .first()
        .and_then(|row| row.first())
        .cloned()
        .unwrap_or_default();
    let mut notes: Vec<String> = Vec::new();
    if placed > 0 {
        notes.push(format!(
            "停止 {placed}件は振り分け前(記号)を文字種で振り分けました\
             (数字→内訳-1 / 片仮名→内訳-2 / 英字→内訳-3)"
        ));
    }
    if blank_count > 0 {
        notes.push(format!(
            "内訳番号99(名前なし) {blank_count}件・{}分は、名前の欄を空のまま内訳-1 に入れました",
            minutes_text(blank_minutes)
        ));
    }
    if !unknown.is_empty() {
        notes.push(format!(
            "内訳名が分からない記号は、記号のまま入れました: {}\
             (同じ日の停止内訳CSVを一緒に入れるか、設定部の「停止内訳CSVの置き場所」を\
             指してください)",
            unknown
                .iter()
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    if !unclassed.is_empty() {
        notes.push(format!(
            "文字種で分けられない記号は集計に入れていません: {}\
             (数字・片仮名・英字のどれかにしてください)",
            unclassed
                .iter()
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    result.note = notes.join("。");
    (taken, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 書く(dir: &Path, name: &str, rows: &[Vec<&str>]) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut text = String::from("\u{feff}");
        for row in rows {
            text.push_str(&row.join(","));
            text.push_str("\r\n");
        }
        std::fs::write(&path, text).unwrap();
        path
    }

    fn 置き場所(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_tcsv_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 見出しは共通部品のものと合っている() {
        // **書き写した字が古くなっていないか。** 向こうで名前が変われば落ちます
        for (column, label) in DETAIL_LABELS {
            assert!(
                ncsv::DETAIL_FIELDS.contains(&label),
                "{column} の見出し「{label}」が共通部品にありません"
            );
        }
    }

    #[test]
    fn 前の版の列数でも見分ける() {
        let old_stops: Vec<String> = ncsv::STOP_FIELDS[..14]
            .iter()
            .map(|one| one.to_string())
            .collect();
        assert_eq!(csv_kind(&old_stops), STOPS_CSV, "停止内訳 14列(前の版)");
        let old_detail: Vec<String> = ncsv::DETAIL_FIELDS[..40]
            .iter()
            .map(|one| one.to_string())
            .collect();
        assert_eq!(csv_kind(&old_detail), DETAIL_CSV, "集計明細 40列(前の版)");
        let old_day: Vec<String> = ncsv::AGGREGATE_FIELDS[..11]
            .iter()
            .map(|one| one.to_string())
            .collect();
        assert_eq!(csv_kind(&old_day), DAY_CSV, "集計 14列(前の版)の頭");
    }

    #[test]
    fn 種類を見分ける() {
        let head: Vec<String> = ncsv::DETAIL_FIELDS
            .iter()
            .map(|one| one.to_string())
            .collect();
        assert_eq!(csv_kind(&head), DETAIL_CSV);
        let head: Vec<String> = ncsv::STOP_FIELDS
            .iter()
            .map(|one| one.to_string())
            .collect();
        assert_eq!(csv_kind(&head), STOPS_CSV);
        let head: Vec<String> = ncsv::AGGREGATE_FIELDS
            .iter()
            .map(|one| one.to_string())
            .collect();
        assert_eq!(csv_kind(&head), DAY_CSV);
        let head: Vec<String> = GUIDE_FIELDS.iter().map(|one| one.to_string()).collect();
        assert_eq!(csv_kind(&head), GUIDE_CSV);
        let head: Vec<String> = OLD_FORMULA_FIELDS
            .iter()
            .map(|one| one.to_string())
            .collect();
        assert_eq!(
            csv_kind(&head),
            FORMULA_CSV,
            "前の版の日ごとの計算内容も見分けます"
        );
        assert_eq!(csv_kind(&["なにか".to_string()]), "");
    }

    #[test]
    fn 記号を文字種で振り分ける() {
        assert_eq!(stop_class("0"), Some(0), "数字 → 内訳-1");
        assert_eq!(stop_class("タ"), Some(1), "片仮名 → 内訳-2");
        assert_eq!(stop_class("E"), Some(2), "英字 → 内訳-3");
        assert_eq!(
            stop_class("99"),
            Some(0),
            "名前なしの99 も内訳-1(表の枠は3つ)"
        );
        assert_eq!(stop_class("Ｂ"), None, "分けられない記号");
        assert!(blank_name_ok("99") && blank_name_ok("９９"));
    }

    #[test]
    fn 停止内訳csvから内訳名を作る() {
        let grid: Vec<Vec<String>> = [
            vec![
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
            ],
            vec![
                "2026-08-26",
                "LS",
                "1直",
                "1件ずつ",
                "設備停止",
                "0",
                "朝礼",
                "1",
                "1",
                "A1",
                "作業停止①",
                "1",
                "30",
                "100",
            ],
            vec![
                "2026-08-26",
                "LS",
                "1直",
                "1件ずつ",
                "設備停止",
                "99",
                "",
                "1",
                "2",
                "A1",
                "作業停止②",
                "1",
                "15",
                "0",
            ],
        ]
        .iter()
        .map(|row| row.iter().map(|one| one.to_string()).collect())
        .collect();
        let found = stop_names(&grid);
        assert_eq!(found.get(&by_code("0")).map(String::as_str), Some("朝礼"));
        assert_eq!(
            found.get(&by_code("99")).map(String::as_str),
            Some(""),
            "99 は空のまま"
        );
        assert_eq!(
            found
                .get(&(
                    "2026-08-26".into(),
                    "1直".into(),
                    "1".into(),
                    "1".into(),
                    "作業停止①".into()
                ))
                .map(String::as_str),
            Some("朝礼")
        );
    }

    #[test]
    fn 集計明細csvから行を拾う() {
        let dir = 置き場所("detail");
        let mut head: Vec<&str> = ncsv::DETAIL_FIELDS.to_vec();
        head.truncate(44);
        let mut row = vec![""; 44];
        let put = |row: &mut Vec<&str>, name: &str, value: &'static str| {
            let at = ncsv::DETAIL_FIELDS
                .iter()
                .position(|one| *one == name)
                .unwrap();
            row[at] = value;
        };
        put(&mut row, "日付", "2026年8月26日");
        put(&mut row, "ライン", "LS");
        put(&mut row, "直", "1直");
        put(&mut row, "ページ", "1");
        put(&mut row, "行", "1");
        put(&mut row, "ロット№", "A111111");
        put(&mut row, "梱包作業時間 終了 時", "9");
        put(&mut row, "作業停止① 記号", "0");
        put(&mut row, "作業停止① 時間(分)", "30");
        put(&mut row, "作業停止② 記号", "タ");
        put(&mut row, "作業停止② 時間(分)", "20");
        let path = 書く(&dir, "集計明細_2026-08-26_LS.csv", &[head, row]);

        let mut names = StopNames::new();
        names.insert(by_code("0"), "朝礼".into());
        let (rows, result) = take_csv(&path, None, &names, &["LS".to_string()]);
        assert_eq!(result.line, "機側", "ラインは共通部品の呼び名に");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "2026年8月26日");
        assert_eq!(rows[0][1], "A111111");
        // 内訳-1 は名前(朝礼)、内訳-2 は記号のまま(名前が引けない)
        assert_eq!(rows[0][11], "朝礼");
        assert_eq!(rows[0][12], "30");
        assert_eq!(rows[0][13], "タ");
        assert_eq!(rows[0][14], "20");
        assert!(result.note.contains("振り分け"), "{}", result.note);
        assert!(result.note.contains("記号のまま"), "{}", result.note);
    }

    #[test]
    fn 停止内訳csvは材料にしないと言う() {
        let dir = 置き場所("stops");
        let head: Vec<&str> = ncsv::STOP_FIELDS.to_vec();
        let path = 書く(&dir, "停止内訳_2026-08-26_LS.csv", &[head]);
        let (rows, result) = take_csv(&path, None, &StopNames::new(), &[]);
        assert!(rows.is_empty());
        assert!(
            result.skipped.is_empty(),
            "飛ばしません(名前の出どころです)"
        );
        assert!(result.note.contains("内訳名"), "{}", result.note);
    }

    #[test]
    fn 前に出した集計はそのまま積む() {
        let dir = 置き場所("tallied");
        let coil = vec!["LS".to_string()];
        let head = headers_for("LS", &coil);
        let head: Vec<&str> = head.iter().map(String::as_str).collect();
        let mut row = vec![""; head.len()];
        row[0] = "2026年8月26日";
        row[1] = "A111111";
        let path = 書く(&dir, "機側データ集計_LS_2026.08.26.csv", &[head, row]);
        let (rows, result) = take_csv(&path, None, &StopNames::new(), &coil);
        assert_eq!(rows.len(), 1);
        assert_eq!(result.line, "機側");
        assert_eq!(rows[0][1], "A111111");
    }
}
