//! 板集計の書き出し ── CSV 1本、または Excel(グラフ付き)
//!
//! Python 側(`converter/plate_out.py`)を移したものです。
//!
//! **ダウンロードはしません。** 設定部の出力先フォルダへ直接書きます。
//!
//! | 入れるもの | |
//! |---|---|
//! | グラフ | 日別の推移(重量・枚数・稼働率)・直別・停止の分類 |
//! | 集計 | **1行=1日**(直は列)。グラフはこのセルを指しています |
//! | 停止集計 | 分類ごとの内訳(円グラフの材料) |
//! | 停止内訳 | 読んだままの停止 |
//! | 元データ | CSVで出すのと同じ行(直ごと) |

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::plate_graph::{self, ShiftRow};
use crate::plate_source::{self, Collected, Row};
use crate::xlsx::{self, Chart, Series, Sheet, Value};

/// 出すファイルの頭
pub const PREFIX: &str = "板集計";

/// シートの名前。**グラフはこの名前で表を指します**
pub const SHEET_DAILY: &str = "集計";
pub const SHEET_STOP_TOTAL: &str = "停止集計";
pub const SHEET_STOP: &str = "停止内訳";
pub const SHEET_SOURCE: &str = "元データ";

const COL_DATE: &str = "日付";
const COL_LINE: &str = "ライン";
const COL_SHEETS: &str = "合計(枚)";
const COL_WEIGHT: &str = "合計(t)";
const COL_WORK: &str = "作業時間合計(分)";
const COL_OPERATING: &str = "稼働時間合計(分)";
const COL_STOP: &str = "停止合計(分)";
const COL_RATE: &str = "稼働率(％)";
const COL_CUM_SHEETS: &str = "日毎累計(枚)";
const COL_CUM_WEIGHT: &str = "日毎累計(t)";

/// 停止の分類の列(日別シート)。名前はVBAのブックに寄せます
const STOP_COLUMNS_OUT: [(&str, &str); 4] = [
    ("管理ロス設備停止", "管理ロス停止(分)"),
    ("段取り・突発停止", "突発停止(分)"),
    ("ハンドリング停止", "ﾊﾝﾄﾞﾘﾝｸﾞ停止(分)"),
    ("その他", "その他停止(分)"),
];

/// `板集計_L-1_2026-11-01-2026-11-30`
///
/// **ラインを名前に入れます** ── 共有の出力先へ何本も溜まるので、開かずに
/// 「どのラインの、いつからいつまで」が分かる必要があります。
pub fn file_stem(lines: &[String], start: &str, end: &str) -> String {
    let label = match lines.len() {
        1 => lines[0].clone(),
        2..=3 => lines.join("-"),
        _ => format!("{}ライン", lines.len()),
    };
    let span = if start == end {
        start.to_string()
    } else {
        format!("{start}-{end}")
    };
    let raw = format!("{PREFIX}_{label}_{span}");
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
    let out: String = out.trim().chars().take(120).collect();
    if out.is_empty() {
        PREFIX.into()
    } else {
        out
    }
}

/// まとめた集計を**1本の CSV**にする(BOM付きUTF-8)
pub fn write_csv(collected: &Collected, path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut body: Vec<u8> = Vec::new();
    body.extend_from_slice("\u{feff}".as_bytes());
    {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(&mut body);
        writer.write_record(&collected.columns)?;
        for row in &collected.rows {
            let line: Vec<String> = collected
                .columns
                .iter()
                .map(|name| row.get(name).cloned().unwrap_or_default())
                .collect();
            writer.write_record(&line)?;
        }
        writer.flush()?;
    }
    std::fs::write(path, body)?;
    crate::log::info(format!(
        "板集計のCSVを書きました: {} ({} 行)",
        path.display(),
        collected.rows.len()
    ));
    Ok(())
}

/// CSVの字を、**数なら数のまま**シートへ入れる
fn value_of(text: &str) -> Value {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Value::Text(String::new());
    }
    let cleaned = trimmed.replace(',', "");
    let Ok(number) = cleaned.parse::<f64>() else {
        return Value::Text(trimmed.to_string());
    };
    let digits = cleaned.trim_start_matches('-');
    if !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit()) {
        return Value::Int(cleaned.parse::<i64>().unwrap_or(number as i64));
    }
    Value::Float(number)
}

