//! xlsx のセルを読む ── **ふりがな(rPh)は値に混ぜません**
//!
//! Python 側(`converter/cells.py` と `converter/books.py`)を移したものです。
//!
//! 【なぜ自前で読むのか】
//! 2025年のブックを機側データ集計に入れても1枚も拾われませんでした。`A1` が
//!
//! ```text
//! <si><t>集計</t><rPh sb="0" eb="2"><t>シュウケイ</t></rPh></si>
//! ```
//!
//! という形で、`<si>` の中の `<t>` を**全部**つなぐと `集計シュウケイ` に
//! なります。Excel の `Range("A1").Value` はふりがなを返しません ──
//! **VBA が見ている値はあくまで「集計」**です。既成のクレートがここを
//! どう扱うかは保証されないので、読み方は自分で持ちます。

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use crate::html::{self, Event};

/// 読めなかった(xlsx の形をしていない)
#[derive(Debug, Clone)]
pub struct NotXlsx(pub String);

impl std::fmt::Display for NotXlsx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// シート1枚。`cells` は `{"A1": "値"}`
#[derive(Debug, Clone, Default)]
pub struct Sheet {
    pub name: String,
    pub cells: BTreeMap<String, String>,
}

impl Sheet {
    pub fn cell(&self, reference: &str) -> &str {
        self.cells.get(reference).map(String::as_str).unwrap_or("")
    }

    /// セルの一覧を行ごとに畳む。`{12: {"D": "…"}}`
    pub fn rows(&self) -> BTreeMap<u32, BTreeMap<String, String>> {
        let mut rows: BTreeMap<u32, BTreeMap<String, String>> = BTreeMap::new();
        for (reference, text) in &self.cells {
            if let Some((column, number)) = split_ref(reference) {
                rows.entry(number).or_default().insert(column, text.clone());
            }
        }
        rows
    }
}

/// `D12` → `("D", 12)`。読めなければ `None`
pub fn split_ref(reference: &str) -> Option<(String, u32)> {
    let column: String = reference
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    let number: String = reference.chars().skip(column.len()).collect();
    if column.is_empty() || number.is_empty() {
        return None;
    }
    Some((column.to_uppercase(), number.parse().ok()?))
}

/// XML の走り読み(`crate::html`)を使って、札の中の字を集めます。
///
/// `rPh`(ふりがな)の下は読みません。`<r>`(書式で切れた断片)は中に `<t>` が
/// あるので、そのままたどれば拾えます。
fn texts_of(events: &[Event], from: usize) -> (String, usize) {
    let mut out = String::new();
    let mut depth: usize = 0;
    let mut ruby: usize = 0;
    let mut in_text = false;
    let mut at = from;
    while at < events.len() {
        match &events[at] {
            Event::Start { name, .. } => {
                if name == "rph" {
                    ruby += 1;
                } else if name == "t" && ruby == 0 {
                    in_text = true;
                }
                depth += 1;
            }
            Event::End { name } => {
                if depth == 0 {
                    return (out, at); // 囲みの終わり(`</si>` `</is>`)
                }
                depth -= 1;
                if name == "rph" {
                    ruby = ruby.saturating_sub(1);
                } else if name == "t" {
                    in_text = false;
                }
            }
            Event::Text(text) => {
                if in_text && ruby == 0 {
                    out.push_str(text);
                }
            }
        }
        at += 1;
    }
    (out, at)
}

/// 文字列の置き場(`xl/sharedStrings.xml`)。**無いブックもあります**
fn shared_strings(xml: &str) -> Vec<String> {
    let events = html::scan(xml);
    let mut out = Vec::new();
    let mut at = 0;
    while at < events.len() {
        if let Event::Start { name, .. } = &events[at] {
            if name == "si" {
                let (text, end) = texts_of(&events, at + 1);
                out.push(text);
                at = end;
            }
        }
        at += 1;
    }
    out
}

/// シート1枚の `{"A1": "値"}`。**中身のあるセルだけ**
fn cells_of(xml: &str, strings: &[String]) -> BTreeMap<String, String> {
    let events = html::scan(xml);
    let mut found = BTreeMap::new();
    let mut at = 0;
    while at < events.len() {
        let Event::Start { name, attrs } = &events[at] else {
            at += 1;
            continue;
        };
        if name != "c" {
            at += 1;
            continue;
        }
        let get = |key: &str| {
            attrs
                .iter()
                .find(|(one, _)| one == key)
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
        };
        let reference = get("r");
        let kind = get("t");
        // セルの中(`<v>` か `<is>`)を読みます
        let mut text = String::new();
        let mut inside = at + 1;
        while inside < events.len() {
            match &events[inside] {
                Event::End { name } if name == "c" => break,
                Event::Start { name, .. } if name == "is" => {
                    let (found_text, end) = texts_of(&events, inside + 1);
                    text = found_text;
                    inside = end;
                }
                Event::Start { name, .. } if name == "v" => {
                    if let Some(Event::Text(value)) = events.get(inside + 1) {
                        text = value.clone();
                    }
                    inside += 1;
                }
                _ => {}
            }
            inside += 1;
        }
        let value = match kind.as_str() {
            // 共有文字列の番号
            "s" => text
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|at| strings.get(at).cloned())
                .unwrap_or_default(),
            // #REF! などのエラー値
            "e" => String::new(),
            _ => text,
        };
        if !reference.is_empty() && !value.trim().is_empty() {
            found.insert(reference, value.trim().to_string());
        }
        at = inside;
    }
    found
}

