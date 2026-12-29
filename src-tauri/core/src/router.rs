//! 口を1つにまとめる ── **Axum の Router**
//!
//! 第0段では、`/static/` だけを exe の中から出し、残りは Python へ中継します
//! (画面の `/` は版の帯と合言葉を差し込むので、まだ Python 側)。段を追って
//! `/api/…` をこちらへ移していきます ── **画面と口の形は変えません**。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use tower::ServiceExt;

use crate::bridge::{self, Bridge, Phase};
use crate::{
    assets, flash, pages, place, plate_graph, plate_lot, plate_out, plate_paper, plate_source,
    report_db, settings,
};

/// 画面(`/`)を待つ上限。これを過ぎたら「起動しています」を出して、
/// 画面側に読み直してもらいます
const PAGE_WAIT: Duration = Duration::from_millis(400);

/// 画面以外(API・ファイル)が準備を待つ上限
const CALL_WAIT: Duration = Duration::from_secs(120);

#[derive(Clone)]
pub struct Shared {
    pub bridge: Arc<Bridge>,
    /// ツールの置き場所(記録の在りかを案内するため)
    pub root: PathBuf,
    /// 使ってよい画面は1枚(守りは **Rust 側ただ1つ**)
    pub lock: Arc<crate::screen_lock::ScreenLock>,
}

impl Shared {
    pub fn new(bridge: Arc<Bridge>, root: PathBuf) -> Shared {
        Shared {
            bridge,
            root,
            lock: Arc::new(crate::screen_lock::ScreenLock::default()),
        }
    }

    /// 起動ごとの合言葉(本体へ渡しているものと同じ)
    pub fn token(&self) -> String {
        self.bridge.token().to_string()
    }
}

pub fn router(shared: Shared) -> Router {
    Router::new()
        .route("/static/{*path}", get(static_file))
        // ここから下は **Rust が答える口**(第1段)。残りは Python へ中継します
        .route("/api/flash", get(flash_route))
        .route("/api/plate", get(plate_route))
        .route("/api/plate/paper", post(plate_paper_route))
        .route("/api/plate/graph", post(graph_route))
        .route("/api/plate/export", post(export_route))
        .route("/api/plate/lots", post(lots_route))
        .route("/api/plate/lots/export", post(lots_export_route))
        // 連携契約 v1(第5段): 画面の合図・状態・覚えておくタブ
        .route("/api/client/state", post(client_state_route))
        .route("/api/health", get(health_route))
        .route("/api/screen/tab", get(screen_tab_get).post(screen_tab_post))
        // 第5段(2): 設定部(読み書き・開く・配布設定)
        .route("/api/settings", get(settings_get).post(settings_post))
        .route("/api/open", post(open_route))
        .route("/api/distribution", post(distribution_route))
        // 第5段(2): 取り込みと仕事
        .route("/api/input", get(input_list))
        .route("/api/input/scan", post(input_scan))
        .route("/api/input/begin", post(input_begin))
        .route("/api/input/add", post(input_add))
        .route("/api/input/dropped", post(input_dropped))
        .route("/api/input/clear", post(input_clear))
        .route("/api/job", get(job_status))
        .route("/api/job/start", post(job_start))
        .route("/api/job/cancel", post(job_cancel))
        .route("/api/diagnostics", get(diagnostics_route))
        .route("/api/shutdown", post(shutdown_route))
        // 第5段(2): 画面の骨と守りも **Rust が持ちます**
        .route("/", get(index_route))
        .route("/favicon.ico", get(favicon_route))
        .route("/api/screen/claim", post(screen_claim_route))
        .route("/api/screen/release", post(screen_release_route))
        .route("/api/alive", post(alive_route))
        .fallback(proxy)
        .with_state(shared)
}

/// 守り(合言葉・画面の錠・心拍)。**口ごとに、答える前に見ます。**
///
/// 1.28.0 から **Rust 側ただ1つ**です(それまでは Python 側の `/api/gate`
/// を通していました)。本体(Python)はこの exe からしか呼ばれないので、
/// 向こうの守りは二重になります ── `XLCSV_FRONT_GUARD=1` で外します。
fn gate(shared: &Shared, request: &Request) -> Option<Response> {
    let path = request.uri().path().to_string();
    let head = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    // 合言葉は見出しか、`?t=` でも受けます(Python 側と同じ)
    let from_query = request
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .find_map(|one| one.strip_prefix("t=").map(str::to_string))
        .unwrap_or_default();
    let given = {
        let found = head("x-tool-token");
        if found.is_empty() {
            from_query
        } else {
            found
        }
    };
    if let Some(refusal) = crate::guard::check(
        &path,
        &head("host"),
        &head("sec-fetch-site"),
        &given,
        &shared.token(),
        &head(crate::screen_lock::HEADER),
        shared.lock.as_ref(),
    ) {
        let (reason, detail) = refusal.words();
        crate::log::warn(format!("{path} を断りました: {reason}"));
        let mut body = serde_json::json!({"ok": false, "reason": reason, "detail": detail});
        if refusal.screen_lost() {
            body["screen_lost"] = serde_json::json!(true);
        }
        return Some(plain(
            refusal.status(),
            "application/json; charset=utf-8",
            serde_json::to_vec(&body).unwrap_or_default(),
        ));
    }
    None
}

/// `/` ── 画面。準備中なら**待機画面**を返します
async fn index_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let token = shared.token();
    match shared.bridge.phase() {
        Phase::Started => html(
            200,
            crate::shell::render("index.html", &shared.root, &token),
        ),
        // 本体がまだなら待たせます(切り替えは待機画面が `/api/health` で見ます)
        Phase::Starting => html(200, crate::shell::booting(&shared.root, &token)),
        _ => html(503, failure_page(&shared)),
    }
}

/// タブのアイコン。**ブラウザは `data:` を埋めても取りに来ることがあります**
async fn favicon_route() -> Response {
    plain(
        200,
        "image/svg+xml; charset=utf-8",
        crate::shell::favicon().into_bytes(),
    )
}

/// `/api/screen/claim` ── **これから受け取る**ための口(錠は要りません)
async fn screen_claim_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let agent = request
        .headers()
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    let found: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    let claim = shared
        .lock
        .claim(found["tab_id"].as_str().unwrap_or(""), &agent);
    if !claim.ok {
        crate::log::info(format!("2枚目の画面を断りました: {}", claim.detail));
        return plain(
            409,
            "application/json; charset=utf-8",
            serde_json::to_vec(&serde_json::json!({
                "ok": false, "reason": claim.reason, "detail": claim.detail,
                "retry_after": claim.retry_after,
            }))
            .unwrap_or_default(),
        );
    }
    json(serde_json::json!({"ok": true, "screen_id": claim.screen_id}))
}

/// 閉じたぶんは空けます。**そうしないと、次に開くまで待たされます**
async fn screen_release_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let screen = request
        .headers()
        .get(crate::screen_lock::HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    shared.lock.release(&screen);
    json(serde_json::json!({"ok": true}))
}

