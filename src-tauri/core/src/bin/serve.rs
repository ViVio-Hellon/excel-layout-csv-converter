//! 手元で確かめるための待ち受け ── `cargo run -p xlcsv-core --bin serve`
//!
//! 窓(Tauri)は Linux では組み立てられないので(GTK)、口の確認はこれで行います。
//! Python を子として起こし、`127.0.0.1` の空きポートで待ち受けます。
//!
//! ```text
//! XLCSV_ROOT=/…/excel-layout-csv-converter cargo run -p xlcsv-core --bin serve -- 8750
//! ```
//!
//! **配るものではありません**(ブラウザ版の口を Rust へ移す第1段で、
//! これが `ExcelCsvConverter.exe --browser` になります)。

use std::path::PathBuf;
use std::sync::Arc;

use xlcsv_core::bridge::{new_token, Bridge};
use xlcsv_core::router::{router, serve, Shared};

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let root = std::env::var("XLCSV_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::current_dir().expect("いまの場所が分かりません"));
    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let bridge: Arc<Bridge> = Bridge::new(root.clone(), new_token());
    bridge.start();
    eprintln!("Python: {} / 状態: {:?}", bridge.python(), bridge.phase());

    serve(router(Shared { bridge, root }), port).await
}
