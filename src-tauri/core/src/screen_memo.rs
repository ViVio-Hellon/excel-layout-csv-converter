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

fn file(root: &Path) -> PathBuf {
    place::local_root(root).join("data").join("screen.json")
}

/// 前に開いていたタブ。覚えていなければ `plate`
pub fn tab(root: &Path) -> String {
    let found = std::fs::read_to_string(file(root))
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
    if !NAMES.contains(&name) {
        return tab(root);
    }
    let path = file(root);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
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
        // この試しの間だけ、置き場所をここにします
        std::env::set_var("XLCSV_LOCAL_DIR", &dir);
        dir
    }

    #[test]
    fn 覚えて_読み直す() {
        let _dir = 置き場所("tab");
        let root = Path::new(".");
        assert_eq!(tab(root), FIRST, "はじめは板集計");
        assert_eq!(remember(root, "convert"), "convert");
        assert_eq!(tab(root), "convert", "覚えています");
        // 知らない名前は受けません(古い字・いたずら)
        assert_eq!(remember(root, "なにか"), "convert");
        assert_eq!(tab(root), "convert");
        std::env::remove_var("XLCSV_LOCAL_DIR");
    }
}
