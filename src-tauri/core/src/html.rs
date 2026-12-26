//! 紙(印刷用HTML)を読むための、**小さな走り読み**
//!
//! Python 側は `html.parser` を使っています。こちらは同じことをする
//! 最小のものを自前で持ちます ── 読むのは**自分たちが書き出した紙**で、
//! 欲しいのは「開き札・閉じ札・字」だけだからです。
//!
//! 荒れていても止まりません(閉じ忘れ・知らない札は読み飛ばします)。

/// 走り読みが出すもの
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// 開き札(名前は小文字、属性も名前は小文字)
    Start {
        name: String,
        attrs: Vec<(String, String)>,
    },
    End {
        name: String,
    },
    Text(String),
}

/// `&amp;` のような書き方を字に戻す(`convert_charrefs=True` と同じ)
pub fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|end| *end <= 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let found = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            other => other
                .strip_prefix('#')
                .and_then(|digits| match digits.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => digits.parse::<u32>().ok(),
                })
                .and_then(char::from_u32),
        };
        match found {
            Some(ch) => {
                out.push(ch);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn attrs_of(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes: Vec<char> = text.chars().collect();
    let mut at = 0;
    while at < bytes.len() {
        while at < bytes.len() && bytes[at].is_whitespace() {
            at += 1;
        }
        let start = at;
        while at < bytes.len() && !bytes[at].is_whitespace() && bytes[at] != '=' {
            at += 1;
        }
        if start == at {
            break;
        }
        let name: String = bytes[start..at].iter().collect::<String>().to_lowercase();
        while at < bytes.len() && bytes[at].is_whitespace() {
            at += 1;
        }
        let mut value = String::new();
        if at < bytes.len() && bytes[at] == '=' {
            at += 1;
            while at < bytes.len() && bytes[at].is_whitespace() {
                at += 1;
            }
            if at < bytes.len() && (bytes[at] == '"' || bytes[at] == '\'') {
                let quote = bytes[at];
                at += 1;
                let from = at;
                while at < bytes.len() && bytes[at] != quote {
                    at += 1;
                }
                value = bytes[from..at].iter().collect();
                at += 1;
            } else {
                let from = at;
                while at < bytes.len() && !bytes[at].is_whitespace() {
                    at += 1;
                }
                value = bytes[from..at].iter().collect();
            }
        }
        out.push((name, unescape(&value)));
    }
    out
}

/// HTML を走り読みして、開き札・閉じ札・字を並べます。
pub fn scan(text: &str) -> Vec<Event> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        if at > 0 {
            out.push(Event::Text(unescape(&rest[..at])));
        }
        rest = &rest[at..];
        // 注記と宣言は読み飛ばします
        if let Some(body) = rest.strip_prefix("<!--") {
            match body.find("-->") {
                Some(end) => {
                    rest = &body[end + 3..];
                    continue;
                }
                None => return out,
            }
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            match rest.find('>') {
                Some(end) => {
                    rest = &rest[end + 1..];
                    continue;
                }
                None => return out,
            }
        }
        let Some(end) = rest.find('>') else {
            out.push(Event::Text(unescape(rest)));
            return out;
        };
        let inside = &rest[1..end];
        rest = &rest[end + 1..];
        if let Some(name) = inside.strip_prefix('/') {
            let name = name.trim().to_lowercase();
            if !name.is_empty() {
                out.push(Event::End { name });
            }
            continue;
        }
        // **自分で閉じる札**(`<br/>`)は、先に見分けます
        let closed = inside.trim_end().ends_with('/');
        let inside = inside.trim_end().strip_suffix('/').unwrap_or(inside);
        let mut parts = inside.splitn(2, |c: char| c.is_whitespace());
        let name = parts.next().unwrap_or("").trim().to_lowercase();
        if name.is_empty() {
            continue;
        }
        let attrs = attrs_of(parts.next().unwrap_or(""));
        out.push(Event::Start {
            name: name.clone(),
            attrs,
        });
        if closed {
            out.push(Event::End { name });
        }
    }
    if !rest.is_empty() {
        out.push(Event::Text(unescape(rest)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 札と字を並べる() {
        let found =
            scan(r#"<table class="head__keys"><tr><td>作業者名</td><td>山田</td></tr></table>"#);
        assert_eq!(
            found[0],
            Event::Start {
                name: "table".into(),
                attrs: vec![("class".into(), "head__keys".into())]
            }
        );
        assert!(found.contains(&Event::Text("作業者名".into())));
        assert!(found.contains(&Event::End { name: "td".into() }));
    }

    #[test]
    fn 書き方が荒れていても止まらない() {
        // 閉じ忘れ・自分で閉じる札・注記・宣言
        let found = scan("<!DOCTYPE html><!-- めも --><br/><p>字<p>字2");
        assert!(found.contains(&Event::Start {
            name: "br".into(),
            attrs: vec![]
        }));
        assert!(found.contains(&Event::End { name: "br".into() }));
        assert!(found.contains(&Event::Text("字2".into())));
    }

    #[test]
    fn 書き換えた字を戻す() {
        assert_eq!(unescape("a&amp;b&lt;c&gt;d&#39;e&#x41;"), "a&b<c>d'eA");
        assert_eq!(unescape("そのまま"), "そのまま");
        assert_eq!(unescape("& ない"), "& ない");
    }

    #[test]
    fn 属性は引用符のあるなし両方() {
        let found = scan("<td colspan=2 rowspan=\"3\" class='x y'>");
        let Event::Start { attrs, .. } = &found[0] else {
            panic!("開き札ではありません");
        };
        assert_eq!(attrs[0], ("colspan".into(), "2".into()));
        assert_eq!(attrs[1], ("rowspan".into(), "3".into()));
        assert_eq!(attrs[2], ("class".into(), "x y".into()));
    }
}
