//! 作業日(E1)の書き方を、読める形にそろえる
//!
//! Python 側(`converter/workday.py`)を移したものです。**共通部品へ渡す前に、
//! このツールが自分で直します** ── 日報が読めるのは `2026年8月23日` の形だけ
//! ですが、古いブックには別の書き方が入っています。
//!
//! ```text
//! 2025/7/15      スラッシュ
//! 2025-07-15     ハイフン
//! 45853          Excel が日付として持っている数
//! ```
//!
//! どれも**同じ日付**なので、読める形に直してから渡します ──「書いてあるのに
//! 読めません」で止めるより、同じ日付として読むほうが利用者の見ているものに
//! 合います。**日付そのものは変えません。** 直したことは画面とログに出します。

use nippou_core::xlsx::Sheet;

/// 数として読むのは、この範囲だけ(枚数や時間を日付と取り違えないため)
const SERIAL_MIN: i64 = 20000; // 1954-10-03
const SERIAL_MAX: i64 = 80000; // 2119-01-29

/// すでに読める形か(`2026年8月23日` を含む)
fn already(text: &str) -> bool {
    business_parts(text).is_some()
}

/// `…(数)年(数)月(数)日…` を探して、年・月・日を返す
fn business_parts(text: &str) -> Option<(i64, i64, i64)> {
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        if !chars[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let number = |from: usize| -> (i64, usize) {
            let mut to = from;
            while to < chars.len() && chars[to].is_ascii_digit() {
                to += 1;
            }
            let text: String = chars[from..to].iter().collect();
            (text.parse().unwrap_or(0), to)
        };
        let (year, next) = number(at);
        if chars.get(next) != Some(&'年') {
            at = next.max(at + 1);
            continue;
        }
        let (month, next) = number(next + 1);
        if chars.get(next) != Some(&'月') {
            at = next.max(at + 1);
            continue;
        }
        let (day, next) = number(next + 1);
        if chars.get(next) != Some(&'日') {
            at = next.max(at + 1);
            continue;
        }
        return Some((year, month, day));
    }
    None
}

fn format(year: i64, month: i64, day: i64) -> String {
    let ok = jiff::civil::Date::new(year as i16, month as i8, day as i8).is_ok();
    if ok {
        format!("{year}年{month}月{day}日")
    } else {
        String::new() // 2025年13月40日 のような値
    }
}

/// 読める形(`2025年7月15日`)にして返す。直せなければ空
pub fn to_business_date(text: &str) -> String {
    let value = text.trim();
    if value.is_empty() {
        return String::new();
    }
    if already(value) {
        return value.to_string(); // すでに読める
    }
    // スラッシュ・ハイフン・ピリオド区切り
    let parts: Vec<&str> = value.split(['-', '/', '.']).collect();
    if parts.len() == 3 {
        let digits = |text: &str, want: usize| -> Option<i64> {
            let text = text.trim();
            if text.is_empty() || text.len() > want || !text.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            text.parse().ok()
        };
        if let (Some(year), Some(month), Some(day)) = (
            digits(parts[0], 4).filter(|_| parts[0].trim().len() == 4),
            digits(parts[1], 2),
            digits(parts[2], 2),
        ) {
            return format(year, month, day);
        }
    }
    // 8桁(20250715)
    if value.len() == 8 && value.bytes().all(|b| b.is_ascii_digit()) {
        let year: i64 = value[0..4].parse().unwrap_or(0);
        let month: i64 = value[4..6].parse().unwrap_or(0);
        let day: i64 = value[6..8].parse().unwrap_or(0);
        return format(year, month, day);
    }
    // Excel が日付を数で持つとき(**1900年の閏日の分で2日ずらす**)
    let Ok(number) = value.parse::<f64>() else {
        return String::new();
    };
    if number.fract() == 0.0 && (SERIAL_MIN..=SERIAL_MAX).contains(&(number as i64)) {
        let epoch = jiff::civil::Date::new(1899, 12, 30).expect("起点");
        if let Ok(moment) = epoch.checked_add(jiff::Span::new().days(number as i64)) {
            return format(
                moment.year() as i64,
                moment.month() as i64,
                moment.day() as i64,
            );
        }
    }
    String::new()
}

