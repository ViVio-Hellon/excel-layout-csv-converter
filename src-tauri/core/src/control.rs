//! 連携契約 v1(ランチャー ⇔ 業務ツール)の、ツール側の仕組み。
//!
//! 見本(all-lines-graph-analysis の `core/src/control.rs`)と同じ形にしてあります。
//!
//! ```text
//! 動いている exe(デスクトップ版・ブラウザ版のどちらか1つ)
//!   runtime\state.json        pid・起動時刻・モード・URL・状態(starting / ready / busy)
//!   runtime\stop_request.json を 0.3 秒ごとに見る → runtime\stop_reply.json に 0 / 3 を書く
//!   画面からの知らせ(/api/client/state): ページごとの「保存していない変更」と生存の合図
//!
//! 別に起こした exe
//!   --status   state.json と pid(起動時刻つき)で答える
//!   --stop     stop_request.json を置いて答えを待つ(--force は答えが無ければ pid を落とす)
//! ```
//!
//! - デスクトップ版はポートを開かないので、停止の頼みは HTTP ではなくファイルで受けます
//!   (この端末の利用者のフォルダの中だけ。外からは頼めません)。両モードで同じ通り道
//! - 標準出力には通知だけを書き、書けなくても止まりません(`println!` は使いません)
//! - 見回りの間隔が大きく空いたらスリープとみなし、そのぶんを無操作の時間に数えません

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use serde_json::{json, Map, Value};

use crate::{app_config, log, place};

pub const PROTOCOL: i64 = 1;
/// 画面からの合図がこれだけ途切れたら、その画面は無いとみなす
const PAGE_LAPSE: Duration = Duration::from_secs(180);
/// 最後の合図が「裏」(ブラウザが裏のタブを休ませて合図が止まる)なら、ここまで待つ
const HIDDEN_LAPSE: Duration = Duration::from_secs(12 * 60 * 60);
/// ブラウザ版: 画面が1つも無くなってから終わるまで(読み直し・行き来で終わらないように)
const EMPTY_GRACE: Duration = Duration::from_secs(15);
/// 見回りの間がこれより空いたらスリープとみなす
const SLEEP_GAP: Duration = Duration::from_secs(10);
/// デスクトップ版: 画面から知らせが来なくても、これだけ経てば ready を出す
const DESKTOP_READY_FALLBACK: Duration = Duration::from_secs(20);

// ----------------------------------------------------------------------
// 標準出力(通知・--status・--stop の答え)。書けなくても止まらない
// ----------------------------------------------------------------------
pub fn out_line(text: &str) {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(text.as_bytes());
    let _ = lock.write_all(b"\n");
    let _ = lock.flush();
}

static LAUNCHER: AtomicBool = AtomicBool::new(false);

/// `--launcher-protocol 1` で起こされたか(ブラウザ・エラーの窓を自分では出さない)
pub fn launcher() -> bool {
    LAUNCHER.load(Ordering::SeqCst)
}

pub fn set_launcher(on: bool) {
    LAUNCHER.store(on, Ordering::SeqCst);
}

/// ランチャーへの通知(JSON Lines)。ランチャー管理下のときだけ書く
pub fn emit(event: &str, mode: &str, pid: u32, extra: Value) {
    if !launcher() {
        return;
    }
    let mut m = Map::new();
    m.insert("protocol".into(), json!(PROTOCOL));
    m.insert("event".into(), json!(event));
    m.insert("app_id".into(), json!(app_config::APP_ID));
    m.insert("mode".into(), json!(mode));
    m.insert("pid".into(), json!(pid));
    m.insert("version".into(), json!(app_config::VERSION));
    if let Value::Object(x) = extra {
        for (k, v) in x {
            m.insert(k, v);
        }
    }
    out_line(&serde_json::to_string(&Value::Object(m)).unwrap_or_default());
}

pub fn emit_error(mode: &str, code: &str, message: &str) {
    emit(
        "error",
        mode,
        std::process::id(),
        json!({"code": code, "message": message}),
    );
}

// ----------------------------------------------------------------------
// 置き場所(この端末の runtime フォルダ)
// ----------------------------------------------------------------------
static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// ツールの置き場所を覚える(`--status` / `--stop` / 起動のはじめに呼ぶ)
pub fn set_root(root: &Path) {
    let _ = ROOT.set(root.to_path_buf());
}

