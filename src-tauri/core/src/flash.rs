//! ライン速報 ── 日報管理ツールが書いた「いまの枚数」を読んで出す
//!
//! Python 側(`converter/flash_report.py`)をそのまま移したものです。
//! **読むだけ**で、書くのはあちら(日報管理ツール)です。
//!
//! ```text
//! <置き場所>\L-1.json   …ラインごとに1つ、上書き
//! ```
//!
//! 守っている決まりは3つ、どれも向こうと同じです。
//!
//! - **古さを必ず出す** ── 止まっていても速報は同じ顔をしているので、
//!   何分前に書かれたかを添え、90分動いていなければ印を付けます
//! - **読めなくても困らせない** ── 壊れた1つを飛ばして残りを出します
//! - **0 と「無い」は違う** ── 無い欄は無いまま(`null`)持ちます

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// 1回に読むファイルの数の上限(別のものが溜まっていても止まらないように)
pub const MAX_FILES: usize = 60;

/// これだけ経っていたら「止まっているかもしれない」印(分)
pub const STALE_MINUTES: i64 = 90;

/// 数字の欄(無いときは `None` のまま ── 0 と「無い」は違います)
const NUMBERS: [&str; 4] = ["shift_count", "day_total", "target", "diff"];

#[derive(Debug, Default, Clone)]
pub struct Flash {
    pub line: String,
    pub date: String,
    pub date_label: String,
    pub shift: String,
    pub shift_count: Option<f64>,
    pub shifts: Vec<(String, f64)>,
    pub day_total: Option<f64>,
    pub target: Option<f64>,
    pub diff: Option<f64>,
    pub updated_at: String,
    pub age_minutes: Option<i64>,
    pub stale: bool,
    pub file: String,
}

impl Flash {
    pub fn as_json(&self) -> Value {
        let mut shifts = Map::new();
        for (name, value) in &self.shifts {
            shifts.insert(name.clone(), json!(value));
        }
        json!({
            "line": self.line,
            "date": self.date,
            "date_label": self.date_label,
            "shift": self.shift,
            "shift_count": self.shift_count,
            "shifts": Value::Object(shifts),
            "day_total": self.day_total,
            "target": self.target,
            "diff": self.diff,
            "updated_at": self.updated_at,
            "age_minutes": self.age_minutes,
            "stale": self.stale,
            "age_text": age_text(self.age_minutes),
            "file": self.file,
        })
    }
}

/// 「3分前」「2時間10分前」。**数字だけ出さない**ための言葉。
pub fn age_text(minutes: Option<i64>) -> String {
    let Some(minutes) = minutes else {
        return String::new();
    };
    if minutes < 1 {
        return "たった今".into();
    }
    if minutes < 60 {
        return format!("{minutes}分前");
    }
    let (hours, rest) = (minutes / 60, minutes % 60);
    if hours < 24 {
        return if rest > 0 {
            format!("{hours}時間{rest}分前")
        } else {
            format!("{hours}時間前")
        };
    }
    format!("{}日前", hours / 24)
}

/// 数にする。**無い・空は `None`**(0 と区別します)。小数1桁に丸めます。
fn number(value: Option<&Value>) -> Option<f64> {
    let found = match value? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) if !s.is_empty() => s.trim().parse::<f64>().ok()?,
        Value::Bool(b) => {
            // Python の float(True) は 1.0。形が違うものは拾いません
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => return None,
    };
    Some((found * 10.0).round() / 10.0)
}

/// 書かれてから何分経ったか。読めない時計は `None`。
fn minutes_since(text: &str, now: &jiff::Zoned) -> Option<i64> {
    let when = if let Ok(stamp) = text.parse::<jiff::Timestamp>() {
        stamp.to_zoned(now.time_zone().clone())
    } else if let Ok(civil) = text.parse::<jiff::civil::DateTime>() {
        civil.to_zoned(now.time_zone().clone()).ok()?
    } else if let Ok(date) = text.parse::<jiff::civil::Date>() {
        date.to_zoned(now.time_zone().clone()).ok()?
    } else {
        return None;
    };
    let gap = now.timestamp().as_second() - when.timestamp().as_second();
    Some((gap / 60).max(0))
}

