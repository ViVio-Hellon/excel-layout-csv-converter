//! 共有の日報データ(`日報データ.sqlite3`)を**読むだけ**
//!
//! いまここにあるのは「開けるかどうかと、置いてあるライン」を見るところ
//! (画面の札に出すもの)です。ロットを探すところは次の段で移します。
//!
//! 決まりは Python 側(`converter/report_db.py`)と同じです。
//!
//! - **読むだけ。** `?mode=ro` で開きます ── 無いファイルを作らず、書けません
//! - **待たせません。** 届かない共有を確かめるだけで何十秒も止まることが
//!   あるので、`PEEK_SECONDS` 秒で見切ります
//! - **読めなくても止めません。** 理由を画面に出して、ほかの道で続けます
//! - **Access(.accdb)は読みません**(向こうと同じ線引き)

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// 表の名前の頭(向こうの `access_*_table_template` の既定)
pub const HEADER_PREFIX: &str = "T_日報ヘッダー_";
pub const DETAIL_PREFIX: &str = "T_日報明細_";

/// sqlite3 として開く拡張子
pub const SUFFIXES: [&str; 3] = ["sqlite3", "sqlite", "db"];

/// 「開けるか」を見るときの待ち時間。**探すときより短く**
pub const PEEK_SECONDS: f64 = 3.0;

/// 読めたか
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Access,
    Missing,
    Unreachable,
    Timeout,
    Error,
}

