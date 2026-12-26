//! 板集計のグラフ ── まとめた集計から**タイル**を組み立てる
//!
//! Python 側(`converter/plate_graph.py`)を移したものです。
//!
//! **決めるのはここ(サーバ)です。** 何を出すか・単位・丸め・並び・色の意味・
//! データが無いときの文言まで、判断はこの層が持ちます。画面
//! (`app/static/js/chart.js`)は受け取った「ラベルと値の並び」を座標へ写す
//! だけです ── 絵の描き方が変わっても、何を見せるかは動きません。
//!
//! **色は「意味」で渡します。** `mark` / `tone` に渡すのは `qty`(枚数の
//! なかま)・`dur`(時間)・`stop`(停止)・`cat-1`〜 といった**意味**で、
//! 色そのものではありません。何色かは `tokens.css` が1か所で決めます。

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::plate_source::{self, Collected, Row};

pub const KIND_NUMBER: &str = "number";
pub const KIND_BAR: &str = "bar";
pub const KIND_LINE: &str = "line";
pub const KIND_DONUT: &str = "donut";
pub const KIND_TABLE: &str = "table";
pub const KIND_COMBO: &str = "combo";

pub const TONE_QTY: &str = "qty";
pub const TONE_DUR: &str = "dur";
pub const TONE_STOP: &str = "stop";
pub const TONE_CUMULATIVE: &str = "cumulative";

/// 並べて見分けるための色。輪は長い順に並ぶので、長いものが `cat-1`
pub const CAT_TONES: [&str; 9] = [
    "cat-1", "cat-2", "cat-3", "cat-4", "cat-5", "cat-6", "cat-7", "cat-8", "cat-9",
];
pub const CAT_REST: &str = "cat-10";

/// 輪に出す項目の上限。**多すぎると読めない**ので、超えたぶんは「その他」へ
pub const DONUT_LIMIT: usize = 6;

/// 直の色。**Excelのグラフと同じ 青・赤・緑・紫**(入れ替え禁止)
pub const SHIFT_CLASSES: [(&str, &str); 6] = [
    ("1直", "shift-1"),
    ("2直", "shift-2"),
    ("3直", "shift-3"),
    ("日勤", "shift-day"),
    ("4直", "cat-7"),
    ("5直", "cat-9"),
];

/// 1日ぶんの分数。稼働率を出し直すのに使います
pub const MINUTES_PER_DAY: f64 = 24.0 * 60.0;

/// 停止3分類+その他の列
pub const STOP_KIND_COLUMNS: [(&str, &str); 4] = [
    ("管理ロス設備停止(分)", "管理ロス設備停止"),
    ("段取り・突発停止(分)", "段取り・突発停止"),
    ("ハンドリング停止(分)", "ハンドリング停止"),
    ("その他(分)", "その他"),
];

/// 停止の分類ごとの色。**分類は日によって入れ替わらない**ので固定します
pub const STOP_KIND_TONES: [(&str, &str); 4] = [
    ("管理ロス設備停止", "cat-1"),
    ("段取り・突発停止", "cat-2"),
    ("ハンドリング停止", "cat-3"),
    ("その他", CAT_REST),
];

/// 足し算。**Python の `sum()` と同じ答えにします**
///
/// Python 3.12 の `sum()` は、浮動小数の誤差を打ち消しながら足します
/// (Neumaier 補正)。素直に左から足すと最後の桁が変わり、画面の数字が
/// `14.08` と `14.080000000000002` に分かれます(実際に分かれました)。
/// **出どころが同じなら同じ数**にするため、こちらも同じ足し方をします。
pub fn fsum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut total = 0.0f64;
    let mut fix = 0.0f64;
    for value in values {
        let next = total + value;
        if total.abs() >= value.abs() {
            fix += (total - next) + value;
        } else {
            fix += (value - next) + total;
        }
        total = next;
    }
    total + fix
}

/// 数を字にする。**整数は小数点を出しません。** 3桁ごとに `,` を入れます
pub fn fixed(value: f64, digits: usize) -> String {
    let text = if digits == 0 {
        format!("{}", round_half_even(value))
    } else {
        format!("{value:.digits$}")
    };
    // 3桁区切り(Python の `{:,}` と同じ見た目に)
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (whole, frac) = match rest.split_once('.') {
        Some((whole, frac)) => (whole, Some(frac)),
        None => (rest, None),
    };
    let mut grouped = String::new();
    for (at, ch) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    match frac {
        Some(frac) => format!("{sign}{grouped}.{frac}"),
        None => format!("{sign}{grouped}"),
    }
}

