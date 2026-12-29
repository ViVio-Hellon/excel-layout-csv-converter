//! 停止内訳(記号 → 内訳名)── **出どころを2つ持ち、どちらを読んだか言う**
//!
//! `converter/stop_reasons.py` の移しです。決まりそのものは共通部品
//! (`nippou_core::stops`)が持っています。
//!
//! ```text
//! 停止内訳.csv        メモ帳で直せる。**管理者の鍵が要りません**
//! 伝送用ファイルの表  参照用マスタ(作業停止時間内訳_1/_2/_3)
//! ```
//!
//! **重ねません**(分類ごとに、CSVに行があればCSV)── 重ねると
//! 「CSVから消した理由が表から戻ってくる」ので、CSVを書き換えても
//! 一覧から消せなくなります。
//!
//! 伝送用ファイルは **`.sqlite3` を先に見ます**(上流が Access から
//! 移っているため)。無ければ `.accdb` を **cscript → VBScript → ADODB →
//! ACE** で読みます(`access.rs`)。
//!
//! **読めなくても変換は止めません。** 読めなかったことと、その結果どこが
//! 空になるかを言って、先へ進みます。

use std::path::{Path, PathBuf};

use nippou_core::stops::{self, Category, Origin, Reason, Reasons};

use crate::settings::{self, Settings};

/// 参照用マスタの名前(写しの `transmission_master_filename` と同じ)
pub const MASTER_STEM: &str = "伝送用ファイル";
/// 読む表(写しの `stop_reason_tables` と同じ)
pub const TABLES: [&str; 3] = [
    "作業停止時間内訳_1",
    "作業停止時間内訳_2",
    "作業停止時間内訳_3",
];

/// CSVの書き方の見本。画面と `読み方.txt` に出します
pub const SAMPLE: [&str; 4] = [
    "分類,内訳番号,内訳,備考",
    "1,0,休憩食事,",
    "2,イ,突発停止(機械),",
    "3,A,段取り変更,",
];

/// 伝送用ファイルの道。**`.sqlite3` → `.db` → `.accdb` の順に見ます**
pub fn master_path(root: &Path, found: &Settings) -> PathBuf {
    let dir = settings::resolve(root, found.get("ref_dir")).unwrap_or_default();
    for suffix in ["sqlite3", "db"] {
        let candidate = dir.join(format!("{MASTER_STEM}.{suffix}"));
        if candidate.is_file() {
            return candidate;
        }
    }
    // **見つからなくても、その道を返します**(「ありません」は読む側が言う)
    dir.join(format!("{MASTER_STEM}.accdb"))
}

/// 停止内訳が読めたか。**画面・記録で同じものを使います**
#[derive(Debug, Clone, Default)]
pub struct Status {
    pub ok: bool,
    /// 使える記号の数
    pub codes: usize,
    pub csv_path: String,
    pub csv_exists: bool,
    pub csv_error: String,
    pub master_path: String,
    /// 分類 → `CSV` / `マスタ` / ""(どちらにも無い)
    pub origins: Vec<(String, String)>,
    /// CSVの直すところ(行番号つき)。**黙って捨てません**
    pub problems: Vec<String>,
}

impl Status {
    /// 分類ごとの出どころを1行で
    pub fn where_(&self) -> String {
        self.origins
            .iter()
            .map(|(name, origin)| {
                format!("{name}={}", if origin.is_empty() { "無し" } else { origin })
            })
            .collect::<Vec<_>>()
            .join(" / ")
    }

    fn tail(&self) -> String {
        if self.problems.is_empty() {
            return String::new();
        }
        format!(
            "。停止内訳CSVに直すところがあります: {}",
            self.problems
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ／ ")
        )
    }

    /// 人に出す1行(読めたときは出どころ、読めないときは影響まで)
    pub fn text(&self) -> String {
        if self.ok {
            let mut found = format!("停止内訳: {}記号({})", self.codes, self.where_());
            if self.csv_exists {
                found += &format!("／CSV: {}", self.csv_path);
            }
            if self.origins.iter().any(|(_, origin)| origin == "マスタ") {
                found += &format!("／マスタ: {}", self.master_path);
            }
            return found + &self.tail();
        }
        let why = if !self.csv_error.is_empty() {
            format!(" ── {}", self.csv_error)
        } else if self.csv_exists {
            String::new()
        } else {
            " ── ありません".to_string()
        };
        format!(
            "停止内訳が読めません(CSV: {}{why}／マスタ: {})。\
             停止内訳CSVの「内訳」欄が空になります(記号と分類は出ます)。\
             設定部の「停止内訳CSVの置き場所」か「参照用マスタの置き場所」で指定できます{}",
            self.csv_path,
            self.master_path,
            self.tail()
        )
    }