fn plain_sheet(name: &str, columns: &[String], rows: &[Row], notes: Vec<String>) -> Sheet {
    let body: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|column| value_of(row.get(column).map(String::as_str).unwrap_or("")))
                .collect()
        })
        .collect();
    let mut widths = vec![(0, 12), (1, 10)];
    for (at, column) in columns.iter().enumerate() {
        // 長い見出しは幅を取る(切れると読めない)。字数は Python の len() と同じ
        let length = column.chars().count();
        if length >= 10 {
            widths.retain(|(key, _)| *key != at);
            widths.push((at, 22.min(length + 4)));
        }
    }
    Sheet {
        name: name.into(),
        columns: columns.to_vec(),
        rows: body,
        widths,
        notes,
    }
}

/// **1行=1日**の集計シート(直は列で分かれます)
fn daily_sheet(collected: &Collected, notes: Vec<String>) -> Sheet {
    let rows = plate_graph::shift_rows(&collected.rows);
    let mut shifts: Vec<String> = rows
        .iter()
        .filter(|r| !r.shift.is_empty())
        .map(|r| r.shift.clone())
        .collect();
    shifts.sort();
    shifts.dedup();
    shifts.sort_by_key(|name| crate::plate_lot::shift_sort_key(name));
    let many = collected.lines.len() > 1;

    let mut columns: Vec<String> = vec![COL_DATE.into()];
    if many {
        columns.push(COL_LINE.into());
    }
    columns.push(COL_SHEETS.into());
    columns.push(COL_WEIGHT.into());
    for shift in &shifts {
        columns.push(format!("{shift}合計(枚)"));
        columns.push(format!("{shift}合計(t)"));
    }
    columns.push(COL_WORK.into());
    columns.push(COL_OPERATING.into());
    for (_, label) in STOP_COLUMNS_OUT {
        columns.push(label.into());
    }
    columns.push(COL_STOP.into());
    columns.push(COL_RATE.into());
    for shift in &shifts {
        columns.push(format!("生産性{shift}(t/h)"));
    }
    columns.push(COL_CUM_SHEETS.into());
    columns.push(COL_CUM_WEIGHT.into());

    //: (日付, ライン) → その日の直の行
    let mut groups: BTreeMap<(String, String), Vec<&ShiftRow>> = BTreeMap::new();
    for row in &rows {
        let key = (
            row.date.clone(),
            if many {
                row.line.clone()
            } else {
                String::new()
            },
        );
        groups.entry(key).or_default().push(row);
    }
    let mut keys: Vec<(String, String)> = groups.keys().cloned().collect();
    // **日付として**並べます(字の順だと 11月1日 が 11月19日 の後ろへ)
    keys.sort_by(|a, b| {
        plate_source::sort_key(&a.0)
            .cmp(&plate_source::sort_key(&b.0))
            .then(a.1.cmp(&b.1))
    });

    let mut running: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut body: Vec<Vec<Value>> = Vec::new();
    for key in keys {
        let same = &groups[&key];
        let (day, line) = key.clone();
        let total_sheets = plate_graph::fsum(same.iter().map(|r| r.sheets));
        let total_weight = plate_graph::fsum(same.iter().map(|r| r.weight));
        let keep = running.entry(line.clone()).or_insert((0.0, 0.0));
        keep.0 += total_sheets;
        keep.1 += total_weight;
        let mut values: Vec<Value> = vec![Value::Text(day)];
        if many {
            values.push(Value::Text(line));
        }
        values.push(Value::Int(plate_graph::round_half_even(total_sheets)));
        values.push(Value::Float(round2(total_weight)));
        for shift in &shifts {
            let picked: Vec<&&ShiftRow> = same.iter().filter(|r| r.shift == *shift).collect();
            values.push(Value::Int(plate_graph::round_half_even(plate_graph::fsum(
                picked.iter().map(|r| r.sheets),
            ))));
            values.push(Value::Float(round2(plate_graph::fsum(
                picked.iter().map(|r| r.weight),
            ))));
        }
        values.push(Value::Int(plate_graph::round_half_even(plate_graph::fsum(
            same.iter().map(|r| r.work),
        ))));
        values.push(Value::Int(plate_graph::round_half_even(plate_graph::fsum(
            same.iter().map(|r| r.operating),
        ))));
        for (label, _) in STOP_COLUMNS_OUT {
            values.push(Value::Int(plate_graph::round_half_even(plate_graph::fsum(
                same.iter()
                    .map(|r| r.kinds.get(label).copied().unwrap_or(0.0)),
            ))));
        }
        values.push(Value::Int(plate_graph::round_half_even(plate_graph::fsum(
            same.iter().map(|r| r.stop),
        ))));
        values.push(Value::Float(round1(plate_graph::day_rate_pct(same))));
        for shift in &shifts {
            // 生産性は直ごとに持っている数をそのまま(平均しません)
            let picked: Vec<&&ShiftRow> = same.iter().filter(|r| r.shift == *shift).collect();
            if picked.is_empty() {
                values.push(Value::Int(0));
            } else {
                let total = plate_graph::fsum(picked.iter().map(|r| r.productivity));
                values.push(Value::Float(round2(total / picked.len() as f64)));
            }
        }
        values.push(Value::Int(plate_graph::round_half_even(keep.0)));
        values.push(Value::Float(round2(keep.1)));
        body.push(values);
    }

    let mut widths = vec![(0, 14)];
    for (at, name) in columns.iter().enumerate() {
        let length = name.chars().count();
        if length >= 8 {
            widths.retain(|(key, _)| *key != at);
            widths.push((at, 20.min(length + 3)));
        }
    }
    Sheet {
        name: SHEET_DAILY.into(),
        columns,
        rows: body,
        widths,
        notes,
    }
}