fn runtime_dir() -> PathBuf {
    let root = ROOT.get().cloned().unwrap_or_else(|| PathBuf::from("."));
    let dir = place::local_root(&root).join("runtime");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn state_file() -> PathBuf {
    runtime_dir().join("state.json")
}
fn request_file() -> PathBuf {
    runtime_dir().join("stop_request.json")
}
fn reply_file() -> PathBuf {
    runtime_dir().join("stop_reply.json")
}

fn write_json(path: &Path, v: &Value) {
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec(v).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// 1回限りの合言葉(停止の頼みが、いま動いている版のものかを見るため)
fn random_id() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let here = &now as *const u128 as usize;
    format!("{:x}{:x}{:x}", now, std::process::id(), here)
}

// ----------------------------------------------------------------------
// プロセス(pid は起動時刻と組で確かめる。番号の使い回し対策)
// ----------------------------------------------------------------------
pub mod process {
    /// 起動時刻(OS の値そのまま)。動いていなければ None
    #[cfg(windows)]
    pub fn started(pid: u32) -> Option<u64> {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
            fn GetProcessTimes(
                h: *mut c_void,
                c: *mut u64,
                e: *mut u64,
                k: *mut u64,
                u: *mut u64,
            ) -> i32;
            fn GetExitCodeProcess(h: *mut c_void, code: *mut u32) -> i32;
            fn CloseHandle(h: *mut c_void) -> i32;
        }
        unsafe {
            let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
            if h.is_null() {
                return None;
            }
            let (mut c, mut e, mut k, mut u, mut code) = (0u64, 0u64, 0u64, 0u64, 0u32);
            let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) != 0;
            let alive = GetExitCodeProcess(h, &mut code) != 0 && code == 259; // STILL_ACTIVE
            CloseHandle(h);
            if ok && alive {
                Some(c)
            } else {
                None
            }
        }
    }

    #[cfg(not(windows))]
    pub fn started(pid: u32) -> Option<u64> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let rest = stat.rsplit_once(')')?.1;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if fields.first() == Some(&"Z") {
            return None; // 終わったが親が片付けていない
        }
        fields.get(19)?.parse().ok()
    }

    /// 確かめた pid を落とす(`--stop --force`)
    #[cfg(windows)]
    pub fn kill(pid: u32) -> bool {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
            fn TerminateProcess(h: *mut c_void, code: u32) -> i32;
            fn CloseHandle(h: *mut c_void) -> i32;
        }
        unsafe {
            let h = OpenProcess(0x0001, 0, pid); // PROCESS_TERMINATE
            if h.is_null() {
                return false;
            }
            let ok = TerminateProcess(h, 1) != 0;
            CloseHandle(h);
            ok
        }
    }

    #[cfg(not(windows))]
    pub fn kill(pid: u32) -> bool {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe { kill(pid as i32, 9) == 0 }
    }
}

// ----------------------------------------------------------------------
// 動いている側
// ----------------------------------------------------------------------
struct Page {
    last_seen: SystemTime,
    dirty: bool,
    closed: bool,
    /// 最後の合図のとき、画面が裏にあったか(visibilitychange)
    hidden: bool,
}

/// 画面がまだあるとみなすか。最後の合図が表なら3分、裏なら12時間まで待つ
fn page_live(p: &Page, now: SystemTime) -> bool {
    !p.closed && age(now, p.last_seen) < if p.hidden { HIDDEN_LAPSE } else { PAGE_LAPSE }
}

/// ブラウザ版を終えてよいか(画面が無くなってから少し待つ)。処理中・未保存なら終えない
fn browser_should_end(l: &mut Live, now: SystemTime) -> bool {
    if l.mode != "browser" || !l.ever_page {
        return false;
    }
    if l.pages.values().any(|p| page_live(p, now)) {
        l.empty_since = None;
        return false;
    }
    let since = *l.empty_since.get_or_insert(now);
    let unsaved = l.pages.values().any(|p| !p.closed && p.dirty);
    age(now, since) > EMPTY_GRACE && !busy_now(l, now) && !unsaved
}

struct Live {
    mode: String,
    url: String,
    nonce: String,
    started: u64,
    ready: bool,
    started_at: SystemTime,
    pages: HashMap<String, Page>,
    ever_page: bool,
    empty_since: Option<SystemTime>,
    test_busy: bool,
    stopping: bool,
    last_written: String,
}

