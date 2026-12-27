//! 読んだ数と、シートが持っている合計を**突き合わせる**
//!
//! Python 側(`converter/check.py`)を移したものです。**ここは純粋**で、
//! ファイルもDBも触らず、渡された数を比べるだけです。
//!
//! - シートが持っていない合計は**×にせず**「比べていない」と言います
//! - シートが自分で食い違っているとき(合計式が古い)は、**直計の合計**と
//!   比べ、食い違いを知らせに書きます
//! - 1つも比べられなければ `no_totals`(○にはしません ── 確かめていないので)

use std::collections::{BTreeMap, BTreeSet};

/// 突き合わせの許し(重量は小数第1位まで持っているので、丸めのぶんだけ見る)
pub const COUNT_TOLERANCE: f64 = 0.01;
pub const WEIGHT_TOLERANCE: f64 = 0.05;
pub const MINUTE_TOLERANCE: f64 = 0.01;

/// 数として読む。読めなければ 0
pub fn to_number(text: &str) -> f64 {
    text.trim().parse().unwrap_or(0.0)
}

/// 数を人に見せる形に(Python の `%g` と同じ見た目)
fn g(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    if text == "-0" {
        "0".into()
    } else {
        text
    }
}

/// 突き合わせ1件。**何を比べて、いくつ違ったか**まで持つ
#[derive(Debug, Clone)]
pub struct Line {
    pub what: String,
    /// 明細を足した数
    pub read: f64,
    /// シートが持っている数
    pub sheet: f64,
    pub tolerance: f64,
}

impl Line {
    pub fn ok(&self) -> bool {
        (self.read - self.sheet).abs() <= self.tolerance
    }

    pub fn gap(&self) -> f64 {
        self.read - self.sheet
    }

    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "what": self.what, "read": self.read, "sheet": self.sheet,
            "ok": self.ok(), "gap": self.gap(),
        })
    }

    pub fn text(&self) -> String {
        if self.ok() {
            return format!("{}: {} ○", self.what, g(self.read));
        }
        let gap = self.gap();
        format!(
            "{}: 読んだ数 {} / シート {} (差 {}{}) ×",
            self.what,
            g(self.read),
            g(self.sheet),
            if gap >= 0.0 { "+" } else { "" },
            g(gap)
        )
    }
}

/// 1ファイルぶんの突き合わせ
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub name: String,
    pub lines: Vec<Line>,
    /// シートが合計を持っていなかった(古い形など)。**×とは別**
    pub no_totals: bool,
    /// シートが持っていないので比べられなかった項目。**×ではありません**
    pub skipped: Vec<String>,
    /// シート自身の食い違い(合計式が古い、など)。**読み取りの×ではありません**
    pub notes: Vec<String>,
}

impl Report {
    /// **比べた項目が全部合っていれば ○**(1つも比べられなければ ○ にしません)
    pub fn ok(&self) -> bool {
        if self.no_totals || self.lines.is_empty() {
            return false;
        }
        self.lines.iter().all(Line::ok)
    }

    pub fn bad(&self) -> Vec<&Line> {
        self.lines.iter().filter(|one| !one.ok()).collect()
    }

    fn tail(&self) -> String {
        let mut parts = self.notes.clone();
        if !self.skipped.is_empty() {
            parts.push(format!(
                "シートが持っていないので比べていない項目: {}",
                self.skipped.join(" / ")
            ));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("。{}", parts.join("。"))
        }
    }

