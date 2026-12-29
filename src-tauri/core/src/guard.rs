//! 守り ── **Rust 側ただ1つ**になりました(`app/__init__.py` の `_check` の移し)
//!
//! 1. **Host の確認** 外のドメインを `127.0.0.1` に向けられても、Host が
//!    一致しないので弾けます(DNS リバインディング)
//! 2. **同一オリジンの確認** ブラウザが付ける `Sec-Fetch-Site` を見ます。
//!    付かない相手(curl・古い環境)は素通しし、次の合言葉で守ります
//! 3. **起動ごとの合言葉** 画面は `base.html` 経由で受け取ります
//! 4. **画面の占有** 使ってよい画面は1枚だけ(`screen_lock`)
//!
//! 免除するもの:
//! `/api/health`(まだ合言葉を知らない相手が正当に問い合わせます ── 多重
//! 起動の判定と待機画面の切り替え)と `/api/alive`(心拍。合言葉を要求すると、
//! 切れた画面が黙って死んだ扱いになります)。どちらも返すのは状態だけです。

/// 合言葉を要求する道
pub const TOKEN_REQUIRED_PREFIXES: [&str; 1] = ["/api/"];
/// そのうち、合言葉を要求しないもの
pub const TOKEN_EXEMPT: [&str; 3] = ["/api/health", "/api/alive", "/api/client/state"];
/// 「いま使っている画面か」を確かめない道
pub const SCREEN_EXEMPT: [&str; 5] = [
    "/api/health",
    "/api/alive",
    "/api/client/state",
    "/api/screen/claim",
    "/api/shutdown",
];

/// 通らなかった理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// 400 このアドレスからは使えない
    Host(String),
    /// 403 別のページから
    Origin,
    /// 401 合言葉が違う
    Token,
    /// 409 この画面はもう使えない
    Screen,
}

impl Refusal {
    pub fn status(&self) -> u16 {
        match self {
            Refusal::Host(_) => 400,
            Refusal::Origin => 403,
            Refusal::Token => 401,
            Refusal::Screen => 409,
        }
    }

    /// (見出し, 詳しく)。**Python 側と同じ言い回し**にします
    pub fn words(&self) -> (String, String) {
        match self {
            Refusal::Host(host) => ("このアドレスからは利用できません".into(), host.clone()),
            Refusal::Origin => (
                "別のページからは利用できません".into(),
                "アプリの画面から操作してください".into(),
            ),
            Refusal::Token => (
                "この操作は受け付けられません".into(),
                "アプリの画面を開き直してください".into(),
            ),
            Refusal::Screen => (
                "この画面は使えなくなりました".into(),
                "別の画面で開かれたか、しばらく応答がありませんでした。\
                 この画面を閉じて、開き直してください。"
                    .into(),
            ),
        }
    }

    /// 画面はこれを見て覆いを出します(`screen_lost`)
    pub fn screen_lost(&self) -> bool {
        matches!(self, Refusal::Screen)
    }
}

/// 使ってよい宛先(`config/app.json` の `server.host` と同じ考え)
pub fn host_ok(host: &str) -> bool {
    host.is_empty()
        || matches!(host, "127.0.0.1" | "localhost" | "app.localhost")
        // 窓(WebView2)は `app.localhost`、WebKitGTK は `localhost`
        || host.ends_with(".localhost")
}

/// 守りを通すか。`None` なら通ってよい
pub fn check(
    path: &str,
    host: &str,
    sec_fetch_site: &str,
    token_given: &str,
    token_wanted: &str,
    screen_id: &str,
    lock: &crate::screen_lock::ScreenLock,
) -> Option<Refusal> {
    let bare = host.split(':').next().unwrap_or("");
    if !host_ok(bare) {
        return Some(Refusal::Host(bare.to_string()));
    }
    if !TOKEN_REQUIRED_PREFIXES
        .iter()
        .any(|one| path.starts_with(one))
    {
        return None;
    }
    if !sec_fetch_site.is_empty() && sec_fetch_site != "same-origin" && sec_fetch_site != "none" {
        return Some(Refusal::Origin);
    }
    if !TOKEN_EXEMPT.contains(&path) && !same_secret(token_given, token_wanted) {
        return Some(Refusal::Token);
    }
    if !SCREEN_EXEMPT.contains(&path) {
        // **通った操作は生存確認を兼ねます**(長い変換の最中でも締め出されません)
        if !lock.beat(screen_id) {
            return Some(Refusal::Screen);
        }
    }
    None
}