static LIVE: OnceLock<Mutex<Live>> = OnceLock::new();
static INFLIGHT: AtomicUsize = AtomicUsize::new(0);
type ExitHook = Box<dyn Fn() + Send + Sync>;
static EXIT_HOOK: OnceLock<Mutex<Option<ExitHook>>> = OnceLock::new();
type BusyProbe = Box<dyn Fn() -> bool + Send + Sync>;
static BUSY_PROBE: OnceLock<Mutex<Option<BusyProbe>>> = OnceLock::new();

fn live() -> Option<std::sync::MutexGuard<'static, Live>> {
    LIVE.get()
        .map(|m| m.lock().unwrap_or_else(|e| e.into_inner()))
}

/// 変換・書き出しなど、**止めてはいけない処理**の間だけ持つ
pub struct Busy;

impl Busy {
    pub fn start() -> Busy {
        INFLIGHT.fetch_add(1, Ordering::SeqCst);
        Busy
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        INFLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// いま処理中か(画面の口から見るため)
pub fn working() -> bool {
    INFLIGHT.load(Ordering::SeqCst) > 0 || probe_busy()
}

/// **変換が走っているか**を訊く手だてを登録する。
///
/// 変換そのものは、いまはまだ Python 側(`converter/jobs.py`)が走らせて
/// いるので、`--stop` の判断には**向こうに訊いた答え**も混ぜます。
/// (第5段で Python を外したら、`Busy` だけで足りるようになります)
pub fn set_busy_probe(f: impl Fn() -> bool + Send + Sync + 'static) {
    let cell = BUSY_PROBE.get_or_init(|| Mutex::new(None));
    *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
}

fn probe_busy() -> bool {
    BUSY_PROBE
        .get()
        .and_then(|cell| {
            cell.lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .map(|f| f())
        })
        .unwrap_or(false)
}

/// 終わり方(窓を閉じる・待ち受けを止める)を登録する
pub fn set_exit_hook(f: impl Fn() + Send + Sync + 'static) {
    let cell = EXIT_HOOK.get_or_init(|| Mutex::new(None));
    *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
}

/// 画面から「アプリを終了」を押されたときの終わり方(登録された手順)
pub fn shutdown() {
    run_exit_hook();
}

fn run_exit_hook() {
    if let Some(cell) = EXIT_HOOK.get() {
        if let Some(f) = cell.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            f();
            return;
        }
    }
    std::process::exit(0);
}

/// 起動を始めた(錠を握ったあと)。見回りを始める
pub fn begin(root: &Path, mode: &str) {
    set_root(root);
    let pid = std::process::id();
    let test_busy = launcher()
        && std::env::var("LAUNCHER_CONTRACT_TEST_BUSY")
            .map(|v| v.trim() == "1")
            .unwrap_or(false);
    let l = Live {
        mode: mode.into(),
        url: String::new(),
        nonce: random_id(),
        started: process::started(pid).unwrap_or(0),
        ready: false,
        started_at: SystemTime::now(),
        pages: HashMap::new(),
        ever_page: false,
        empty_since: None,
        test_busy,
        stopping: false,
        last_written: String::new(),
    };
    if LIVE.set(Mutex::new(l)).is_err() {
        return;
    }
    let _ = std::fs::remove_file(request_file());
    let _ = std::fs::remove_file(reply_file());
    if test_busy {
        log::info("試験のため、起動直後から処理中として振る舞います(LAUNCHER_CONTRACT_TEST_BUSY)");
    }
    write_state();
    std::thread::spawn(watch);
}

/// ブラウザ版: 待ち受けを始めた → ready
pub fn ready_browser(url: &str) {
    if let Some(mut l) = live() {
        l.url = url.into();
        l.ready = true;
    }
    write_state();
    emit(
        "ready",
        "browser",
        std::process::id(),
        json!({"url": url, "reused": false}),
    );
}

fn ready_desktop_once() {
    let fire = match live() {
        Some(mut l) if !l.ready && l.mode == "desktop" => {
            l.ready = true;
            true
        }
        _ => false,
    };
    if fire {
        write_state();
        emit(
            "ready",
            "desktop",
            std::process::id(),
            json!({"reused": false}),
        );
    }
}

/// 画面からの知らせ(`/api/client/state`)
pub fn client_report(page: &str, dirty: bool, closed: bool, hidden: bool) {
    if page.is_empty() {
        return;
    }
    let desktop = {
        let Some(mut l) = live() else { return };
        l.ever_page = true;
        l.pages.insert(
            page.into(),
            Page {
                last_seen: SystemTime::now(),
                dirty,
                closed,
                hidden,
            },
        );
        if closed {
            log::info(format!(
                "画面が閉じました(残り {})",
                l.pages.values().filter(|p| !p.closed).count()
            ));
        }
        l.mode == "desktop"
    };
    if desktop && !closed {
        ready_desktop_once();
    }
    write_state();
}

/// (止めてよいか, 理由)。分からないときも止めてよくない
fn assess(l: &Live, now: SystemTime) -> (bool, String) {
    if l.test_busy {
        return (
            false,
            "処理中です(契約確認の試験)。終わってから止めてください。".into(),
        );
    }
    if INFLIGHT.load(Ordering::SeqCst) > 0 {
        return (false, "変換の途中です。終わってから止めてください。".into());
    }
    let live_pages: Vec<&Page> = l.pages.values().filter(|p| page_live(p, now)).collect();
    if live_pages.iter().any(|p| p.dirty) {
        return (
            false,
            "保存していない設定があります。画面で保存するか、変更を捨ててから止めてください。"
                .into(),
        );
    }
    // 窓はあるのに**画面が答えない**とき(いちど答えた画面が黙った)は、
    // 未保存があるか分からないので止めません。
    // ただし**一度も答えていない**なら、まだ何も打てていないので止めてよい
    // ── 本体(Python)が起きられず、やることの画面が出ていないときです
    if l.mode == "desktop" && l.ever_page && live_pages.is_empty() {
        return (
            false,
            "画面が答えないため、保存していない設定があるか分かりません。窓を確かめてください。"
                .into(),
        );
    }
    (true, String::new())
}

fn age(now: SystemTime, then: SystemTime) -> Duration {
    now.duration_since(then).unwrap_or_default()
}

fn busy_now(l: &Live, now: SystemTime) -> bool {
    if l.test_busy || INFLIGHT.load(Ordering::SeqCst) > 0 || probe_busy() {
        return true;
    }
    l.pages.values().any(|p| p.dirty && page_live(p, now))
}

fn write_state() {
    let Some(mut l) = live() else { return };
    let now = SystemTime::now();
    let state = if !l.ready {
        "starting"
    } else if busy_now(&l, now) {
        "busy"
    } else {
        "ready"
    };
    let v = json!({
        "app_id": app_config::APP_ID, "pid": std::process::id(), "started": l.started,
        "mode": l.mode, "url": l.url, "state": state, "nonce": l.nonce,
        "version": app_config::VERSION,
    });
    let text = v.to_string();
    if text != l.last_written {
        write_json(&state_file(), &v);
        l.last_written = text;
    }
}

/// 終わるときに状態を片付ける(この exe が書いたものだけ)
pub fn finish() {
    if let Some(v) = read_json(&state_file()) {
        if v["pid"].as_u64() == Some(std::process::id() as u64) {
            let _ = std::fs::remove_file(state_file());
        }
    }
}

fn watch() {
    let mut last_tick = SystemTime::now();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = SystemTime::now();
        let gap = age(now, last_tick);
        last_tick = now;
        let mut shutdown = None;
        {
            let Some(mut l) = live() else { return };
            if l.stopping {
                continue;
            }
            if gap > SLEEP_GAP {
                // スリープから戻った: 眠っていた時間を無操作に数えない
                for p in l.pages.values_mut() {
                    p.last_seen += gap;
                }
                if let Some(t) = l.empty_since.as_mut() {
                    *t += gap;
                }
                log::info(format!(
                    "スリープから戻ったとみなしました({} 秒)",
                    gap.as_secs()
                ));
            }
            let fallback =
                l.mode == "desktop" && !l.ready && age(now, l.started_at) > DESKTOP_READY_FALLBACK;
            if browser_should_end(&mut l, now) {
                l.stopping = true;
                shutdown = Some("ブラウザの画面が閉じられたので終わります");
            }
            drop(l);
            if fallback {
                ready_desktop_once();
            }
        }
        if let Some(why) = shutdown {
            log::info(why);
            finish();
            run_exit_hook();
            continue;
        }
        handle_request();
        write_state();
    }
}