    pub fn as_json(&self) -> serde_json::Value {
        let mut origins = serde_json::Map::new();
        for (name, origin) in &self.origins {
            origins.insert(name.clone(), serde_json::json!(origin));
        }
        serde_json::json!({
            "ok": self.ok, "codes": self.codes, "text": self.text(),
            "csv_path": self.csv_path, "csv_exists": self.csv_exists,
            "csv_error": self.csv_error, "master_path": self.master_path,
            "origins": serde_json::Value::Object(origins),
            "problems": self.problems,
        })
    }
}

/// 伝送用ファイルの3つの表を読む。読めなければ空(理由つき)
pub fn read_master(root: &Path, path: &Path) -> (Reasons, String) {
    let mut out = Reasons::default();
    if !path.is_file() {
        return (out, String::new());
    }
    let sqlite = path
        .extension()
        .map(|one| {
            let text = one.to_string_lossy().to_lowercase();
            text == "sqlite3" || text == "db"
        })
        .unwrap_or(false);
    for (at, table) in TABLES.iter().enumerate() {
        let rows = if sqlite {
            read_sqlite_table(path, table)
        } else {
            crate::access::read_table(root, path, table)
        };
        match rows {
            Err(reason) => return (Reasons::default(), reason),
            Ok(rows) => {
                for row in rows {
                    let code = row.get("内訳番号").cloned().unwrap_or_default();
                    let label = row.get("内訳").cloned().unwrap_or_default();
                    if code.is_empty() && label.is_empty() {
                        continue;
                    }
                    out[at].push(Reason { code, label });
                }
            }
        }
    }
    (out, String::new())
}

/// `.sqlite3` の表を読む(**共有のファイルは読むだけ**)
fn read_sqlite_table(
    path: &Path,
    table: &str,
) -> Result<Vec<std::collections::BTreeMap<String, String>>, String> {
    let open = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    );
    let conn = open.map_err(|e| format!("開けません: {e}"))?;
    let sql = format!("SELECT \"内訳番号\", \"内訳\" FROM \"{table}\"");
    let mut stmt = conn.prepare(&sql).map_err(|e| format!("読めません: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let code: String = row.get::<_, Option<String>>(0)?.unwrap_or_default();
            let label: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            Ok((code, label))
        })
        .map_err(|e| format!("読めません: {e}"))?;
    let mut out = Vec::new();
    for row in rows {
        let (code, label) = row.map_err(|e| format!("読めません: {e}"))?;
        let mut one = std::collections::BTreeMap::new();
        one.insert("内訳番号".to_string(), code);
        one.insert("内訳".to_string(), label);
        out.push(one);
    }
    Ok(out)
}

/// いまの設定で停止内訳を読み、**どこから読めたか**を返す
pub fn read(root: &Path, found: &Settings) -> (Status, stops::Picked) {
    let csv_path = settings::stop_csv_path(root, found).unwrap_or_else(|| {
        // 空なら参照用マスタの置き場所の既定の名前(写しの既定と同じ)
        settings::resolve(root, found.get("ref_dir"))
            .unwrap_or_default()
            .join(settings::STOP_CSV_NAME)
    });
    let master = master_path(root, found);
    let mut status = Status {
        csv_path: csv_path.display().to_string(),
        master_path: master.display().to_string(),
        csv_exists: csv_path.is_file(),
        ..Status::default()
    };
    let csv = match std::fs::read(&csv_path) {
        Ok(raw) => stops::parse_csv(&raw),
        Err(reason) if status.csv_exists => {
            status.csv_error = reason.to_string();
            stops::ReasonCsv::default()
        }
        Err(_) => stops::ReasonCsv::default(),
    };
    status.problems = csv
        .problems
        .iter()
        .map(|one| format!("{}行目: {}", one.line, one.reason))
        .collect();
    let (rows, trouble) = read_master(root, &master);
    if !trouble.is_empty() && status.csv_error.is_empty() {
        status.csv_error = trouble;
    }
    let picked = stops::pick(csv.reasons, rows);
    status.origins = Category::ALL
        .iter()
        .zip(picked.origins.iter())
        .map(|(category, origin)| {
            (
                category.name().to_string(),
                match origin {
                    Origin::Csv => "CSV".to_string(),
                    Origin::Master => "マスタ".to_string(),
                    Origin::Nowhere => String::new(),
                },
            )
        })
        .collect();
    let codes = picked.labels();
    status.codes = codes.len();
    status.ok = !codes.is_empty();
    (status, picked)
}

