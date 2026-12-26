//! 窓と口の記録 ── `<ツール名>_shell.log`
//!
//! 【なぜ Python の記録と分けるのか】
//! Python 側(`converter/logging_utils.py`)は `_app.log` と `_launcher.log` を
//! **入れ替えながら**書いています。同じファイルを2つのプロセスが入れ替えると、
//! 片方の書き込みが消えます。置き場所(`logs`)と書き方(日時・水準・名前)は
//! 揃えたうえで、**ファイルだけ分けます**。
//!
//! 第5段(Python を外す)で、これが唯一の記録になります。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::place;

/// 1本の上限。超えたら `.1` へ送ります(Python 側と同じ 2MB)
const MAX_BYTES: u64 = 2 * 1024 * 1024;

static SINK: OnceLock<Mutex<Option<Sink>>> = OnceLock::new();

struct Sink {
    path: PathBuf,
    file: File,
}

fn sink() -> &'static Mutex<Option<Sink>> {
    SINK.get_or_init(|| Mutex::new(None))
}

/// ツール名(`config/app.json` の `log_name`)。Python 側と同じ決め方
fn tool_name(root: &Path) -> String {
    std::fs::read_to_string(root.join("config").join("app.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|conf| {
            conf.get("log_name")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "ExcelCsvConverter".into())
}

/// 書き先を決めます。**書けない場所でも落ちません**(黙って記録しないだけ)。
pub fn start(root: &Path) {
    start_at(&place::local_root(root).join("logs"), &tool_name(root));
}

/// 書き先を名指しして決めます(試験はこちら ── 環境変数を触ると、
/// 並んで走るほかの試験と取り合いになります)
pub fn start_at(dir: &Path, tool: &str) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join(format!("{tool}_shell.log"));
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) {
        *sink().lock().expect("記録を開けません") = Some(Sink { path, file });
    }
}

fn write(level: &str, message: &str) {
    let now = jiff::Zoned::now();
    let line = format!(
        "{} {:<7} shell: {}\n",
        now.strftime("%Y-%m-%d %H:%M:%S"),
        level,
        message
    );
    let mut held = match sink().lock() {
        Ok(held) => held,
        Err(_) => return,
    };
    let Some(found) = held.as_mut() else {
        // まだ書き先が決まっていないとき(試験・起動のいちばん最初)
        eprint!("{line}");
        return;
    };
    // 大きくなったら 1世代だけ残して入れ替えます
    if found.file.metadata().map(|m| m.len()).unwrap_or(0) > MAX_BYTES {
        let old = found.path.with_extension("log.1");
        let _ = std::fs::rename(&found.path, old);
        if let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&found.path)
        {
            found.file = file;
        }
    }
    let _ = found.file.write_all(line.as_bytes());
    let _ = found.file.flush();
}

pub fn info(message: impl AsRef<str>) {
    write("INFO", message.as_ref());
}

pub fn warn(message: impl AsRef<str>) {
    write("WARNING", message.as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 記録は置き場所に同じ書き方で残る() {
        let dir = std::env::temp_dir().join(format!("xlcsv_log_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("logs")).unwrap();

        start_at(&dir.join("logs"), "ExcelCsvConverter");
        info("起きました");
        warn("うまくいきませんでした");

        let path = dir.join("logs").join("ExcelCsvConverter_shell.log");
        let text = std::fs::read_to_string(&path).unwrap();
        // 2026-12-26 09:00:00 INFO    shell: 起きました
        // (ほかの試験も同じ書き先に書くので、自分の行を探します)
        let mine = text
            .lines()
            .find(|line| line.ends_with("INFO    shell: 起きました"))
            .unwrap_or_else(|| panic!("自分の行がありません:\n{text}"));
        assert!(text.contains("WARNING shell: うまくいきませんでした"));
        assert_eq!(&mine[4..5], "-", "日付から始めます: {mine}");
        *sink().lock().unwrap() = None;
    }
}