    pub fn summary(&self) -> String {
        if self.no_totals {
            return "シートに合計が入っていないので、突き合わせられません".into();
        }
        if self.lines.is_empty() {
            return format!(
                "比べられる合計がシートにありません{}",
                self.tail().trim_start_matches('。')
            );
        }
        if self.ok() {
            return format!("{}項目すべて一致{}", self.lines.len(), self.tail());
        }
        let bad = self.bad();
        format!(
            "{}/{}項目がちがいます ── {}{}",
            bad.len(),
            self.lines.len(),
            bad.iter()
                .take(4)
                .map(|one| one.text())
                .collect::<Vec<_>>()
                .join(" / "),
            self.tail()
        )
    }

    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name,
            "ok": self.ok(),
            "no_totals": self.no_totals,
            "summary": self.summary(),
            "skipped": self.skipped,
            "notes": self.notes,
            "lines": self.lines.iter().map(Line::as_json).collect::<Vec<_>>(),
        })
    }

    /// 1項目ぶん。**シートが持っていなければ比べません**
    fn add(&mut self, what: &str, read: f64, sheet: Option<f64>, tolerance: f64) {
        match sheet {
            None => self.skipped.push(what.to_string()),
            Some(sheet) => self.lines.push(Line {
                what: what.to_string(),
                read,
                sheet,
                tolerance,
            }),
        }
    }

    /// 日計。**シートが直合計と食い違うときは、直計の合計と比べます**
    fn day(
        &mut self,
        what: &str,
        read: f64,
        sheet: Option<f64>,
        direct: Option<f64>,
        tolerance: f64,
    ) {
        let mut sheet = sheet;
        if let (Some(found), Some(direct)) = (sheet, direct) {
            if (direct - found).abs() > tolerance {
                self.notes.push(format!(
                    "シートの{what}({})が直合計の足し算({})と食い違っています\
                     (ブックの合計式が計算し直されていません)。直合計のほうと比べました",
                    g(found),
                    g(direct)
                ));
                sheet = Some(direct);
            }
        }
        self.add(what, read, sheet, tolerance);
    }
}

/// **1つでも欠けていたら `None`。** 足せた分だけ比べると嘘になります
fn sum_or_none(values: &[Option<f64>]) -> Option<f64> {
    if values.is_empty() || values.iter().any(Option::is_none) {
        return None;
    }
    Some(values.iter().flatten().sum())
}

