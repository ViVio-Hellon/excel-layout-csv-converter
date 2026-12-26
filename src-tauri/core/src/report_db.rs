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

/// 持ってくる当たりの行の上限。**画面の上限の10倍**
pub const CAP: usize = 2000;

/// 読むのに待つ秒数(開くのも問い合わせも、まとめてこの中で)
pub const SECONDS: f64 = 8.0;

/// ページの列。VBA が作った表は `頁`、途中の版のものは `ページ`
pub const PAGE_NAMES: [&str; 2] = ["頁", "ページ"];

/// 見出しの列(共有の名前 → 集計明細CSVの見出し)
pub const HEADER_MAP: [(&str, &str); 3] = [
    ("担当者", "作業者"),
    ("昼勤", "昼稼働"),
    ("理由", "作業コメント"),
];

/// 明細の列(共有の名前 → 集計明細CSVの見出し)。**CSVと同じ字にそろえます**
pub const DETAIL_MAP: [(&str, &str); 30] = [
    ("LOT", "ロット№"),
    ("ZAI", "材・調質"),
    ("SIZ", "製品寸法 厚×幅×丈"),
    ("KEN", "検入枚数"),
    ("KZ", "梱包作業時間 開始 時"),
    ("KH", "梱包作業時間 開始 分"),
    ("SZ", "梱包作業時間 終了 時"),
    ("SH", "梱包作業時間 終了 分"),
    ("HIT", "作業人数"),
    ("AI", "合紙"),
    ("MAI", "梱包数量 個装単位 枚数"),
    ("TUT", "梱包数量 梱包単位 包数"),
    ("VC", "ＶＣ種別 両面・片面"),
    ("ET", "etc 反転・EX etc"),
    ("S", "作業停止① 記号"),
    ("TH", "作業停止① 時間(分)"),
    ("SS", "作業停止② 記号"),
    ("THS", "作業停止② 時間(分)"),
    ("STH", "作業停止③ 記号"),
    ("THT", "作業停止③ 時間(分)"),
    ("CON", "実績合計 枚数"),
    ("WEI", "実績合計 重量"),
    ("TIM", "作業時間(分)"),
    ("UNI", "単重"),
    ("Others1", "用途コード"),
    ("Others2", "用途名"),
    ("Others3", "納入先"),
    ("Others4", "包装仕様書No"),
    ("Others5", "コイル縦割"),
    ("Others6", "コイル横縦割"),
];

/// `2026年11月17日` / `2026-11-17` のどちらも読みます。
pub fn parse_report_date(text: &str) -> Option<jiff::civil::Date> {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.split('日').next() {
        if trimmed.contains('年') && trimmed.contains('月') {
            let parts: Vec<&str> = rest.split(['年', '月']).collect();
            if parts.len() == 3 {
                let year = parts[0].parse().ok()?;
                let month = parts[1].parse().ok()?;
                let day = parts[2].parse().ok()?;
                return jiff::civil::Date::new(year, month, day).ok();
            }
        }
    }
    crate::plate_source::parse_date(trimmed)
}

