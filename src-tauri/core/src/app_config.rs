//! このツールの名札(`config/app.json`)
//!
//! **app_id は変えません**(連携契約 v1 §1)── 保存先・錠・ランチャーの
//! 登録がこのIDに結び付いています。

use std::path::Path;

/// 連携契約 v1 §1 の app_id
pub const APP_ID: &str = "nlm.excel-csv-converter";
/// ランチャーに出す名前
pub const DISPLAY_NAME: &str = "エクセル → CSV 変換器";
/// 版(Cargo と `config/app.json` は試験でそろえています)
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `config/app.json` を読む(無くても止まりません)
pub fn conf(root: &Path) -> serde_json::Value {
    std::fs::read_to_string(root.join("config").join("app.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// 設定の app_id。読めなければ決め打ち(契約の値)
pub fn app_id(root: &Path) -> String {
    conf(root)["app_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(APP_ID)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn app_idと版は設定と合っている() {
        let conf = conf(&root());
        assert_eq!(conf["app_id"].as_str(), Some(APP_ID), "連携契約 v1 §1");
        assert_eq!(conf["version"].as_str(), Some(VERSION), "版をそろえます");
        assert_eq!(conf["display_name"].as_str(), Some(DISPLAY_NAME));
        assert_eq!(app_id(&root()), APP_ID);
        // 設定が読めなくても、契約の値を返します
        assert_eq!(app_id(Path::new("/ありません")), APP_ID);
    }
}
