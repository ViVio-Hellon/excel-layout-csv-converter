//! ドラッグで受け取ったブックの置き場所(`converter/intake.py` の移し)
//!
//! ブラウザは、放り込まれたファイルの**本当の場所を教えません**。渡されるのは
//! 中身だけなので、いったんこの端末の置き場所へ写してから、フォルダを指した
//! ときと**同じ道**で読みます。
//!
//! ```text
//! ドラッグ → <この端末の置き場所>\work\intake\<用途>\ へ写す → 変換が読む
//! ```
//!
//! **窓(デスクトップ版)は写しません** ── 本当の場所が取れるので、その場で
//! 読みます(大きさの上限もありません)。
//!
//! 置き場所は**用途ごと**です(変換タブ / 機側データ集計タブ)── 片方を
//! 片づけたときに、もう片方まで消えないように。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use unicode_normalization::UnicodeNormalization;

use crate::place;

/// 変換が読める拡張子(`run::SUFFIXES` と同じもの)
pub const SUFFIXES: [&str; 2] = ["xlsx", "xlsm"];
/// 機側データ集計が読める拡張子。**CSVも受けます**
pub const TALLY_SUFFIXES: [&str; 3] = ["xlsx", "xlsm", "csv"];

/// 受け取り置き場の名前
pub const CONVERT: &str = "convert";
pub const TALLY: &str = "tally";

