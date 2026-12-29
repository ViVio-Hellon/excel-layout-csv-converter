//! 画面の口 ── **Axum の Router 1つ**。窓(Tauri)は知りません。
//!
//! 第0段(土台)のいまの姿です。
//!
//! ```text
//!   画面(HTML/CSS/JS)
//!        │
//!        ├─ /static/…  ──▶ **exe の中から**出します(`assets`)
//!        │
//!        └─ それ以外    ──▶ Python へ中継(`bridge` → `bridge.py`)
//!                            画面(`/`)・API・設定は当面そのまま
//! ```
//!
//! **運び方は2通り、口は1つ**です。
//!
//! | | 運び方 | 使うところ |
//! |---|---|---|
//! | 窓 | `call()` ── Router を**直に**呼ぶ(ソケットを開かない) | デスクトップ版 |
//! | 待ち受け | `serve()` ── `127.0.0.1` の空きポート | ブラウザ版・確かめ |
//!
//! どちらも同じ `router()` を通るので、**処理を2通り持ちません**。

pub mod access;
pub mod app_config;
pub mod assets;
pub mod bridge;
pub mod browser;
pub mod check;
pub mod check_report;
pub mod cli;
pub mod control;

pub mod distribution;
pub mod flash;
pub mod guard;
pub mod html;
pub mod intake;
pub mod jobs;
pub mod log;
pub mod pages;
pub mod place;
pub mod plate_graph;
pub mod plate_lot;
pub mod plate_out;
pub mod plate_paper;
pub mod plate_source;
pub mod report_db;
pub mod router;
pub mod run;
pub mod screen_lock;
pub mod screen_memo;
pub mod settings;
pub mod shell;
pub mod stop_reasons;
pub mod tally;
pub mod tally_csv;
pub mod totals;
pub mod workday;
pub mod xlsx;
pub mod xlsx_read;

pub use bridge::{Bridge, Phase};
pub use router::{bind, call, router, serve, serve_on};