/// Python の `round()` と同じ丸め(**五捨五入ではなく偶数丸め**)
pub fn round_half_even(value: f64) -> i64 {
    let floor = value.floor();
    let diff = value - floor;
    let found = if (diff - 0.5).abs() < f64::EPSILON {
        // ちょうど半分なら偶数側へ
        if (floor as i64) % 2 == 0 {
            floor
        } else {
            floor + 1.0
        }
    } else {
        value.round()
    };
    found as i64
}

/// 小数1桁で丸める(Python の `round(x, 1)` と同じ偶数丸め)
fn round1(value: f64) -> f64 {
    round_half_even(value * 10.0) as f64 / 10.0
}

/// 小数2桁で丸める
fn round2(value: f64) -> f64 {
    round_half_even(value * 100.0) as f64 / 100.0
}

/// 複合グラフの1本。**単位が違うものを1枚に重ねるためのもの**
#[derive(Debug, Clone, Default)]
pub struct Series {
    pub key: String,
    pub title: String,
    pub kind: String,
    pub unit: String,
    pub axis: String,
    pub stack: String,
    pub values: Vec<f64>,
    pub mark: String,
}

impl Series {
    fn as_json(&self) -> Value {
        json!({
            "key": self.key, "title": self.title, "kind": self.kind,
            "unit": self.unit,
            "axis": if self.axis.is_empty() { "left" } else { &self.axis },
            "values": self.values, "stack": self.stack, "mark": self.mark,
        })
    }
}

/// タイル1枚。**画面はこれを写すだけ**
#[derive(Debug, Clone)]
pub struct Tile {
    pub key: String,
    pub title: String,
    pub kind: String,
    pub note: String,
    pub unit: String,
    pub value: String,
    pub labels: Vec<String>,
    pub values: Vec<f64>,
    pub series: Vec<Series>,
    pub slices: Vec<Value>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total: String,
    pub empty: String,
    pub tone: String,
    pub point_classes: Vec<String>,
}

impl Default for Tile {
    fn default() -> Self {
        Self {
            key: String::new(),
            title: String::new(),
            kind: String::new(),
            note: String::new(),
            unit: String::new(),
            value: String::new(),
            labels: Vec::new(),
            values: Vec::new(),
            series: Vec::new(),
            slices: Vec::new(),
            columns: Vec::new(),
            rows: Vec::new(),
            total: String::new(),
            empty: "この期間のデータはありません".into(),
            tone: String::new(),
            point_classes: Vec::new(),
        }
    }
}

impl Tile {
    pub fn has_data(&self) -> bool {
        match self.kind.as_str() {
            KIND_NUMBER => !self.value.is_empty(),
            KIND_DONUT => !self.slices.is_empty(),
            KIND_TABLE => !self.rows.is_empty(),
            KIND_COMBO => self
                .series
                .iter()
                .any(|one| one.values.iter().any(|v| *v != 0.0)),
            _ => self.values.iter().any(|v| *v != 0.0),
        }
    }

    pub fn as_json(&self) -> Value {
        json!({
            "key": self.key, "title": self.title, "kind": self.kind,
            "note": self.note, "unit": self.unit, "value": self.value,
            "labels": self.labels, "values": self.values,
            "series": self.series.iter().map(Series::as_json).collect::<Vec<_>>(),
            "slices": self.slices, "columns": self.columns,
            "rows": self.rows, "total": self.total, "empty": self.empty,
            "has_data": self.has_data(), "tone": self.tone,
            "point_classes": self.point_classes,
        })
    }
}

/// 集計CSVの1行(1日・1ライン・1直)を**数にしたもの**
#[derive(Debug, Clone, Default)]
pub struct ShiftRow {
    pub date: String,
    pub line: String,
    pub shift: String,
    pub sheets: f64,
    pub weight: f64,
    pub work: f64,
    pub operating: f64,
    pub stop: f64,
    pub kinds: BTreeMap<String, f64>,
    pub rate: f64,
    pub productivity: f64,
}