/// `/api/alive` ── 画面の心拍。**返すのは状態だけ**(合言葉は要りません)
async fn alive_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let screen = request
        .headers()
        .get(crate::screen_lock::HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    let found: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    // 画面が居るかどうかは、連携契約の合図と同じ仕組みで覚えます
    let page = found["page"].as_str().unwrap_or("");
    let leaving =
        found["leaving"].as_bool().unwrap_or(false) || found["closed"].as_bool().unwrap_or(false);
    let hidden = found["state"].as_str().unwrap_or("") == "hidden";
    if !page.is_empty() {
        crate::control::client_report(page, false, leaving, hidden);
    }
    json(serde_json::json!({
        "ok": true,
        "screen_ok": shared.lock.beat(&screen),
        "ready": shared.bridge.phase() == Phase::Started,
    }))
}

fn plain(status: u16, kind: &str, body: Vec<u8>) -> Response {
    Response::builder()
        .status(status)
        .header("Content-Type", kind)
        .header("Cache-Control", "no-store")
        .body(Body::from(body))
        .expect("応答を組み立てられません")
}

/// Python 側(`converter/wire.py` の `json_response`)と同じ形で返します
fn json(payload: serde_json::Value) -> Response {
    plain(
        200,
        "application/json; charset=utf-8",
        serde_json::to_vec(&payload).expect("応答を組み立てられません"),
    )
}

fn html(status: u16, body: String) -> Response {
    plain(status, "text/html; charset=utf-8", body.into_bytes())
}

/// 断りは**理由を必ず添えます**(Python 側 `converter/wire.py` の `refuse` と同じ形)
fn refuse(status: u16, reason: &str, detail: &str) -> Response {
    let body = serde_json::json!({"ok": false, "reason": reason, "detail": detail});
    plain(
        status,
        "application/json; charset=utf-8",
        serde_json::to_vec(&body).expect("断りを組み立てられません"),
    )
}

/// 画面から来た見出し(`Host` は入れ直します ── Python 側が見ます)
fn headers_of(request: &Request) -> Vec<(String, String)> {
    let host = request.uri().host().unwrap_or("app.localhost").to_string();
    let mut headers: Vec<(String, String)> = request
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .filter(|(k, _)| !k.eq_ignore_ascii_case("host"))
        .collect();
    headers.push(("Host".into(), host));
    headers
}

/// 本体(Python)の支度ができているか。できていなければ**断りを返します**
fn not_ready(shared: &Shared, wants_page: bool) -> Option<Response> {
    let bridge = shared.bridge.as_ref();
    if bridge.phase() == Phase::Starting {
        let limit = if wants_page { PAGE_WAIT } else { CALL_WAIT };
        if !bridge.wait_started(limit) && bridge.phase() == Phase::Starting {
            return Some(html(200, pages::starting()));
        }
    }
    if bridge.phase() != Phase::Started {
        return Some(if wants_page {
            html(503, failure_page(shared))
        } else {
            refuse(
                503,
                "本体が動いていません",
                "このツールを開き直してください",
            )
        });
    }
    None
}

/// `/api/client/state` ── 画面の生存の合図と「保存していない設定」
///
/// 連携契約 v1 §6・§10: 未保存があるあいだ `--stop` は 3 を返します。
/// ブラウザ版は、画面が全部閉じられたら自分で終わります。
/// **錠も守りも要りません**(業務のデータは載りません)。
async fn client_state_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    let found: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    crate::control::client_report(
        found["page"].as_str().unwrap_or(""),
        found["dirty"].as_bool().unwrap_or(false),
        found["closed"].as_bool().unwrap_or(false),
        found["hidden"].as_bool().unwrap_or(false),
    );
    json(serde_json::json!({"ok": true}))
}

/// `/api/health` ── 起動確認(**Rust が答えます**)
///
/// 連携契約 v1 §4: ランチャーは、通知の `app_id` と `pid` がここと
/// 合っているかで「開いてよいか」を決めます。**この exe の pid** を
/// 返さなければならないので、Python に中継しません(向こうは子の pid を
/// 返します)。画面が見る項目(`ready`・`stage`・`job`・`screen`)は、
/// 向こうに訊いた答えをそのまま載せます。
async fn health_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let mut found = serde_json::json!({});
    let headers = headers_of(&request);
    if shared.bridge.phase() == Phase::Started {
        if let Ok(reply) = shared.bridge.call("GET", "/api/health", "", headers, b"") {
            if let Ok(serde_json::Value::Object(map)) =
                serde_json::from_slice::<serde_json::Value>(&reply.body)
            {
                found = serde_json::Value::Object(map);
            }
        }
    }
    let ready =
        shared.bridge.phase() == Phase::Started && found["ready"].as_bool().unwrap_or(false);
    found["app_id"] = serde_json::json!(crate::app_config::APP_ID);
    found["display_name"] = serde_json::json!(crate::app_config::DISPLAY_NAME);
    found["version"] = serde_json::json!(crate::app_config::VERSION);
    found["pid"] = serde_json::json!(std::process::id()); // **この exe の pid**(契約 §4)
    found["ready"] = serde_json::json!(ready);
    json(found)
}

/// `/api/screen/tab` ── 前に開いていたタブ(端末に覚えます)
///
/// ブラウザ版の待ち受けは**ポートが毎回変わる**ので、ブラウザの
/// `localStorage` は毎回空になります(連携契約 v1 §4)。覚えておく値は
/// ここ(この端末の置き場所)へ移しました。
async fn screen_tab_get(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    json(serde_json::json!({"ok": true, "tab": crate::screen_memo::tab(&shared.root)}))
}

async fn screen_tab_post(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    let found: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    let tab = crate::screen_memo::remember(&shared.root, found["tab"].as_str().unwrap_or(""));
    json(serde_json::json!({"ok": true, "tab": tab}))
}

/// `/api/diagnostics` ── 調べるときの1枚
async fn diagnostics_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    json(serde_json::json!({
        "ok": true,
        "text": crate::check_report::describe(&shared.root),
        "pid": std::process::id(),
        "logs": crate::log::paths(&shared.root),
        "local_root": place::local_root(&shared.root).display().to_string(),
        "config_error": crate::check_report::load_error(&shared.root),
        "version_problem": "",
        "version_note": "",
        "intake": crate::intake::folder(&shared.root, crate::intake::CONVERT)
            .display().to_string(),
        "screen": shared.lock.status(),
        "job": crate::jobs::runner().snapshot(),
    }))
}

/// `/api/shutdown` ── **出どころと、実行中かを確かめてから**終わります。
///
/// 止めてよいのは「いま使っている画面」だけです(`stop.bat` は exe の
/// `--stop` を通るので、この口は使いません ── 連携契約 v1 §6)。
async fn shutdown_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let screen = request
        .headers()
        .get(crate::screen_lock::HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let by_screen = shared.lock.holds(&screen);
    let body = body_json(request).await;
    if !by_screen {
        crate::log::warn("停止を断りました(出どころを確かめられません)");
        return refuse(
            403,
            "停止できません",
            "この操作の出どころを確かめられません。いま使っている画面か、stop.bat から止めてください",
        );
    }
    let runner = crate::jobs::runner();
    let force = body["force"].as_bool().unwrap_or(false);
    if runner.running() && !force {
        let job = runner.snapshot();
        return plain(
            409,
            "application/json; charset=utf-8",
            serde_json::to_vec(&serde_json::json!({
                "ok": false, "running": true, "reason": "変換中です",
                "detail": format!("{}/{} 本まで進んでいます。中止して終了しますか?",
                                  job["done"], job["total"]),
            }))
            .unwrap_or_default(),
        );
    }
    if runner.running() {
        runner.cancel();
    }
    crate::log::info("停止を受け付けました(画面)");
    // 終わり方は連携契約の仕組みに任せます(窓を閉じる・待ち受けを止める)
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        crate::control::finish();
        crate::control::shutdown();
    });
    json(serde_json::json!({"ok": true}))
}

