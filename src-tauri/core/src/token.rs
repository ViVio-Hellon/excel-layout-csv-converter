//! 起動ごとの合言葉(画面の HTML に入ります)
//!
//! `bridge.rs`(Python との橋)にあったものを、Python を外すときにここへ
//! 移しました。**推し当てられない**ことだけが要るので、時計と場所と
//! 数えを混ぜて作ります(鍵として使うものではありません ── この端末の
//! 中で、画面以外からの操作を断るためのものです)。

use std::sync::atomic::{AtomicU64, Ordering};

static COUNT: AtomicU64 = AtomicU64::new(0);

/// 新しい合言葉。**ASCII だけ**(HTTP の見出しに入れるため)
pub fn new() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|one| one.as_nanos())
        .unwrap_or(0);
    let count = COUNT.fetch_add(1, Ordering::SeqCst);
    let here = &count as *const u64 as usize;
    format!("{now:x}{count:x}{here:x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn そのつど違う_asciiだけ() {
        let a = new();
        let b = new();
        assert_ne!(a, b);
        assert!(a.len() >= 16, "短すぎます: {a}");
        assert!(a.chars().all(|one| one.is_ascii_hexdigit()), "{a}");
    }
}