/// まとめた集計の行を読む。**空欄は 0**
pub fn shift_rows(rows: &[Row]) -> Vec<ShiftRow> {
    let num = |row: &Row, name: &str| {
        plate_source::number(row.get(name).map(String::as_str).unwrap_or(""))
    };
    rows.iter()
        .map(|row| {
            let text = |name: &str| row.get(name).cloned().unwrap_or_default();
            ShiftRow {
                date: text("日付"),
                line: text("ライン"),
                shift: text("直"),
                sheets: num(row, "合計枚数"),
                weight: num(row, "合計重量(t)"),
                work: num(row, "作業時間合計(分)"),
                operating: num(row, "稼働時間合計(分)"),
                stop: num(row, "停止合計(分)"),
                rate: num(row, "稼働率(%)"),
                productivity: num(row, "生産性(t/h)"),
                kinds: STOP_KIND_COLUMNS
                    .iter()
                    .map(|(column, label)| (label.to_string(), num(row, column)))
                    .collect(),
            }
        })
        .collect()
}

/// 日ごとにまとめる(**並びは日付順**)
fn by_date(rows: &[ShiftRow]) -> Vec<(String, Vec<&ShiftRow>)> {
    let mut found: BTreeMap<String, Vec<&ShiftRow>> = BTreeMap::new();
    for row in rows {
        found.entry(row.date.clone()).or_default().push(row);
    }
    let mut out: Vec<(String, Vec<&ShiftRow>)> = found.into_iter().collect();
    out.sort_by_key(|(date, _)| plate_source::sort_key(date));
    out
}

/// その日の稼働率(%)。**直ごとの平均ではなく、合計から出し直す。**
///
/// 直の平均にすると、1直だけ動いた日と3直とも動いた日が同じ数字になります。
pub fn day_rate_pct(rows: &[&ShiftRow]) -> f64 {
    if rows.is_empty() {
        return 0.0;
    }
    let stopped = fsum(rows.iter().map(|one| one.stop));
    let whole = MINUTES_PER_DAY * rows.len() as f64;
    ((whole - stopped) / whole * 100.0).max(0.0)
}

fn number_tile(
    key: &str,
    title: &str,
    note: &str,
    value: f64,
    unit: &str,
    tone: &str,
    digits: usize,
) -> Tile {
    Tile {
        key: key.into(),
        title: title.into(),
        kind: KIND_NUMBER.into(),
        note: note.into(),
        unit: unit.into(),
        value: fixed(value, digits),
        tone: tone.into(),
        ..Tile::default()
    }
}

/// 期間の合計(大きな数字)。**最初に目に入るもの**
pub fn total_tiles(rows: &[ShiftRow], note: &str) -> Vec<Tile> {
    let days = by_date(rows);
    let rate = if days.is_empty() {
        0.0
    } else {
        fsum(days.iter().map(|(_, same)| day_rate_pct(same))) / days.len() as f64
    };
    vec![
        number_tile(
            "weight",
            "合計重量",
            note,
            fsum(rows.iter().map(|r| r.weight)),
            "t",
            TONE_QTY,
            2,
        ),
        number_tile(
            "sheets",
            "合計枚数",
            note,
            fsum(rows.iter().map(|r| r.sheets)),
            "枚",
            TONE_QTY,
            0,
        ),
        number_tile("rate", "稼働率(日の平均)", note, rate, "%", TONE_DUR, 1),
        number_tile(
            "stop",
            "停止合計",
            note,
            fsum(rows.iter().map(|r| r.stop)),
            "分",
            TONE_STOP,
            0,
        ),
    ]
}

