//! 紙(印刷用HTML)を探して**開く**
//!
//! 画面の「日報を見る」が使います。日報管理ツールの「紙を見る」と同じ役目
//! ですが、あちらは日報データから紙を組み立てるのに対し、**こちらは既に
//! 書き出されている紙を開くだけ**です(このツールは読むだけで何も作りません)。
//!
//! ```text
//! <参照パス>\<ライン>\印刷\2026.11\17\印刷_2026年11月17日_L-1_1直_1.html
//! ```
//!
//! **ダウンロードはしません。** 中身を画面へ送らず、この端末の既定の
//! ブラウザにファイルを開かせます ── どこにも写しが残りません。

use std::path::{Path, PathBuf};

use jiff::civil::Date;

/// ラインフォルダの下の種類(`csv_export.KIND_PRINT` と同じ字)
pub const KIND_PRINT: &str = "印刷";

/// 紙のファイル名を分ける。`印刷_<日付>_<ライン>_<直>_<頁>.html`
///
/// **ラインに `_` が入ることがある**ので、真ん中は欲張って取ります
/// (Python 側の `FILE_NAME` の `(?P<line>.+)` と同じ)。
fn split_name(name: &str) -> Option<(&str, &str, &str, &str)> {
    let rest = name.strip_prefix("印刷_")?.strip_suffix(".html")?;
    let (head, page) = rest.rsplit_once('_')?;
    if page.is_empty() || !page.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (head, shift) = head.rsplit_once('_')?;
    let (date, line) = head.split_once('_')?;
    if date.is_empty() || line.is_empty() || shift.is_empty() {
        return None;
    }
    Some((date, line, shift, page))
}

/// 頁の比べ方(`01` と `1` は同じ)
fn page_key(text: &str) -> String {
    let trimmed = text.trim().trim_start_matches('0');
    if trimmed.is_empty() {
        "0".into()
    } else {
        trimmed.into()
    }
}

/// その直のそのページの紙を1つ。無ければ `None`。
///
/// 日の名前は `17` とも `7` とも書かれ得るので、両方のフォルダを見ます。
pub fn find_page(base: &Path, line: &str, day: Date, shift: &str, page: &str) -> Option<PathBuf> {
    let want = page_key(page);
    let folder =
        base.join(line)
            .join(KIND_PRINT)
            .join(format!("{:04}.{:02}", day.year(), day.month()));
    for name in [day.day().to_string(), format!("{:02}", day.day())] {
        let here = folder.join(&name);
        if !here.is_dir() {
            continue;
        }
        let Ok(found) = std::fs::read_dir(&here) else {
            return None;
        };
        let mut files: Vec<PathBuf> = found
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .map(|e| e.to_string_lossy().to_lowercase() == "html")
                        .unwrap_or(false)
            })
            .collect();
        files.sort();
        for path in files {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let Some((_, _, found_shift, found_page)) = split_name(&name) else {
                continue;
            };
            if found_shift == shift && page_key(found_page) == want {
                return Some(path);
            }
        }
    }
    None
}

/// この端末の既定のアプリで開く(**写しは作りません**)。
pub fn open(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        // ShellExecuteW は 32 より大きい値を返せば成功(古い API の作法)
        let done = unsafe {
            windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
            )
        };
        if (done as isize) <= 32 {
            return Err(format!("開けませんでした(コード {})", done as isize));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|reason| reason.to_string())
    }
}

/// 紙の頭の「作業者名」。集計明細CSVの「作業者」に当たります
pub const HEAD_WORKER: &str = "作業者名";

/// 集計から除くページに付く印(向こうの `AUTO_STAMP`)
pub const AUTO_STAMP: &str = "自動";

/// 1回に開く紙の上限。**開く前に絞っている**ので、ふつうはここまで行きません
pub const MAX_FILES: usize = 2000;