/// 1つ読む。読めない・形が違うものは `None`(**捨てて続けます**)。
pub fn read_one(path: &Path, now: &jiff::Zoned) -> Option<Flash> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(reason) => {
            crate::log::info(format!(
                "ライン速報を読めませんでした: {} ({reason})",
                path.display()
            ));
            return None;
        }
    };
    // BOM 付き(utf-8-sig)でも読みます
    let raw: Value = match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(raw) => raw,
        Err(reason) => {
            crate::log::info(format!(
                "ライン速報を読めませんでした: {} ({reason})",
                path.display()
            ));
            return None;
        }
    };
    let raw = raw.as_object()?;

    let text_of = |key: &str| -> String {
        match raw.get(key) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        }
    };
    let mut shifts = Vec::new();
    if let Some(Value::Object(found)) = raw.get("shifts") {
        for (name, value) in found {
            if let Some(number) = number(Some(value)) {
                shifts.push((name.clone(), number));
            }
        }
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let line = {
        let found = text_of("line");
        if found.is_empty() {
            stem
        } else {
            found
        }
    };
    let date = text_of("date");
    let date_label = {
        let found = text_of("date_label");
        if found.is_empty() {
            date.clone()
        } else {
            found
        }
    };
    let mut one = Flash {
        line,
        date,
        date_label,
        shift: text_of("shift"),
        shifts,
        updated_at: text_of("updated_at"),
        file: path.display().to_string(),
        ..Flash::default()
    };
    for name in NUMBERS {
        let found = number(raw.get(name));
        match name {
            "shift_count" => one.shift_count = found,
            "day_total" => one.day_total = found,
            "target" => one.target = found,
            _ => one.diff = found,
        }
    }
    // 目標との差は、あちらが書いていなければこちらで出します
    // (**目標が 0 のときは出しません** ── Python 側と同じ)
    if one.diff.is_none() {
        if let (Some(target), Some(total)) = (one.target, one.day_total) {
            if target != 0.0 {
                one.diff = Some(((total - target) * 10.0).round() / 10.0);
            }
        }
    }
    one.age_minutes = minutes_since(&one.updated_at, now);
    one.stale = one.age_minutes.is_some_and(|m| m >= STALE_MINUTES);
    Some(one)
}

