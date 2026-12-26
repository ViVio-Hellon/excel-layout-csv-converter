//! 手元で確かめるための入口 ── `cargo run -p xlcsv-core --bin serve`
//!
//! 窓(Tauri)は Linux では組み立てられないので(GTK)、口の確認はこれで行います。
//! **中身は配る exe の `--browser` とまったく同じ道**です
//! (`xlcsv_core::browser::run`)。
//!
//! ```text
//! XLCSV_ROOT=/…/excel-layout-csv-converter cargo run -p xlcsv-core --bin serve
//! ```

use std::path::PathBuf;

fn main() -> ! {
    let root = std::env::var("XLCSV_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::current_dir().expect("いまの場所が分かりません"));
    xlcsv_core::log::start(&root);
    xlcsv_core::browser::run(root)
}