/// 日別の推移。**ラインが2つ以上なら、ライン別に重ねます**
pub fn trend_tiles(rows: &[ShiftRow], lines: &[String]) -> Vec<Tile> {
    let days = by_date(rows);
    if days.is_empty() {
        return Vec::new();
    }
    let labels: Vec<String> = days.iter().map(|(date, _)| date.clone()).collect();

    if lines.len() <= 1 {
        let weights = days
            .iter()
            .map(|(_, s)| fsum(s.iter().map(|r| r.weight)))
            .collect();
        let rates = days.iter().map(|(_, s)| round1(day_rate_pct(s))).collect();
        let sheets = days
            .iter()
            .map(|(_, s)| fsum(s.iter().map(|r| r.sheets)))
            .collect();
        return vec![
            Tile {
                key: "trend_weight".into(),
                title: "日別の重量推移".into(),
                kind: KIND_LINE.into(),
                unit: "t".into(),
                labels: labels.clone(),
                values: weights,
                tone: TONE_QTY.into(),
                ..Tile::default()
            },
            Tile {
                key: "trend_rate".into(),
                title: "日別の稼働率推移".into(),
                kind: KIND_LINE.into(),
                unit: "%".into(),
                labels: labels.clone(),
                values: rates,
                tone: TONE_DUR.into(),
                ..Tile::default()
            },
            Tile {
                key: "trend_sheets".into(),
                title: "日別の枚数推移".into(),
                kind: KIND_LINE.into(),
                unit: "枚".into(),
                labels,
                values: sheets,
                tone: TONE_QTY.into(),
                ..Tile::default()
            },
        ];
    }

    let per_line = |unit: &str, pick: &dyn Fn(&[&ShiftRow]) -> f64| -> Vec<Series> {
        lines
            .iter()
            .enumerate()
            .map(|(index, line)| Series {
                key: format!("line-{line}"),
                title: line.clone(),
                kind: "line".into(),
                unit: unit.into(),
                axis: "left".into(),
                mark: CAT_TONES[index % CAT_TONES.len()].into(),
                values: days
                    .iter()
                    .map(|(_, same)| {
                        let mine: Vec<&ShiftRow> =
                            same.iter().filter(|r| r.line == *line).copied().collect();
                        pick(&mine)
                    })
                    .collect(),
                stack: String::new(),
            })
            .collect()
    };

    vec![
        Tile {
            key: "trend_weight".into(),
            title: "日別の重量推移(ライン別)".into(),
            kind: KIND_COMBO.into(),
            unit: "t".into(),
            labels: labels.clone(),
            series: per_line("t", &|rs| round2(fsum(rs.iter().map(|r| r.weight)))),
            ..Tile::default()
        },
        Tile {
            key: "trend_rate".into(),
            title: "日別の稼働率推移(ライン別)".into(),
            kind: KIND_COMBO.into(),
            unit: "%".into(),
            labels: labels.clone(),
            series: per_line("%", &|rs| round1(day_rate_pct(rs))),
            ..Tile::default()
        },
        Tile {
            key: "trend_sheets".into(),
            title: "日別の枚数推移(ライン別)".into(),
            kind: KIND_COMBO.into(),
            unit: "枚".into(),
            labels,
            series: per_line("枚", &|rs| fsum(rs.iter().map(|r| r.sheets))),
            ..Tile::default()
        },
    ]
}

/// その日の枚数(棒)と累積枚数(線)。**目盛りは左右で別**
pub fn cumulative_tile(rows: &[ShiftRow]) -> Tile {
    let days = by_date(rows);
    let labels: Vec<String> = days.iter().map(|(date, _)| date.clone()).collect();
    let daily: Vec<f64> = days
        .iter()
        .map(|(_, same)| fsum(same.iter().map(|r| r.sheets)))
        .collect();
    let mut running = Vec::with_capacity(daily.len());
    let mut total = 0.0;
    for value in &daily {
        total += value;
        running.push(total);
    }
    Tile {
        key: "trend_cumulative".into(),
        title: "日別の枚数と累積枚数".into(),
        kind: KIND_COMBO.into(),
        unit: "枚".into(),
        labels,
        series: vec![
            Series {
                key: "count".into(),
                title: "その日の枚数".into(),
                kind: "bar".into(),
                unit: "枚".into(),
                axis: "left".into(),
                values: daily,
                mark: TONE_QTY.into(),
                stack: String::new(),
            },
            Series {
                key: "cumulative".into(),
                title: "累積枚数".into(),
                kind: "line".into(),
                unit: "枚".into(),
                axis: "right".into(),
                values: running,
                mark: TONE_CUMULATIVE.into(),
                stack: String::new(),
            },
        ],
        ..Tile::default()
    }
}

