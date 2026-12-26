//! 画面のファイルを **exe の中に畳み込む**
//!
//! 【なぜ畳み込むのか】
//! これまで画面(`app/static/`)は配ったフォルダから読んでいました。そのため
//! 「exe だけ新しくて中身が古い」という入れ違いが起こり得ます(実際に起きて、
//! 1.15.x で見分けと乗り換えを足しました)。exe の中に入れてしまえば、
//! **その食い違いが起こりようがなくなります**。
//!
//! 畳み込むのは `/static/` の下だけです ── `app/templates/` は Python が
//! 値を差し込んで組み立てるので(版の帯・合言葉)、まだ向こうに置きます。

use rust_embed::Embed;

/// `app/static/` の中身。`rust-embed` がビルド時に実行ファイルへ入れます
#[derive(Embed)]
#[folder = "../../app/static/"]
pub struct Static;

/// 拡張子から種類を決めます。**Python 側(`mimetypes`)と同じ答えにします**
/// ── 画面が読み込めるかどうかはここで決まるので、2通りの答えを作りません。
pub fn content_type(name: &str) -> String {
    let kind = match name.rsplit('.').next().unwrap_or("") {
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "html" => "text/html",
        "map" => "application/json",
        "ico" => "image/vnd.microsoft.icon",
        "png" => "image/png",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };
    // Python 側は種類に関わらず charset を付けています。合わせます
    format!("{kind}; charset=utf-8")
}

/// 1つ取り出す。**上の階層へは出さない**(`..` を含む道は断ります)。
pub fn get(path: &str) -> Option<std::borrow::Cow<'static, [u8]>> {
    if path.is_empty() || path.split('/').any(|part| part == ".." || part == ".") {
        return None;
    }
    Static::get(path).map(|file| file.data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 画面のファイルが入っている() {
        // 1つでも欠けると画面が白くなります。要のものを名指しで見ます
        for name in [
            "js/app.js",
            "js/api.js",
            "js/chart.js",
            "js/views/plate.js",
            "js/views/flash.js",
            "css/base.css",
            "css/tokens.css",
        ] {
            assert!(get(name).is_some(), "{name} が exe に入っていません");
        }
    }

    #[test]
    fn 中身は元のファイルと同じ() {
        // 畳み込んだものが古いと、直したはずの画面が出ません
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/static");
        for name in ["js/app.js", "css/components.css"] {
            let disk = std::fs::read(root.join(name)).unwrap();
            assert_eq!(get(name).unwrap().as_ref(), disk.as_slice(), "{name}");
        }
    }

    #[test]
    fn 上の階層は断る() {
        assert!(get("../../../etc/passwd").is_none());
        assert!(get("js/../../bridge.py").is_none());
        assert!(get("").is_none());
    }

    #[test]
    fn 種類はpythonと同じ答え() {
        assert_eq!(content_type("app.js"), "text/javascript; charset=utf-8");
        assert_eq!(content_type("base.css"), "text/css; charset=utf-8");
        assert_eq!(
            content_type("なにか.bin"),
            "application/octet-stream; charset=utf-8"
        );
    }
}