/// 一度に受けられる本数(`config/app.json` の `limits.max_files`)
fn max_files(root: &Path) -> usize {
    crate::app_config::conf(root)["limits"]["max_files"]
        .as_u64()
        .unwrap_or(100) as usize
}

/// 1本の大きさの上限
fn max_file_bytes(root: &Path) -> usize {
    crate::app_config::conf(root)["limits"]["max_file_mb"]
        .as_u64()
        .unwrap_or(50) as usize
        * 1024
        * 1024
}

/// どちらの受け取り置き場か。**知らない名前なら断ります**
fn intake_of(
    request: &Request,
    body: &serde_json::Value,
) -> Option<&'static crate::intake::Intake> {
    let head = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    let from_query = request
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .find_map(|one| one.strip_prefix("kind=").map(str::to_string))
        .unwrap_or_default();
    let kind = body["kind"]
        .as_str()
        .map(str::to_string)
        .filter(|one| !one.is_empty())
        .unwrap_or_else(|| {
            if from_query.is_empty() {
                head("x-intake")
            } else {
                from_query
            }
        });
    crate::intake::get(&kind)
}

fn unknown_intake() -> Response {
    refuse(
        400,
        "知らない受け取り先です",
        &format!(
            "使えるのは {} と {} です",
            crate::intake::CONVERT,
            crate::intake::TALLY
        ),
    )
}

/// `/api/input` ── いま受け取っているもの
async fn input_list(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let Some(store) = intake_of(&request, &serde_json::Value::Null) else {
        return unknown_intake();
    };
    json(serde_json::json!({
        "ok": true, "kind": store.kind,
        "names": store.names(&shared.root), "count": store.count(&shared.root),
        "suffixes": store.suffixes.iter().map(|one| format!(".{one}")).collect::<Vec<_>>(),
        "limit": max_files(&shared.root),
    }))
}

/// `/api/input/scan` ── 指したフォルダに何本あるかを**押す前に**見せます
async fn input_scan(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let body = body_json(request).await;
    let found = settings::load(&shared.root);
    let folder = body["folder"]
        .as_str()
        .map(str::to_string)
        .filter(|one| !one.is_empty())
        .unwrap_or_else(|| found.get("input_dir").to_string());
    if folder.is_empty() {
        return json(serde_json::json!({
            "ok": true, "count": 0, "names": [], "message": "入力フォルダが未設定です",
        }));
    }
    let path = match settings::resolve(&shared.root, &folder) {
        Ok(path) => path,
        Err(reason) => {
            return json(serde_json::json!({
                "ok": false, "count": 0, "names": [], "message": reason,
            }))
        }
    };
    let books = crate::run::gather(std::slice::from_ref(&path));
    let limit = max_files(&shared.root);
    let over = books.len() > limit;
    let message = if over {
        format!(
            "{} 本見つかりました ── 一度に読めるのは {limit} 本までです。フォルダを分けてください",
            books.len()
        )
    } else {
        format!("{} 本見つかりました", books.len())
    };
    json(serde_json::json!({
        "ok": !over, "count": books.len(), "over": over, "limit": limit,
        "names": books.iter().take(limit).map(|one| one.file_name()
            .map(|x| x.to_string_lossy().to_string()).unwrap_or_default())
            .collect::<Vec<_>>(),
        "message": message,
    }))
}

/// `/api/input/begin` ── 新しく受け取り始めます(前の組は消します)
async fn input_begin(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    if crate::jobs::runner().running() {
        return refuse(200, "実行中は受け取れません", "終わるまで待ってください");
    }
    let body = body_json(request).await;
    let Some(store) = intake_of_body(&body) else {
        return unknown_intake();
    };
    store.begin(&shared.root);
    json(serde_json::json!({
        "ok": true, "kind": store.kind, "count": 0, "limit": max_files(&shared.root),
    }))
}

/// `/api/input/add` ── 放り込まれた1本。**中身をそのまま本文で受けます**
async fn input_add(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    if crate::jobs::runner().running() {
        return refuse(200, "実行中は受け取れません", "終わるまで待ってください");
    }
    let name = request
        .headers()
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .map(percent_decode)
        .unwrap_or_default();
    let Some(store) = intake_of(&request, &serde_json::Value::Null) else {
        return unknown_intake();
    };
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    match store.add(
        &shared.root,
        &name,
        &body,
        max_files(&shared.root),
        max_file_bytes(&shared.root),
    ) {
        Ok(saved) => json(serde_json::json!({
            "ok": true, "name": saved, "kind": store.kind,
            "count": store.count(&shared.root), "limit": max_files(&shared.root),
        })),
        Err(message) => json(serde_json::json!({
            "ok": false, "message": message, "kind": store.kind,
            "count": store.count(&shared.root),
        })),
    }
}

