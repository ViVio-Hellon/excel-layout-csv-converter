//! 画面の口を1つ呼んで、答えを JSON で出す ── **突き合わせ試験のため**だけ
//!
//! 配る exe には入りません(exe は同じ Router を窓・ブラウザ版から使います)。
//!
//! ```text
//! api-dump <GET|POST> <道> [本文JSON]
//!   XLCSV_ROOT       ツールの置き場所(既定 .)
//!   XLCSV_LOCAL_DIR  この端末の置き場所(設定・受け取り置き場)
//! ```

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let method = args.first().cloned().unwrap_or_else(|| "GET".into());
    let path = args.get(1).cloned().unwrap_or_else(|| "/".into());
    let body = args.get(2).cloned().unwrap_or_default();
    let root = PathBuf::from(std::env::var("XLCSV_ROOT").unwrap_or_else(|_| ".".into()));

    let token = "api-dump-token".to_string();
    let bridge = xlcsv_core::bridge::Bridge::stopped_with(root.clone(), token.clone());
    let shared = xlcsv_core::router::Shared::new(bridge, root);
    let screen = shared.lock.claim("api-dump", "api-dump").screen_id;
    let routes = xlcsv_core::router::router(shared);

    let request = http::Request::builder()
        .method(method.as_str())
        .uri(&path)
        .header("X-Tool-Token", &token)
        .header(xlcsv_core::screen_lock::HEADER, &screen)
        .header("Content-Type", "application/json")
        .body(body.into_bytes())
        .expect("要求を組み立てられません");

    let turn = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("仕組みを作れません");
    let reply = turn.block_on(xlcsv_core::router::call(&routes, request));
    let status = reply.status().as_u16();
    let text = String::from_utf8_lossy(reply.body()).to_string();
    // 画面と同じ形で出します(status も見るので、包んで出します)
    let body: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::json!(text));
    println!("{}", serde_json::json!({"status": status, "body": body}));
}