/// 置き場所にあるぶん全部。`(ライン順の速報, 困っていること)`。
pub fn read(base: &Path, now: &jiff::Zoned) -> (Vec<Flash>, String) {
    if !base.is_dir() {
        return (
            Vec::new(),
            format!("ライン速報の置き場所が見つかりません: {}", base.display()),
        );
    }
    let mut files: Vec<PathBuf> = match std::fs::read_dir(base) {
        Ok(found) => found
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .map(|e| e.to_string_lossy().to_lowercase() == "json")
                        .unwrap_or(false)
            })
            .collect(),
        Err(reason) => {
            return (
                Vec::new(),
                format!("ライン速報の置き場所を読めません({reason})"),
            )
        }
    };
    if files.is_empty() {
        return (
            Vec::new(),
            "ライン速報がまだありません ── 日報管理ツール側の\
             「ライン速報の置き場所」を同じところに合わせてください"
                .into(),
        );
    }
    files.sort();
    let mut out: Vec<Flash> = files
        .iter()
        .take(MAX_FILES)
        .filter_map(|path| read_one(path, now))
        .collect();
    out.sort_by(|a, b| a.line.cmp(&b.line));
    if out.is_empty() {
        return (
            Vec::new(),
            "ライン速報を読めませんでした(形が違うようです)".into(),
        );
    }
    (out, String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_flash_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn いま() -> jiff::Zoned {
        "2026-11-26T17:00:00[Asia/Tokyo]".parse().unwrap()
    }

    fn 置く(dir: &Path, name: &str, body: &str) {
        std::fs::write(dir.join(name), body).unwrap();
    }

    #[test]
    fn 古さは言葉にする() {
        assert_eq!(age_text(None), "");
        assert_eq!(age_text(Some(0)), "たった今");
        assert_eq!(age_text(Some(3)), "3分前");
        assert_eq!(age_text(Some(60)), "1時間前");
        assert_eq!(age_text(Some(130)), "2時間10分前");
        assert_eq!(age_text(Some(60 * 24 + 5)), "1日前");
    }

    #[test]
    fn ゼロと無いは違う() {
        let dir = 置き場所("zero");
        置く(
            &dir,
            "L-1.json",
            r#"{"line": "L-1", "shift_count": 0, "day_total": null,
            "updated_at": "2026-11-26T16:55:00"}"#,
        );
        let one = read_one(&dir.join("L-1.json"), &いま()).unwrap();
        assert_eq!(one.shift_count, Some(0.0), "0 は 0 のまま");
        assert_eq!(one.day_total, None, "無いものは無いまま");
        assert_eq!(one.age_minutes, Some(5));
        assert!(!one.stale);
    }

    #[test]
    fn 目標との差は無ければこちらで出す() {
        let dir = 置き場所("diff");
        置く(
            &dir,
            "L-1.json",
            r#"{"line": "L-1", "day_total": 260, "target": 140}"#,
        );
        assert_eq!(
            read_one(&dir.join("L-1.json"), &いま()).unwrap().diff,
            Some(120.0)
        );
        // **目標が 0 のときは出しません**(Python 側と同じ)
        置く(
            &dir,
            "L-2.json",
            r#"{"line": "L-2", "day_total": 260, "target": 0}"#,
        );
        assert_eq!(read_one(&dir.join("L-2.json"), &いま()).unwrap().diff, None);
        // あちらが書いていれば、そちらを使います
        置く(
            &dir,
            "L-3.json",
            r#"{"line": "L-3", "day_total": 260, "target": 140, "diff": 7}"#,
        );
        assert_eq!(
            read_one(&dir.join("L-3.json"), &いま()).unwrap().diff,
            Some(7.0)
        );
    }

    #[test]
    fn 止まっていれば印を付ける() {
        let dir = 置き場所("stale");
        置く(
            &dir,
            "L-1.json",
            r#"{"line": "L-1", "updated_at": "2026-11-26T15:00:00"}"#,
        );
        let one = read_one(&dir.join("L-1.json"), &いま()).unwrap();
        assert_eq!(one.age_minutes, Some(120));
        assert!(one.stale, "90分を超えたら印");
    }

    #[test]
    fn 壊れた1つは飛ばして残りを出す() {
        let dir = 置き場所("broken");
        置く(&dir, "L-1.json", r#"{"line": "L-1"}"#);
        置く(&dir, "L-2.json", "{ こわれて");
        置く(&dir, "L-3.json", "[1, 2, 3]");
        置く(&dir, "めも.txt", "json ではありません");
        let (found, problem) = read(&dir, &いま());
        assert_eq!(problem, "");
        assert_eq!(found.len(), 1, "読めたものだけ出します");
        assert_eq!(found[0].line, "L-1");
    }

    #[test]
    fn 置き場所が無いときは困りごとを返す() {
        let (found, problem) = read(Path::new("/そんなフォルダはありません"), &いま());
        assert!(found.is_empty());
        assert!(problem.contains("見つかりません"), "{problem}");

        let dir = 置き場所("empty");
        let (_, problem) = read(&dir, &いま());
        assert!(problem.contains("まだありません"), "{problem}");

        置く(&dir, "L-1.json", "{ こわれて");
        let (_, problem) = read(&dir, &いま());
        assert!(problem.contains("形が違う"), "{problem}");
    }

    #[test]
    fn ライン順に並べる() {
        let dir = 置き場所("order");
        for name in ["L-3", "L-1", "L-2"] {
            置く(
                &dir,
                &format!("{name}.json"),
                &format!(r#"{{"line": "{name}"}}"#),
            );
        }
        let (found, _) = read(&dir, &いま());
        assert_eq!(
            found
                .iter()
                .map(|one| one.line.as_str())
                .collect::<Vec<_>>(),
            ["L-1", "L-2", "L-3"]
        );
    }

    #[test]
    fn 名前が無ければファイル名をラインにする() {
        let dir = 置き場所("stem");
        置く(&dir, "L-9.json", r#"{"day_total": 10}"#);
        assert_eq!(
            read_one(&dir.join("L-9.json"), &いま()).unwrap().line,
            "L-9"
        );
    }

    #[test]
    fn 多すぎても止まらない() {
        let dir = 置き場所("many");
        for i in 0..(MAX_FILES + 10) {
            置く(&dir, &format!("L-{i:03}.json"), r#"{"day_total": 1}"#);
        }
        let (found, _) = read(&dir, &いま());
        assert_eq!(found.len(), MAX_FILES, "上限まで");
    }
}
