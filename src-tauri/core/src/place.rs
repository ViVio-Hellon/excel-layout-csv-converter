//! この端末の置き場所(記録・錠)
//!
//! Python 側(`converter/app_config.py` の `local_dir`)と**同じ場所**を指します。
//! 片方だけ変えると、ログを探しても出てこなくなります。

use std::path::{Path, PathBuf};

/// この端末のための場所(`%LOCALAPPDATA%\<名前>`)。
///
/// 名前は `config/app.json` の `local_dir_name`。`XLCSV_LOCAL_DIR` があれば
/// それを優先します(試験と、持ち出し用)。
pub fn local_root(root: &Path) -> PathBuf {
    if let Ok(found) = std::env::var("XLCSV_LOCAL_DIR") {
        if !found.trim().is_empty() {
            return PathBuf::from(found);
        }
    }
    let name = std::fs::read_to_string(root.join("config").join("app.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|conf| {
            conf.get("local_dir_name")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "ExcelCsvConverter".into());
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(base).join(name);
    }
    if let Ok(base) = std::env::var("XDG_DATA_HOME") {
        return PathBuf::from(base).join(name);
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".local")
        .join("share")
        .join(name)
}

/// 記録の置き場所(起動できなかったときに窓へ出します)
pub fn log_hint(root: &Path) -> String {
    local_root(root).join("logs").display().to_string()
}

/// フォルダをエクスプローラーで開く。**開けなければ理由を返します**
///
/// 開くのは呼ぶ側が確かめた場所だけです(画面から渡された道をそのまま
/// 開くと、任意の場所を開かせる隙になります)。
pub fn open_folder(target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    let tried = std::process::Command::new("explorer.exe")
        .arg(target)
        .spawn()
        .map(|_| ());
    #[cfg(target_os = "macos")]
    let tried = std::process::Command::new("open")
        .arg(target)
        .spawn()
        .map(|_| ());
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let tried = std::process::Command::new("xdg-open")
        .arg(target)
        .spawn()
        .map(|_| ());
    tried.map_err(|reason| reason.to_string())
}

/// **2つ目を起動させない**ための錠(OS のファイルロック)。取れたら握ったまま返します。
///
/// 多重起動の防止は `tauri-plugin-single-instance` がしますが、その仕組みは
/// OS ごとに違い(Linux は D-Bus)、使えない環境では黙って素通しになります。
/// 同じ出力先へ2つの Python が書きに行かないよう、ここでも止めます。
/// 錠はプロセスが終われば OS が外すので、落ちても残りません。
///
/// 窓(デスクトップ版)もブラウザ版(`--browser`)も**同じ錠**を使います ──
/// 2つの画面が同じ出力先へ書きに行かないようにするためです。
pub fn take_instance_lock(root: &Path) -> Option<std::fs::File> {
    take_instance_lock_at(&local_root(root).join("runtime"))
}

/// 錠そのもの(置き場所を名指しして取ります)。試験はこちらを呼びます ──
/// 環境変数で置き場所を変えると、**並んで走るほかの試験と取り合い**になります
pub fn take_instance_lock_at(dir: &Path) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("desktop.lock"))
        .ok()?;
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 錠は1つしか取れない() {
        let dir = std::env::temp_dir().join(format!("xlcsv_lock_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let first = take_instance_lock_at(&dir);
        assert!(first.is_some());
        assert!(take_instance_lock_at(&dir).is_none(), "2つ目は取れない");
        drop(first);
        assert!(
            take_instance_lock_at(&dir).is_some(),
            "1つ目が終われば取れる"
        );
    }
}
