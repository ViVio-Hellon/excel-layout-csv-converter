//! エクセル → CSV 変換器 デスクトップ版の外枠(Rust / Tauri)
//!
//! **業務の処理は `xlcsv-core` が持ちます**(1.28.0 で Python を外しました)。
//! ここが持つのは OS の仕事だけです:
//!
//! - 窓(WebView2 / WebKitGTK)を出す
//! - 画面の要求(`app://localhost/…`)を口(`xlcsv-core` の Axum Router)へ渡す
//! - 2つ目を起こさせない(`runtime/desktop.lock`)
//! - 終わるときに確かめる(変換中なら訊く)
//!
//! **ポートを使いません。** ブラウザ版のように 127.0.0.1 で待ち受けないので、
//! ファイアウォールの警告も、ポートの取り合いもありません。
//! ブラウザ版(`Start.vbs`)は予備としてそのまま残っています ──
//! **同時には動きません**(あとから開いたほうが止まります。判定は錠と
//! `xlcsv_core::control` の state.json です)。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tauri::{
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};
use xlcsv_core::router as web;
use xlcsv_core::{control, place};

/// 窓の名前(帯にも出ます)
const TITLE: &str = "エクセル → CSV 変換器";

/// 画面を読み込む独自の宛先。**ネットワークを通りません。**
const SCHEME: &str = "app";

/// 画面の宛先。Windows の WebView2 は `http://app.localhost/`、
/// それ以外(WebKitGTK)は `app://localhost/` になります
fn app_url(path: &str) -> tauri::Url {
    let base = if cfg!(windows) {
        format!("http://{SCHEME}.localhost")
    } else {
        format!("{SCHEME}://localhost")
    };
    format!("{base}{path}")
        .parse()
        .expect("宛先を組み立てられません")
}

fn is_app_url(url: &tauri::Url) -> bool {
    match url.scheme() {
        SCHEME => true,
        "http" | "https" => url
            .host_str()
            .map(|h| h == format!("{SCHEME}.localhost"))
            .unwrap_or(false),
        _ => false,
    }
}

/// 中身を探すときに見る、直下のフォルダの数の上限(多すぎるフォルダを総なめしない)
const LOOK_INSIDE: usize = 40;

/// 入れ子をたどる深さの上限(`main\main\main` のような二重三重も拾う)
const LOOK_DEEP: usize = 3;