/// 受け取った名前を、この端末で使える形にする。
///
/// フォルダ区切りは**名前の一部として渡ってくることがある**ので
/// (フォルダごと放り込んだ場合)、最後の1つだけを採ります。
pub fn safe_name(name: &str) -> String {
    let text: String = name.trim().nfc().collect();
    let last = text.replace('\\', "/");
    let last = last.split('/').next_back().unwrap_or("");
    let cleaned: String = last
        .chars()
        .map(|one| {
            if matches!(one, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                || (one as u32) < 0x20
            {
                '_'
            } else {
                one
            }
        })
        .collect();
    let cleaned = cleaned.trim_start_matches('.').to_string();
    let cut: String = cleaned.chars().take(120).collect();
    if cut.is_empty() {
        "無題.xlsx".to_string()
    } else {
        cut
    }
}

fn suffix_of(path: &Path) -> String {
    path.extension()
        .map(|one| one.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// 放り込まれたぶんを1組として持つ
#[derive(Default)]
struct Held {
    names: Vec<String>,
    /// **写さずに、その場で読む相手**(デスクトップ版)。空ならふだんどおり
    paths: Vec<PathBuf>,
}

pub struct Intake {
    pub kind: &'static str,
    pub suffixes: &'static [&'static str],
    held: Mutex<Held>,
}

static CONVERT_INTAKE: OnceLock<Intake> = OnceLock::new();
static TALLY_INTAKE: OnceLock<Intake> = OnceLock::new();

/// 用途から受け取り置き場を選ぶ。**知らない名前は断ります**
pub fn get(kind: &str) -> Option<&'static Intake> {
    match kind {
        TALLY => Some(TALLY_INTAKE.get_or_init(|| Intake {
            kind: TALLY,
            suffixes: &TALLY_SUFFIXES,
            held: Mutex::new(Held::default()),
        })),
        "" | CONVERT => Some(CONVERT_INTAKE.get_or_init(|| Intake {
            kind: CONVERT,
            suffixes: &SUFFIXES,
            held: Mutex::new(Held::default()),
        })),
        _ => None,
    }
}

/// 両方片づける(起動のときと終わるときに呼びます)
pub fn clear_all(root: &Path) {
    for kind in [CONVERT, TALLY] {
        if let Some(one) = get(kind) {
            one.clear(root);
        }
    }
}

/// 受け取り置き場(`work\intake\<用途>`)
pub fn folder(root: &Path, kind: &str) -> PathBuf {
    place::local_root(root)
        .join("work")
        .join("intake")
        .join(kind)
}

impl Intake {
    pub fn folder(&self, root: &Path) -> PathBuf {
        folder(root, self.kind)
    }

    /// 新しく受け取り始める。**前の組は消します**(混ざらないように)
    pub fn begin(&self, root: &Path) {
        self.clear(root);
        let _ = std::fs::create_dir_all(self.folder(root));
    }

    /// 1本受け取る。**上限と拡張子と大きさはここで断ります**
    pub fn add(
        &self,
        root: &Path,
        name: &str,
        data: &[u8],
        limit: usize,
        max_bytes: usize,
    ) -> Result<String, String> {
        let clean = safe_name(name);
        let suffix = suffix_of(Path::new(&clean));
        if !self.suffixes.contains(&suffix.as_str()) {
            return Err(format!(
                "{clean}: 読めるのは {} です",
                self.suffixes
                    .iter()
                    .map(|one| format!(".{one}"))
                    .collect::<Vec<_>>()
                    .join(" と ")
            ));
        }
        if clean.starts_with("~$") {
            return Err(format!("{clean}: Excelが開いている間の作業ファイルです"));
        }
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if held.names.len() >= limit {
            return Err(format!("一度に受けられるのは {limit} 本までです"));
        }
        if data.len() > max_bytes {
            return Err(format!(
                "{clean}: 大きすぎます(上限 {}MB)",
                max_bytes / 1024 / 1024
            ));
        }
        let target = self.folder(root);
        let _ = std::fs::create_dir_all(&target);
        let mut path = target.join(&clean);
        let stem = Path::new(&clean)
            .file_stem()
            .map(|one| one.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut index = 1;
        while path.exists() {
            // 同じ名前が2つ来ることがあります
            path = target.join(format!("{stem}({index}).{suffix}"));
            index += 1;
        }
        std::fs::write(&path, data).map_err(|e| format!("{clean}: 書けません({e})"))?;
        let saved = path
            .file_name()
            .map(|one| one.to_string_lossy().to_string())
            .unwrap_or(clean);
        held.names.push(saved.clone());
        Ok(saved)
    }

    /// **写さずに、本当の場所をそのまま読む**(窓の落とし込み)
    pub fn use_paths(
        &self,
        root: &Path,
        paths: &[String],
        limit: usize,
    ) -> Result<Vec<PathBuf>, String> {
        let mut found: Vec<PathBuf> = Vec::new();
        for one in paths {
            let path = PathBuf::from(one);
            if path.is_dir() {
                for inside in crate::run::gather(std::slice::from_ref(&path)) {
                    if self.suffixes.contains(&suffix_of(&inside).as_str()) {
                        found.push(inside);
                    }
                }
                continue;
            }
            let name = path
                .file_name()
                .map(|one| one.to_string_lossy().to_string())
                .unwrap_or_default();
            if !self.suffixes.contains(&suffix_of(&path).as_str()) {
                return Err(format!(
                    "{name}: 読めるのは {} です",
                    self.suffixes
                        .iter()
                        .map(|one| format!(".{one}"))
                        .collect::<Vec<_>>()
                        .join(" と ")
                ));
            }
            if name.starts_with("~$") {
                return Err(format!("{name}: Excelが開いている間の作業ファイルです"));
            }
            if !path.is_file() {
                return Err(format!("{name}: 見つかりません"));
            }
            found.push(path);
        }
        if found.len() > limit {
            return Err(format!(
                "一度に受けられるのは {limit} 本までです(いまは {} 本)",
                found.len()
            ));
        }
        found.sort_by_key(|one| {
            one.file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default()
        });
        {
            let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
            // **写したものと混ぜません。** どちらか一方です
            held.names.clear();
            held.paths = found.clone();
        }
        let _ = std::fs::remove_dir_all(self.folder(root)); // 前に写したものは要りません
        Ok(found)
    }

    /// 受け取った相手。受け取った順ではなく**名前順**
    pub fn files(&self, root: &Path) -> Vec<PathBuf> {
        let held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if !held.paths.is_empty() {
            return held
                .paths
                .iter()
                .filter(|one| one.is_file())
                .cloned()
                .collect();
        }
        let target = self.folder(root);
        let mut found: Vec<PathBuf> = held
            .names
            .iter()
            .map(|name| target.join(name))
            .filter(|path| path.exists())
            .collect();
        found.sort_by_key(|one| {
            one.file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default()
        });
        found
    }

    /// 写さずに読む相手を持っているか(画面に「写していません」と出すため)
    pub fn in_place(&self) -> bool {
        !self
            .held
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .paths
            .is_empty()
    }

    pub fn names(&self, root: &Path) -> Vec<String> {
        self.files(root)
            .iter()
            .map(|one| {
                one.file_name()
                    .map(|x| x.to_string_lossy().to_string())
                    .unwrap_or_default()
            })
            .collect()
    }

    pub fn count(&self, root: &Path) -> usize {
        self.files(root).len()
    }

    /// 写したものを消し、覚えていた場所も忘れます。
    ///
    /// **消すのは `work\intake` に写したものだけ**です ── 落とし込みで
    /// 指された本当のブックには触りません(人のファイルを消しません)。
    pub fn clear(&self, root: &Path) {
        {
            let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
            held.names.clear();
            held.paths.clear();
        }
        match std::fs::remove_dir_all(self.folder(root)) {
            Ok(()) => {}
            Err(reason) if reason.kind() == std::io::ErrorKind::NotFound => {}
            Err(reason) => crate::log::warn(format!("受け取り置き場を消せませんでした: {reason}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_intake_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 名前は安全な形にする() {
        assert_eq!(safe_name("日報.xlsx"), "日報.xlsx");
        assert_eq!(safe_name(r"C:\共有\日報.xlsx"), "日報.xlsx");
        assert_eq!(safe_name("フォルダ/中身.xlsx"), "中身.xlsx");
        assert_eq!(safe_name("a:b?c.xlsx"), "a_b_c.xlsx");
        assert_eq!(safe_name("  "), "無題.xlsx");
        assert_eq!(safe_name(".隠し.xlsx"), "隠し.xlsx");
    }

    #[test]
    fn 受け取って_数えて_片づける() {
        let dir = 置き場所("add");
        let intake = Intake {
            kind: "試し",
            suffixes: &SUFFIXES,
            held: Mutex::new(Held::default()),
        };
        intake.begin(&dir);
        assert_eq!(
            intake.add(&dir, "日報.xlsx", b"x", 100, 50 * 1024 * 1024),
            Ok("日報.xlsx".into())
        );
        // 同じ名前が2つ来ても消しません
        assert_eq!(
            intake.add(&dir, "日報.xlsx", b"y", 100, 50 * 1024 * 1024),
            Ok("日報(1).xlsx".into())
        );
        assert_eq!(intake.count(&dir), 2);
        assert_eq!(
            intake.names(&dir),
            vec!["日報(1).xlsx", "日報.xlsx"],
            "名前順"
        );
        intake.clear(&dir);
        assert_eq!(intake.count(&dir), 0);
    }

    #[test]
    fn 読めない相手は断る() {
        let dir = 置き場所("bad");
        let intake = Intake {
            kind: "試し2",
            suffixes: &SUFFIXES,
            held: Mutex::new(Held::default()),
        };
        let got = intake.add(&dir, "メモ.txt", b"x", 100, 50);
        assert!(got.unwrap_err().contains("読めるのは .xlsx と .xlsm です"));
        let got = intake.add(&dir, "~$日報.xlsx", b"x", 100, 50);
        assert!(got.unwrap_err().contains("Excelが開いている間"));
        let got = intake.add(&dir, "大きい.xlsx", &[0u8; 80], 100, 50);
        assert!(got.unwrap_err().contains("大きすぎます"));
        let got = intake.add(&dir, "日報.xlsx", b"x", 0, 50);
        assert!(got.unwrap_err().contains("一度に受けられるのは 0 本"));
    }

    #[test]
    fn 用途ごとに分かれている() {
        assert_eq!(get(CONVERT).unwrap().kind, CONVERT);
        assert_eq!(get("").unwrap().kind, CONVERT, "省いたら変換タブ");
        assert_eq!(get(TALLY).unwrap().suffixes, &TALLY_SUFFIXES);
        assert!(get("なにか").is_none(), "知らない名前は断ります");
    }

    #[test]
    fn 窓の落とし込みは写さない() {
        let dir = 置き場所("inplace");
        let book = dir.join("本物.xlsx");
        std::fs::write(&book, b"x").unwrap();
        let intake = Intake {
            kind: "試し3",
            suffixes: &SUFFIXES,
            held: Mutex::new(Held::default()),
        };
        let found = intake
            .use_paths(&dir, &[book.display().to_string()], 100)
            .unwrap();
        assert_eq!(found, vec![book.clone()]);
        assert!(intake.in_place(), "写していません");
        // **片づけても、人のブックは消しません**
        intake.clear(&dir);
        assert!(book.is_file());
    }
}