/// `/api/input/dropped` ── **落とされたファイルの本当の場所**(窓だけ)
async fn input_dropped(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    if crate::jobs::runner().running() {
        return refuse(200, "実行中は受け取れません", "終わるまで待ってください");
    }
    let body = body_json(request).await;
    let Some(store) = intake_of_body(&body) else {
        return unknown_intake();
    };
    let paths: Vec<String> = body["paths"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|one| one.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if paths.is_empty() {
        return json(serde_json::json!({
            "ok": false, "message": "場所が空です", "kind": store.kind,
            "count": store.count(&shared.root),
        }));
    }
    match store.use_paths(&shared.root, &paths, max_files(&shared.root)) {
        Ok(found) => {
            crate::log::info(format!("落とし込み(写さずに読みます): {} 本", found.len()));
            json(serde_json::json!({
                "ok": true, "kind": store.kind, "count": found.len(),
                "names": found.iter().map(|one| one.file_name()
                    .map(|x| x.to_string_lossy().to_string()).unwrap_or_default())
                    .collect::<Vec<_>>(),
                "in_place": true, "limit": max_files(&shared.root),
            }))
        }
        Err(message) => json(serde_json::json!({
            "ok": false, "message": message, "kind": store.kind,
            "count": store.count(&shared.root),
        })),
    }
}

/// `/api/input/clear` ── 片づけます
async fn input_clear(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    if crate::jobs::runner().running() {
        return refuse(200, "実行中は片づけられません", "終わるまで待ってください");
    }
    let body = body_json(request).await;
    let Some(store) = intake_of_body(&body) else {
        return unknown_intake();
    };
    store.clear(&shared.root);
    json(serde_json::json!({"ok": true, "kind": store.kind, "count": 0}))
}

/// `/api/job` ── いまの進み具合
async fn job_status(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    json(serde_json::json!({"ok": true, "job": crate::jobs::runner().snapshot()}))
}

/// `/api/job/start` ── 始めます(変換タブ / 機側データ集計タブ)
async fn job_start(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let body = body_json(request).await;
    let found = settings::load(&shared.root);
    let dry_run = body["dry_run"].as_bool().unwrap_or(false);
    let runner = crate::jobs::runner();
    let limit = max_files(&shared.root);

    if body["tab"].as_str().unwrap_or("convert") == "tally" {
        // 機側データ集計タブ。**変換はしません**(4本組CSVは出ません)
        if found.get("output_dir").is_empty() && !dry_run {
            return refuse(
                400,
                "設定を確かめてください",
                "出力先フォルダが未設定です(設定部で指定してください)",
            );
        }
        let Some(store) = crate::intake::get(crate::intake::TALLY) else {
            return unknown_intake();
        };
        let sources = store.files(&shared.root);
        return match runner.start_tally(
            &shared.root,
            sources,
            &found,
            dry_run,
            body["any_sheet"].as_bool().unwrap_or(false),
            limit,
        ) {
            Ok(job) => json(serde_json::json!({"ok": true, "job": job})),
            Err(reason) => refuse(400, "始められません", &reason),
        };
    }

    let source = body["source"].as_str().unwrap_or("intake").to_string();
    let mut problems = settings::problems(&shared.root, &found, source == "folder");
    if dry_run {
        // 書かないので、出力先は要りません
        problems.retain(|one| !one.contains("出力先"));
    }
    if !problems.is_empty() {
        return refuse(400, "設定を確かめてください", &problems.join("／"));
    }
    let books = if source == "folder" {
        match settings::resolve(&shared.root, found.get("input_dir")) {
            Ok(path) => crate::run::gather(std::slice::from_ref(&path)),
            Err(reason) => return refuse(400, "設定を確かめてください", &reason),
        }
    } else {
        match crate::intake::get(crate::intake::CONVERT) {
            Some(store) => store.files(&shared.root),
            None => return unknown_intake(),
        }
    };
    match runner.start(
        &shared.root,
        books,
        &found,
        dry_run,
        body["tally"].as_bool().unwrap_or(false),
        limit,
    ) {
        Ok(job) => json(serde_json::json!({"ok": true, "job": job})),
        Err(reason) => refuse(400, "始められません", &reason),
    }
}

/// `/api/job/cancel` ── 中止を頼みます(**読み取り中だけ効きます**)
async fn job_cancel(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let runner = crate::jobs::runner();
    let accepted = runner.cancel();
    json(serde_json::json!({
        "ok": true, "accepted": accepted, "job": runner.snapshot(),
    }))
}

/// 本文を JSON として読む(空なら `null`)
async fn body_json(request: Request) -> serde_json::Value {
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null)
}

/// 本文の `kind` から受け取り置き場を選ぶ
fn intake_of_body(body: &serde_json::Value) -> Option<&'static crate::intake::Intake> {
    crate::intake::get(body["kind"].as_str().unwrap_or(""))
}

/// `%E6%97%A5` のような符号を戻します(名前は見出しに入って来ます)
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let Ok(one) = u8::from_str_radix(&text[at + 1..at + 3], 16) {
                out.push(one);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// 設定部が画面へ返すもの。**経路2つで同じ形**にするため1か所で組みます
fn settings_payload(shared: &Shared, message: &str) -> serde_json::Value {
    let found = settings::load(&shared.root);
    let (status, _picked) = crate::stop_reasons::read(&shared.root, &found);
    serde_json::json!({
        "ok": true,
        "settings": found.as_json(),
        "paths": settings::describe_paths(&shared.root, &found),
        "message": message,
        "problems": settings::problems(&shared.root, &found, false),
        // **停止内訳がどこから読めたか**も返します(出どころが2つあるので)
        "stop_reasons": status.as_json(),
        "logs": crate::log::paths(&shared.root),
        // 配布設定(配った先で使う値)。**どの値が配布設定から来たか**も入っています
        "distribution": crate::distribution::state(&shared.root, &found),
    })
}

/// `/api/settings` ── 読む
async fn settings_get(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    json(settings_payload(&shared, ""))
}

/// `/api/settings` ── 書く(**変換中は変えられません**)
async fn settings_post(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    if crate::jobs::runner().running() {
        return refuse(
            200,
            "変換中は設定を変えられません",
            "終わるまで待つか、中止してください",
        );
    }
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    let values: serde_json::Value =
        serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    let saved = settings::save(&shared.root, &values);
    crate::log::info(format!("設定を保存しました: {}", saved.as_json()));
    json(settings_payload(&shared, "保存しました"))
}

/// `/api/open` ── 出力先やログのフォルダを開く。
///
/// 開けるのは**このアプリが知っている場所だけ**です(画面から渡された道を
/// そのまま開くと、任意の場所を開かせる隙になります)。
async fn open_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    let found: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    let what = found["what"].as_str().unwrap_or("out").to_string();
    let settings = settings::load(&shared.root);
    let target = match what.as_str() {
        "out" => settings::resolve(&shared.root, settings.get("output_dir")),
        "input" => settings::resolve(&shared.root, settings.get("input_dir")),
        "logs" => Ok(crate::log::folder(&shared.root)),
        other => return refuse(400, "開けない場所です", other),
    };
    let target = match target {
        Ok(path) => path,
        Err(reason) => return refuse(400, "場所が決まっていません", &reason),
    };
    if !target.is_dir() {
        return refuse(400, "まだありません", &target.display().to_string());
    }
    if let Err(reason) = crate::place::open_folder(&target) {
        return refuse(500, "開けませんでした", &reason);
    }
    json(serde_json::json!({"ok": true, "opened": target.display().to_string()}))
}

/// `/api/distribution` ── 配布設定を**書き出す・読み込み直す・消す**
async fn distribution_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    if crate::jobs::runner().running() {
        return refuse(
            200,
            "変換中は配布設定を変えられません",
            "終わるまで待つか、中止してください",
        );
    }
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    let found: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    let what = found["what"].as_str().unwrap_or("").to_string();
    let result = match what.as_str() {
        "export" => {
            let items: Option<Vec<String>> = found["items"].as_array().map(|list| {
                list.iter()
                    .filter_map(|one| one.as_str().map(str::to_string))
                    .collect()
            });
            crate::distribution::export(&shared.root, items.as_deref())
        }
        "reload" => crate::distribution::reload_now(&shared.root),
        "forget" => crate::distribution::forget(&shared.root),
        other => return refuse(400, "できない操作です", other),
    };
    crate::log::info(format!(
        "配布設定: {what} → {}",
        result["message"].as_str().unwrap_or("")
    ));
    let mut payload = settings_payload(&shared, result["message"].as_str().unwrap_or(""));
    payload["ok"] = serde_json::json!(result["ok"].as_bool().unwrap_or(false));
    payload["distribution_result"] = result;
    json(payload)
}