/// 直別の棒。**棒1本ずつを直の色で塗ります**(色は画面が持つ)
pub fn shift_tiles(rows: &[ShiftRow]) -> Vec<Tile> {
    let mut names: Vec<String> = rows
        .iter()
        .filter(|r| !r.shift.is_empty())
        .map(|r| r.shift.clone())
        .collect();
    names.sort();
    names.dedup();
    names.sort_by_key(|name| crate::plate_lot::shift_sort_key(name));
    if names.is_empty() {
        return Vec::new();
    }
    let marks: Vec<String> = names
        .iter()
        .map(|name| {
            SHIFT_CLASSES
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, tone)| tone.to_string())
                .unwrap_or_default()
        })
        .collect();
    let weights: Vec<f64> = names
        .iter()
        .map(|name| {
            round2(fsum(
                rows.iter().filter(|r| r.shift == *name).map(|r| r.weight),
            ))
        })
        .collect();
    let stops: Vec<f64> = names
        .iter()
        .map(|name| fsum(rows.iter().filter(|r| r.shift == *name).map(|r| r.stop)))
        .collect();
    vec![
        Tile {
            key: "shift_weight".into(),
            title: "直別の重量".into(),
            kind: KIND_BAR.into(),
            unit: "t".into(),
            labels: names.clone(),
            values: weights,
            tone: TONE_QTY.into(),
            point_classes: marks.clone(),
            ..Tile::default()
        },
        Tile {
            key: "shift_stop".into(),
            title: "直別の停止時間".into(),
            kind: KIND_BAR.into(),
            unit: "分".into(),
            labels: names,
            values: stops,
            tone: TONE_STOP.into(),
            point_classes: marks,
            ..Tile::default()
        },
    ]
}

/// 停止の内訳(分類)の輪。**分類の色は固定**(日によって入れ替えません)
pub fn stop_kind_tile(rows: &[ShiftRow]) -> Tile {
    let pairs: Vec<(String, f64)> = STOP_KIND_COLUMNS
        .iter()
        .map(|(_, label)| {
            (
                label.to_string(),
                fsum(
                    rows.iter()
                        .map(|r| r.kinds.get(*label).copied().unwrap_or(0.0)),
                ),
            )
        })
        .filter(|(_, value)| *value > 0.0)
        .collect();
    let total = fsum(pairs.iter().map(|(_, value)| *value));
    let mut ordered = pairs;
    ordered.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let slices = ordered
        .iter()
        .map(|(label, value)| {
            json!({
                "label": label,
                "value": round_half_even(*value),
                "pct": if total > 0.0 { round1(value / total * 100.0) } else { 0.0 },
                "mark": STOP_KIND_TONES.iter().find(|(key, _)| key == label)
                    .map(|(_, tone)| *tone).unwrap_or(""),
            })
        })
        .collect();
    Tile {
        key: "stop_kinds".into(),
        title: "停止の内訳(分類)".into(),
        kind: KIND_DONUT.into(),
        unit: "分".into(),
        slices,
        total: fixed(total, 0),
        tone: TONE_STOP.into(),
        empty: "この期間に停止はありません".into(),
        ..Tile::default()
    }
}