/// シート名の頭(`2025年7月15日_機側`)から。読めなければ空
pub fn from_sheet_name(sheet_name: &str) -> String {
    to_business_date(sheet_name.split('_').next().unwrap_or(""))
}

/// 作業日(E1)を読める形に直したシートを返す。
///
/// 戻りは (シート, 直した言葉)。直していなければ2つめは空です ──
/// **黙って直さない**で、画面とログに「こう読みました」と出すため。
pub fn fix_sheet(sheet: &Sheet) -> (Sheet, String) {
    let written = sheet.cell("E1").trim().to_string();
    if already(&written) {
        return (sheet.clone(), String::new());
    }
    let from_cell = to_business_date(&written);
    let fixed = if from_cell.is_empty() {
        from_sheet_name(&sheet.name)
    } else {
        from_cell.clone()
    };
    if fixed.is_empty() {
        return (sheet.clone(), String::new());
    }
    let mut found = sheet.clone();
    found.cells.insert("E1".into(), fixed.clone());
    let source = if from_cell.is_empty() {
        "シート名"
    } else {
        "作業日(E1)"
    };
    let note = format!(
        "作業日を {} → {fixed} として読みました({source})",
        if written.is_empty() {
            "(空)"
        } else {
            &written
        }
    );
    (found, note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 読める形はそのまま() {
        assert_eq!(to_business_date("2026年8月23日"), "2026年8月23日");
        assert_eq!(to_business_date(" 2026年8月23日 "), "2026年8月23日");
    }

    #[test]
    fn 区切りのある書き方を直す() {
        for text in ["2025/7/15", "2025-07-15", "2025.7.15"] {
            assert_eq!(to_business_date(text), "2025年7月15日", "{text}");
        }
        assert_eq!(to_business_date("20250715"), "2025年7月15日");
    }

    #[test]
    fn excelの数も直す() {
        // 45853 = 2025-07-15(1900年の閏日のぶん2日ずれる決まり)
        assert_eq!(to_business_date("45853"), "2025年7月15日");
        assert_eq!(
            to_business_date("40"),
            "",
            "枚数のような小さい数は日付にしません"
        );
        assert_eq!(to_business_date("100000"), "", "大きすぎる数も");
    }

    #[test]
    fn 直せないものは空() {
        for text in ["", "きのう", "2025/13/40"] {
            assert_eq!(to_business_date(text), "", "{text}");
        }
        // **すでに「年月日」の形なら触りません**(日付として妙でも、
        // 直すのはこちらの仕事ではありません ── 断るのは日報側)
        assert_eq!(to_business_date("2025年13月40日"), "2025年13月40日");
    }

    #[test]
    fn シートのe1を直して言葉を添える() {
        let sheet = Sheet {
            name: "2025年7月15日_機側".into(),
            cells: [("E1".to_string(), "2025/7/15".to_string())]
                .into_iter()
                .collect(),
        };
        let (fixed, note) = fix_sheet(&sheet);
        assert_eq!(fixed.cell("E1"), "2025年7月15日");
        assert!(note.contains("作業日(E1)"), "{note}");

        // E1 が読めないときだけシート名を使います
        let odd = Sheet {
            name: "2025年7月15日_機側".into(),
            cells: [("E1".to_string(), "きのう".to_string())]
                .into_iter()
                .collect(),
        };
        let (fixed, note) = fix_sheet(&odd);
        assert_eq!(fixed.cell("E1"), "2025年7月15日");
        assert!(note.contains("シート名"), "{note}");

        // すでに読める形なら触りません
        let good = Sheet {
            name: "x".into(),
            cells: [("E1".to_string(), "2026年8月23日".to_string())]
                .into_iter()
                .collect(),
        };
        let (same, note) = fix_sheet(&good);
        assert_eq!(same.cell("E1"), "2026年8月23日");
        assert_eq!(note, "");
    }
}