/// `config/app.json` の版を数字3つで。読めなければ `None`。
fn version_of(root: &Path) -> Option<(u64, u64, u64)> {
    let text = std::fs::read_to_string(root.join("config").join("app.json")).ok()?;
    let conf: serde_json::Value = serde_json::from_str(&text).ok()?;
    let raw = conf.get("version")?.as_str()?;
    let mut parts = raw.split('.').map(|p| p.trim().parse::<u64>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// 直下に**より新しい中身**が入っていれば、そのフォルダ。
///
/// Windows の「すべて展開」は、同じ名前のフォルダがすでにあるところへ
/// 展開すると1つ下へ入れ子になります(`…\main\main\`)。exe は自分と同じ
/// 階層の `config\app.json` を読むので、**新しい中身が1つ下に入ったまま古い
/// 中身で動く**ことがありました ── そのときはこちらから下を見ます。
///
/// **上げる方向にしか動きません。** 版が読めないフォルダ・同じ版・古い版は
/// 選びません(古いものをわざと脇に置いてある端末を巻き込まないため)。
fn newer_inside(root: &Path) -> Option<PathBuf> {
    let mut best = version_of(root)?;
    let mut found = None;
    for entry in std::fs::read_dir(root).ok()?.flatten().take(LOOK_INSIDE) {
        let dir = entry.path();
        if !dir.is_dir() || !is_root(&dir) {
            continue;
        }
        if let Some(version) = version_of(&dir) {
            if version > best {
                best = version;
                found = Some(dir);
            }
        }
    }
    found
}

/// ここがツール一式の置き場所か(**目印は `config\app.json`**)
fn is_root(dir: &Path) -> bool {
    dir.join("config").join("app.json").is_file()
}

/// ツール一式の置き場所。`config\app.json` が居るフォルダを、exe から上へたどって探します。
/// `XLCSV_ROOT` で指定もできます(開発中に `target/release` から動かすため)。
///
/// 見つけたあと、**1つ下に新しい中身が入っていないか**も見ます(`newer_inside`)。
/// 入っていればそちらで動かし、どこへ移ったかを `XLCSV_INSIDE_FROM` に
/// 覚えます(記録と診断情報に出します)。
fn app_root() -> PathBuf {
    let found = picked_root();
    let mut at = found.clone();
    for _ in 0..LOOK_DEEP {
        match newer_inside(&at) {
            Some(deeper) => at = deeper,
            None => break,
        }
    }
    if at != found {
        std::env::set_var("XLCSV_INSIDE_FROM", &found);
    }
    at
}

fn picked_root() -> PathBuf {
    if let Ok(found) = std::env::var("XLCSV_ROOT") {
        let path = PathBuf::from(found);
        if is_root(&path) {
            return path;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut at = exe.parent().map(Path::to_path_buf);
        while let Some(dir) = at {
            if is_root(&dir) {
                return dir;
            }
            at = dir.parent().map(Path::to_path_buf);
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

// ------------------------------------------------------------------
// 画面から呼ぶもの(`app/static/js/desktop.js`)
// ------------------------------------------------------------------
/// 窓を閉じる。画面の「終了」の最後に呼びます(JS からは窓を閉じられません)。
#[tauri::command]
fn close_window(window: WebviewWindow) {
    let _ = window.close();
}

/// デスクトップ版かどうかを画面へ伝えます(`desktop.js` が見ます)。
#[tauri::command]
fn is_desktop() -> bool {
    true
}

// ------------------------------------------------------------------
// 終わり方
// ------------------------------------------------------------------
/// 終わり方を確かめている最中か。確かめの窓を出しているあいだに、もう一度
/// 「閉じて」が来ても(× を続けて押した・`stop.bat` が頼んだ)窓を重ねません。
static CONFIRMING: AtomicBool = AtomicBool::new(false);

/// × の確かめの窓のボタン。
const QUIT_YES: &str = "終了する";
const QUIT_NO: &str = "やめる";

/// × の確かめの窓で「終了する」を押したか。**はっきり「終了する」のときだけ真。**
///
/// 窓の答えの読み方を部品まかせにしません ── 窓が出せなかった・窓の × で
/// 閉じた・知らない答え は、どれも「やめる」(終わらない)。確かめが黙って
/// 「はい」になると、変換の途中で落ちて中途半端なCSVが残ります。
fn chose_quit(answer: &MessageDialogResult) -> bool {
    match answer {
        MessageDialogResult::Custom(label) => label == QUIT_YES,
        // ボタンの名前を出せない環境では OK / キャンセルで返ります
        MessageDialogResult::Ok => true,
        _ => false,
    }
}

/// 窓の × を押した。**画面の「終了」と同じ確認を通ります**(変換中なら訊く)。
/// 窓を出さずに答える(押す人のいない確かめで止まらないように)。
///
/// `XLCSV_QUIET=1`(契約確認の試験)と、ランチャー管理下のときです。
fn quiet() -> bool {
    control::launcher()
        || std::env::var("XLCSV_QUIET")
            .map(|v| v.trim() == "1")
            .unwrap_or(false)
}

fn confirm_close(app: AppHandle) {
    if CONFIRMING.swap(true, Ordering::SeqCst) {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        return;
    }
    thread::spawn(move || {
        let runner = xlcsv_core::jobs::runner();
        if !runner.running() {
            exit_soon(app);
            return;
        }
        // 変換中。**訊いてから**にします(途中で落とすと半分書いたCSVが残ります)
        let job = runner.snapshot();
        let message = format!(
            "変換中です。\n\n{}/{} 本まで進んでいます。中止して終了しますか?",
            job["done"], job["total"]
        );
        if quiet() {
            // 訊く相手がいません。**中断はしません** ── 変換中なら
            // そのまま動かし続けます(止めたいときは --stop --force)
            xlcsv_core::log::info("変換中なので窓を閉じません(訊く相手がいません)");
            CONFIRMING.store(false, Ordering::SeqCst);
            return;
        }
        let answer = app
            .dialog()
            .message(message)
            .title(TITLE)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                QUIT_YES.into(),
                QUIT_NO.into(),
            ))
            .blocking_show_with_result();
        if chose_quit(&answer) {
            runner.cancel();
            exit_soon(app);
        } else {
            CONFIRMING.store(false, Ordering::SeqCst);
        }
    });
}

fn exit_soon(app: AppHandle) {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(1200));
        app.exit(0);
    });
}

/// コンソールから起こされたとき(`start.bat`・`--status`)は、そのコンソールへ
/// 書けるようにする。
///
/// **向け先があるときは呼びません。** `AttachConsole` は、ファイルや
/// パイプへ向けてあった標準出力を**そのコンソールへ付け替えてしまいます**
/// ── `exe --status > ファイル` が空になり、ランチャーにも ready が
/// 届かなくなります(連携契約 v1 §10。Actions で実際に空になりました)。
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
    };
    unsafe {
        let now = GetStdHandle(STD_OUTPUT_HANDLE);
        if !now.is_null() && now != INVALID_HANDLE_VALUE {
            return; // すでに向け先がある(ファイル・パイプ・コンソール)
        }
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    let root = app_root();
    xlcsv_core::log::start(&root);
    xlcsv_core::log::info(format!(
        "起動 版{} 置き場所={}",
        env!("CARGO_PKG_VERSION"),
        root.display()
    ));

    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|one| one == flag);
    // 連携契約 v1 §2: `--launcher-protocol 1` のときだけランチャー管理下。
    // このとき窓もブラウザも自分では出さず、通知(JSON Lines)で伝えます
    control::set_launcher(
        args.iter()
            .position(|one| one == "--launcher-protocol")
            .and_then(|at| args.get(at + 1))
            .map(|v| v == "1")
            .unwrap_or(false),
    );
    control::set_root(&root);

    // **窓のアプリは、そのままでは文字が出ません。**
    // `windows_subsystem = "windows"` で作っているので、コンソールから
    // 動かしても親のコンソールに繋がりません ── 文字で答える用のときだけ
    // 繋ぎ直します。**向け先があるものは触りません**(連携契約 v1 §10:
    // 標準出力がパイプ・ファイルなら、そのまま使う)
    #[cfg(windows)]
    if has("--status")
        || has("--stop")
        || has("--version")
        || has("--convert")
        || has("--compare")
        || has("--compare-books")
        || has("--console")
    {
        attach_console();
    }

    if has("--version") {
        control::out_line(&format!("{TITLE} {}", env!("CARGO_PKG_VERSION")));
        return;
    }
    // 連携契約 v1 §5: 0 = 使える / 2 = 準備中 / 1 = 動いていない
    if has("--status") {
        let (line, code) = control::status(has("--text"));
        control::out_line(&line);
        std::process::exit(code);
    }
    // 連携契約 v1 §6: 0 = 止めた / 3 = 処理中・未保存で止めなかった / 1 = 失敗
    if has("--stop") {
        let (line, code) = control::stop(has("--force"));
        control::out_line(&line);
        std::process::exit(code);
    }

    // **窓を出さずに済む仕事**(変換・出力の比べ)。実物のブックで
    // 「いまの版」と「新しい版」をくらべるために足しました
    // (`docs/実物のブックで比べる.md`)
    if let Some(code) = xlcsv_core::cli::run(&root, &args) {
        std::process::exit(code);
    }

    // `--browser` は窓を出しません(ブラウザで開きます)
    if has("--browser") {
        xlcsv_core::browser::run_with(root, &args);
    }

    // ここから下はデスクトップ版(窓)。**ポートを開きません**
    let held = place::take_instance_lock(&root);
    if held.is_some() {
        control::begin(&root, "desktop");
    } else if control::wait_ready(Duration::from_secs(10)).mode.as_deref() == Some("browser") {
        // 連携契約 v1 §3: 別のモードが動いている
        let text = "ブラウザ版がもう動いています。先に終わらせてください。";
        xlcsv_core::log::warn(text);
        control::emit_error("desktop", "already_running_other_mode", text);
        if !control::launcher() {
            eprintln!("{text}");
        }
        std::process::exit(2);
    } else if control::launcher() {
        // 同じモードが動いている: 動いている方の ready(reused)を出して終わる
        std::process::exit(xlcsv_core::browser::reused("desktop"));
    }
    let holding = held.is_some();
    if let Some(lock) = held {
        Box::leak(Box::new(lock)); // 終わるまで握っておきます
    }

    // 変換が走っているあいだは止めません(連携契約 v1 §6)
    control::set_busy_probe(|| xlcsv_core::jobs::runner().running());

    // **口は1つ**(`xlcsv-core` の Axum Router)。窓はそれを
    // **ソケットを開かずに**呼びます ── ポートの取り合いもファイアウォールの
    // 警告もありません。ブラウザ版は同じ Router を待ち受けに載せます
    let routes = web::router(web::Shared::new(root.clone()));

    let app = tauri::Builder::default()
        // 2つ目を開こうとしたら、開いている窓を前に出すだけ
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol(SCHEME, move |_ctx, request, responder| {
            let routes = routes.clone();
            // 要求ごとに別のスレッドで答えます(画面は心拍・進捗・操作を同時に出します)。
            // Router は非同期なので、そのスレッドの中だけで回します
            thread::spawn(move || {
                let turn = tokio::runtime::Builder::new_current_thread()
                    .build()
                    .expect("応答の仕組みを作れません");
                responder.respond(turn.block_on(web::call(&routes, request)));
            });
        })
        .invoke_handler(tauri::generate_handler![close_window, is_desktop])
        .on_window_event(move |window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    confirm_close(window.app_handle().clone());
                }
            }
        })
        .setup(move |app| {
            if !holding {
                // すでに1つ動いています(窓を前に出すのは single-instance の仕事)
                app.handle().exit(0);
                return Ok(());
            }
            // `--stop` で止まるとき(未保存・処理中が無いと確かめたあと): 窓を閉じて終わる
            let handle = app.handle().clone();
            control::set_exit_hook(move || handle.exit(0));
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(app_url("/")))
                .title(TITLE)
                .inner_size(1280.0, 860.0)
                .min_inner_size(960.0, 640.0)
                .center()
                // **ファイルの落下は Tauri に受けさせます。**
                // ブラウザ(HTML)の落下は中身しか渡してくれませんが、こちらは
                // **本当の場所**が取れます ── 写さずにその場で読めるので、
                // コピーも「1本 50MB まで」の上限もありません
                // (画面側は `app/static/js/desktop.js` が受け取ります)
                .on_navigation(|url| {
                    // アプリの外のページは窓の中で開きません
                    is_app_url(url)
                })
                .build()?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("アプリを組み立てられませんでした");

    app.run(move |_app, event| {
        if let RunEvent::Exit = event {
            // 標準入力を閉じて Python に終わってもらいます。終わらなければ止めます
            control::finish();
            xlcsv_core::log::info("終了しました");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 画面の宛先はosで決まる() {
        let url = app_url("/api/health?x=1");
        assert!(is_app_url(&url));
        assert!(url.as_str().ends_with("/api/health?x=1"));
        // 社内サイトや外のページは窓の中で開かない
        assert!(!is_app_url(&"http://example.com/".parse().unwrap()));
        assert!(!is_app_url(&"https://nlm.example.jp/view".parse().unwrap()));
    }

    #[test]
    fn 終了の確かめは終了するを押したときだけ終わる() {
        assert!(chose_quit(&MessageDialogResult::Custom(QUIT_YES.into())));
        assert!(chose_quit(&MessageDialogResult::Ok));
        // やめる・窓の × で閉じた・知らない答え は、どれも終わらない
        assert!(!chose_quit(&MessageDialogResult::Custom(QUIT_NO.into())));
        assert!(!chose_quit(&MessageDialogResult::Cancel));
        assert!(!chose_quit(&MessageDialogResult::Custom("".into())));
    }

    #[test]
    fn ツールの置き場所と錠() {
        // 環境変数を触るので1つの試験にまとめます(試験は並んで走ります)
        let dir = std::env::temp_dir().join(format!("xlcsv_desktop_test_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(
            dir.join("config").join("app.json"),
            r#"{"local_dir_name": "変換器テスト"}"#,
        )
        .unwrap();
        std::env::remove_var("XLCSV_LOCAL_DIR");
        assert!(place::log_hint(&dir).contains("変換器テスト"));

        // `XLCSV_ROOT` は config/app.json が居るときだけ効く
        let 空 = dir.join("からっぽ");
        std::fs::create_dir_all(&空).unwrap();
        std::env::set_var("XLCSV_ROOT", &空);
        assert_ne!(app_root(), 空, "config/app.json が無いフォルダは使わない");
        std::env::set_var("XLCSV_ROOT", &dir);
        assert_eq!(app_root(), dir, "config/app.json が居れば使う");
        std::env::remove_var("XLCSV_ROOT");

        std::env::set_var("XLCSV_LOCAL_DIR", dir.join("local"));

        // 入れ子: 1つ下に新しい中身があれば、そちらで動かす
        let nest = dir.join("excel-layout-csv-converter-main");
        std::fs::create_dir_all(nest.join("config")).unwrap();
        std::fs::create_dir_all(nest.join("config")).unwrap();
        std::fs::write(nest.join("config").join("app.json"), "{}").unwrap();
        std::fs::write(
            dir.join("config").join("app.json"),
            r#"{"local_dir_name": "変換器テスト", "version": "1.12.0"}"#,
        )
        .unwrap();
        std::fs::write(
            nest.join("config").join("app.json"),
            r#"{"version": "1.15.2"}"#,
        )
        .unwrap();
        assert_eq!(newer_inside(&dir).as_deref(), Some(nest.as_path()));
        std::env::set_var("XLCSV_ROOT", &dir);
        assert_eq!(app_root(), nest, "新しい中身が1つ下にあればそちらを使う");
        assert_eq!(
            std::env::var("XLCSV_INSIDE_FROM").unwrap(),
            dir.to_string_lossy(),
            "どこから移ったかを Python へ伝える"
        );
        // 古い中身・同じ版は選ばない(わざと脇に置いたものを巻き込まない)
        std::fs::write(
            nest.join("config").join("app.json"),
            r#"{"version": "1.11.0"}"#,
        )
        .unwrap();
        assert_eq!(newer_inside(&dir), None, "古い中身は選ばない");
        assert_eq!(app_root(), dir);
        std::env::remove_var("XLCSV_ROOT");
        std::env::remove_var("XLCSV_INSIDE_FROM");
        std::fs::remove_dir_all(&nest).unwrap();

        // 錠そのものの試験は core(`place::take_instance_lock`)にあります
        std::env::remove_var("XLCSV_LOCAL_DIR");
    }
}