fn round1(value: f64) -> f64 {
    plate_graph::round_half_even(value * 10.0) as f64 / 10.0
}

fn round2(value: f64) -> f64 {
    plate_graph::round_half_even(value * 100.0) as f64 / 100.0
}

/// **分類ごと**に並べた停止の表と、その行の範囲(円グラフが見ます)
fn stop_pie_sheet(stops: &[Row]) -> (Sheet, Vec<(String, usize, usize)>) {
    let mut totals: BTreeMap<(String, String), (f64, f64)> = BTreeMap::new();
    for row in stops {
        let section = row.get("区分").map(String::as_str).unwrap_or("");
        if !section.is_empty() && section != "直の合計" {
            continue; // 1件ずつの行を足すと二重になります
        }
        let name = row
            .get("内訳")
            .filter(|t| !t.trim().is_empty())
            .or_else(|| row.get("記号"))
            .map(|t| t.trim().to_string())
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let kind = {
            let found = row.get("分類").cloned().unwrap_or_default();
            if found.is_empty() {
                "(分類なし)".to_string()
            } else {
                found
            }
        };
        let found = totals.entry((kind, name)).or_insert((0.0, 0.0));
        found.0 += plate_source::number(row.get("停止時間(分)").map(String::as_str).unwrap_or(""));
        let count = plate_source::number(row.get("回数").map(String::as_str).unwrap_or(""));
        found.1 += if count == 0.0 { 1.0 } else { count };
    }

    let mut kinds: Vec<String> = totals.keys().map(|(kind, _)| kind.clone()).collect();
    kinds.sort();
    kinds.dedup();
    let mut body: Vec<Vec<Value>> = Vec::new();
    let mut spans: Vec<(String, usize, usize)> = Vec::new();
    for kind in kinds {
        let mut picked: Vec<(&String, &(f64, f64))> = totals
            .iter()
            .filter(|((k, _), _)| *k == kind)
            .map(|((_, name), value)| (name, value))
            .collect();
        picked.sort_by(|a, b| {
            b.1 .0
                .partial_cmp(&a.1 .0)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let first = body.len() + 1; // 表の中の番号(1から)
        for (name, value) in picked {
            body.push(vec![
                Value::Text(kind.clone()),
                Value::Text(name.clone()),
                Value::Int(plate_graph::round_half_even(value.1)),
                Value::Int(plate_graph::round_half_even(value.0)),
            ]);
        }
        spans.push((kind, first, body.len()));
    }
    let sheet = Sheet {
        name: SHEET_STOP_TOTAL.into(),
        columns: ["分類", "内訳", "回数", "(分)"]
            .iter()
            .map(|one| one.to_string())
            .collect(),
        rows: body,
        widths: vec![(0, 18), (1, 24)],
        notes: Vec::new(),
    };
    (sheet, spans)
}

/// グラフを組む。**VBAのブックと同じ並び**です
fn charts_of(daily: &Sheet, stops: &Sheet, spans: &[(String, usize, usize)]) -> Vec<Chart> {
    let at = |name: &str| -> Option<usize> { daily.columns.iter().position(|one| one == name) };
    let Some(date_at) = at(COL_DATE) else {
        return Vec::new();
    };
    let shifts: Vec<String> = daily
        .columns
        .iter()
        .filter(|name| name.ends_with("合計(枚)") && *name != COL_SHEETS)
        .map(|name| name.trim_end_matches("合計(枚)").to_string())
        .collect();
    let mut charts: Vec<Chart> = Vec::new();
    let mut add = |title: &str,
                   pairs: Vec<(String, String, &str)>,
                   y_title: &str,
                   secondary: Option<(&str, &str)>| {
        let mut series: Vec<Series> = pairs
            .iter()
            .filter_map(|(label, name, kind)| {
                at(name).map(|column| Series::new(label, column, kind))
            })
            .collect();
        if let Some((name, label)) = secondary {
            if let Some(column) = at(name) {
                let mut one = Series::new(label, column, "line");
                one.axis = "secondary".into();
                series.push(one);
            }
        }
        if !series.is_empty() {
            charts.push(Chart {
                title: title.into(),
                source: daily.name.clone(),
                labels: date_at,
                series,
                y_title: y_title.into(),
                ..Chart::default()
            });
        }
    };

    add(
        "直重量(t)",
        shifts
            .iter()
            .map(|s| (format!("{s}(t)"), format!("{s}合計(t)"), "bar"))
            .collect(),
        "t",
        None,
    );
    add(
        "直枚数(枚)",
        shifts
            .iter()
            .map(|s| (format!("{s}(枚)"), format!("{s}合計(枚)"), "bar"))
            .collect(),
        "枚",
        None,
    );
    let mut times: Vec<(String, String, &str)> = vec![
        ("作業時間合計".into(), COL_WORK.into(), "bar"),
        ("稼働時間合計".into(), COL_OPERATING.into(), "bar"),
    ];
    for (_, label) in STOP_COLUMNS_OUT {
        times.push((label.into(), label.into(), "bar"));
    }
    add("停止・稼働時間(分)", times, "分", None);
    add(
        "生産性(t/h)",
        shifts
            .iter()
            .map(|s| (s.clone(), format!("生産性{s}(t/h)"), "bar"))
            .collect(),
        "t/h",
        None,
    );
    add(
        "稼働率(％)",
        vec![("稼働率".into(), COL_RATE.into(), "line")],
        "％",
        None,
    );
    add(
        "累積枚数(枚)",
        vec![("日毎累計".into(), COL_CUM_SHEETS.into(), "line")],
        "枚",
        None,
    );
    // **桁が2つ違うので、累積だけ右の目盛り**(Excelの「第2軸に移動」と同じ)
    add(
        "直枚数・累積枚数推移",
        shifts
            .iter()
            .map(|s| (format!("{s}(枚)"), format!("{s}合計(枚)"), "bar"))
            .collect(),
        "枚",
        Some((COL_CUM_SHEETS, "累積枚数(右目盛り)")),
    );

    for (kind, first, last) in spans {
        if last < first {
            continue;
        }
        charts.push(Chart {
            title: format!("「{kind}」(分)"),
            source: stops.name.clone(),
            kind: "pie".into(),
            labels: 1, // 内訳の列
            series: vec![Series::new("(分)", 3, "pie")],
            row_from: stops.first_data_row() + first - 1,
            row_to: stops.first_data_row() + last - 1,
            ..Chart::default()
        });
    }
    charts
}

/// シートの頭に出す覚え書き。**読めなかったものも書きます**
pub fn notes_of(collected: &Collected, start: &str, end: &str) -> Vec<String> {
    let mut found = vec![
        format!("板集計  期間 {start} 〜 {end}"),
        format!(
            "ライン: {}   日数: {}   行: {}   読んだCSV: {}",
            if collected.lines.is_empty() {
                "(なし)".to_string()
            } else {
                collected.lines.join("／")
            },
            collected.dates.len(),
            collected.rows.len(),
            collected.files
        ),
    ];
    if !collected.skipped.is_empty() {
        found.push(format!(
            "読めなかったもの: {} 件(下に理由)",
            collected.skipped.len()
        ));
        for (line, date, reason) in collected.skipped.iter().take(20) {
            found.push(format!("  ・{line} {date} {reason}"));
        }
        if collected.skipped.len() > 20 {
            found.push(format!("  ・ほか {} 件", collected.skipped.len() - 20));
        }
    }
    found
}

/// Excel を1つ書く(**グラフ付き**)。並びは「絵 → 日ごとの数 → 停止 → 元のまま」
pub fn write_xlsx(collected: &Collected, path: &Path, notes: Vec<String>) -> std::io::Result<()> {
    let daily = daily_sheet(collected, notes);
    let (stops, spans) = stop_pie_sheet(&collected.stops);
    let charts = charts_of(&daily, &stops, &spans);
    let mut sheets = vec![daily.clone(), stops];
    if !collected.stops.is_empty() {
        sheets.push(plain_sheet(
            SHEET_STOP,
            &collected.stop_columns,
            &collected.stops,
            Vec::new(),
        ));
    }
    // **元のまま**も残します(CSVで出したものと同じ行)
    sheets.push(plain_sheet(
        SHEET_SOURCE,
        &collected.columns,
        &collected.rows,
        Vec::new(),
    ));
    xlsx::write(path, &sheets, &charts)?;
    crate::log::info(format!(
        "板集計のExcelを書きました: {} ({} 日・グラフ {} 枚)",
        path.display(),
        daily.rows.len(),
        charts.len()
    ));
    Ok(())
}

/// 書き出したもの(画面に返します)
pub struct Written {
    pub path: PathBuf,
    pub kind: String,
}

/// CSV か Excel を1つ書いて、**何をどこへ書いたか**を返す
pub fn write(
    collected: &Collected,
    out_dir: &Path,
    kind: &str,
    start: &str,
    end: &str,
) -> std::io::Result<Written> {
    let lines = if collected.lines.is_empty() {
        vec!["なし".to_string()]
    } else {
        collected.lines.clone()
    };
    let stem = file_stem(&lines, start, end);
    let path = if kind == "xlsx" {
        let path = out_dir.join(format!("{stem}.xlsx"));
        write_xlsx(collected, &path, notes_of(collected, start, end))?;
        path
    } else {
        let path = out_dir.join(format!("{stem}.csv"));
        write_csv(collected, &path)?;
        path
    };
    Ok(Written {
        path,
        kind: kind.to_string(),
    })
}

/// 書き出したものを画面へ返す形に
pub fn written_json(written: &Written, collected: &Collected) -> serde_json::Value {
    serde_json::json!({
        "path": written.path.display().to_string(),
        "name": written.path.file_name().unwrap_or_default().to_string_lossy(),
        "kind": written.kind,
        "rows": collected.rows.len(),
        "stops": collected.stops.len(),
        "days": collected.dates.len(),
        "lines": collected.lines,
        "skipped": collected.skipped.iter().map(|(line, date, reason)| serde_json::json!({
            "line": line, "date": date, "reason": reason,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 名前にラインと期間が入る() {
        assert_eq!(
            file_stem(&["L-1".into()], "2026-11-01", "2026-11-30"),
            "板集計_L-1_2026-11-01-2026-11-30"
        );
        assert_eq!(
            file_stem(&["L-1".into(), "LS".into()], "2026-11-01", "2026-11-01"),
            "板集計_L-1-LS_2026-11-01"
        );
        // 多いときは数に(名前が長すぎると Windows が断ります)
        let many: Vec<String> = (1..=5).map(|i| format!("L-{i}")).collect();
        assert!(file_stem(&many, "2026-11-01", "2026-11-30").contains("5ライン"));
        // 使えない字は `_` に
        assert!(file_stem(&["A/B".into()], "2026-11-01", "2026-11-01").contains("A_B"));
    }

    #[test]
    fn 数は数のまま入れる() {
        assert_eq!(value_of("40"), Value::Int(40));
        assert_eq!(value_of("2.40"), Value::Float(2.4));
        assert_eq!(value_of("1,200"), Value::Int(1200));
        assert_eq!(value_of("2026-11-17"), Value::Text("2026-11-17".into()));
        assert_eq!(value_of("  "), Value::Text(String::new()));
    }
}