/// 紙1枚ぶん(1ページ)
#[derive(Debug, Default, Clone)]
pub struct Sheet {
    pub date: String,
    pub line: String,
    pub shift: String,
    pub page: String,
    pub worker: String,
    pub stamp: String,
    pub columns: Vec<String>,
    pub rows: Vec<crate::plate_source::Row>,
}

impl Sheet {
    /// 集計から除かれたページか(紙の「自動」の印で見ます)
    pub fn excluded(&self) -> bool {
        self.stamp.contains(AUTO_STAMP)
    }
}

#[derive(Default)]
struct Reader {
    sheets: Vec<Sheet>,
    sheet: Option<Sheet>,
    where_: &'static str,
    text: String,
    head_line: usize,
    span: (usize, usize),
    top: Vec<(String, usize, usize)>,
    bottom: Vec<String>,
    head_rows: Vec<Vec<String>>,
    row: Vec<String>,
    table_done: bool,
}

fn has_class(attrs: &[(String, String)], want: &str) -> bool {
    attrs
        .iter()
        .find(|(name, _)| name == "class")
        .map(|(_, value)| value.split_whitespace().any(|one| one == want))
        .unwrap_or(false)
}

fn count_of(attrs: &[(String, String)], name: &str) -> usize {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(1)
}

impl Reader {
    /// 上段と下段をつないだ、**集計明細CSVと同じ見出し**。
    ///
    /// 上段で `rowspan=2` の欄は単独(`ロット№`)。`colspan=n` の欄は下段から
    /// n 個を取って `梱包作業時間 開始 時` のようにつなぎます。**先頭の「行」は
    /// 落とします**(表の1列目で、欄ではありません)。
    ///
    /// 見分けるのは **`rowspan`** です ── まとめの欄は1つしかぶら下がって
    /// いなくても `colspan="1"` で出るので、colspan で見分けると下段と
    /// 1つずつずれます(ずれました)。
    fn labels(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut at = 0;
        for (text, colspan, rowspan) in &self.top {
            if *rowspan >= 2 {
                out.push(text.clone());
                continue;
            }
            for _ in 0..*colspan {
                if at < self.bottom.len() {
                    out.push(format!("{text} {}", self.bottom[at]).trim().to_string());
                } else {
                    out.push(text.clone());
                }
                at += 1;
            }
        }
        if out.first().map(|one| one == "行").unwrap_or(false) {
            out.remove(0);
        }
        out
    }

    /// 表の1行。**先頭は行番号**で、そのあとが見出しと同じ並びです。
    fn add_row(&mut self, cells: &[String]) {
        let Some(sheet) = self.sheet.as_mut() else {
            return;
        };
        if cells.is_empty() {
            return;
        }
        if !cells[1..].iter().any(|cell| !cell.is_empty()) {
            return; // 打っていない行(紙の空欄)
        }
        let mut row = crate::plate_source::Row::new();
        row.insert("行".into(), cells[0].clone());
        for (name, value) in sheet.columns.iter().zip(cells[1..].iter()) {
            if !name.is_empty() && name != "行" {
                row.insert(name.clone(), value.clone());
            }
        }
        sheet.rows.push(row);
    }
}