fn handle_request() {
    let Some(req) = read_json(&request_file()) else {
        return;
    };
    let _ = std::fs::remove_file(request_file());
    let id = req["id"].as_str().unwrap_or("").to_string();
    let force = req["force"].as_bool().unwrap_or(false);
    let (ok, nonce_ok, why) = {
        let Some(l) = live() else { return };
        let (ok, why) = assess(&l, SystemTime::now());
        (ok, req["nonce"].as_str() == Some(l.nonce.as_str()), why)
    };
    if !nonce_ok {
        write_json(
            &reply_file(),
            &json!({"id": id, "code": 1, "message": "停止の頼みが、いま動いている版のものではありません。"}),
        );
        return;
    }
    if force || ok {
        log::info(if force {
            "強制終了の頼みを受けて終わります"
        } else {
            "停止の頼みを受けて終わります"
        });
        write_json(
            &reply_file(),
            &json!({"id": id, "code": 0, "message": "終了します。"}),
        );
        if let Some(mut l) = live() {
            l.stopping = true;
        }
        finish();
        if force {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(5));
                std::process::exit(0);
            });
        }
        run_exit_hook();
    } else {
        log::info(format!("停止の頼みを断りました: {why}"));
        write_json(&reply_file(), &json!({"id": id, "code": 3, "message": why}));
    }
}