/// `/api/flash` ── ライン速報(**Rust が答えます**。読むだけ)
async fn flash_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let found = settings::load(&shared.root);
    let where_ = found.get("flash_dir");
    if where_.is_empty() {
        return json(serde_json::json!({
            "ok": false, "dir": "", "lines": [],
            "problem": "ライン速報の置き場所が未設定です(設定タブで指定してください)"
        }));
    }
    let base = match settings::resolve(&shared.root, where_) {
        Ok(base) => base,
        Err(reason) => {
            return json(serde_json::json!({
                "ok": false, "dir": where_, "lines": [], "problem": reason
            }))
        }
    };
    let (lines, problem) = flash::read(&base, &jiff::Zoned::now());
    json(serde_json::json!({
        "ok": problem.is_empty(),
        "dir": base.display().to_string(),
        "problem": problem,
        "stale_minutes": flash::STALE_MINUTES,
        "lines": lines.iter().map(|one| one.as_json()).collect::<Vec<_>>(),
    }))
}

/// 板データ参照パス。`(場所, 困っていること)` ── 無ければ画面に出します
fn plate_base(root: &Path) -> Result<PathBuf, String> {
    let found = settings::load(root);
    let where_ = found.get("plate_dir");
    if where_.is_empty() {
        return Err("板データ参照パスが未設定です(設定タブで指定してください)".into());
    }
    let Ok(base) = settings::resolve(root, where_) else {
        return Err("板データ参照パスの書き方が読めません".into());
    };
    if !base.is_dir() {
        return Err(format!("板データ参照パスが見つかりません: {where_}"));
    }
    Ok(base)
}

/// `/api/plate` ── 参照パスの様子(ラインの一覧と、見せる期間の既定)
async fn plate_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let base = match plate_base(&shared.root) {
        Ok(base) => base,
        Err(problem) => {
            return json(serde_json::json!({"ok": false, "problem": problem, "lines": []}))
        }
    };
    let found = plate_source::lines(&base);
    let (start, end) = plate_source::span(&found);
    // 共有の日報データ(ロットを探すの本命)。未設定なら `null`
    let settings = settings::load(&shared.root);
    let shared_db = settings.get("report_db");
    let read = if shared_db.is_empty() {
        serde_json::Value::Null
    } else {
        match settings::resolve(&shared.root, shared_db) {
            Err(_) => serde_json::Value::Null,
            Ok(path) => {
                let state = report_db::state(&path, report_db::PEEK_SECONDS);
                serde_json::json!({
                    "path": path.display().to_string(),
                    "ok": state.ok(),
                    "reason": state.reason(),
                    "lines": state.lines,
                })
            }
        }
    };
    json(serde_json::json!({
        "ok": true,
        "base": base.display().to_string(),
        "problem": "",
        "lines": found.iter().map(|one| one.as_json()).collect::<Vec<_>>(),
        "span": {"start": start, "end": end},
        "max_days": plate_source::MAX_DAYS,
        "shared": read,
    }))
}

/// まとめる指定(グラフ・書き出し)。ラインは**一覧にある名前だけ**受けます
/// ── 画面から来た字をそのままフォルダ名に使うと、`..\..` のような字で
/// 参照パスの外を読ませられます。
struct PlateAsk {
    base: PathBuf,
    lines: Vec<String>,
    start: jiff::civil::Date,
    end: jiff::civil::Date,
    kind: String,
}

impl PlateAsk {
    /// 「2026-11-01 〜 2026-11-30 ／ L-1」(画面にも書き出しにも同じ字)
    fn note(&self) -> String {
        let start = plate_source::date_text(self.start);
        let end = plate_source::date_text(self.end);
        let span = if start == end {
            start
        } else {
            format!("{start} 〜 {end}")
        };
        format!("{span} ／ {}", self.lines.join("・"))
    }
}

fn plate_ask(root: &Path, asked: &serde_json::Value) -> Result<PlateAsk, Box<Response>> {
    let base = plate_base(root)
        .map_err(|problem| Box::new(refuse(400, "板データを読めません", &problem)))?;
    let names: Vec<String> = asked["lines"]
        .as_array()
        .map(|found| {
            found
                .iter()
                .map(|one| one.as_str().unwrap_or("").trim().to_string())
                .filter(|one| !one.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if names.is_empty() {
        return Err(Box::new(refuse(
            400,
            "ラインが選ばれていません",
            "読むラインを1つ以上選んでください",
        )));
    }
    let real = plate_source::lines(&base);
    let unknown: Vec<String> = names
        .iter()
        .filter(|name| {
            !real
                .iter()
                .any(|one| one.has_aggregate && one.name == **name)
        })
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(Box::new(refuse(
            400,
            "そのラインはありません",
            &format!("{} ── 一覧から選び直してください", unknown.join("／")),
        )));
    }
    let text_of = |key: &str| asked[key].as_str().unwrap_or("").trim().to_string();
    let (Some(start), Some(end)) = (
        plate_source::parse_date(&text_of("start")),
        plate_source::parse_date(&text_of("end")),
    ) else {
        return Err(Box::new(refuse(
            400,
            "期間が読めません",
            "日付は 2026-11-01 のように指定してください",
        )));
    };
    let kind = {
        let found = text_of("kind");
        if found.is_empty() {
            "csv".to_string()
        } else {
            found
        }
    };
    Ok(PlateAsk {
        base,
        lines: names,
        start,
        end,
        kind,
    })
}

fn plate_collect(ask: &PlateAsk) -> Result<plate_source::Collected, Box<Response>> {
    plate_source::collect(&ask.base, &ask.lines, ask.start, ask.end, true)
        .map_err(|problem| Box::new(refuse(400, "期間が広すぎます", &problem)))
}

/// `/api/plate/graph` ── 期間ぶんまとめて、**グラフのタイル**を返す
async fn graph_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let asked = match asked_of(request).await {
        Ok(asked) => asked,
        Err(refusal) => return *refusal,
    };
    let ask = match plate_ask(&shared.root, &asked) {
        Ok(ask) => ask,
        Err(refusal) => return *refusal,
    };
    let collected = match plate_collect(&ask) {
        Ok(found) => found,
        Err(refusal) => return *refusal,
    };
    let mut board = plate_graph::build(&collected, &ask.note());
    board["ok"] = serde_json::Value::Bool(true);
    board["summary"] = collected.as_json();
    json(board)
}

/// 出力先(**無ければ作ります**)。未設定なら断りを返します
fn out_dir_of(root: &Path) -> Result<PathBuf, Box<Response>> {
    let found = settings::load(root);
    let text = found.get("output_dir");
    if text.is_empty() {
        return Err(Box::new(refuse(
            400,
            "出力先が決まっていません",
            "出力先フォルダが未設定です(設定部で指定してください)",
        )));
    }
    let Ok(path) = settings::resolve(root, text) else {
        return Err(Box::new(refuse(
            400,
            "出力先が決まっていません",
            "出力先フォルダの書き方が読めません",
        )));
    };
    if let Err(reason) = std::fs::create_dir_all(&path) {
        return Err(Box::new(refuse(
            500,
            "書けませんでした",
            &reason.to_string(),
        )));
    }
    Ok(path)
}

/// `/api/plate/export` ── まとめたものを**出力先フォルダへ**書く(CSV か Excel)
///
/// **ダウンロードはしません。** 出す先は設定部の「出力先フォルダ」です。
async fn export_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let asked = match asked_of(request).await {
        Ok(asked) => asked,
        Err(refusal) => return *refusal,
    };
    let ask = match plate_ask(&shared.root, &asked) {
        Ok(ask) => ask,
        Err(refusal) => return *refusal,
    };
    if ask.kind != "csv" && ask.kind != "xlsx" {
        return refuse(400, "その形では出せません", &ask.kind);
    }
    let out_dir = match out_dir_of(&shared.root) {
        Ok(path) => path,
        Err(refusal) => return *refusal,
    };
    let collected = match plate_collect(&ask) {
        Ok(found) => found,
        Err(refusal) => return *refusal,
    };
    if collected.empty() {
        return json(serde_json::json!({
            "ok": false,
            "message": "その期間に読める集計がありませんでした",
            "summary": collected.as_json(),
        }));
    }
    match plate_out::write(
        &collected,
        &out_dir,
        &ask.kind,
        &plate_source::date_text(ask.start),
        &plate_source::date_text(ask.end),
    ) {
        Ok(written) => {
            let name = written
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            crate::log::info(format!("板集計を書きました: {name}"));
            json(serde_json::json!({
                "ok": true,
                "written": plate_out::written_json(&written, &collected),
                "summary": collected.as_json(),
                "message": format!("{name} を書きました"),
            }))
        }
        Err(reason) => {
            crate::log::warn(format!("板集計を書けませんでした: {reason}"));
            refuse(500, "書けませんでした", &reason.to_string())
        }
    }
}

