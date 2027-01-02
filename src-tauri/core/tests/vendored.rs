//! 共通部品の写し(`vendor/nippou-core`)が、**元と1バイトも違わない**か
//!
//! 1. 記録した指紋(`vendor/nippou-core.sha256`)と、いつも比べます
//! 2. 元(all-tools)が読めるときは、**元のコミットそのもの**とも比べます。
//!    all-tools が非公開になる・網に出られないときは 1 だけになります
//!
//! 落ちたら、写しのほうを直したということです。写しは直しません ──
//! all-tools で直して、写し直します(`VENDOR.md`)。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

const SOURCE: &str = "https://github.com/ViVio-Hellon/all-tools";
const INSIDE: &str = "crates/nippou-core/";
/// 写していないもの(元の試験・見本。組み立てには要りません)
const LEFT_OUT: [&str; 3] = ["golden/", "tests/", "examples/"];

fn vendor() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor")
}

fn copy() -> PathBuf {
    vendor().join("nippou-core")
}

/// 写しのファイル(道)。単独で組み立てたときの `target/` は数えません
fn files() -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("写しがありません").flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path != base.join("target") {
                    walk(base, &path, out);
                }
            } else {
                let name = path.strip_prefix(base).unwrap().to_string_lossy();
                out.push(name.replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(&copy(), &copy(), &mut out);
    out.sort();
    out
}

fn record() -> String {
    std::fs::read_to_string(vendor().join("nippou-core.sha256")).expect("指紋がありません")
}

fn commit() -> String {
    let record = record();
    let line = record.lines().find_map(|l| l.strip_prefix("# commit "));
    line.expect("指紋にコミットがありません").trim().to_string()
}

#[test]
fn 写しは記録した指紋と同じ() {
    let record = record();
    let want: BTreeMap<String, String> = record
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once("  "))
        .map(|(hash, name)| (name.to_string(), hash.to_string()))
        .collect();
    let mine: BTreeMap<String, String> = files()
        .into_iter()
        .map(|name| {
            let raw = std::fs::read(copy().join(&name)).unwrap();
            let hash = Sha256::digest(raw);
            (name, hash.iter().map(|b| format!("{b:02x}")).collect())
        })
        .collect();
    assert!(!want.is_empty(), "指紋が空です");
    assert_eq!(mine, want, "写しが記録と違います(写しは直しません)");
}

#[test]
fn 文書のコミット番号は指紋と同じ() {
    let text = std::fs::read_to_string(vendor().join("../VENDOR.md")).unwrap();
    assert!(
        text.contains(&commit()),
        "VENDOR.md のコミット番号が違います"
    );
}

/// 鍵は訊かせません(非公開になったら、待たずに「読めない」になります)
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let done = Command::new("git")
        .args(["-c", "credential.helper=", "-c", "http.lowSpeedLimit=1"])
        .args(["-c", "http.lowSpeedTime=20"])
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .output()
        .ok()?;
    done.status
        .success()
        .then(|| String::from_utf8_lossy(&done.stdout).into_owned())
}

/// 元のコミットの、道 → git の番号。**中身は取りません**(一覧だけで比べられます)
fn source(work: &Path) -> Option<BTreeMap<String, String>> {
    git(work, &["init", "-q"])?;
    git(work, &["remote", "add", "origin", SOURCE])?;
    let commit = commit();
    let fetch = ["fetch", "-q", "--depth=1", "--filter=blob:none", "origin"];
    git(work, &[&fetch[..], &[commit.as_str()]].concat())?;
    let listed = git(work, &["ls-tree", "-r", "-z", &commit, INSIDE])?;
    let rows = listed.split('\0').filter_map(|row| {
        let (head, name) = row.split_once('\t')?;
        let name = name.strip_prefix(INSIDE)?;
        let hash = head.split(' ').nth(2)?;
        (!LEFT_OUT.iter().any(|out| name.starts_with(out)))
            .then(|| (name.to_string(), hash.to_string()))
    });
    Some(rows.collect())
}

#[test]
fn 元が読めるなら元とも同じ() {
    let work = std::env::temp_dir().join(format!("xlcsv_vendored_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    let found = source(&work);
    let Some(want) = found else {
        let _ = std::fs::remove_dir_all(&work);
        eprintln!("元(all-tools)が読めないので、記録した指紋とだけ比べました");
        return;
    };
    assert!(!want.is_empty(), "元に {INSIDE} がありません");
    let mine: BTreeMap<String, String> = files()
        .into_iter()
        .map(|name| {
            let path = copy().join(&name);
            let path = path.to_string_lossy().into_owned();
            let hash = git(&work, &["hash-object", "--no-filters", &path]);
            (name, hash.expect("番号を出せません").trim().to_string())
        })
        .collect();
    let _ = std::fs::remove_dir_all(&work);
    assert_eq!(mine, want, "写しが元と違います");
    eprintln!("元(all-tools {})と {} 本とも同じです", commit(), mine.len());
}
