//! シートが持っている合計欄を拾う(検算の相手)
//!
//! Python 側(`converter/totals.py`)を移したものです。
//!
//! **値が「空欄」か「0」かを分けて持ちます** ── 空欄を0として比べると、
//! 読み取りが合っているのに「ずれている」と言ってしまいます。
//!
//! 直の切れ目は共通部品の `SHIFT_BANDS` をそのまま使います(こちらで書き
//! 写すと、片方だけ直したときにずれます)。

use std::collections::BTreeMap;

use nippou_core::sheet::SHIFT_BANDS;

/// 停止の3分類。`read_totals` と同じ欄・同じ呼び名
pub const STOP_CELLS: [(&str, &str); 3] = [
    ("管理ロス停止", "T"),
    ("突発停止", "V"),
    ("ハンドリング停止", "X"),
];

/// 日計が載っている行(枚数・重量)
const DAY_ROW: u32 = 3;
const DAY_COUNT: &str = "AA";
const DAY_WEIGHT: &str = "AB";

/// 停止の合計が載っている行
const STOP_ROW: u32 = 4;

/// 停止の「振り分け後」── 内訳名と時間の対(作業停止内訳-1/2/3)
///
/// シートは停止を2か所に持っています。**AJ列から右は「振り分け前」**で、
/// 記号のまま先に書き込む欄です。左の S〜X がそれを停止名に振り分けたもので、
/// **シート自身の合計(T4/V4/X4)もこちら側**を数えています。
const STOP_PAIRS: [(&str, &str); 3] = [("S", "T"), ("U", "V"), ("W", "X")];

/// 明細の範囲(見出しの下から、3直の終わりまで)
const FIRST_ROW: u32 = 8;
const LAST_ROW: u32 = 151;

/// シートが持っている合計。**値が `None` なら「持っていない」**
#[derive(Debug, Clone, Default)]
pub struct SheetTotals {
    pub by_shift: BTreeMap<String, (Option<f64>, Option<f64>)>,
    pub day: (Option<f64>, Option<f64>),
    pub stops: Vec<(String, Option<f64>)>,
}

impl SheetTotals {
    /// 1つも持っていない(古い形のブックなど)
    pub fn nothing(&self) -> bool {
        !self
            .by_shift
            .values()
            .flat_map(|(count, weight)| [count, weight])
            .chain([&self.day.0, &self.day.1])
            .chain(self.stops.iter().map(|(_, value)| value))
            .any(|value| value.is_some())
    }
}

/// 数として読む。**空欄や数でないものは `None`**(0ではありません)
pub fn number_or_none(text: &str) -> Option<f64> {
    let stripped = text.trim();
    if stripped.is_empty() {
        return None;
    }
    stripped.parse().ok()
}

type Rows<'a> = BTreeMap<u32, BTreeMap<&'a str, &'a str>>;

fn cell<'a>(rows: &'a Rows<'a>, row: u32, column: &str) -> &'a str {
    rows.get(&row)
        .and_then(|values| values.get(column))
        .copied()
        .unwrap_or("")
}

/// **振り分け後**の停止時間の合計(分)。シートの T4/V4/X4 と比べる相手
pub fn stop_minutes(rows: &Rows<'_>) -> f64 {
    let mut found = 0.0;
    for number in FIRST_ROW..=LAST_ROW {
        for (_name, minutes) in STOP_PAIRS {
            if let Some(value) = number_or_none(cell(rows, number, minutes)) {
                found += value;
            }
        }
    }
    found
}

/// 合計欄を拾う。**シートの中身は変えません**
pub fn read(rows: &Rows<'_>) -> SheetTotals {
    SheetTotals {
        by_shift: SHIFT_BANDS
            .iter()
            .map(|(shift, _start, _end, total)| {
                (
                    shift.to_string(),
                    (
                        number_or_none(cell(rows, *total, DAY_COUNT)),
                        number_or_none(cell(rows, *total, DAY_WEIGHT)),
                    ),
                )
            })
            .collect(),
        day: (
            number_or_none(cell(rows, DAY_ROW, DAY_COUNT)),
            number_or_none(cell(rows, DAY_ROW, DAY_WEIGHT)),
        ),
        stops: STOP_CELLS
            .iter()
            .map(|(name, column)| {
                (
                    name.to_string(),
                    number_or_none(cell(rows, STOP_ROW, column)),
                )
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 表<'a>(cells: &[(u32, &'a str, &'a str)]) -> Rows<'a> {
        let mut rows: Rows<'a> = BTreeMap::new();
        for (number, column, value) in cells {
            rows.entry(*number).or_default().insert(column, value);
        }
        rows
    }

    #[test]
    fn 空欄と0を分ける() {
        assert_eq!(number_or_none(""), None);
        assert_eq!(number_or_none("  "), None);
        assert_eq!(number_or_none("#VALUE!"), None, "比べられない字も None");
        assert_eq!(number_or_none("0"), Some(0.0));
        assert_eq!(number_or_none("2.5"), Some(2.5));
    }

    #[test]
    fn 合計欄を拾う() {
        // 直の合計行は SHIFT_BANDS の4つめ(1直=55・2直=103・3直=151)
        let rows = 表(&[
            (3, "AA", "30"),
            (3, "AB", "3000"),
            (4, "T", "30"),
            (4, "V", "20"),
            (4, "X", ""),
            (55, "AA", "30"),
            (55, "AB", "3000"),
        ]);
        let found = read(&rows);
        assert!(!found.nothing());
        assert_eq!(found.day, (Some(30.0), Some(3000.0)));
        assert_eq!(found.by_shift["1直"], (Some(30.0), Some(3000.0)));
        assert_eq!(found.by_shift["2直"], (None, None), "空欄は持っていない");
        assert_eq!(found.stops[0], ("管理ロス停止".to_string(), Some(30.0)));
        assert_eq!(found.stops[2].1, None);
    }

    #[test]
    fn 何も無ければ持っていないと言う() {
        assert!(read(&表(&[(8, "D", "X7100")])).nothing());
    }

    #[test]
    fn 振り分け後の停止を足す() {
        let rows = 表(&[
            (8, "T", "30"),
            (9, "V", "20"),
            (10, "X", "10"),
            (200, "T", "99"),
        ]);
        assert_eq!(stop_minutes(&rows), 60.0, "明細の範囲だけ(200行目は外)");
    }
}