/// 紙のHTMLを読む(1つの窓に何ページ入っていても拾います)。
pub fn parse(text: &str) -> Vec<Sheet> {
    let mut it = Reader {
        span: (1, 1),
        ..Reader::default()
    };
    for event in crate::html::scan(text) {
        match event {
            crate::html::Event::Text(found) => it.text.push_str(&found),
            crate::html::Event::Start { name, attrs } => match name.as_str() {
                "section" if has_class(&attrs, "sheet") => {
                    it.sheet = Some(Sheet::default());
                    it.where_ = "";
                    it.table_done = false;
                    it.top.clear();
                    it.bottom.clear();
                    it.head_rows.clear();
                }
                "table" if has_class(&attrs, "head__keys") => it.where_ = "head",
                "div" if has_class(&attrs, "backfill-stamp") => {
                    it.where_ = "stamp";
                    it.text.clear();
                }
                "thead" if !it.table_done => {
                    it.where_ = "thead";
                    it.head_line = 0;
                }
                "tbody" if !it.table_done => it.where_ = "tbody",
                "tr" => it.row.clear(),
                "td" | "th" => {
                    it.text.clear();
                    it.span = (count_of(&attrs, "colspan"), count_of(&attrs, "rowspan"));
                }
                _ => {}
            },
            crate::html::Event::End { name } => {
                let text = it.text.trim().to_string();
                match name.as_str() {
                    "td" | "th" => {
                        match it.where_ {
                            "thead" => {
                                if it.head_line == 0 {
                                    it.top.push((text, it.span.0, it.span.1));
                                } else {
                                    it.bottom.push(text);
                                }
                            }
                            "head" | "tbody" => it.row.push(text),
                            _ => {}
                        }
                        it.text.clear();
                    }
                    "tr" => {
                        match it.where_ {
                            "head" => {
                                let row = std::mem::take(&mut it.row);
                                it.head_rows.push(row);
                            }
                            "tbody" => {
                                let row = std::mem::take(&mut it.row);
                                it.add_row(&row);
                            }
                            "thead" => it.head_line += 1,
                            _ => {}
                        }
                        it.row.clear();
                    }
                    "div" if it.where_ == "stamp" => {
                        if let Some(sheet) = it.sheet.as_mut() {
                            sheet.stamp = text;
                        }
                        it.where_ = "";
                        it.text.clear();
                    }
                    "table" if it.where_ == "head" => it.where_ = "",
                    "thead" => {
                        it.where_ = "";
                        let labels = it.labels();
                        if let Some(sheet) = it.sheet.as_mut() {
                            sheet.columns = labels;
                        }
                    }
                    "tbody" if it.where_ == "tbody" => {
                        // **読むのは明細の表だけ**です。紙にはこのあと合計と
                        // その直の集計が続きますが、ロットの行はここにしかありません
                        it.table_done = true;
                        it.where_ = "";
                    }
                    "section" if it.sheet.is_some() => {
                        let worker = it
                            .head_rows
                            .iter()
                            .find(|row| row.len() >= 2 && row[0] == HEAD_WORKER)
                            .map(|row| row[1].clone());
                        let mut sheet = it.sheet.take().expect("紙があります");
                        if let Some(worker) = worker {
                            sheet.worker = worker;
                        }
                        it.sheets.push(sheet);
                    }
                    _ => {}
                }
            }
        }
    }
    it.sheets
}

/// 紙を1枚読む。読めなければ `None`(**探すのは止めません**)。
pub fn read(path: &Path) -> Option<Sheet> {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(reason) => {
            crate::log::warn(format!(
                "紙を読めませんでした: {} ({reason})",
                path.display()
            ));
            return None;
        }
    };
    let mut sheets = parse(&String::from_utf8_lossy(&raw));
    if sheets.is_empty() {
        return None;
    }
    let mut sheet = sheets.remove(0);
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    if let Some((_, line, shift, page)) = split_name(&name) {
        // **ファイル名を信じます**(紙の頭は「2026年11月17日1直」と
        // つながっていて切り出しにくい)。日付はフォルダから入れ直します
        sheet.line = line.to_string();
        sheet.shift = shift.to_string();
        sheet.page = page.to_string();
    }
    Some(sheet)
}