impl Status {
    pub fn as_text(&self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Access => "access",
            Status::Missing => "missing",
            Status::Unreachable => "unreachable",
            Status::Timeout => "timeout",
            Status::Error => "error",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Readout {
    pub status: Status,
    pub path: PathBuf,
    pub detail: String,
    pub seconds: f64,
    pub lines: Vec<String>,
}

impl Readout {
    pub fn ok(&self) -> bool {
        self.status == Status::Ok
    }

    /// 読まなかった・読めなかったわけ。**「〜ので」まで。**
    pub fn reason(&self) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        match self.status {
            Status::Ok => String::new(),
            Status::Access => format!("共有の日報データ({name})が Access なので"),
            Status::Missing => format!("共有の日報データ({name})がまだ無いので"),
            Status::Unreachable => {
                let where_ = self
                    .path
                    .parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                format!("共有の日報データの置き場所({where_})に届かないので")
            }
            Status::Timeout => format!(
                "共有の日報データを読むのに {}秒を超えたので",
                trim_zero(self.seconds)
            ),
            Status::Error => {
                let why = if self.detail.is_empty() {
                    String::new()
                } else {
                    format!("({})", self.detail)
                };
                format!("共有の日報データ({name})を読めなかったので{why}")
            }
        }
    }
}

/// `3.0` を `3` と書く(Python の `%g` に合わせます)
fn trim_zero(value: f64) -> String {
    let text = format!("{value}");
    text.trim_end_matches(".0").to_string()
}

pub fn is_sqlite(path: &Path) -> bool {
    path.extension()
        .map(|e| SUFFIXES.contains(&e.to_string_lossy().to_lowercase().as_str()))
        .unwrap_or(false)
}

/// 百分率で書き換える(道に記号や漢字が入っていても URI にする)
fn percent(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// 読むだけで開くための `file:` の道。
///
/// **共有(UNC)の道が肝です。** `\\\\サーバ\\共有\\…` をそのまま
/// `file://サーバ/…` にすると、sqlite3 は `サーバ` を**宛先**と読み、
/// `invalid uri authority` で開けません(現場で出ました)。宛先を空にして
/// 道だけを渡すために、**斜線を4本**にします。
pub fn uri_of(path: &Path) -> String {
    let text = path.display().to_string().replace('\\', "/");
    if let Some(rest) = text.strip_prefix("//") {
        format!("file:////{}?mode=ro", percent(rest.trim_start_matches('/')))
    } else {
        format!("file:{}?mode=ro", percent(&text))
    }
}

/// ライン名 → (見出しの表, 明細の表)。**表の名前からラインを拾います**
fn table_lines(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    let mut found: Vec<String> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type='table'")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    for name in rows {
        names.push(name?);
    }
    names.sort();
    for name in &names {
        let Some(line) = name.strip_prefix(HEADER_PREFIX) else {
            continue;
        };
        if names.contains(&format!("{DETAIL_PREFIX}{line}")) {
            found.push(line.to_string());
        }
    }
    Ok(found)
}

/// 開けるかどうかと、置いてあるラインだけ見る(画面の札に出します)。
pub fn state(path: &Path, seconds: f64) -> Readout {
    let mut out = Readout {
        status: Status::Ok,
        path: path.to_path_buf(),
        detail: String::new(),
        seconds,
        lines: Vec::new(),
    };
    if !is_sqlite(path) {
        out.status = Status::Access;
        return out;
    }
    let exists = path.is_file();
    let reachable = exists || path.parent().map(|p| p.is_dir()).unwrap_or(false);
    if !exists {
        out.status = if reachable {
            Status::Missing
        } else {
            Status::Unreachable
        };
        return out;
    }

    // **見切ります。** 届かない共有は、開くだけで何十秒も止まることがあります
    let (sender, receiver) = mpsc::channel();
    let uri = uri_of(path);
    let wait = Duration::from_secs_f64(seconds);
    std::thread::spawn(move || {
        let found = (|| -> rusqlite::Result<Vec<String>> {
            let conn = rusqlite::Connection::open_with_flags(
                &uri,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
            )?;
            conn.busy_timeout(wait)?;
            table_lines(&conn)
        })();
        let _ = sender.send(found);
    });

    match receiver.recv_timeout(wait) {
        Ok(Ok(lines)) => {
            out.lines = lines;
            out.status = Status::Ok;
        }
        Ok(Err(reason)) => {
            crate::log::warn(format!(
                "共有の日報データを読めませんでした {}: {reason}",
                path.display()
            ));
            out.status = Status::Error;
            out.detail = reason.to_string();
        }
        Err(_) => {
            crate::log::warn(format!(
                "共有の日報データを {seconds}秒で読み終われませんでした: {}",
                path.display()
            ));
            out.status = Status::Timeout;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_db_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn 日報データを作る(path: &Path, lines: &[&str]) {
        let conn = rusqlite::Connection::open(path).unwrap();
        for line in lines {
            conn.execute_batch(&format!(
                "CREATE TABLE \"{HEADER_PREFIX}{line}\" (報告日 TEXT);
                 CREATE TABLE \"{DETAIL_PREFIX}{line}\" (報告日 TEXT, LOT TEXT);"
            ))
            .unwrap();
        }
    }

    #[test]
    fn 置いてあるラインを出す() {
        let dir = 置き場所("lines");
        let path = dir.join("日報データ.sqlite3");
        日報データを作る(&path, &["L-1", "LS"]);
        let found = state(&path, PEEK_SECONDS);
        assert!(found.ok(), "{:?}", found.status);
        assert_eq!(found.lines, ["L-1", "LS"]);
        assert_eq!(found.reason(), "");
    }

    #[test]
    fn 明細だけの表はラインにしない() {
        let dir = 置き場所("half");
        let path = dir.join("日報データ.sqlite3");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(&format!("CREATE TABLE \"{DETAIL_PREFIX}L-9\" (LOT TEXT);"))
            .unwrap();
        drop(conn);
        assert!(state(&path, PEEK_SECONDS).lines.is_empty());
    }

    #[test]
    fn 読めないときは理由を言う() {
        let dir = 置き場所("why");
        // Access は読みません
        let access = state(&dir.join("日報データ.accdb"), PEEK_SECONDS);
        assert_eq!(access.status, Status::Access);
        assert!(
            access.reason().contains("Access なので"),
            "{}",
            access.reason()
        );

        // まだ無い(置き場所には届く)
        let missing = state(&dir.join("日報データ.sqlite3"), PEEK_SECONDS);
        assert_eq!(missing.status, Status::Missing);
        assert!(missing.reason().contains("まだ無いので"));

        // 置き場所に届かない
        let far = state(Path::new("/ありません/日報データ.sqlite3"), PEEK_SECONDS);
        assert_eq!(far.status, Status::Unreachable);
        assert!(far.reason().contains("届かないので"));

        // 形が違う(sqlite3 ではない中身)
        let broken = dir.join("こわれ.sqlite3");
        std::fs::write(&broken, "これはデータベースではありません").unwrap();
        let bad = state(&broken, PEEK_SECONDS);
        assert_eq!(bad.status, Status::Error);
        assert!(
            bad.reason().contains("読めなかったので"),
            "{}",
            bad.reason()
        );
    }

    #[test]
    fn 共有の道は斜線4本にする() {
        assert_eq!(
            uri_of(Path::new("//サーバ/共有/日報データ.sqlite3")),
            format!(
                "file:////{}?mode=ro",
                percent("サーバ/共有/日報データ.sqlite3")
            )
        );
        assert!(uri_of(Path::new("/tmp/a b.sqlite3")).contains("a%20b"));
        assert!(!uri_of(Path::new("/tmp/x.sqlite3")).starts_with("file:////"));
    }

    #[test]
    fn 時間を書くときは余計な0を付けない() {
        assert_eq!(trim_zero(3.0), "3");
        assert_eq!(trim_zero(2.5), "2.5");
    }
}
