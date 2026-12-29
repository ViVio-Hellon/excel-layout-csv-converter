//! 画面の骨(外枠と中身)と、起動待機画面
//!
//! これまで画面の HTML は Python(`app/shell.py` + `app/templates/`)が
//! 組み立てていました。**合言葉と守りを Rust 側へ移すため**、ここへ
//! 持ってきます ── 合言葉は Rust が作っているので(`bridge::new_token`)、
//! 画面に書き込むのも Rust の仕事になります。
//!
//! 差し込みは `{{名前}}` の置き換えだけです(Python 側と同じ)。
//! テンプレートの仕組みは持ち込みません。

use std::path::Path;

use rust_embed::Embed;

use crate::{app_config, place};

/// `app/templates/` の中身。exe に畳み込みます(画面と同じ扱い)
#[derive(Embed)]
#[folder = "../../app/templates/"]
pub struct Templates;

/// タブのアイコン。**文字とアイコンの出どころはここ1つ**
pub fn favicon() -> String {
    favicon_colored("#1f6feb")
}

pub fn favicon_colored(color: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 32 32\">\
<rect width=\"32\" height=\"32\" rx=\"6\" fill=\"{color}\"/>\
<text x=\"16\" y=\"23\" font-size=\"18\" font-family=\"sans-serif\" \
text-anchor=\"middle\" fill=\"#ffffff\">変</text></svg>"
    )
}