// ----------------------------------------------------------------------
// 別に起こした exe の側(--status / --stop / 2つ目の起動)
// ----------------------------------------------------------------------
#[derive(Debug, Clone)]
pub struct Seen {
    /// stopped / starting / ready / busy
    pub state: String,
    pub mode: Option<String>,
    pub pid: Option<u32>,
    pub url: String,
    nonce: String,
}

/// いま動いているもの(state.json と pid・起動時刻で確かめる)
pub fn seen() -> Seen {
    let stopped = Seen {
        state: "stopped".into(),
        mode: None,
        pid: None,
        url: String::new(),
        nonce: String::new(),
    };
    let file = read_json(&state_file());
    let valid = file.as_ref().and_then(|v| {
        let pid = v["pid"].as_u64()? as u32;
        let started = v["started"].as_u64()?;
        (process::started(pid) == Some(started)).then_some((pid, v))
    });
    match valid {
        Some((pid, v)) => Seen {
            state: v["state"].as_str().unwrap_or("starting").into(),
            mode: v["mode"].as_str().map(str::to_string),
            pid: Some(pid),
            url: v["url"].as_str().unwrap_or("").into(),
            nonce: v["nonce"].as_str().unwrap_or("").into(),
        },
        None => {
            if file.is_some() {
                // 前に落ちた残り。確かめて片付ける
                let _ = std::fs::remove_file(state_file());
                log::info("前の起動の状態ファイルが残っていたので片付けました(異常終了の後始末)");
            }
            stopped
        }
    }
}

