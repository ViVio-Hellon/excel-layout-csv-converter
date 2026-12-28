//! 画面が覚えておく小さな値(いまは「前に開いていたタブ」だけ)
//!
//! ブラウザ版の待ち受けは**ポートが毎回変わります**(連携契約 v1 §4)。
//! ブラウザから見ると毎回ちがう出どころになるので、`localStorage` は
//! 毎回空です。**覚えておく値はサーバー側へ移しました。**
//!
//! ```text
//! <この端末の置き場所>\data\screen.json   {"tab": "plate"}
//! ```
//!
//! 設定(`data\settings.json`)とは**別のファイル**にしてあります ──
//! 向こうは画面で変える業務の設定で、いまは Python が書いています。
//! 混ぜると、保存の決まりが2つになります。

use std::path::{Path, PathBuf};

use crate::place;

/// 出せるタブ。**ここに無い名前は受けません**(覚えていた字が古い場合)
pub const NAMES: [&str; 5] = ["convert", "tally", "plate", "flash", "settings"];
/// はじめて開いたときのタブ(`app/static/js/tabs.js` の FIRST と同じ)
pub const FIRST: &str = "plate";

/// 覚える場所(`<この端末の置き場所>\data`)
pub fn data_dir(root: &Path) -> PathBuf {
    place::local_root(root).join("data")
}

/// 前に開いていたタブ。覚えていなければ `plate`
pub fn tab(root: &Path) -> String {
    tab_at(&data_dir(root))
}

/// 覚える場所を**名指しして**読む。試験はこちらを呼びます ──
/// 環境変数で置き場所を変えると、**並んで走るほかの試験と取り合い**になります
pub fn tab_at(data: &Path) -> String {
    let found = std::fs::read_to_string(data.join("screen.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|v| v["tab"].as_str().map(str::to_string))
        .unwrap_or_default();
    if NAMES.contains(&found.as_str()) {
        found
    } else {
        FIRST.to_string()
    }
}

/// 覚える。**知らない名前は覚えません**(返すのは覚えた字)
pub fn remember(root: &Path, name: &str) -> String {
    remember_at(&data_dir(root), name)
}

/// 覚える場所を名指しして覚える(試験用)
pub fn remember_at(data: &Path, name: &str) -> String {
    if !NAMES.contains(&name) {
        return tab_at(data);
    }
    let path = data.join("screen.json");
    let _ = std::fs::create_dir_all(data);
    let text = serde_json::json!({"tab": name}).to_string();
    // 書けなくても画面は動きます(覚えられないだけ)
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_memo_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 覚えて_読み直す() {
        let data = 置き場所("tab");
        assert_eq!(tab_at(&data), FIRST, "はじめは板集計");
        assert_eq!(remember_at(&data, "convert"), "convert");
        assert_eq!(tab_at(&data), "convert", "覚えています");
        // 知らない名前は受けません(古い字・いたずら)
        assert_eq!(remember_at(&data, "なにか"), "convert");
        assert_eq!(tab_at(&data), "convert");
    }

    /// **前の版のデータはそのまま使えます** ── 設定(`settings.json`)には
    /// 触らず、別のファイルに覚えます
    #[test]
    fn 前の版の設定には触らない() {
        let data = 置き場所("keep");
        let settings = data.join("settings.json");
        let before = r#"{"input_dir": "D:\\入力", "line": "LS"}"#;
        std::fs::write(&settings, before).unwrap();

        assert_eq!(
            tab_at(&data),
            FIRST,
            "覚えが無ければ板集計(前の版からの続き)"
        );
        remember_at(&data, "tally");
        assert_eq!(
            std::fs::read_to_string(&settings).unwrap(),
            before,
            "設定のファイルは1バイトも変わりません"
        );
        assert!(data.join("screen.json").is_file(), "覚えるのは別のファイル");
    }

    #[test]
    fn 覚える場所は設定と同じフォルダ() {
        let root = Path::new(".");
        assert_eq!(
            data_dir(root),
            place::local_root(root).join("data"),
            "設定と同じ data フォルダ(別のファイル)"
        );
    }
}