/// `data:` に埋められる形(Python の `urllib.parse.quote` と同じ字を残します)
pub fn quote(text: &str) -> String {
    let keep = |b: u8| b.is_ascii_alphanumeric() || b"_.-~/".contains(&b);
    let mut out = String::new();
    for b in text.as_bytes() {
        if keep(*b) {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 画面の JavaScript が起動時に受け取る値。
///
/// **間隔と上限の出どころはサーバー側ただ1つ** ── 画面にも同じ数を書くと、
/// 片方を直したときに食い違います。
pub fn boot_values(root: &Path, token: &str) -> serde_json::Value {
    let conf = app_config::conf(root);
    let number = |path: [&str; 2], fallback: i64| -> i64 {
        conf[path[0]][path[1]].as_i64().unwrap_or(fallback)
    };
    serde_json::json!({
        "app_id": app_config::APP_ID,
        "display_name": app_config::DISPLAY_NAME,
        "version": app_config::VERSION,
        // 起動ごとの合言葉。画面はこれを付けて `/api/*` を呼びます
        "token": token,
        "screen_header": crate::screen_lock::HEADER,
        "max_files": number(["limits", "max_files"], 100),
        "max_file_mb": number(["limits", "max_file_mb"], 50),
        "heartbeat_ms": number(["monitoring", "heartbeat_seconds"], 3) * 1000,
        "job_poll_ms": number(["monitoring", "job_poll_ms"], 400),
        "monitor_level": conf["monitor_level"].as_i64().unwrap_or(2),
    })
}

/// 外枠(`base.html`)に中身を差し込んで返す
pub fn render(page: &str, root: &Path, token: &str) -> String {
    let text = |name: &str| {
        Templates::get(name)
            .map(|f| String::from_utf8_lossy(&f.data).to_string())
            .unwrap_or_default()
    };
    let body = text(page);
    let mut html = text("base.html").replace("{{CONTENT}}", &body);
    let boot = serde_json::to_string(&boot_values(root, token)).unwrap_or_default();
    for (key, value) in [
        ("APP_NAME", app_config::DISPLAY_NAME.to_string()),
        ("VERSION", format!("v{}", app_config::VERSION)),
        // 版の食い違いの札。**exe と中身は1つになったので、もう出ません**
        ("VERSION_NOTE", String::new()),
        ("FAVICON", quote(&favicon())),
        ("BOOT", boot),
    ] {
        html = html.replace(&format!("{{{{{key}}}}}"), &value);
    }
    html
}

/// 起動待機画面(`converter/boot_screen.py` と同じ役目)。
///
/// **準備が終わるまでに何か出す**ためのものです ── 白い画面のままだと
/// 「動いていない」のか「待てばよい」のかが分かりません。
pub fn booting(root: &Path, token: &str) -> String {
    let logs = place::local_root(root).join("logs");
    format!(
        r#"<!DOCTYPE html>
<html lang="ja">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{name}</title>
<link rel="icon" href="data:image/svg+xml,{icon}">
<style>
 body{{margin:0;min-height:100vh;display:grid;place-items:center;
      background:#f3f4f6;color:#16202b;
      font-family:"Yu Gothic UI","Meiryo",system-ui,sans-serif}}
 .card{{background:#fff;border:1px solid #d7dde5;border-radius:12px;
       padding:28px 32px;max-width:640px;box-shadow:0 1px 3px rgba(0,0,0,.06)}}
 h1{{font-size:17px;margin:0 0 10px}}
 p{{margin:6px 0;font-size:14px;line-height:1.7}}
 .dim{{color:#5b6672;font-size:13px}}
 .bar{{height:4px;border-radius:2px;background:#e6eaf0;overflow:hidden;margin:14px 0 4px}}
 .bar i{{display:block;height:100%;width:40%;background:#1f6feb;
        animation:slide 1.3s ease-in-out infinite}}
 @keyframes slide{{0%{{margin-left:-40%}}100%{{margin-left:100%}}}}
</style>
</head>
<body>
<div class="card">
  <h1>{name} を準備しています</h1>
  <div class="bar"><i></i></div>
  <p id="stage">起動の準備中です。準備ができると、この画面が切り替わります。</p>
  <p class="dim">そのままお待ちください。切り替わらないときは、記録を見てください:<br>{logs}</p>
</div>
<script>
 const TOKEN = {token};
 async function look() {{
   try {{
     const r = await fetch("/api/health", {{cache: "no-store"}});
     const d = await r.json();
     if (d && d.ready) {{ location.reload(); return; }}
     if (d && d.stage) {{ document.getElementById("stage").textContent = d.stage; }}
   }} catch (e) {{ /* まだ答えられません */ }}
   setTimeout(look, 600);
 }}
 look();
</script>
</body>
</html>
"#,
        name = escape(app_config::DISPLAY_NAME),
        icon = quote(&favicon()),
        logs = escape(&logs.display().to_string()),
        token = serde_json::to_string(token).unwrap_or_else(|_| "\"\"".into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn 画面の骨が入っている() {
        assert!(Templates::get("base.html").is_some());
        assert!(Templates::get("index.html").is_some());
    }

    #[test]
    fn 差し込み口が残らない() {
        let html = render("index.html", &root(), "あいことば");
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(!html.contains("{{"), "差し込み口が残っています");
        assert!(html.contains("あいことば"), "合言葉を画面へ渡します");
        assert!(html.contains("panel-convert"), "中身が入っています");
    }

    #[test]
    fn 起動時の値はサーバーが決める() {
        let boot = boot_values(&root(), "x");
        assert_eq!(boot["app_id"], app_config::APP_ID);
        assert_eq!(boot["max_files"], 100);
        assert_eq!(boot["max_file_mb"], 50);
        assert_eq!(boot["heartbeat_ms"], 3000, "設定の秒を ms にします");
        assert_eq!(boot["job_poll_ms"], 400);
        assert_eq!(boot["screen_header"], crate::screen_lock::HEADER);
    }

    #[test]
    fn 待機画面は記録の在りかを出す() {
        let html = booting(&root(), "x");
        assert!(html.contains("準備しています"));
        assert!(html.contains("/api/health"), "準備ができたら切り替わります");
    }

    #[test]
    fn 符号化はpythonと同じ字を残す() {
        assert_eq!(quote("a/b~c-d_e.f"), "a/b~c-d_e.f");
        assert_eq!(quote("<svg>"), "%3Csvg%3E");
        assert_eq!(quote("変"), "%E5%A4%89");
    }
}