fn read_in(book: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let mut file = book.by_name(name).ok()?;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw).ok()?;
    Some(String::from_utf8_lossy(&raw).to_string())
}

/// ブックの中の全シートを、**ブックに並んでいる順**で返す。
///
/// 並び順を変えません ── VBA の `For Each ws In wb.Worksheets` と同じ順で
/// 拾わないと、同じ行が違う順番で積まれます(転記は順番で結果が変わる)。
pub fn read_sheets(path: &Path) -> Result<Vec<Sheet>, NotXlsx> {
    let file =
        std::fs::File::open(path).map_err(|reason| NotXlsx(format!("開けません({reason})")))?;
    let mut book = zip::ZipArchive::new(file)
        .map_err(|_| NotXlsx("xlsx ではありません(ZIPとして開けません)".into()))?;

    let strings = read_in(&mut book, "xl/sharedStrings.xml")
        .map(|xml| shared_strings(&xml))
        .unwrap_or_default();

    let workbook = read_in(&mut book, "xl/workbook.xml")
        .ok_or_else(|| NotXlsx("xlsx の中身が足りません('xl/workbook.xml')".into()))?;
    let rels = read_in(&mut book, "xl/_rels/workbook.xml.rels")
        .ok_or_else(|| NotXlsx("xlsx の中身が足りません('xl/_rels/workbook.xml.rels')".into()))?;

    // 関係ファイルから道を辿ります(`sheet1.xml` と決め打ちにしません ──
    // 並べ替えたブックでは番号と並び順が合いません)
    let mut targets: BTreeMap<String, String> = BTreeMap::new();
    for event in html::scan(&rels) {
        if let Event::Start { name, attrs } = event {
            if name == "relationship" {
                let get = |key: &str| {
                    attrs
                        .iter()
                        .find(|(one, _)| one == key)
                        .map(|(_, value)| value.clone())
                        .unwrap_or_default()
                };
                targets.insert(get("id"), get("target"));
            }
        }
    }
    let inside: Vec<String> = (0..book.len())
        .filter_map(|at| {
            let one = book.by_index(at).ok()?;
            one.name().ok().map(|name| name.to_string())
        })
        .collect();

    let mut found: Vec<(String, String)> = Vec::new();
    for event in html::scan(&workbook) {
        if let Event::Start { name, attrs } = event {
            if name != "sheet" {
                continue;
            }
            let get = |key: &str| {
                attrs
                    .iter()
                    .find(|(one, _)| one == key)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default()
            };
            let target = targets.get(&get("r:id")).cloned().unwrap_or_default();
            if target.is_empty() {
                continue;
            }
            let path = if target.starts_with("xl/") {
                target
            } else {
                format!("xl/{}", target.trim_start_matches('/'))
            };
            if inside.contains(&path) {
                found.push((get("name"), path));
            }
        }
    }
    if found.is_empty() {
        return Err(NotXlsx("シートが1枚もありません".into()));
    }
    let mut sheets = Vec::new();
    for (name, path) in found {
        let xml = read_in(&mut book, &path).unwrap_or_default();
        sheets.push(Sheet {
            name,
            cells: cells_of(&xml, &strings),
        });
    }
    Ok(sheets)
}

/// 先頭のシート1枚
pub fn first_sheet(path: &Path) -> Result<Sheet, NotXlsx> {
    let mut sheets = read_sheets(path)?;
    if sheets.is_empty() {
        return Err(NotXlsx("シートが1枚もありません".into()));
    }
    Ok(sheets.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ふりがなは値に混ぜない() {
        let xml = r#"<sst><si><t>集計</t><rPh sb="0" eb="2"><t>シュウケイ</t></rPh></si>
                     <si><r><t>前</t></r><r><t>後</t></r></si>
                     <si><t>ふつう</t></si></sst>"#;
        assert_eq!(shared_strings(xml), ["集計", "前後", "ふつう"]);
    }

    #[test]
    fn セルの中身を読む() {
        let strings = vec!["集計".to_string(), "L-1".to_string()];
        let xml = r#"<worksheet><sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
            <row r="8"><c r="D8" t="inlineStr"><is><t>X7100</t></is></c>
                       <c r="L8"><v>9</v></c>
                       <c r="M8" t="e"><v>#REF!</v></c>
                       <c r="N8"/></row>
            </sheetData></worksheet>"#;
        let cells = cells_of(xml, &strings);
        assert_eq!(cells.get("A1").map(String::as_str), Some("集計"));
        assert_eq!(cells.get("B1").map(String::as_str), Some("L-1"));
        assert_eq!(cells.get("D8").map(String::as_str), Some("X7100"));
        assert_eq!(cells.get("L8").map(String::as_str), Some("9"));
        assert_eq!(cells.get("M8"), None, "エラー値は空あつかい");
        assert_eq!(cells.get("N8"), None, "空のセルは持ちません");
    }

    #[test]
    fn 行ごとに畳む() {
        let sheet = Sheet {
            name: "2026年8月23日_機側".into(),
            cells: [("D8", "X7100"), ("L8", "9"), ("D9", "X7101")]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        };
        let rows = sheet.rows();
        assert_eq!(rows[&8].get("D").map(String::as_str), Some("X7100"));
        assert_eq!(rows[&9].len(), 1);
        assert_eq!(split_ref("AA12"), Some(("AA".into(), 12)));
        assert_eq!(split_ref("12"), None);
    }
}
