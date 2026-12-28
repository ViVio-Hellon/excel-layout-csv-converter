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

/// `/api/client/state` ── 画面の生存の合図と「保存していない設定」
///
/// 連携契約 v1 §6・§10: 未保存があるあいだ `--stop` は 3 を返します。
/// ブラウザ版は、画面が全部閉じられたら自分で終わります。
/// **錠も守りも要りません**(業務のデータは載りません)。
async fn client_state_route(request: Request) -> Response {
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
async fn screen_tab_get(State(shared): State<Shared>) -> Response {
    json(serde_json::json!({"ok": true, "tab": crate::screen_memo::tab(&shared.root)}))
}

async fn screen_tab_post(State(shared): State<Shared>, request: Request) -> Response {
    let body = to_bytes(request.into_body(), bridge::MAX_BODY)
        .await
        .unwrap_or_default();
    let found: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    let tab = crate::screen_memo::remember(&shared.root, found["tab"].as_str().unwrap_or(""));
    json(serde_json::json!({"ok": true, "tab": tab}))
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
    if let Some(refusal) = pass_gate(&shared, &request) {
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
    if let Some(refusal) = pass_gate(&shared, &request) {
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
    if let Some(refusal) = pass_gate(&shared, &request) {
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
    if let Some(refusal) = pass_gate(&shared, &request) {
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
    if let Some(refusal) = pass_gate(&shared, &request) {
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
        // 中継する口(業務のデータを返すもの)は断ります
        let got = 取る("/api/job").await;
        assert_eq!(got.status(), 503);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["ok"], false);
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
        let routes = 試験用();
        let request = http::Request::builder()
            .method("POST")
            .uri("/api/client/state")
            .header("Content-Type", "application/json")
            .body(br#"{"page":"ab","dirty":false,"closed":false,"hidden":false}"#.to_vec())
            .unwrap();
        let got = call(&routes, request).await;
        assert_eq!(got.status(), 200);
        let body: serde_json::Value = serde_json::from_slice(got.body()).unwrap();
        assert_eq!(body["ok"], true);
    }

    /// 覚えておくタブ(ポートが毎回変わるので localStorage は使えません)
    ///
    /// **置き場所は変えません**(環境変数を使うと、並んで走るほかの試験と
    /// 取り合いになります)。読み書きそのものは `screen_memo` の試験で見ます
    #[tokio::test]
    async fn 覚えておくタブを読み書きできる() {
        let routes = 試験用();
        let request = http::Request::builder()
            .method("POST")
            .uri("/api/screen/tab")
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
