//! 診断用の1枚(`converter/app_config.py` の `describe` の移し)
//!
//! `--check` と画面の「調べる」に出します。**どこを読み書きするか**を、
//! 開かなくても分かる形で並べます。

use std::path::Path;

use crate::{app_config, place, settings};

/// 設定が読めなかった理由(空なら読めています)
pub fn load_error(root: &Path) -> String {
    let path = root.join("config").join("app.json");
    match std::fs::read_to_string(&path) {
        Err(reason) => format!("設定ファイルを読めません({}): {reason}", path.display()),
        Ok(text) => match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(_) => String::new(),
            Err(reason) => format!(
                "設定ファイルの書き方が読めません({}): {reason}",
                path.display()
            ),
        },
    }
}

/// 診断用の1枚
pub fn describe(root: &Path) -> String {
    let conf = app_config::conf(root);
    let found = settings::load(root);
    let mut lines = vec![
        format!("アプリID      : {}", app_config::app_id(root)),
        format!("表示名        : {}", app_config::DISPLAY_NAME),
        format!("バージョン    : {}", app_config::VERSION),
        format!(
            "監視レベル    : {}",
            conf["monitor_level"].as_i64().unwrap_or(2)
        ),
        format!(
            "設定ファイル  : {}",
            root.join("config").join("app.json").display()
        ),
        format!("アプリ本体    : {}", root.display()),
        format!("ローカル領域  : {}", place::local_root(root).display()),
        // **ポートは出しません**(待ち受けは毎回ちがう番号。連携契約 v1 §4)
        "待ち受け      : そのとき空いている番号(ランチャーへ通知します)".to_string(),
        format!(
            "受け入れ上限  : {} 本 / 1本 {}MB",
            conf["limits"]["max_files"].as_i64().unwrap_or(100),
            conf["limits"]["max_file_mb"].as_i64().unwrap_or(50)
        ),
        format!("記録の置き場所: {}", crate::log::folder(root).display()),
    ];
    for item in settings::describe_paths(root, &found)
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let text = item["text"].as_str().unwrap_or("");
        if text.is_empty() {
            continue;
        }
        lines.push(format!(
            "{:<14}: {}{}",
            item["label"].as_str().unwrap_or(""),
            item["resolved"].as_str().unwrap_or(""),
            match item["note"].as_str().unwrap_or("") {
                "" => String::new(),
                note => format!("   ({note})"),
            }
        ));
    }
    let trouble = load_error(root);
    if !trouble.is_empty() {
        lines.push(format!("【注意】{trouble} — 既定値で動作しています"));
    }
    let note = crate::log::note();
    if !note.is_empty() {
        lines.push(format!("【注意】{note}"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn 要るものが並ぶ() {
        let text = describe(&root());
        assert!(text.contains("アプリID      : nlm.excel-csv-converter"));
        assert!(text.contains("バージョン    :"));
        assert!(text.contains("ローカル領域  :"));
        assert!(text.contains("記録の置き場所:"));
        // **番号は出しません**(待ち受けは毎回ちがうので、見に行かせない)
        assert!(!text.contains("8741"), "{text}");
    }

    #[test]
    fn 設定が読めなければ言う() {
        assert_eq!(load_error(&root()), "", "ふだんは空");
        let said = load_error(Path::new("/ありません"));
        assert!(said.contains("設定ファイルを読めません"), "{said}");
    }
}