/// 探す指定。ラインは**「全ライン」(`*`)も受けます** ── 期間とロット№だけ
/// 分かっていて、どのラインか覚えていないことのほうが多いからです。
struct LotAsk {
    base: PathBuf,
    lines: Vec<String>,
    start: jiff::civil::Date,
    end: jiff::civil::Date,
    lot: String,
    shared: Option<PathBuf>,
}

fn lot_ask(root: &Path, asked: &serde_json::Value) -> Result<LotAsk, Box<Response>> {
    let base = plate_base(root)
        .map_err(|problem| Box::new(refuse(400, "板データを読めません", &problem)))?;
    let text_of = |key: &str| asked[key].as_str().unwrap_or("").trim().to_string();

    let line = {
        let found = text_of("line");
        if found.is_empty() {
            "*".to_string()
        } else {
            found
        }
    };
    let mut chosen = Vec::new();
    if line != "*" {
        let real = plate_source::lines(&base);
        if !real.iter().any(|one| one.has_aggregate && one.name == line) {
            return Err(Box::new(refuse(
                400,
                "そのラインはありません",
                &format!("{line} ── 一覧から選び直してください"),
            )));
        }
        chosen.push(line);
    }
    let Some(start) = plate_source::parse_date(&text_of("start")) else {
        return Err(Box::new(refuse(
            400,
            "開始日が読めません",
            "日付は 2026-11-01 のように指定してください",
        )));
    };
    let Some(end) = plate_source::parse_date(&text_of("end")) else {
        return Err(Box::new(refuse(
            400,
            "終了日が読めません",
            "日付は 2026-11-30 のように指定してください",
        )));
    };
    // 共有の日報データ。**読めるかどうかはここで決めません**(理由は探す側が出します)
    let found = settings::load(root);
    let shared = match found.get("report_db") {
        "" => None,
        text => settings::resolve(root, text).ok(),
    };
    Ok(LotAsk {
        base,
        lines: chosen,
        start,
        end,
        lot: text_of("lot"),
        shared,
    })
}

async fn asked_of(request: Request) -> Result<serde_json::Value, Box<Response>> {
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .map_err(|_| Box::new(refuse(413, "大きすぎます", bridge::TOO_LARGE_MESSAGE)))?;
    Ok(serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null))
}

fn lot_search(ask: &LotAsk) -> Result<plate_lot::Outcome, Box<Response>> {
    plate_lot::search(
        &ask.base,
        &ask.lines,
        ask.start,
        ask.end,
        &ask.lot,
        ask.shared.as_deref(),
    )
    .map_err(|bad| Box::new(refuse(400, &bad.message, "")))
}

/// `/api/plate/lots` ── 期間とロット№で探す(**読むだけ**。何も書きません)
async fn lots_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let asked = match asked_of(request).await {
        Ok(asked) => asked,
        Err(refusal) => return *refusal,
    };
    let ask = match lot_ask(&shared.root, &asked) {
        Ok(ask) => ask,
        Err(refusal) => return *refusal,
    };
    match lot_search(&ask) {
        Ok(found) => {
            let mut out = found.as_json();
            out["ok"] = serde_json::Value::Bool(true);
            json(out)
        }
        Err(refusal) => *refusal,
    }
}

/// `/api/plate/lots/export` ── 当たった行を**出力先フォルダへ** CSV で書く
async fn lots_export_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let asked = match asked_of(request).await {
        Ok(asked) => asked,
        Err(refusal) => return *refusal,
    };
    let ask = match lot_ask(&shared.root, &asked) {
        Ok(ask) => ask,
        Err(refusal) => return *refusal,
    };
    // 出力先(**無ければ作ります**)
    let found = settings::load(&shared.root);
    let out_dir = match found.get("output_dir") {
        "" => {
            return refuse(
                400,
                "出力先が決まっていません",
                "出力先フォルダが未設定です(設定部で指定してください)",
            )
        }
        text => match settings::resolve(&shared.root, text) {
            Ok(path) => path,
            Err(_) => {
                return refuse(
                    400,
                    "出力先が決まっていません",
                    "出力先フォルダの書き方が読めません",
                )
            }
        },
    };
    let result = match lot_search(&ask) {
        Ok(found) => found,
        Err(refusal) => return *refusal,
    };
    let mut out = result.as_json();
    if result.rows.is_empty() {
        out["ok"] = serde_json::Value::Bool(false);
        out["message"] = "当たった行がないので書きませんでした".into();
        return json(out);
    }
    match plate_lot::write_csv(&result, &out_dir, ask.start, ask.end) {
        Ok((path, rows)) => {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            out["ok"] = serde_json::Value::Bool(true);
            out["written"] = serde_json::json!({
                "path": path.display().to_string(),
                "name": name,
                "rows": rows,
                "total": result.total,
            });
            out["message"] = format!("{name} を書きました({rows} 行)").into();
            json(out)
        }
        Err(reason) => {
            crate::log::warn(format!("ロット検索のCSVを書けませんでした: {reason}"));
            refuse(500, "書けませんでした", &reason.to_string())
        }
    }
}