/// 停止内訳CSVの「直の合計」の行だけを足す(**1件ずつも足すと二重に数えます**)
fn stop_totals(stops: &[Row], with_kind: bool) -> Vec<((String, String), (f64, f64))> {
    let mut totals: BTreeMap<(String, String), (f64, f64)> = BTreeMap::new();
    for row in stops {
        let section = row.get("区分").map(String::as_str).unwrap_or("");
        if !section.is_empty() && section != "直の合計" {
            continue;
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
        let kind = if with_kind {
            row.get("分類").cloned().unwrap_or_default()
        } else {
            String::new()
        };
        let found = totals.entry((kind, name)).or_insert((0.0, 0.0));
        found.0 += plate_source::number(row.get("停止時間(分)").map(String::as_str).unwrap_or(""));
        let count = plate_source::number(row.get("回数").map(String::as_str).unwrap_or(""));
        found.1 += if count == 0.0 { 1.0 } else { count };
    }
    let mut out: Vec<((String, String), (f64, f64))> = totals.into_iter().collect();
    out.sort_by(|a, b| {
        b.1 .0
            .partial_cmp(&a.1 .0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// 停止の項目ごとの輪。**手が打てるのは項目まで降りたとき**だけです
pub fn stop_item_tile(stops: &[Row]) -> Tile {
    let mut ordered: Vec<(String, f64)> = stop_totals(stops, false)
        .into_iter()
        .filter(|(_, (value, _))| *value > 0.0)
        .map(|((_, name), (value, _))| (name, value))
        .collect();
    let mut rest = 0.0;
    if ordered.len() > DONUT_LIMIT {
        rest = fsum(ordered[DONUT_LIMIT..].iter().map(|(_, value)| *value));
        ordered.truncate(DONUT_LIMIT);
    }
    let total = fsum(ordered.iter().map(|(_, value)| *value)) + rest;
    let mut slices: Vec<Value> = ordered
        .iter()
        .enumerate()
        .map(|(index, (name, value))| {
            json!({
                "label": name,
                "value": round_half_even(*value),
                "pct": if total > 0.0 { round1(value / total * 100.0) } else { 0.0 },
                "mark": CAT_TONES[index % CAT_TONES.len()],
            })
        })
        .collect();
    if rest > 0.0 {
        slices.push(json!({
            "label": "その他(まとめ)",
            "value": round_half_even(rest),
            "pct": if total > 0.0 { round1(rest / total * 100.0) } else { 0.0 },
            "mark": CAT_REST,
        }));
    }
    Tile {
        key: "stop_items".into(),
        title: "停止の項目ごと".into(),
        kind: KIND_DONUT.into(),
        unit: "分".into(),
        slices,
        total: fixed(total, 0),
        tone: TONE_STOP.into(),
        note: format!("長い順に {DONUT_LIMIT} 項目まで(残りはまとめ)"),
        empty: "停止内訳CSVがありません".into(),
        ..Tile::default()
    }
}

/// 日別の表。**グラフで見当を付けて、数はここで読みます**
pub fn day_table_tile(rows: &[ShiftRow]) -> Tile {
    let table = by_date(rows)
        .into_iter()
        .map(|(day, same)| {
            let mut lines: Vec<String> = same.iter().map(|r| r.line.clone()).collect();
            lines.sort();
            lines.dedup();
            vec![
                day,
                lines.join("／"),
                same.len().to_string(),
                fixed(fsum(same.iter().map(|r| r.sheets)), 0),
                fixed(fsum(same.iter().map(|r| r.weight)), 2),
                fixed(fsum(same.iter().map(|r| r.stop)), 0),
                fixed(day_rate_pct(&same), 1),
            ]
        })
        .collect();
    Tile {
        key: "day_table".into(),
        title: "日別の集計(表)".into(),
        kind: KIND_TABLE.into(),
        columns: [
            "日付",
            "ライン",
            "直の数",
            "枚数",
            "重量(t)",
            "停止(分)",
            "稼働率(%)",
        ]
        .iter()
        .map(|one| one.to_string())
        .collect(),
        rows: table,
        ..Tile::default()
    }
}

/// 停止の項目(表)。輪に出なかった項目も**全部**出します
pub fn stop_table_tile(stops: &[Row]) -> Tile {
    let rows = stop_totals(stops, true)
        .into_iter()
        .map(|((kind, name), (value, count))| vec![kind, name, fixed(value, 0), fixed(count, 0)])
        .collect();
    Tile {
        key: "stop_table".into(),
        title: "停止の項目(表)".into(),
        kind: KIND_TABLE.into(),
        columns: ["分類", "内訳", "停止時間(分)", "回数"]
            .iter()
            .map(|one| one.to_string())
            .collect(),
        rows,
        ..Tile::default()
    }
}

/// まとめたものから、画面に並べるタイルを全部作る。
///
/// 並びがそのまま画面の並びです ── **大きな数字 → 推移 → 内訳 → 表**。
pub fn build(collected: &Collected, note: &str) -> Value {
    let rows = shift_rows(&collected.rows);
    let mut tiles: Vec<Tile> = Vec::new();
    tiles.extend(total_tiles(&rows, note));
    tiles.extend(trend_tiles(&rows, &collected.lines));
    tiles.push(cumulative_tile(&rows));
    tiles.extend(shift_tiles(&rows));
    tiles.push(stop_kind_tile(&rows));
    tiles.push(stop_item_tile(&collected.stops));
    tiles.push(day_table_tile(&rows));
    tiles.push(stop_table_tile(&collected.stops));
    json!({
        "note": note,
        "tiles": tiles.iter().map(Tile::as_json).collect::<Vec<_>>(),
    })
}