/// 準備ができるまで待つ(2つ目の起動・`--stop`)
pub fn wait_ready(limit: Duration) -> Seen {
    let end = SystemTime::now() + limit;
    loop {
        let s = seen();
        if s.state != "starting" || SystemTime::now() > end {
            return s;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn mode_label(mode: Option<&str>) -> &'static str {
    match mode {
        Some("browser") => "ブラウザ版",
        Some("desktop") => "デスクトップ版",
        _ => "",
    }
}

/// `--status`。(標準出力の1行, 終了コード)
pub fn status(text: bool) -> (String, i32) {
    let s = seen();
    let label = mode_label(s.mode.as_deref());
    let (message, code) = match s.state.as_str() {
        "ready" if s.mode.as_deref() == Some("browser") => {
            (format!("ブラウザ版が使えます({})", s.url), 0)
        }
        "ready" => (format!("{label}が使えます"), 0),
        "busy" if s.mode.as_deref() == Some("browser") => (
            format!(
                "ブラウザ版が使えます(処理中か、保存していない設定があります)({})",
                s.url
            ),
            0,
        ),
        "busy" => (
            format!("{label}が使えます(処理中か、保存していない設定があります)"),
            0,
        ),
        "starting" => (
            format!(
                "{}準備中です",
                if label.is_empty() {
                    String::new()
                } else {
                    format!("{label}の")
                }
            ),
            2,
        ),
        _ => ("動いていません".to_string(), 1),
    };
    if text {
        return (message, code);
    }
    let mut m = Map::new();
    m.insert("protocol".into(), json!(PROTOCOL));
    m.insert("app_id".into(), json!(app_config::APP_ID));
    m.insert("state".into(), json!(s.state));
    m.insert("mode".into(), json!(s.mode));
    m.insert("pid".into(), json!(s.pid));
    if s.mode.as_deref() == Some("browser") && !s.url.is_empty() {
        m.insert("url".into(), json!(s.url));
    }
    m.insert("message".into(), json!(message));
    (
        serde_json::to_string(&Value::Object(m)).unwrap_or_default(),
        code,
    )
}

fn wait_gone(pid: u32, started: Option<u64>, limit: Duration) -> bool {
    let end = SystemTime::now() + limit;
    while SystemTime::now() < end {
        let now = process::started(pid);
        if now.is_none() || (started.is_some() && now != started) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

/// `--stop`。(標準出力の1行, 終了コード 0 / 3 / 1)
pub fn stop(force: bool) -> (String, i32) {
    let s = wait_ready(Duration::from_secs(if force { 3 } else { 10 }));
    if s.state == "stopped" {
        return ("動いていません(止める必要はありません)。".into(), 0);
    }
    let Some(pid) = s.pid else {
        return (
            "起動の途中で、止める相手を確かめられませんでした。少し待ってからもう一度止めてください。".into(),
            1,
        );
    };
    let started = process::started(pid);
    let label = mode_label(s.mode.as_deref());
    let id = random_id();
    let _ = std::fs::remove_file(reply_file());
    write_json(
        &request_file(),
        &json!({"id": id, "force": force, "nonce": s.nonce, "by": std::process::id()}),
    );
    let end = SystemTime::now() + Duration::from_secs(if force { 5 } else { 10 });
    let mut reply = None;
    while SystemTime::now() < end {
        if let Some(r) = read_json(&reply_file()) {
            if r["id"].as_str() == Some(id.as_str()) {
                let _ = std::fs::remove_file(reply_file());
                reply = Some(r);
                break;
            }
        }
        if process::started(pid).is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_file(request_file());
    match reply.as_ref().and_then(|r| r["code"].as_i64()) {
        Some(3) => (
            reply.unwrap()["message"]
                .as_str()
                .unwrap_or("処理中のため止めませんでした。")
                .to_string(),
            3,
        ),
        Some(0) | None => {
            if wait_gone(pid, started, Duration::from_secs(20)) {
                log::info(format!(
                    "{label}を止めました(pid {pid}{})",
                    if force { "・強制" } else { "" }
                ));
                return (format!("{label}を終了しました。"), 0);
            }
            if force && process::kill(pid) && wait_gone(pid, started, Duration::from_secs(10)) {
                log::warn(format!("{label}が答えないので落としました(pid {pid})"));
                return (format!("{label}が答えないので強制終了しました。"), 0);
            }
            if reply.is_some() {
                (
                    format!("{label}は終了の手続きをしましたが、まだ動いています。"),
                    1,
                )
            } else {
                (
                    format!("{label}が答えません(固まっているかもしれません)。強制終了するときは --stop --force で止めてください。"),
                    1,
                )
            }
        }
        Some(_) => (
            reply.unwrap()["message"]
                .as_str()
                .unwrap_or("止められませんでした。")
                .to_string(),
            1,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(test_busy: bool) -> Live {
        Live {
            mode: "browser".into(),
            url: String::new(),
            nonce: String::new(),
            started: 0,
            ready: true,
            started_at: SystemTime::now(),
            pages: HashMap::new(),
            ever_page: true,
            empty_since: None,
            test_busy,
            stopping: false,
            last_written: String::new(),
        }
    }

    fn page(
        l: &mut Live,
        id: &str,
        ago: Duration,
        now: SystemTime,
        dirty: bool,
        closed: bool,
        hidden: bool,
    ) {
        l.pages.insert(
            id.into(),
            Page {
                last_seen: now - ago,
                dirty,
                closed,
                hidden,
            },
        );
    }

    /// 画面が無くなったと判断してから、待ち時間(15秒)を過ぎたときに終えるか
    fn ends(l: &mut Live, now: SystemTime) -> bool {
        if browser_should_end(l, now) {
            return true;
        }
        browser_should_end(l, now + EMPTY_GRACE + Duration::from_secs(1))
    }

    const MIN: u64 = 60;
    const HOUR: u64 = 60 * MIN;

    #[test]
    fn 表の画面は3分で閉じたとみなす() {
        let now = SystemTime::now();
        let mut l = live(false);
        page(
            &mut l,
            "a",
            Duration::from_secs(2 * MIN),
            now,
            false,
            false,
            false,
        );
        assert!(!ends(&mut l, now), "表で2分なら、まだ開いている");
        let mut l = live(false);
        page(
            &mut l,
            "a",
            Duration::from_secs(4 * MIN),
            now,
            false,
            false,
            false,
        );
        assert!(ends(&mut l, now), "表で3分を過ぎたら閉じたとみなす");
    }

    #[test]
    fn 裏の画面は12時間まで待つ() {
        let now = SystemTime::now();
        let mut l = live(false);
        page(
            &mut l,
            "a",
            Duration::from_secs(4 * MIN),
            now,
            false,
            false,
            true,
        );
        assert!(!ends(&mut l, now), "裏なら3分では終わらない");
        let mut l = live(false);
        page(
            &mut l,
            "a",
            Duration::from_secs(12 * HOUR + MIN),
            now,
            false,
            false,
            true,
        );
        assert!(ends(&mut l, now), "裏で12時間を過ぎたら閉じたとみなす");
    }

    #[test]
    fn 閉じた知らせは猶予のあとで終わる() {
        let now = SystemTime::now();
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(1), now, false, true, true);
        assert!(
            !browser_should_end(&mut l, now),
            "閉じた知らせのすぐあとは待つ(画面の行き来)"
        );
        assert!(
            browser_should_end(&mut l, now + EMPTY_GRACE + Duration::from_secs(1)),
            "15秒で終わる"
        );
    }

    #[test]
    fn 未保存や処理中なら終わらない() {
        let now = SystemTime::now();
        for hidden in [false, true] {
            let ago = Duration::from_secs(if hidden { 13 * HOUR } else { 4 * MIN });
            let mut l = live(false);
            page(&mut l, "a", ago, now, true, false, hidden);
            assert!(!ends(&mut l, now), "未保存なら終わらない(hidden={hidden})");
            let mut l = live(true);
            page(&mut l, "a", ago, now, false, false, hidden);
            assert!(!ends(&mut l, now), "処理中なら終わらない(hidden={hidden})");
        }
    }

    #[test]
    fn デスクトップ版と画面を開いていないブラウザ版は終えない() {
        let now = SystemTime::now();
        let mut l = live(false);
        l.ever_page = false;
        assert!(
            !ends(&mut l, now),
            "画面を一度も開いていないブラウザ版は終わらない"
        );
        let mut l = live(false);
        l.mode = "desktop".into();
        page(
            &mut l,
            "a",
            Duration::from_secs(4 * MIN),
            now,
            false,
            false,
            false,
        );
        assert!(!ends(&mut l, now), "デスクトップ版は窓で終わる");
    }

    #[test]
    fn 窓が一度も答えていなければ止めてよい() {
        let now = SystemTime::now();
        // 画面がまだ無い(本体が起きられなかった等): 打てていないので止めてよい
        let mut l = live(false);
        l.mode = "desktop".into();
        l.ever_page = false;
        assert!(assess(&l, now).0, "一度も答えていない窓は止めてよい");
        // いちど答えた画面が黙ったら、分からないので止めない
        let mut l = live(false);
        l.mode = "desktop".into();
        page(
            &mut l,
            "a",
            Duration::from_secs(10 * MIN),
            now,
            false,
            false,
            false,
        );
        let (ok, why) = assess(&l, now);
        assert!(!ok);
        assert!(why.contains("画面が答えない"), "{why}");
    }

    #[test]
    fn 処理中は止めない_未保存も止めない() {
        let now = SystemTime::now();
        // 処理中(試験の印)
        let l = live(true);
        let (ok, why) = assess(&l, now);
        assert!(!ok);
        assert!(why.contains("処理中"), "{why}");
        // 未保存
        let mut l = live(false);
        page(&mut l, "a", Duration::from_secs(1), now, true, false, false);
        let (ok, why) = assess(&l, now);
        assert!(!ok);
        assert!(why.contains("保存していない"), "{why}");
        // どちらでもなければ止めてよい
        let mut l = live(false);
        page(
            &mut l,
            "a",
            Duration::from_secs(1),
            now,
            false,
            false,
            false,
        );
        assert!(assess(&l, now).0);
    }

    #[test]
    fn 合言葉はそのつど違う() {
        assert_ne!(random_id(), random_id());
    }
}