/// `/api/plate/paper` ── 「日報を見る」。その行のあるページの紙を別の窓で開く
///
/// **ダウンロードはしません**(この端末の既定のブラウザに開かせます)。
/// 開けるのは参照パスの中だけで、**画面から来た字がそのまま道になることは
/// ありません** ── ラインは一覧にある名前しか受けません。
async fn plate_paper_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let base = match plate_base(&shared.root) {
        Ok(base) => base,
        Err(problem) => return refuse(400, "板データを読めません", &problem),
    };
    let asked = match asked_of(request).await {
        Ok(asked) => asked,
        Err(refusal) => return *refusal,
    };
    let text_of = |key: &str| asked[key].as_str().unwrap_or("").trim().to_string();

    let line = text_of("line");
    if !plate_source::lines(&base)
        .iter()
        .any(|one| one.name == line)
    {
        return refuse(
            400,
            "そのラインはありません",
            &format!("{line} ── 探し直してください"),
        );
    }
    let Some(day) = plate_source::parse_date(&text_of("date")) else {
        return refuse(400, "日付が読めません", &text_of("date"));
    };
    let (shift, page) = (text_of("shift"), text_of("page"));
    if shift.is_empty() || page.is_empty() {
        return refuse(
            400,
            "直とページが要ります",
            &format!(
                "直={} ページ={}",
                if shift.is_empty() { "(空)" } else { &shift },
                if page.is_empty() { "(空)" } else { &page }
            ),
        );
    }
    let Some(path) = plate_paper::find_page(&base, &line, day, &shift, &page) else {
        return refuse(
            404,
            "その直の日報(印刷用HTML)がありません",
            &format!(
                "{} {line} {shift} {page}ページ ── {} に書き出されていないようです\
                 (日報管理ツールの印刷で残ります)",
                plate_source::date_text(day),
                base.join(&line).join(plate_paper::KIND_PRINT).display()
            ),
        );
    };
    if let Err(reason) = plate_paper::open(&path) {
        crate::log::warn(format!(
            "日報を開けませんでした: {} ({reason})",
            path.display()
        ));
        return refuse(500, "開けませんでした", &reason);
    }
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    crate::log::info(format!("日報を開きました: {}", path.display()));
    json(serde_json::json!({
        "ok": true,
        "path": path.display().to_string(),
        "name": name,
        "message": format!("{name} を開きました"),
    }))
}

/// `/static/…` ── **exe の中から**出します
async fn static_file(axum::extract::Path(path): axum::extract::Path<String>) -> Response {
    match assets::get(&path) {
        Some(data) => plain(200, &assets::content_type(&path), data.into_owned()),
        None => refuse(404, "そのファイルはありません", &path),
    }
}

/// 残り全部 ── Python へ中継します
async fn proxy(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(refusal) = gate(&shared, &request) {
        return refusal;
    }
    let bridge = shared.bridge.as_ref();
    let method = request.method().clone();
    let uri = request.uri().clone();
    let path = uri.path().to_string();
    let wants_page = method == "GET" && !path.starts_with("/api/");

    if bridge.phase() == Phase::Starting {
        let limit = if wants_page { PAGE_WAIT } else { CALL_WAIT };
        if !bridge.wait_started(limit) && bridge.phase() == Phase::Starting {
            return html(200, pages::starting());
        }
    }
    if bridge.phase() != Phase::Started {
        if wants_page {
            return html(503, failure_page(&shared));
        }
        return refuse(
            503,
            "本体が動いていません",
            "このツールを開き直してください",
        );
    }

    let host = uri.host().unwrap_or("app.localhost").to_string();
    let mut headers: Vec<(String, String)> = request
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .filter(|(k, _)| !k.eq_ignore_ascii_case("host"))
        .collect();
    headers.push(("Host".into(), host));

    let body = match to_bytes(request.into_body(), bridge::MAX_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => return refuse(413, "大きすぎます", bridge::TOO_LARGE_MESSAGE),
    };

    match bridge.call(
        method.as_str(),
        &path,
        uri.query().unwrap_or(""),
        headers,
        &body,
    ) {
        Ok(reply) => {
            let mut builder = Response::builder().status(reply.status);
            for (k, v) in &reply.headers {
                // 長さと転送の方法は運び手(WebView / Axum)が決めます
                if k.eq_ignore_ascii_case("content-length")
                    || k.eq_ignore_ascii_case("transfer-encoding")
                {
                    continue;
                }
                builder = builder.header(k.as_str(), v.as_str());
            }
            builder
                .body(Body::from(reply.body))
                .unwrap_or_else(|_| refuse(500, "応答を組み立てられません", ""))
        }
        Err(reason) => {
            crate::log::warn(format!("{method} {path} に答えられません: {reason}"));
            if wants_page {
                html(503, failure_page(&shared))
            } else {
                refuse(503, "本体が答えません", &reason)
            }
        }
    }
}

fn failure_page(shared: &Shared) -> String {
    let bridge = shared.bridge.as_ref();
    pages::failure(
        bridge.failure().as_ref(),
        &bridge.python(),
        &bridge.stderr_tail(),
        &place::log_hint(&shared.root),
    )
}

/// **ソケットを開かずに**1件通す(窓から使います)。
///
/// 窓(`src/main.rs`)は独自の宛先 `app://localhost/…` で要求を受け取り、
/// これを呼びます ── ポートを1つも開かないのはこのためです。
pub async fn call(router: &Router, request: http::Request<Vec<u8>>) -> http::Response<Vec<u8>> {
    let request = request.map(Body::from);
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("Router は失敗しません");
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, bridge::MAX_BODY).await.unwrap_or_default();
    http::Response::from_parts(parts, bytes.to_vec())
}

/// 待ち受けの口(開いたポートが分かります)
pub struct Bound {
    pub listener: tokio::net::TcpListener,
    pub port: u16,
}

/// 127.0.0.1 で待ち受け口を取ります。**外からは繋がりません**
/// (`0` を渡すと、空いているところを OS に選ばせます)。
pub async fn bind(port: u16) -> std::io::Result<Bound> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let port = listener.local_addr()?.port();
    Ok(Bound { listener, port })
}

/// 取った口で待ち受けます(ブラウザ版)。
pub async fn serve_on(listener: tokio::net::TcpListener, router: Router) -> std::io::Result<()> {
    axum::serve(listener, router).await
}

/// 取った口で待ち受け、`stop` が終わったら**行儀よく**閉じます
/// (`--stop` と「画面を閉じた」で止めるため)。
pub async fn serve_until(
    listener: tokio::net::TcpListener,
    router: Router,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, router)
        .with_graceful_shutdown(stop)
        .await
}

