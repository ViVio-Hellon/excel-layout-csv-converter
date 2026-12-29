//! 画面の占有 ── **2枚目は開かせません**(`converter/screen_lock.py` の移し)
//!
//! 同じアプリを2枚開けると、2つの画面が同じ作業状態を奪い合います。片方で
//! 「変換開始」、もう片方で「中止」。**どちらが本当か分からない**状態に
//! なるので、開くこと自体を断ります。
//!
//! 3段で止めます: ①プロセス(錠)②ここ(使ってよい画面は1枚)
//! ③ブラウザ(`screen.js` が複製タブを自分で断る)。
//!
//! **再読込は断りません** ── タブは自分の `tab_id` を持ち歩くので、同じ
//! タブなら持ち主の入れ替えとして通します。
//!
//! **数えるのは「起きていた時間」です。** PC がスリープすると時計は進むので、
//! そのぶんを差し引きます(Python 側の `awake_clock` と同じ考え)。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 画面が自分の番号を入れて送るヘッダ。**名前の出どころはここ1つ**
pub const HEADER: &str = "X-Screen-Id";

/// 既定の時間切れ(`config/app.json` の `monitoring.screen_timeout_seconds`)
pub const TIMEOUT_SECS: u64 = 12;

#[derive(Debug, Clone)]
struct Holder {
    tab_id: String,
    screen_id: String,
    agent: String,
    since: Instant,
    last_seen: Instant,
}

/// 占有を求めた結果。断るときは**理由を必ず添えます**
#[derive(Debug, Clone, Default)]
pub struct Claim {
    pub ok: bool,
    pub screen_id: String,
    pub reason: String,
    pub detail: String,
    pub retry_after: u64,
}

pub struct ScreenLock {
    timeout: AtomicU64,
    holder: Mutex<Option<Holder>>,
}

impl Default for ScreenLock {
    fn default() -> Self {
        Self::new(TIMEOUT_SECS)
    }
}

impl ScreenLock {
    pub fn new(timeout_secs: u64) -> Self {
        ScreenLock {
            timeout: AtomicU64::new(timeout_secs),
            holder: Mutex::new(None),
        }
    }

    pub fn set_timeout(&self, secs: u64) {
        self.timeout.store(secs, Ordering::SeqCst);
    }

    pub fn timeout(&self) -> u64 {
        self.timeout.load(Ordering::SeqCst)
    }

    /// **呼ぶたびに期限切れを片づけます**(掃除役を別に持たないため)
    fn current(&self, held: &mut Option<Holder>, now: Instant) -> Option<Holder> {
        if let Some(one) = held.as_ref() {
            if now.duration_since(one.last_seen) > Duration::from_secs(self.timeout()) {
                *held = None;
                return None;
            }
        }
        held.clone()
    }

    pub fn claim(&self, tab_id: &str, agent: &str) -> Claim {
        let tab_id = tab_id.trim();
        if tab_id.is_empty() {
            return Claim {
                ok: false,
                reason: "画面の識別子がありません".into(),
                detail: "ブラウザの設定で保存が禁止されている可能性があります".into(),
                ..Claim::default()
            };
        }
        let now = Instant::now();
        let mut held = self.holder.lock().unwrap_or_else(|e| e.into_inner());
        let holder = self.current(&mut held, now);
        if let Some(one) = holder.as_ref() {
            if one.tab_id != tab_id {
                let age = now.duration_since(one.since).as_secs();
                return Claim {
                    ok: false,
                    reason: "この画面は開けません".into(),
                    detail: format!(
                        "すでに別の画面で開かれています(開かれてから {age} 秒)。\
                         2枚開くと、どちらの操作が効いているのか分からなくなるため、\
                         開くことをお断りしています。"
                    ),
                    retry_after: self.timeout(),
                    ..Claim::default()
                };
            }
        }
        let screen_id = crate::bridge::new_token();
        *held = Some(Holder {
            tab_id: tab_id.to_string(),
            screen_id: screen_id.clone(),
            agent: agent.chars().take(120).collect(),
            since: holder.map(|one| one.since).unwrap_or(now),
            last_seen: now,
        });
        Claim {
            ok: true,
            screen_id,
            ..Claim::default()
        }
    }