/// 期間の紙を並べる。`(日付, ライン, 直, ページ, 道)`。
///
/// **開かずに**ファイル名だけで絞れるので、集計明細にあるページは読まずに
/// 済みます。
pub fn pages(
    base: &Path,
    line: &str,
    start: Date,
    end: Date,
) -> Vec<(String, String, String, String, PathBuf)> {
    let root = base.join(line).join(KIND_PRINT);
    let mut out = Vec::new();
    if !root.is_dir() {
        return out;
    }
    let mut months: Vec<PathBuf> = match std::fs::read_dir(&root) {
        Ok(found) => found
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect(),
        Err(_) => return out,
    };
    months.sort();
    for month in months {
        let name = month
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let Some((year, mon)) = crate::plate_source::month_of(&name) else {
            continue;
        };
        let mut days: Vec<PathBuf> = match std::fs::read_dir(&month) {
            Ok(found) => found
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect(),
            Err(_) => continue,
        };
        days.sort();
        for folder in days {
            let text = folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let Some(number) = crate::plate_source::day_of(&text) else {
                continue;
            };
            let Ok(day) = Date::new(year, mon, number) else {
                continue;
            };
            if day < start || day > end {
                continue;
            }
            let Ok(found) = std::fs::read_dir(&folder) else {
                continue;
            };
            let mut files: Vec<PathBuf> = found
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file()
                        && path
                            .file_name()
                            .map(|n| n.to_string_lossy().starts_with("印刷_"))
                            .unwrap_or(false)
                        && path
                            .extension()
                            .map(|e| e.to_string_lossy().to_lowercase() == "html")
                            .unwrap_or(false)
                })
                .collect();
            files.sort();
            for path in files {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                let Some((_, line_name, shift, page)) = split_name(&name) else {
                    continue;
                };
                out.push((
                    crate::plate_source::date_text(day),
                    line_name.to_string(),
                    shift.to_string(),
                    page.to_string(),
                    path.clone(),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_paper_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn 紙を置く(base: &Path, line: &str, month: &str, day: &str, name: &str) -> PathBuf {
        let dir = base.join(line).join(KIND_PRINT).join(month).join(day);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, "<html>日報</html>").unwrap();
        path
    }

    #[test]
    fn 名前を分ける() {
        assert_eq!(
            split_name("印刷_2026年11月17日_L-1_1直_1.html"),
            Some(("2026年11月17日", "L-1", "1直", "1"))
        );
        // ラインに `_` が入っていても外しません(真ん中は欲張って取る)
        assert_eq!(
            split_name("印刷_2026年11月17日_L_1_A_2直_03.html"),
            Some(("2026年11月17日", "L_1_A", "2直", "03"))
        );
        for bad in [
            "印刷_2026_L-1_1直_x.html",
            "ほか.html",
            "印刷_2026年11月17日_1直_1.html",
        ] {
            assert_eq!(split_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn その直のそのページを出す() {
        let base = 置き場所("find");
        let want = 紙を置く(
            &base,
            "L-1",
            "2026.11",
            "17",
            "印刷_2026年11月17日_L-1_1直_2.html",
        );
        紙を置く(
            &base,
            "L-1",
            "2026.11",
            "17",
            "印刷_2026年11月17日_L-1_1直_1.html",
        );
        紙を置く(
            &base,
            "L-1",
            "2026.11",
            "17",
            "印刷_2026年11月17日_L-1_2直_2.html",
        );
        let day = Date::new(2026, 11, 17).unwrap();
        assert_eq!(
            find_page(&base, "L-1", day, "1直", "2").as_deref(),
            Some(want.as_path())
        );
        // `02` と `2` は同じ頁
        assert_eq!(
            find_page(&base, "L-1", day, "1直", "02").as_deref(),
            Some(want.as_path())
        );
        assert!(find_page(&base, "L-1", day, "3直", "2").is_none(), "無い直");
        assert!(find_page(&base, "L-1", day, "1直", "9").is_none(), "無い頁");
    }

    #[test]
    fn 日のフォルダは0付きでも0無しでも見る() {
        let base = 置き場所("zero");
        let want = 紙を置く(
            &base,
            "L-1",
            "2026.11",
            "07",
            "印刷_2026年11月7日_L-1_1直_1.html",
        );
        let day = Date::new(2026, 11, 7).unwrap();
        assert_eq!(
            find_page(&base, "L-1", day, "1直", "1").as_deref(),
            Some(want.as_path())
        );
    }

    #[test]
    fn 無い場所でも落ちない() {
        let day = Date::new(2026, 11, 17).unwrap();
        assert!(find_page(Path::new("/ありません"), "L-1", day, "1直", "1").is_none());
    }
}
