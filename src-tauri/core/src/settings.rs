//! 使う人が画面で変えた設定を**読む**だけ
//!
//! 置き場所も中身も Python 側(`converter/user_settings.py`)と同じものです。
//!
//! ```text
//! <置き場所>\data\settings.json
//! ```
//!
//! **書くのはまだ Python です。** 読むのは「同じファイルを見る」だけなので
//! 決まりが2つになりませんが、整える決まり(引用符を外す・相対は本体から)は
//! 両方に要るので、**同じ結果になるよう**に書いてあります(試験で見ます)。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::place;

/// 画面から変えられる項目(Python 側の `FIELDS` と同じ並び)
pub const FIELDS: [&str; 9] = [
    "input_dir",
    "output_dir",
    "line",
    "ref_dir",
    "stop_csv",
    "plate_dir",
    "report_db",
    "flash_dir",
    "log_dir",
];

#[derive(Debug, Default, Clone)]
pub struct Settings {
    values: BTreeMap<String, String>,
}

impl Settings {
    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).unwrap_or("")
    }
}

/// 打たれた道を、**実際に見に行く形**にする(引用符と前後の空白を外す)
pub fn clean(text: &str) -> String {
    text.trim().trim_matches('"').trim().to_string()
}

/// `~` を開いた道。相対は**アプリ本体のフォルダから**たどります
/// (いまの作業フォルダからにすると、起動のしかたで指す先が変わります)。
pub fn resolve(root: &Path, text: &str) -> Result<PathBuf, String> {
    let trimmed = clean(text);
    if trimmed.is_empty() {
        return Err("道が空です".into());
    }
    let opened = if let Some(rest) = trimmed.strip_prefix('~') {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        PathBuf::from(format!("{home}{rest}"))
    } else {
        PathBuf::from(&trimmed)
    };
    Ok(if opened.is_absolute() {
        opened
    } else {
        root.join(opened)
    })
}

fn defaults(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let text = std::fs::read_to_string(root.join("config").join("app.json")).unwrap_or_default();
    let conf: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
    for key in FIELDS {
        let found = conf["defaults"][key].as_str().unwrap_or("");
        out.insert(key.to_string(), found.to_string());
    }
    out
}

/// 保存された設定。無ければ `config/app.json` の既定値(Python 側と同じ)。
pub fn load(root: &Path) -> Settings {
    load_from(&place::local_root(root).join("data"), root)
}

/// 置き場所を名指しして読む(試験と、置き場所が決まっているとき)。
pub fn load_from(data_dir: &Path, root: &Path) -> Settings {
    let mut values = defaults(root);
    let path = data_dir.join("settings.json");
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(raw) = serde_json::from_str::<serde_json::Value>(&text) {
            for key in FIELDS {
                if let Some(found) = raw.get(key) {
                    let text = match found {
                        serde_json::Value::String(s) => s.clone(),
                        serde_json::Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    values.insert(key.to_string(), text);
                }
            }
        }
    }
    Settings {
        values: values
            .into_iter()
            .map(|(key, value)| (key, clean(&value)))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_set_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        dir
    }

    #[test]
    fn 引用符と空白を外す() {
        assert_eq!(clean("  \"C:\\\\共有\\\\速報\"  "), "C:\\\\共有\\\\速報");
        assert_eq!(clean(""), "");
    }

    #[test]
    fn 相対の道は本体のフォルダから() {
        let root = Path::new("/tool");
        assert_eq!(
            resolve(root, "data/速報").unwrap(),
            Path::new("/tool/data/速報")
        );
        assert_eq!(
            resolve(root, "/共有/速報").unwrap(),
            Path::new("/共有/速報")
        );
        assert!(resolve(root, "   ").is_err(), "空の道は断ります");
    }

    #[test]
    fn 保存された設定を読む() {
        let dir = 置き場所("load");
        std::fs::write(
            dir.join("data").join("settings.json"),
            r#"{"flash_dir": " \"/共有/速報\" ", "plate_dir": "/共有/板"}"#,
        )
        .unwrap();
        let found = load_from(&dir.join("data"), &dir);
        assert_eq!(
            found.get("flash_dir"),
            "/共有/速報",
            "引用符は外して持ちます"
        );
        assert_eq!(found.get("plate_dir"), "/共有/板");
        assert_eq!(found.get("line"), "", "書かれていない欄は空");
    }

    #[test]
    fn 壊れた設定でも落ちない() {
        let dir = 置き場所("broken");
        std::fs::write(dir.join("data").join("settings.json"), "{ こわれて").unwrap();
        assert_eq!(load_from(&dir.join("data"), &dir).get("flash_dir"), "");
    }
}