/// `(読めたか, 1行の知らせ)`
pub fn notice(root: &Path, found: &Settings) -> (bool, String) {
    let (status, _picked) = read(root, found);
    (status.ok, status.text())
}

/// 記号 → 内訳名。**読めなければ空**(呼ぶ側は記号のまま出します)
pub fn codes(root: &Path, found: &Settings) -> stops::Labels {
    read(root, found).1.labels()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_stop_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn 設定(dir: &Path, stop_csv: &str) -> Settings {
        let values = serde_json::json!({
            "ref_dir": dir.display().to_string(),
            "stop_csv": stop_csv,
            "output_dir": dir.display().to_string(),
        });
        settings::save_to(&dir.join("data"), dir, &values)
    }

    #[test]
    fn csvから読めたら出どころを言う() {
        let dir = 置き場所("csv");
        std::fs::write(
            dir.join("停止内訳.csv"),
            "分類,内訳番号,内訳,備考\n1,0,休憩食事,\n2,イ,突発停止(機械),\n",
        )
        .unwrap();
        let found = 設定(&dir, "");
        let (status, picked) = read(dir.as_path(), &found);
        assert!(status.ok, "{}", status.text());
        assert_eq!(status.codes, 2);
        assert!(status.csv_exists);
        assert_eq!(
            picked.labels().get("0").map(String::as_str),
            Some("休憩食事")
        );
        assert!(status.text().contains("設備停止=CSV"), "{}", status.text());
        assert!(
            status.text().contains("ハンドリング=無し"),
            "{}",
            status.text()
        );
    }

    #[test]
    fn 読めないときは影響まで言う() {
        let dir = 置き場所("none");
        let found = 設定(&dir, "");
        let (status, _picked) = read(dir.as_path(), &found);
        assert!(!status.ok);
        assert!(status.text().contains("停止内訳が読めません"));
        assert!(status.text().contains("「内訳」欄が空になります"));
        assert!(!notice(dir.as_path(), &found).0);
    }

    #[test]
    fn 伝送用ファイルはsqlite3を先に見る() {
        let dir = 置き場所("master");
        let found = 設定(&dir, "");
        // 無ければ accdb の道を返します(読む側が「ありません」と言う)
        assert!(master_path(dir.as_path(), &found)
            .display()
            .to_string()
            .ends_with("伝送用ファイル.accdb"));
        std::fs::write(dir.join("伝送用ファイル.sqlite3"), b"").unwrap();
        assert!(master_path(dir.as_path(), &found)
            .display()
            .to_string()
            .ends_with("伝送用ファイル.sqlite3"));
    }

    #[test]
    fn マスタから読む_csvに無い分類だけ() {
        let dir = 置き場所("pick");
        // sqlite3 の表を作ります(本物と同じ列名)
        let db = dir.join("伝送用ファイル.sqlite3");
        let conn = rusqlite::Connection::open(&db).unwrap();
        for table in TABLES {
            conn.execute(
                &format!("CREATE TABLE \"{table}\" (\"内訳番号\" TEXT, \"内訳\" TEXT)"),
                [],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO \"作業停止時間内訳_1\" VALUES ('0', '休憩食事')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO \"作業停止時間内訳_3\" VALUES ('A', '段取り変更')",
            [],
        )
        .unwrap();
        drop(conn);
        // CSV は分類2だけ持ちます
        std::fs::write(
            dir.join("停止内訳.csv"),
            "分類,内訳番号,内訳,備考\n2,イ,突発停止(機械),\n",
        )
        .unwrap();
        let found = 設定(&dir, "");
        let (status, picked) = read(dir.as_path(), &found);
        assert!(status.ok);
        assert_eq!(status.codes, 3, "CSV1つ + マスタ2つ");
        let labels = picked.labels();
        assert_eq!(labels.get("イ").map(String::as_str), Some("突発停止(機械)"));
        assert_eq!(labels.get("0").map(String::as_str), Some("休憩食事"));
        assert_eq!(labels.get("A").map(String::as_str), Some("段取り変更"));
        let text = status.text();
        assert!(text.contains("設備停止=マスタ"), "{text}");
        assert!(text.contains("不稼働=CSV"), "{text}");
    }
}
