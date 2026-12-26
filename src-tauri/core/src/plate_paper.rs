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
