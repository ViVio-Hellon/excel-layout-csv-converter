//! ブラウザ版の入口(`ExcelCsvConverter.exe --browser`)
//!
//! **窓を出さずに** `127.0.0.1` で待ち受け、既定のブラウザで開きます。
//! 口は窓のときと**同じ Router** です ── 処理を2通り持たないためです。
//!
//! 待ち受けは**ポート0**(OS が選ぶ)だけです(連携契約 v1 §4)。決まった
//! 番号へ戻る道は持ちません ── `--port` は試験のときだけ使います。
//! 取った口は、そのまま待ち受けへ渡します(開け直しません)。

use std::path::PathBuf;
use std::time::Duration;

use crate::{control, log, place, router as web};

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

/// 同じモードでもう動いている(連携契約 v1 §3): 動いている方の ready(reused)を出して 0 で終わる
pub fn reused(mode: &str) -> i32 {
    let s = control::wait_ready(Duration::from_secs(30));
    match s.pid {
        Some(pid) if s.state != "starting" && s.state != "stopped" => {
            let mut extra = serde_json::json!({"reused": true});
            if mode == "browser" {
                extra["url"] = serde_json::json!(s.url);
            }
            control::emit("ready", mode, pid, extra);
            0
        }
        _ => {
            control::emit_error(mode, "internal", "もう動いている方の準備が終わりません。");
            1
        }
    }
}

/// 試験のときだけ使う待ち受け口(`--port`)。ふだんは 0(OS が選ぶ)
fn test_port(args: &[String]) -> u16 {
    args.iter()
        .position(|one| one == "--port")
        .and_then(|at| args.get(at + 1))
        .and_then(|text| text.parse().ok())
        .unwrap_or(0)
}

/// ブラウザ版として動きます。**戻りません**(止まるまで待ちます)。
pub fn run(root: PathBuf) -> ! {
    run_with(root, &[])
}

/// 引数つき(`--port` は試験用、`--no-browser` はブラウザを開かない)
pub fn run_with(root: PathBuf, args: &[String]) -> ! {
    control::set_root(&root);
    let no_browser = control::launcher() || args.iter().any(|one| one == "--no-browser");
    // 2つ目を起こさない錠は、窓のときと同じものを使います
    let Some(lock) = place::take_instance_lock(&root) else {
        std::process::exit(already_running("browser", no_browser));
    };
    Box::leak(Box::new(lock));
    control::begin(&root, "browser");

    let routes = web::router(web::Shared::new(root.clone()));
    let turn = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("待ち受けの仕組みを作れません");
    let ran = turn.block_on(async move {
        // 連携契約 v1 §4: ポート0で OS に選ばせ、この口をそのまま待ち受けへ渡します
        let bound = match web::bind(test_port(args)).await {
            Ok(bound) => bound,
            Err(reason) => {
                let text = format!("ブラウザ版を始められませんでした: {reason}");
                log::warn(&text);
                control::emit_error("browser", "bind_failed", &text);
                if !control::launcher() {
                    eprintln!("{text}");
                }
                control::finish();
                return Err(());
            }
        };
        let url = format!("http://127.0.0.1:{}/", bound.port);
        log::info(format!("ブラウザ版で待ち受けます {url}"));
        // **業務の処理はこの exe の中**です(1.28.0 で Python を外しました)。
        // 待つ相手がいないので、待ち受けを始めたらすぐ ready です(契約 §3)
        // 契約の url は**入口だけ**(url + api/health で確かめられるように)
        control::ready_browser(&url);
        let stop = std::sync::Arc::new(tokio::sync::Notify::new());
        let stop2 = stop.clone();
        control::set_exit_hook(move || stop2.notify_one());
        if !control::launcher() {
            control::out_line(&url); // start.bat の窓に出す
        }
        if !no_browser {
            open_browser(&url); // 待ち受けを始めてから開く
        }
        let served = web::serve_until(bound.listener, routes, async move {
            stop.notified().await;
        })
        .await;
        if let Err(reason) = served {
            log::warn(format!("待ち受けが終わりました: {reason}"));
        }
        Ok(())
    });
    control::finish();
    log::info("終了しました");
    std::process::exit(if ran.is_ok() { 0 } else { 1 });
}

/// もう動いているときの返し方(連携契約 v1 §3)
fn already_running(mode: &str, no_browser: bool) -> i32 {
    let seen = control::wait_ready(Duration::from_secs(10));
    let other = match (mode, seen.mode.as_deref()) {
        ("browser", Some("desktop")) => {
            Some("デスクトップ版がもう動いています。先に終わらせてください。")
        }
        ("desktop", Some("browser")) => {
            Some("ブラウザ版がもう動いています。先に終わらせてください。")
        }
        _ => None,
    };
    if let Some(text) = other {
        log::warn(format!("起動しません: {text}"));
        control::emit_error(mode, "already_running_other_mode", text);
        if !control::launcher() {
            eprintln!("{text}");
        }
        return 2;
    }
    log::warn("すでに1つ動いています(2つ目は起こしません)");
    if control::launcher() {
        return reused(mode);
    }
    if mode == "browser" && !no_browser && !seen.url.is_empty() {
        open_browser(&seen.url); // 動いている画面を開くだけ
    } else {
        eprintln!("すでに1つ動いています。開いている画面を使ってください。");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn 待ち受けはポート0_試験のときだけ番号を受ける() {
        assert_eq!(test_port(&[]), 0, "ふだんは OS に選ばせます");
        assert_eq!(
            test_port(&["--port".into(), "8741".into()]),
            8741,
            "--port は試験用"
        );
        // 数でなければ 0(決まった番号へ戻る道は持ちません)
        assert_eq!(test_port(&["--port".into(), "なんとか".into()]), 0);
    }

    #[test]
    fn 設定のポートは見ない() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let conf = crate::app_config::conf(&root);
        assert!(
            conf["server"]["port"].as_u64().is_some(),
            "設定には残っていますが(前の版のため)、"
        );
        assert_eq!(test_port(&[]), 0, "待ち受けには使いません");
    }
}