/// 突き合わせを組む
///
/// `read_by_shift`  … 直 → (枚数, 重量)。**明細を足したもの**
/// `sheet_by_shift` … 直 → (枚数, 重量)。**シートの合計欄**(`None` は空欄)
/// `sheet_day`      … (枚数, 重量)。その日の合計(`None` は空欄)
/// `sheet_stops`    … 分類 → 分(`None` は空欄)。3つ足したものと比べる
pub fn build(
    name: &str,
    read_by_shift: &BTreeMap<String, (f64, f64)>,
    read_stops: f64,
    totals: &crate::totals::SheetTotals,
) -> Report {
    let mut report = Report {
        name: name.to_string(),
        ..Report::default()
    };
    let shift_counts: Vec<Option<f64>> = totals.by_shift.values().map(|(c, _)| *c).collect();
    let shift_weights: Vec<Option<f64>> = totals.by_shift.values().map(|(_, w)| *w).collect();
    let stop_values: Vec<Option<f64>> = totals.stops.iter().map(|(_, value)| *value).collect();
    if !shift_counts
        .iter()
        .chain(shift_weights.iter())
        .chain([&totals.day.0, &totals.day.1])
        .chain(stop_values.iter())
        .any(Option::is_some)
    {
        report.no_totals = true;
        return report;
    }

    let shifts: BTreeSet<&String> = read_by_shift.keys().chain(totals.by_shift.keys()).collect();
    for shift in shifts {
        let (read_c, read_w) = read_by_shift.get(shift).copied().unwrap_or((0.0, 0.0));
        let (sheet_c, sheet_w) = totals.by_shift.get(shift).copied().unwrap_or((None, None));
        report.add(&format!("{shift} 枚数"), read_c, sheet_c, COUNT_TOLERANCE);
        report.add(&format!("{shift} 重量"), read_w, sheet_w, WEIGHT_TOLERANCE);
    }

    let read_day_c: f64 = read_by_shift.values().map(|(c, _)| c).sum();
    let read_day_w: f64 = read_by_shift.values().map(|(_, w)| w).sum();
    report.day(
        "日計 枚数",
        read_day_c,
        totals.day.0,
        sum_or_none(&shift_counts),
        COUNT_TOLERANCE,
    );
    report.day(
        "日計 重量",
        read_day_w,
        totals.day.1,
        sum_or_none(&shift_weights),
        WEIGHT_TOLERANCE,
    );
    report.add(
        "停止 合計(分)",
        read_stops,
        sum_or_none(&stop_values),
        MINUTE_TOLERANCE,
    );
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::totals::SheetTotals;

    fn 合計(
        by_shift: &[(&str, Option<f64>, Option<f64>)],
        day: (Option<f64>, Option<f64>),
        stops: &[Option<f64>],
    ) -> SheetTotals {
        SheetTotals {
            by_shift: by_shift
                .iter()
                .map(|(name, c, w)| (name.to_string(), (*c, *w)))
                .collect(),
            day,
            stops: crate::totals::STOP_CELLS
                .iter()
                .zip(stops.iter())
                .map(|((name, _), value)| (name.to_string(), *value))
                .collect(),
        }
    }

    fn 読んだ(pairs: &[(&str, f64, f64)]) -> BTreeMap<String, (f64, f64)> {
        pairs
            .iter()
            .map(|(name, c, w)| (name.to_string(), (*c, *w)))
            .collect()
    }

    #[test]
    fn 合計が無ければ比べない() {
        let found = build(
            "試し.xlsx",
            &読んだ(&[("1直", 30.0, 3000.0)]),
            0.0,
            &合計(&[("1直", None, None)], (None, None), &[None, None, None]),
        );
        assert!(found.no_totals);
        assert!(!found.ok(), "確かめていないので ○ にはしません");
        assert!(found.summary().contains("突き合わせられません"));
    }

    #[test]
    fn 合えば全部一致と言う() {
        let found = build(
            "試し.xlsx",
            &読んだ(&[("1直", 30.0, 3000.0)]),
            50.0,
            &合計(
                &[("1直", Some(30.0), Some(3000.0))],
                (Some(30.0), Some(3000.0)),
                &[Some(30.0), Some(20.0), Some(0.0)],
            ),
        );
        assert!(found.ok(), "{}", found.summary());
        assert!(found.summary().contains("すべて一致"));
    }

    #[test]
    fn 違えばどこがいくつ違うか言う() {
        let found = build(
            "試し.xlsx",
            &読んだ(&[("1直", 31.0, 3000.0)]),
            50.0,
            &合計(
                &[("1直", Some(30.0), Some(3000.0))],
                (Some(30.0), Some(3000.0)),
                &[Some(30.0), Some(20.0), Some(0.0)],
            ),
        );
        assert!(!found.ok());
        let text = found.summary();
        assert!(text.contains("1直 枚数"), "{text}");
        assert!(text.contains("差 +1"), "{text}");
    }

    #[test]
    fn 持っていない項目は比べていないと言う() {
        let found = build(
            "試し.xlsx",
            &読んだ(&[("1直", 30.0, 3000.0)]),
            50.0,
            &合計(
                &[("1直", Some(30.0), None)],
                (Some(30.0), None),
                &[Some(30.0), Some(20.0), Some(0.0)],
            ),
        );
        assert!(found.ok(), "{}", found.summary());
        assert!(
            found.summary().contains("比べていない項目"),
            "{}",
            found.summary()
        );
        assert!(found.skipped.iter().any(|one| one == "1直 重量"));
    }

    #[test]
    fn シートが自分で食い違えば直計と比べる() {
        // 直合計 30 なのに日計が 28(合計式が古い)
        let found = build(
            "試し.xlsx",
            &読んだ(&[("1直", 30.0, 3000.0)]),
            0.0,
            &合計(
                &[("1直", Some(30.0), Some(3000.0))],
                (Some(28.0), Some(3000.0)),
                &[Some(0.0), Some(0.0), Some(0.0)],
            ),
        );
        assert!(found.ok(), "{}", found.summary());
        assert!(
            found.notes[0].contains("計算し直されていません"),
            "{:?}",
            found.notes
        );
    }
}