    /// 生存確認。**持ち主でなければ偽**(画面は無効表示へ切り替えます)
    pub fn beat(&self, screen_id: &str) -> bool {
        let now = Instant::now();
        let mut held = self.holder.lock().unwrap_or_else(|e| e.into_inner());
        if self.current(&mut held, now).is_none() {
            return false;
        }
        match held.as_mut() {
            Some(one) if one.screen_id == screen_id => {
                one.last_seen = now;
                true
            }
            _ => false,
        }
    }

    pub fn release(&self, screen_id: &str) -> bool {
        let now = Instant::now();
        let mut held = self.holder.lock().unwrap_or_else(|e| e.into_inner());
        match self.current(&mut held, now) {
            Some(one) if one.screen_id == screen_id => {
                *held = None;
                true
            }
            _ => false,
        }
    }

    pub fn holds(&self, screen_id: &str) -> bool {
        if screen_id.is_empty() {
            return false;
        }
        let now = Instant::now();
        let mut held = self.holder.lock().unwrap_or_else(|e| e.into_inner());
        matches!(self.current(&mut held, now), Some(one) if one.screen_id == screen_id)
    }

    pub fn busy(&self) -> bool {
        let now = Instant::now();
        let mut held = self.holder.lock().unwrap_or_else(|e| e.into_inner());
        self.current(&mut held, now).is_some()
    }

    pub fn status(&self) -> serde_json::Value {
        let now = Instant::now();
        let mut held = self.holder.lock().unwrap_or_else(|e| e.into_inner());
        match self.current(&mut held, now) {
            None => serde_json::json!({"busy": false}),
            Some(one) => serde_json::json!({
                "busy": true,
                "age": now.duration_since(one.since).as_secs(),
                "silent": now.duration_since(one.last_seen).as_secs(),
                "agent": one.agent,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 画面は1枚だけ() {
        let lock = ScreenLock::default();
        let first = lock.claim("tab-1", "試験");
        assert!(first.ok);
        // 別のタブは断ります(理由つき)
        let second = lock.claim("tab-2", "試験");
        assert!(!second.ok);
        assert_eq!(second.reason, "この画面は開けません");
        assert!(second.detail.contains("すでに別の画面で開かれています"));
        assert_eq!(second.retry_after, TIMEOUT_SECS);
        // **同じタブの再読込は通します**(持ち主の入れ替え)
        let again = lock.claim("tab-1", "試験");
        assert!(again.ok);
        assert_ne!(again.screen_id, first.screen_id, "番号は取り直します");
        assert!(!lock.beat(&first.screen_id), "古い番号はもう使えません");
        assert!(lock.beat(&again.screen_id));
    }

    #[test]
    fn 名札が無ければ断る() {
        let lock = ScreenLock::default();
        let found = lock.claim("  ", "試験");
        assert!(!found.ok);
        assert_eq!(found.reason, "画面の識別子がありません");
    }

    #[test]
    fn 閉じたぶんは空く() {
        let lock = ScreenLock::default();
        let one = lock.claim("tab-1", "");
        assert!(lock.busy());
        assert!(lock.holds(&one.screen_id));
        assert!(lock.release(&one.screen_id));
        assert!(!lock.busy(), "空いたので次の画面が開けます");
        assert!(lock.claim("tab-2", "").ok);
    }

    #[test]
    fn 答えが途切れたら空ける() {
        let lock = ScreenLock::new(0); // すぐ時間切れ
        let one = lock.claim("tab-1", "");
        std::thread::sleep(Duration::from_millis(5));
        assert!(
            !lock.beat(&one.screen_id),
            "途切れた画面は持ち主ではありません"
        );
        assert!(lock.claim("tab-2", "").ok, "次の画面は開けます");
    }

    #[test]
    fn 様子を出せる() {
        let lock = ScreenLock::default();
        assert_eq!(lock.status()["busy"], false);
        lock.claim("tab-1", "Mozilla/5.0");
        let found = lock.status();
        assert_eq!(found["busy"], true);
        assert_eq!(found["agent"], "Mozilla/5.0");
    }
}
