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
use crate::{assets, flash, pages, place, plate_paper, plate_source, report_db, settings};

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
}

pub fn router(shared: Shared) -> Router {
    Router::new()
        .route("/static/{*path}", get(static_file))
        // ここから下は **Rust が答える口**(第1段)。残りは Python へ中継します
        .route("/api/flash", get(flash_route))
        .route("/api/plate", get(plate_route))
        .route("/api/plate/paper", post(plate_paper_route))
        .fallback(proxy)
        .with_state(shared)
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

/// 守り(合言葉・画面の錠・心拍)は **Python 側ただ1つ**です。
///
/// Rust が答える口も、答える前にここを通します ── 2か所に書くと、片方だけ
/// 直したときに片方が緩みます。通らなければ、**向こうの断りをそのまま**
/// 画面へ返します(言い回しも状態も変わりません)。
fn pass_gate(shared: &Shared, request: &Request) -> Option<Response> {
    let bridge = shared.bridge.as_ref();
    let path = request.uri().path().to_string();
    match bridge.call("GET", "/api/gate", "", headers_of(request), b"") {
        Ok(reply) if reply.status == 200 => None,
        Ok(reply) => {
            let mut builder = Response::builder().status(reply.status);
            for (k, v) in &reply.headers {
                if k.eq_ignore_ascii_case("content-length")
                    || k.eq_ignore_ascii_case("transfer-encoding")
                {
                    continue;
                }
                builder = builder.header(k.as_str(), v.as_str());
            }
            Some(
                builder
                    .body(Body::from(reply.body))
                    .unwrap_or_else(|_| refuse(500, "応答を組み立てられません", "")),
            )
        }
        Err(reason) => {
            crate::log::warn(format!("{path} の守りを確かめられません: {reason}"));
            Some(refuse(503, "本体が答えません", &reason))
        }
    }
}

/// `/api/flash` ── ライン速報(**Rust が答えます**。読むだけ)
async fn flash_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = pass_gate(&shared, &request) {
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
    if let Some(refusal) = pass_gate(&shared, &request) {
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

/// `/api/plate/paper` ── 「日報を見る」。その行のあるページの紙を別の窓で開く
///
/// **ダウンロードはしません**(この端末の既定のブラウザに開かせます)。
/// 開けるのは参照パスの中だけで、**画面から来た字がそのまま道になることは
/// ありません** ── ラインは一覧にある名前しか受けません。
async fn plate_paper_route(State(shared): State<Shared>, request: Request) -> Response {
    if let Some(problem) = not_ready(&shared, false) {
        return problem;
    }
    if let Some(refusal) = pass_gate(&shared, &request) {
        return refusal;
    }
    let base = match plate_base(&shared.root) {
        Ok(base) => base,
        Err(problem) => return refuse(400, "板データを読めません", &problem),
    };
    let body = match to_bytes(request.into_body(), bridge::MAX_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => return refuse(413, "大きすぎます", bridge::TOO_LARGE_MESSAGE),
    };
    let asked: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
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

/// 取って、待ち受けるところまで(確かめ用)。
pub async fn serve(router: Router, port: u16) -> std::io::Result<()> {
    let bound = bind(port).await?;
    eprintln!("http://127.0.0.1:{}/", bound.port);
    serve_on(bound.listener, router).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Python を起こさない Router(中継は「動いていません」になります)
    fn 試験用() -> Router {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        router(Shared {
            bridge: Bridge::stopped(root.clone()),
            root,
        })
    }

    async fn 取る(path: &str) -> http::Response<Vec<u8>> {
        let request = http::Request::builder().uri(path).body(Vec::new()).unwrap();
        call(&試験用(), request).await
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

    #[tokio::test]
    async fn 本体が動いていなければapiは断る() {
        let got = 取る("/api/health").await;
        assert_eq!(got.status(), 503);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["ok"], false);
    }

    #[tokio::test]
    async fn 本体が動いていなければ画面は理由を出す() {
        let got = 取る("/").await;
        assert_eq!(got.status(), 503);
        let text = String::from_utf8_lossy(got.body()).to_string();
        assert!(text.contains("<html"), "画面は HTML で返します");
    }
}