/// 共有の値を字に。**`1.0` は `1`** にします(VBAの整数が REAL で入ります)。
pub fn as_text(value: &rusqlite::types::Value) -> String {
    use rusqlite::types::Value;
    match value {
        Value::Null => String::new(),
        Value::Integer(n) => n.to_string(),
        Value::Real(f) if *f == f.trunc() && f.is_finite() => format!("{}", *f as i64),
        Value::Real(f) => f.to_string(),
        Value::Text(text) => text.trim().to_string(),
        Value::Blob(bytes) => String::from_utf8_lossy(bytes).trim().to_string(),
    }
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// その行のページ(`頁` と `ページ` のどちらでも。無ければ `1`)
fn page_of(row: &std::collections::BTreeMap<String, rusqlite::types::Value>) -> String {
    for name in PAGE_NAMES {
        if let Some(value) = row.get(name) {
            let text = as_text(value);
            if !text.is_empty() {
                return text;
            }
        }
    }
    "1".into()
}

type Rows = Vec<crate::plate_source::Row>;

/// 期間と**ロット№の当たり方**で、明細の行を読む。
///
/// 当たり方を関数で渡すのは、全角・小文字を揃えてから頭を比べるためです
/// ── SQL の `LIKE` では書けません。SQLの中から呼ぶので、**当たらない行は
/// 持ってきません**。`lines` が空なら、置いてある表のライン全部です。
pub fn lot_rows(
    path: &Path,
    lines: &[String],
    start: jiff::civil::Date,
    end: jiff::civil::Date,
    wanted: &str,
    seconds: f64,
    cap: usize,
) -> (Readout, Rows, bool) {
    let mut out = Readout {
        status: Status::Ok,
        path: path.to_path_buf(),
        detail: String::new(),
        seconds,
        lines: Vec::new(),
    };
    if !is_sqlite(path) {
        out.status = Status::Access;
        return (out, Vec::new(), false);
    }
    let exists = path.is_file();
    let reachable = exists || path.parent().map(|p| p.is_dir()).unwrap_or(false);
    if !exists {
        out.status = if reachable {
            Status::Missing
        } else {
            Status::Unreachable
        };
        return (out, Vec::new(), false);
    }

    let (sender, receiver) = mpsc::channel();
    let uri = uri_of(path);
    let wait = Duration::from_secs_f64(seconds);
    let (lines, wanted) = (lines.to_vec(), wanted.to_string());
    std::thread::spawn(move || {
        let found = read_lots(&uri, &lines, start, end, &wanted, wait, cap);
        let _ = sender.send(found);
    });

    match receiver.recv_timeout(wait) {
        Ok(Ok((names, rows, truncated))) => {
            out.lines = names;
            crate::log::info(format!(
                "共有の日報データから {} 行(ライン {})",
                rows.len(),
                if out.lines.is_empty() {
                    "(なし)".into()
                } else {
                    out.lines.join("／")
                }
            ));
            (out, rows, truncated)
        }
        Ok(Err(reason)) => {
            crate::log::warn(format!(
                "共有の日報データを読めませんでした {}: {reason}",
                path.display()
            ));
            out.status = Status::Error;
            out.detail = reason.to_string();
            (out, Vec::new(), false)
        }
        Err(_) => {
            crate::log::warn(format!(
                "共有の日報データを {seconds}秒で読み終われませんでした: {}",
                path.display()
            ));
            out.status = Status::Timeout;
            (out, Vec::new(), false)
        }
    }
}

#[allow(clippy::type_complexity)]
fn read_lots(
    uri: &str,
    lines: &[String],
    start: jiff::civil::Date,
    end: jiff::civil::Date,
    wanted: &str,
    wait: Duration,
    cap: usize,
) -> rusqlite::Result<(Vec<String>, Rows, bool)> {
    use std::collections::BTreeMap;

    let conn = rusqlite::Connection::open_with_flags(
        uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )?;
    conn.busy_timeout(wait)?;
    let flags = rusqlite::functions::FunctionFlags::SQLITE_UTF8
        | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC;
    conn.create_scalar_function("in_span", 1, flags, move |ctx| {
        let text: String = ctx.get_raw(0).as_str().unwrap_or("").to_string();
        let found = parse_report_date(&text);
        Ok(matches!(found, Some(day) if day >= start && day <= end) as i64)
    })?;
    let needle = wanted.to_string();
    conn.create_scalar_function("lot_hit", 1, flags, move |ctx| {
        let text: String = ctx.get_raw(0).as_str().unwrap_or("").to_string();
        Ok(crate::plate_lot::tidy_lot(&text).starts_with(&needle) as i64)
    })?;

    let names = table_lines(&conn)?;
    let mut rows: Rows = Vec::new();
    let mut truncated = false;
    for line in &names {
        if !lines.is_empty() && !lines.contains(line) {
            continue;
        }
        let header_table = format!("{HEADER_PREFIX}{line}");
        let detail_table = format!("{DETAIL_PREFIX}{line}");

        // 見出し(その直・そのページの作業者と昼稼働)
        let mut heads: BTreeMap<(String, String, String), Vec<(String, String)>> = BTreeMap::new();
        {
            let sql = format!(
                "SELECT * FROM {} WHERE in_span(\"報告日\")",
                quote(&header_table)
            );
            let mut stmt = conn.prepare(&sql)?;
            let columns: Vec<String> = stmt.column_names().map(|n| n.to_string()).collect();
            let mut found = stmt.query([])?;
            while let Some(row) = found.next()? {
                let values = row_values(row, &columns)?;
                let stamp = values.get("報告日").map(as_text).unwrap_or_default();
                let shift = values.get("直").map(as_text).unwrap_or_default();
                let page = page_of(&values);
                let head = HEADER_MAP
                    .iter()
                    .map(|(name, label)| {
                        (
                            label.to_string(),
                            values.get(*name).map(as_text).unwrap_or_default(),
                        )
                    })
                    .collect();
                heads.insert((stamp, shift, page), head);
            }
        }
        if heads.is_empty() {
            continue;
        }

        // 明細(当たった行だけ)
        let left = cap + 1 - rows.len();
        let sql = format!(
            "SELECT * FROM {} WHERE in_span(\"報告日\") AND lot_hit(\"LOT\") LIMIT ?",
            quote(&detail_table)
        );
        let mut stmt = conn.prepare(&sql)?;
        let columns: Vec<String> = stmt.column_names().map(|n| n.to_string()).collect();
        let mut found = stmt.query([left as i64])?;
        while let Some(row) = found.next()? {
            let values = row_values(row, &columns)?;
            let stamp = values.get("報告日").map(as_text).unwrap_or_default();
            let shift = values.get("直").map(as_text).unwrap_or_default();
            let page = page_of(&values);
            let Some(head) = heads.get(&(stamp.clone(), shift.clone(), page.clone())) else {
                continue; // 見出しの無い明細は紙の鍵にならない
            };
            let day = parse_report_date(&stamp);
            let mut one = crate::plate_source::Row::new();
            one.insert(
                "日付".into(),
                day.map(crate::plate_source::date_text).unwrap_or(stamp),
            );
            let name = values.get("ライン").map(as_text).unwrap_or_default();
            one.insert(
                "ライン".into(),
                if name.is_empty() { line.clone() } else { name },
            );
            one.insert("直".into(), shift);
            one.insert("ページ".into(), page);
            one.insert(
                "行".into(),
                values.get("行番号").map(as_text).unwrap_or_default(),
            );
            for (name, label) in DETAIL_MAP {
                if let Some(value) = values.get(name) {
                    one.insert(label.to_string(), as_text(value));
                }
            }
            for (label, value) in head {
                one.insert(label.clone(), value.clone());
            }
            rows.push(one);
        }
        if rows.len() > cap {
            truncated = true;
            rows.truncate(cap);
            return Ok((names, rows, truncated));
        }
    }
    Ok((names, rows, truncated))
}

fn row_values(
    row: &rusqlite::Row,
    columns: &[String],
) -> rusqlite::Result<std::collections::BTreeMap<String, rusqlite::types::Value>> {
    let mut out = std::collections::BTreeMap::new();
    for (at, name) in columns.iter().enumerate() {
        out.insert(name.clone(), row.get::<_, rusqlite::types::Value>(at)?);
    }
    Ok(out)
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