/// 取って、待ち受けるところまで(確かめ用)。
pub async fn serve(router: Router, port: u16) -> std::io::Result<()> {
    let bound = bind(port).await?;
    eprintln!("http://127.0.0.1:{}/", bound.port);
    serve_on(bound.listener, router).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 試験で使う合言葉。**ASCII です** ── 見出しに入れた日本語は
    /// そのままでは読み出せません(本物も `bridge::new_token` で ASCII)
    const 合言葉: &str = "test-token-0123456789";

    fn 試験の共有() -> Shared {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        Shared::new(Bridge::stopped_with(root.clone(), 合言葉.into()), root)
    }

    /// 合言葉と画面を持った要求(守りそのものは `守り` の試験で見ます)
    fn 通る(shared: &Shared, method: &str, path: &str) -> http::request::Builder {
        let screen = shared.lock.claim("tab-試験", "試験").screen_id;
        http::Request::builder()
            .method(method)
            .uri(path)
            .header("X-Tool-Token", 合言葉)
            .header(crate::screen_lock::HEADER, screen)
    }

    async fn 取る(path: &str) -> http::Response<Vec<u8>> {
        let shared = 試験の共有();
        let routes = router(shared.clone());
        let request = 通る(&shared, "GET", path).body(Vec::new()).unwrap();
        call(&routes, request).await
    }

    #[tokio::test]
    async fn 画面のファイルはexeから出る() {
        let got = 取る("/static/js/app.js").await;
        assert_eq!(got.status(), 200);
        assert_eq!(
            got.headers()["Content-Type"],
            "text/javascript; charset=utf-8"
        );
        // 画面は毎回読み直させます(古い JS が残ると直したはずの不具合が戻ります)
        assert_eq!(got.headers()["Cache-Control"], "no-store");
        assert_eq!(
            got.body().as_slice(),
            std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/static/js/app.js")
            )
            .unwrap()
            .as_slice()
        );
    }

    #[tokio::test]
    async fn 無いファイルは理由を添えて断る() {
        let got = 取る("/static/js/ない.js").await;
        assert_eq!(got.status(), 404);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["ok"], false);
        assert_eq!(body["reason"], "そのファイルはありません");
    }

    #[tokio::test]
    async fn 上の階層は取れない() {
        for path in ["/static/../bridge.py", "/static/js/../../../etc/passwd"] {
            let got = 取る(path).await;
            assert_ne!(got.status(), 200, "{path} が通ってしまいました");
        }
    }

    /// 第5段(2): 画面の口は**本体(Python)が居なくても**答えます
    #[tokio::test]
    async fn 画面の口はpythonが居なくても答える() {
        for path in [
            "/api/job",
            "/api/settings",
            "/api/input",
            "/api/diagnostics",
        ] {
            let got = 取る(path).await;
            assert_eq!(got.status(), 200, "{path}");
            let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
            assert_eq!(body["ok"], true, "{path}");
        }
    }

    /// 連携契約 v1 §4: ランチャーは `app_id` と `pid` で確かめるので、
    /// **準備中でも答えます**(`ready` が false になるだけ)
    #[tokio::test]
    async fn 起動確認はこのexeのpidで答える() {
        let got = 取る("/api/health").await;
        assert_eq!(got.status(), 200, "準備中でも答えます");
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["app_id"], crate::app_config::APP_ID);
        assert_eq!(body["pid"], std::process::id());
        assert_eq!(body["ready"], false, "本体がまだなら ready は false");
        assert_eq!(body["version"], crate::app_config::VERSION);
    }

    /// 画面の合図(連携契約 v1 §6)。**守りも錠も要りません**
    #[tokio::test]
    async fn 画面の合図は本体が動いていなくても受ける() {
        let shared = 試験の共有();
        let routes = router(shared.clone());
        let request = 通る(&shared, "POST", "/api/client/state")
            .header("Content-Type", "application/json")
            .body(br#"{"page":"ab","dirty":false,"closed":false,"hidden":false}"#.to_vec())
            .unwrap();
        let got = call(&routes, request).await;
        assert_eq!(got.status(), 200);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["ok"], true);
    }

    /// 守りは **Rust 側ただ1つ**(1.28.0。それまでは Python の `/api/gate`)
    #[tokio::test]
    async fn 合言葉が無ければ断る() {
        let routes = router(試験の共有());
        let request = http::Request::builder()
            .uri("/api/settings")
            .body(Vec::new())
            .unwrap();
        let got = call(&routes, request).await;
        assert_eq!(got.status(), 401);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["reason"], "この操作は受け付けられません");
    }

    #[tokio::test]
    async fn 画面を持っていなければ断る() {
        let shared = 試験の共有();
        let routes = router(shared.clone());
        let request = http::Request::builder()
            .uri("/api/settings")
            .header("X-Tool-Token", 合言葉)
            .body(Vec::new())
            .unwrap();
        let got = call(&routes, request).await;
        assert_eq!(got.status(), 409);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["screen_lost"], true);
    }

    #[tokio::test]
    async fn 画面を受け取って返す() {
        let shared = 試験の共有();
        let routes = router(shared.clone());
        let ask = |tab: &str| {
            http::Request::builder()
                .method("POST")
                .uri("/api/screen/claim")
                .header("X-Tool-Token", 合言葉)
                .header("Content-Type", "application/json")
                .body(format!(r#"{{"tab_id":"{tab}"}}"#).into_bytes())
                .unwrap()
        };
        let got = call(&routes, ask("tab-1")).await;
        assert_eq!(got.status(), 200);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        let screen = body["screen_id"].as_str().unwrap().to_string();
        assert!(!screen.is_empty());
        // **2枚目は断ります**
        let got = call(&routes, ask("tab-2")).await;
        assert_eq!(got.status(), 409);
        // 閉じたら空きます
        let request = http::Request::builder()
            .method("POST")
            .uri("/api/screen/release")
            .header("X-Tool-Token", 合言葉)
            .header(crate::screen_lock::HEADER, &screen)
            .body(Vec::new())
            .unwrap();
        assert_eq!(call(&routes, request).await.status(), 200);
        assert_eq!(call(&routes, ask("tab-2")).await.status(), 200);
    }

    /// 心拍は**合言葉を要りません**(切れた画面が黙って死んだ扱いにならないように)
    #[tokio::test]
    async fn 心拍は合言葉が無くても通る() {
        let routes = router(試験の共有());
        let request = http::Request::builder()
            .method("POST")
            .uri("/api/alive")
            .header("Content-Type", "application/json")
            .body(br#"{"tab":"a","page":"b"}"#.to_vec())
            .unwrap();
        let got = call(&routes, request).await;
        assert_eq!(got.status(), 200);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["screen_ok"], false, "持ち主でなければ偽");
    }

    #[tokio::test]
    async fn 画面とアイコンはexeが返す() {
        let got = 取る("/favicon.ico").await;
        assert_eq!(got.status(), 200);
        assert!(String::from_utf8_lossy(got.body()).contains("<svg"));
        // 本体がまだなら、画面は**理由**を出します(503)
        let got = 取る("/").await;
        assert_eq!(got.status(), 503);
    }

    /// 覚えておくタブ(ポートが毎回変わるので localStorage は使えません)
    ///
    /// **置き場所は変えません**(環境変数を使うと、並んで走るほかの試験と
    /// 取り合いになります)。読み書きそのものは `screen_memo` の試験で見ます
    #[tokio::test]
    async fn 覚えておくタブを読み書きできる() {
        let shared = 試験の共有();
        let routes = router(shared.clone());
        let request = 通る(&shared, "POST", "/api/screen/tab")
            .header("Content-Type", "application/json")
            .body(br#"{"tab":"flash"}"#.to_vec())
            .unwrap();
        let got = call(&routes, request).await;
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["tab"], "flash");
        let got = 取る("/api/screen/tab").await;
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["tab"], "flash", "次に開いたとき同じタブが出ます");
        // 片付け(この端末の置き場所に覚えたので、元に戻します)
        let data = crate::screen_memo::data_dir(Path::new(env!("CARGO_MANIFEST_DIR")));
        let _ = std::fs::remove_file(data.join("screen.json"));
    }

    #[tokio::test]
    async fn 本体が動いていなければ画面は理由を出す() {
        let got = 取る("/").await;
        assert_eq!(got.status(), 503);
        let text = String::from_utf8_lossy(got.body()).to_string();
        assert!(text.contains("<html"), "画面は HTML で返します");
    }
}

#[cfg(test)]
mod 型の確かめ {
    #[test]
    fn sharedは送れる() {
        fn need<T: Send + Sync + 'static>() {}
        need::<super::Shared>();
    }
}
