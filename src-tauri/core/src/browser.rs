//! ブラウザ版の入口(`ExcelCsvConverter.exe --browser`)
//!
//! **窓を出さずに** `127.0.0.1` で待ち受け、既定のブラウザで開きます。
//! 口は窓のときと**同じ Router** です ── 処理を2通り持たないためです。
//!
//! これまでの `Start.vbs` → `start_app.py`(Python の `http.server`)に
//! あたるもので、第5段で向こうを外します。

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use crate::bridge::{self, Bridge};
use crate::{log, place, router as web};

/// 待ち受けポート(`config/app.json` の `server.port`)。既定は 8741
pub fn wanted_port(root: &Path) -> u16 {
    std::fs::read_to_string(root.join("config").join("app.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|conf| conf["server"]["port"].as_u64())
        .and_then(|n| u16::try_from(n).ok())
        .unwrap_or(8741)
}

/// 既定のブラウザで開く。**落ちません**(開けなければ記録だけ残します)
pub fn open_browser(url: &str) {
    let tried = if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/c", "start", "", url])
            .spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if tried.is_err() {
        log::warn(format!("ブラウザを開けませんでした: {url}"));
    }
}

/// ブラウザ版として動きます。**戻りません**(画面の「終了」まで待ちます)。
pub fn run(root: PathBuf) -> ! {
    let bridge = Bridge::new(root.clone(), bridge::new_token());
    // 2つ目を起こさない錠は、窓のときと同じものを使います
    let Some(lock) = place::take_instance_lock(&root) else {
        log::warn("すでに1つ動いています(ブラウザ版は起こしません)");
        eprintln!("すでに1つ動いています。開いている画面を使ってください。");
        std::process::exit(0);
    };
    Box::leak(Box::new(lock));

    bridge.set_on_quit(|| {
        log::info("画面から終了を受け取りました");
        std::process::exit(0);
    });
    let starter = bridge.clone();
    thread::spawn(move || starter.start());

    let routes = web::router(web::Shared {
        bridge: bridge.clone(),
        root: root.clone(),
    });
    let turn = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("待ち受けの仕組みを作れません");
    turn.block_on(async move {
        // 決めたポートが塞がっていたら、空いているところで開きます
        let wanted = wanted_port(&root);
        let bound = match web::bind(wanted).await {
            Ok(bound) => bound,
            Err(_) => {
                log::warn(format!(
                    "ポート {wanted} は塞がっています。空いているところで開きます"
                ));
                web::bind(0).await.expect("127.0.0.1 で待ち受けられません")
            }
        };
        let url = format!("http://127.0.0.1:{}/", bound.port);
        log::info(format!("ブラウザ版で待ち受けます {url}"));
        println!("{url}");
        open_browser(&url);
        if let Err(reason) = web::serve_on(bound.listener, routes).await {
            log::warn(format!("待ち受けが終わりました: {reason}"));
        }
    });
    bridge.shutdown(Duration::from_secs(8));
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 待ち受けポートは設定から読む() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert_eq!(wanted_port(&root), 8741, "config/app.json の server.port");
        // 設定が無い・壊れていても止まりません
        assert_eq!(wanted_port(Path::new("/そんなフォルダはありません")), 8741);
    }
}