/// 文字数で差が出ないように比べます(`secrets.compare_digest` と同じ考え)。
///
/// **空どうしは通しません** ── 合言葉を作れていないときに、何も付けない
/// 相手が通ってしまわないように
pub fn same_secret(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() || a.len() != b.len() {
        return false;
    }
    let mut same = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        same |= x ^ y;
    }
    same == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen_lock::ScreenLock;

    fn 錠付き() -> (ScreenLock, String) {
        let lock = ScreenLock::default();
        let claim = lock.claim("tab-1", "試験");
        (lock, claim.screen_id)
    }

    #[test]
    fn 合言葉が違えば断る() {
        let (lock, screen) = 錠付き();
        let got = check(
            "/api/settings",
            "127.0.0.1:8741",
            "",
            "ちがう",
            "あいことば",
            &screen,
            &lock,
        );
        assert_eq!(got, Some(Refusal::Token));
        assert_eq!(got.unwrap().status(), 401);
    }

    #[test]
    fn 画面を持っていなければ断る() {
        let (lock, _screen) = 錠付き();
        let got = check(
            "/api/settings",
            "127.0.0.1",
            "",
            "あ",
            "あ",
            "よその番号",
            &lock,
        );
        assert_eq!(got, Some(Refusal::Screen));
        assert!(got.unwrap().screen_lost(), "画面は覆いを出します");
    }

    #[test]
    fn 起動確認と心拍は免除() {
        let lock = ScreenLock::default();
        for path in ["/api/health", "/api/alive", "/api/client/state"] {
            assert_eq!(
                check(path, "127.0.0.1", "", "", "あいことば", "", &lock),
                None,
                "{path} は合言葉も画面も要りません"
            );
        }
    }

    #[test]
    fn 画面を受け取る口と停止は錠を要らない() {
        let lock = ScreenLock::default();
        for path in ["/api/screen/claim", "/api/shutdown"] {
            assert_eq!(
                check(path, "127.0.0.1", "", "あ", "あ", "", &lock),
                None,
                "{path} は画面を持っていなくても通ります(合言葉は要ります)"
            );
        }
    }

    #[test]
    fn 別のページからは断る() {
        let (lock, screen) = 錠付き();
        assert_eq!(
            check(
                "/api/settings",
                "127.0.0.1",
                "cross-site",
                "あ",
                "あ",
                &screen,
                &lock
            ),
            Some(Refusal::Origin)
        );
        // ブラウザが付けない相手(curl)は素通し(合言葉で守ります)
        assert_eq!(
            check("/api/settings", "127.0.0.1", "", "あ", "あ", &screen, &lock),
            None
        );
    }

    #[test]
    fn 外からの宛先は断る() {
        let lock = ScreenLock::default();
        let got = check("/", "www.example.com", "", "", "", "", &lock);
        assert_eq!(got, Some(Refusal::Host("www.example.com".into())));
        // 窓(WebView2)の宛先は通します
        assert!(host_ok("app.localhost"));
        assert!(host_ok("127.0.0.1"));
        assert!(host_ok("localhost"));
    }

    #[test]
    fn 画面のファイルは守りの外() {
        let lock = ScreenLock::default();
        assert_eq!(
            check("/static/js/app.js", "127.0.0.1", "", "", "あ", "", &lock),
            None
        );
    }

    #[test]
    fn 比べ方は長さが違っても落ちない() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abc", "abd"));
        assert!(!same_secret("abc", "abcd"));
        assert!(!same_secret("", ""), "空どうしは通しません");
    }
}
