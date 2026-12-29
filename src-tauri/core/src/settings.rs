//! 使う人が画面で変えた設定(読み書き)
//!
//! 置き場所も中身も、前の版(`converter/user_settings.py`)と**同じ**です。
//!
//! ```text
//! <置き場所>\data\settings.json
//! ```
//!
//! 1.28.0 から**書くのもここ**です(それまでは Python が書いていました)。
//! 書き方は同じ ── 一時のファイルへ書いてから置き換えるので、
//! **途中で壊れた設定が残りません**。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::place;

/// 項目の表示名。**出どころはここ1つ**(画面・配布設定・記録で同じ字)
pub const LABELS: [(&str, &str); 9] = [
    ("input_dir", "入力フォルダ"),
    ("output_dir", "出力先フォルダ"),
    ("line", "ライン"),
    ("ref_dir", "参照用マスタの置き場所"),
    ("stop_csv", "停止内訳CSVの置き場所"),
    ("plate_dir", "板データ参照パス"),
    ("report_db", "共有の日報データ"),
    ("flash_dir", "ライン速報の置き場所"),
    ("log_dir", "ログの置き場所"),
];

/// 停止内訳CSVの名前。**フォルダを指されたときに探す相手**
pub const STOP_CSV_NAME: &str = "停止内訳.csv";

pub fn label(key: &str) -> &str {
    LABELS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, text)| *text)
        .unwrap_or(key)
}

/// 画面から変えられる項目(前の版の `FIELDS` と同じ並び)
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

impl Settings {
    /// 画面へ返す形(**項目の並びは前の版と同じ**)
    pub fn as_json(&self) -> serde_json::Value {
        let mut out = serde_json::Map::new();
        for key in FIELDS {
            out.insert(key.to_string(), serde_json::json!(self.get(key)));
        }
        serde_json::Value::Object(out)
    }
}

/// 設定を書く。**書けたものを返します**(画面はこれを表示し直します)
pub fn save(root: &Path, values: &serde_json::Value) -> Settings {
    save_to(&place::local_root(root).join("data"), root, values)
}

/// 置き場所を名指しして書く(試験用)
pub fn save_to(data_dir: &Path, root: &Path, values: &serde_json::Value) -> Settings {
    let mut found = load_from(data_dir, root);
    for key in FIELDS {
        if let Some(one) = values.get(key) {
            let text = one.as_str().map(str::to_string).unwrap_or_default();
            found.values.insert(key.to_string(), clean(&text));
        }
    }
    let _ = std::fs::create_dir_all(data_dir);
    let path = data_dir.join("settings.json");
    let text = serde_json::to_string_pretty(&found.as_json()).unwrap_or_default();
    // **途中で壊れた設定を残さない**(一時のファイルへ書いてから置き換える)
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
    found
}

/// 停止内訳CSVの道。**フォルダを指されたらその中の `停止内訳.csv`**。
///
/// 空なら `None` ── 参照用マスタの置き場所にある既定の名前にまかせます。
pub fn stop_csv_path(root: &Path, found: &Settings) -> Option<PathBuf> {
    let text = found.get("stop_csv");
    if text.is_empty() {
        return None;
    }
    let path = resolve(root, text).ok()?;
    // **まだ無いファイルも受けます**(これから置く場合)。拡張子が無ければ
    // フォルダとみなして、その中の既定の名前を指します
    if path.is_dir() || path.extension().is_none() {
        return Some(path.join(STOP_CSV_NAME));
    }
    Some(path)
}

/// 1項目ずつ、**どこを指していて、そこはあるのか**
pub fn describe_paths(root: &Path, found: &Settings) -> serde_json::Value {
    let mut out: Vec<serde_json::Value> = Vec::new();
    for key in [
        "input_dir",
        "output_dir",
        "ref_dir",
        "plate_dir",
        "flash_dir",
        "log_dir",
    ] {
        let text = found.get(key);
        let mut item = serde_json::json!({
            "key": key, "label": label(key), "text": text,
            "resolved": "", "exists": false, "note": "",
        });
        if !text.is_empty() {
            match resolve(root, text) {
                Ok(path) => {
                    item["resolved"] = serde_json::json!(path.display().to_string());
                    item["exists"] = serde_json::json!(path.is_dir());
                    if !path.is_dir() {
                        item["note"] =
                            serde_json::json!(if key == "output_dir" || key == "log_dir" {
                                "まだありません"
                            } else {
                                "見つかりません"
                            });
                    }
                }
                Err(reason) => item["note"] = serde_json::json!(reason),
            }
        }
        out.push(item);
    }
    // 共有の日報データは**ファイル**です(`日報データ.sqlite3`)
    let text = found.get("report_db");
    let mut item = serde_json::json!({
        "key": "report_db", "label": label("report_db"), "text": text,
        "resolved": "", "exists": false, "note": "",
    });
    if !text.is_empty() {
        match resolve(root, text) {
            Ok(path) => {
                item["resolved"] = serde_json::json!(path.display().to_string());
                item["exists"] = serde_json::json!(path.is_file());
                if !path.is_file() {
                    item["note"] =
                        serde_json::json!(if path.parent().map(|p| p.is_dir()).unwrap_or(false) {
                            "まだありません"
                        } else {
                            "置き場所に届きません"
                        });
                }
            }
            Err(reason) => item["note"] = serde_json::json!(reason),
        }
    }
    out.push(item);
    // 停止内訳CSVは**ファイル**を指します(フォルダを指されたら中の既定の名前)
    let text = found.get("stop_csv");
    let mut item = serde_json::json!({
        "key": "stop_csv", "label": label("stop_csv"), "text": text,
        "resolved": "", "exists": false, "note": "",
    });
    if !text.is_empty() {
        match stop_csv_path(root, found) {
            None => item["note"] = serde_json::json!("書き方が読めません"),
            Some(path) => {
                item["resolved"] = serde_json::json!(path.display().to_string());
                item["exists"] = serde_json::json!(path.is_file());
                if !path.is_file() {
                    item["note"] = serde_json::json!("まだありません(参照用マスタの表を読みます)");
                }
            }
        }
    }
    out.push(item);
    serde_json::Value::Array(out)
}

/// 変換を始めてよいか。**空なら始められます**
pub fn problems(root: &Path, found: &Settings, need_input: bool) -> Vec<String> {
    let mut out = Vec::new();
    let output = found.get("output_dir");
    if output.is_empty() {
        out.push("出力先フォルダが未設定です(設定部で指定してください)".to_string());
    } else if resolve(root, output).is_err() {
        out.push("出力先フォルダの書き方が読めません".to_string());
    }
    if need_input {
        let input = found.get("input_dir");
        if input.is_empty() {
            out.push("入力フォルダが未設定です".to_string());
        } else if !resolve(root, input).map(|p| p.is_dir()).unwrap_or(false) {
            out.push(format!("入力フォルダが見つかりません: {input}"));
        }
    }
    out
}

/// 出力先を用意する。**無ければ作ります**(作れなければ理由を返します)
pub fn ensure_output(root: &Path, found: &Settings) -> Result<PathBuf, String> {
    let path = resolve(root, found.get("output_dir"))?;
    std::fs::create_dir_all(&path).map_err(|e| format!("出力先を作れません: {e}"))?;
    Ok(path)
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
