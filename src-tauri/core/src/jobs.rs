//! 変換の実行 ── 進み具合を出し、途中で止められるようにする
//!
//! `converter/jobs.py` の移しです。**数の出どころは変えません** ──
//! ここは `run::convert` / `tally::build` を呼ぶだけで、数を自分で
//! 作りません(2通りの道で同じ数を出さないため)。
//!
//! 【なぜ別の糸(スレッド)なのか】
//! 100本の変換は分単位でかかります。受けた要求の中で回すと、その間
//! 画面からの問い合わせに答えられず、**止まったように見えます**。
//!
//! 【中止のしかた】
//! 1本読むごとに中止を見ます。**CSVを書くのは全部読み終えたあと**なので、
//! 読み取り中に止めれば書きかけは残りません。逆に、書き出しが始まって
//! からは止めません(4本組のCSVを半分書いた状態のほうが危ない)。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use crate::settings::Settings;
use crate::{run, settings, tally};

/// 状態の名前。画面にそのまま出すので、**ここが唯一の出どころ**
pub const READY: &str = "待機中";
pub const RUNNING: &str = "実行中";
pub const DONE: &str = "完了";
pub const STOPPED: &str = "中止しました";
pub const FAILED: &str = "失敗しました";

/// 仕事の種類。画面のタブと同じ
pub const KIND_CONVERT: &str = "変換";
pub const KIND_TALLY: &str = "機側データ集計";

pub const PHASE_READ: &str = "読み取り";
pub const PHASE_WRITE: &str = "CSVの書き出し";
pub const PHASE_TALLY: &str = "機側データ集計";
pub const PHASE_END: &str = "終わりました";

/// 1本ぶんの結果。画面の一覧はこれを並べます
#[derive(Debug, Clone, Default)]
pub struct FileRow {
    pub name: String,
    pub ok: bool,
    pub verify_ok: bool,
    pub no_totals: bool,
    pub report_date: String,
    pub line_text: String,
    pub line: String,
    pub pages: usize,
    pub rows: usize,
    pub error: String,
    pub verify: String,
    /// 読むときに手を入れたこと(作業日の書き方を直した、など)
    pub note: String,
    pub marks: Vec<String>,
}

impl FileRow {
    /// ○ 読めて数も合った / ! 読めたが合わない / × 読めなかった
    pub fn mark(&self) -> &'static str {
        if !self.ok {
            return "×";
        }
        if self.verify_ok {
            "○"
        } else {
            "!"
        }
    }

    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "name": self.name, "ok": self.ok, "verify_ok": self.verify_ok,
            "no_totals": self.no_totals, "report_date": self.report_date,
            "line_text": self.line_text, "line": self.line,
            "pages": self.pages, "rows": self.rows, "error": self.error,
            "verify": self.verify, "note": self.note, "marks": self.marks,
            "mark": self.mark(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub state: String,
    pub phase: String,
    pub total: usize,
    pub done: usize,
    pub current: String,
    pub dry_run: bool,
    pub out_dir: String,
    pub line: String,
    pub started_at: Option<SystemTime>,
    pub finished_at: Option<SystemTime>,
    pub message: String,
    pub error: String,
    pub files: Vec<FileRow>,
    pub written: usize,
    pub master_notice: String,
    pub master_ok: bool,
    /// 機側データ集計(VBAと同じ転記)。頼まれたときだけ動きます
    pub tally: bool,
    /// シート名の `_機側` を問わずに読む。**VBAと違う読み方をするしるし**
    pub any_sheet: bool,
    pub tally_rows: usize,
    pub tally_path: String,
    pub tally_paths: Vec<String>,
    pub tally_message: String,
}

impl Default for Job {
    fn default() -> Self {
        Job {
            id: String::new(),
            kind: KIND_CONVERT.into(),
            state: READY.into(),
            phase: String::new(),
            total: 0,
            done: 0,
            current: String::new(),
            dry_run: false,
            out_dir: String::new(),
            line: String::new(),
            started_at: None,
            finished_at: None,
            message: String::new(),
            error: String::new(),
            files: Vec::new(),
            written: 0,
            master_notice: String::new(),
            master_ok: false,
            tally: false,
            any_sheet: false,
            tally_rows: 0,
            tally_path: String::new(),
            tally_paths: Vec::new(),
            tally_message: String::new(),
        }
    }
}

impl Job {
    pub fn read_ok(&self) -> usize {
        self.files.iter().filter(|one| one.ok).count()
    }

    pub fn verified(&self) -> usize {
        self.files
            .iter()
            .filter(|one| one.ok && one.verify_ok)
            .count()
    }

    /// 読めたが、数がシートと合わなかったもの。**黙って通しません**
    pub fn suspect(&self) -> usize {
        self.files
            .iter()
            .filter(|one| one.ok && !one.verify_ok)
            .count()
    }

    pub fn bad(&self) -> usize {
        self.files.iter().filter(|one| !one.ok).count()
    }

    pub fn elapsed(&self) -> u64 {
        let Some(start) = self.started_at else {
            return 0;
        };
        let end = self.finished_at.unwrap_or_else(SystemTime::now);
        end.duration_since(start).unwrap_or_default().as_secs()
    }

    /// あと何秒くらいか。**読み取り中だけ**(書き出しは数えません)
    pub fn remaining(&self) -> Option<u64> {
        if self.state != RUNNING || self.phase != PHASE_READ || self.done < 1 {
            return None;
        }
        let per = self.elapsed() as f64 / self.done as f64;
        Some((per * (self.total - self.done) as f64).max(0.0) as u64)
    }

    pub fn as_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "kind": self.kind,
            "state": self.state,
            "phase": self.phase,
            "running": self.state == RUNNING,
            "total": self.total,
            "done": self.done,
            "percent": (self.done * 100).checked_div(self.total).unwrap_or(0),
            "current": self.current,
            "dry_run": self.dry_run,
            "out_dir": self.out_dir,
            "line": self.line,
            "elapsed": self.elapsed(),
            "remaining": self.remaining(),
            "message": self.message,
            "error": self.error,
            "written": self.written,
            "master_notice": self.master_notice,
            "master_ok": self.master_ok,
            "tally": self.tally,
            "tally_rows": self.tally_rows,
            "tally_path": self.tally_path,
            "tally_paths": self.tally_paths,
            "any_sheet": self.any_sheet,
            "tally_message": self.tally_message,
            "files": self.files.iter().map(FileRow::as_json).collect::<Vec<_>>(),
            "counts": {
                "files": self.files.len(),
                "read_ok": self.read_ok(),
                "verified": self.verified(),
                "suspect": self.suspect(),
                "bad": self.bad(),
            },
        })
    }
}

/// 変換を1つだけ走らせる。**同時に2つは受けません**
pub struct Runner {
    job: Mutex<Job>,
    cancel: AtomicBool,
}

impl Default for Runner {
    fn default() -> Self {
        Runner {
            job: Mutex::new(Job::default()),
            cancel: AtomicBool::new(false),
        }
    }
}

/// アプリで1つ
static RUNNER: OnceLock<Arc<Runner>> = OnceLock::new();

pub fn runner() -> Arc<Runner> {
    RUNNER.get_or_init(|| Arc::new(Runner::default())).clone()
}

impl Runner {
    pub fn running(&self) -> bool {
        self.job.lock().unwrap_or_else(|e| e.into_inner()).state == RUNNING
    }

    pub fn snapshot(&self) -> serde_json::Value {
        self.job.lock().unwrap_or_else(|e| e.into_inner()).as_json()
    }

    /// 中止を頼む。**読み取り中だけ効きます**(書き出しは止めません)
    pub fn cancel(&self) -> bool {
        if !self.running() {
            return false;
        }
        self.cancel.store(true, Ordering::SeqCst);
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        job.message = "中止しています(いま読んでいる1本の区切りまで)".into();
        crate::log::info(format!("[job={}] 中止を受け付けました", job.id));
        true
    }

    fn new_id() -> String {
        crate::bridge::new_token().chars().take(12).collect()
    }

    /// 変換を始める。**始められないときは理由を返します**
    pub fn start(
        self: &Arc<Self>,
        root: &Path,
        books: Vec<PathBuf>,
        found: &Settings,
        dry_run: bool,
        tally_too: bool,
        limit: usize,
    ) -> Result<serde_json::Value, String> {
        {
            let job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            if job.state == RUNNING {
                return Err("すでに変換中です".into());
            }
        }
        if books.is_empty() {
            return Err("読む相手がありません(.xlsx / .xlsm)".into());
        }
        if books.len() > limit {
            return Err(format!(
                "一度に読めるのは {limit} 本までです(いまは {} 本)。分けて実行してください",
                books.len()
            ));
        }
        let out_dir = if dry_run {
            String::new()
        } else {
            settings::ensure_output(root, found)?.display().to_string()
        };
        let (master_ok, master_notice) = crate::stop_reasons::notice(root, found);
        let id = Self::new_id();
        {
            let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            *job = Job {
                id: id.clone(),
                state: RUNNING.into(),
                phase: PHASE_READ.into(),
                total: books.len(),
                dry_run,
                out_dir: out_dir.clone(),
                tally: tally_too,
                line: found.get("line").to_string(),
                started_at: Some(SystemTime::now()),
                master_ok,
                master_notice,
                ..Job::default()
            };
        }
        self.cancel.store(false, Ordering::SeqCst);
        crate::log::info(format!(
            "[job={id}] 変換開始(画面から) {}本 line={} 確かめるだけ={dry_run} 機側データ集計={tally_too} → {}",
            books.len(),
            if found.get("line").is_empty() { "(自動)" } else { found.get("line") },
            if out_dir.is_empty() { "(書きません)" } else { &out_dir }
        ));
        let me = self.clone();
        let root = root.to_path_buf();
        let found = found.clone();
        std::thread::Builder::new()
            .name("convert".into())
            .spawn(move || me.run(&root, books, found, dry_run, tally_too))
            .map_err(|e| format!("変換を始められません: {e}"))?;
        Ok(self.snapshot())
    }

    /// 機側データ集計だけを走らせる(変換はしません)
    pub fn start_tally(
        self: &Arc<Self>,
        root: &Path,
        sources: Vec<PathBuf>,
        found: &Settings,
        dry_run: bool,
        any_sheet: bool,
        limit: usize,
    ) -> Result<serde_json::Value, String> {
        {
            let job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            if job.state == RUNNING {
                return Err("すでに実行中です".into());
            }
        }
        if sources.is_empty() {
            return Err("読む相手がありません(.xlsx / .xlsm / .csv)".into());
        }
        if sources.len() > limit {
            return Err(format!(
                "一度に読めるのは {limit} 本までです(いまは {} 本)。分けて実行してください",
                sources.len()
            ));
        }
        // **確かめるだけなら、出力先は作りません**(書かないので)
        let out_dir = if dry_run {
            String::new()
        } else {
            settings::ensure_output(root, found)?.display().to_string()
        };
        let id = Self::new_id();
        {
            let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            *job = Job {
                id: id.clone(),
                kind: KIND_TALLY.into(),
                state: RUNNING.into(),
                phase: PHASE_TALLY.into(),
                total: sources.len(),
                out_dir: out_dir.clone(),
                tally: true,
                dry_run,
                any_sheet,
                started_at: Some(SystemTime::now()),
                ..Job::default()
            };
        }
        self.cancel.store(false, Ordering::SeqCst);
        crate::log::info(format!(
            "[job={id}] 機側データ集計 開始(画面から) {}本 → {out_dir}",
            sources.len()
        ));
        let me = self.clone();
        let root = root.to_path_buf();
        let found = found.clone();
        std::thread::Builder::new()
            .name("tally".into())
            .spawn(move || me.run_tally(&root, sources, found, dry_run, any_sheet))
            .map_err(|e| format!("機側データ集計を始められません: {e}"))?;
        Ok(self.snapshot())
    }

    // -- 中身 --------------------------------------------------------
    fn run(
        self: &Arc<Self>,
        root: &Path,
        books: Vec<PathBuf>,
        found: Settings,
        dry_run: bool,
        tally_too: bool,
    ) {
        let _busy = crate::control::Busy::start(); // **止めません**(契約 §6)
        let out = if dry_run {
            root.join(".")
        } else {
            PathBuf::from(
                self.job
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .out_dir
                    .clone(),
            )
        };
        let stop_csv = settings::stop_csv_path(root, &found);
        let coil = tally::coil_lines(root);
        let line = found.get("line").to_string();
        let me = self.clone();
        let cancelled = Arc::new(AtomicBool::new(false));
        let watch = cancelled.clone();
        let result = run::convert(
            &books,
            &out,
            &line,
            dry_run,
            stop_csv.as_deref(),
            &coil,
            |one, at, total| {
                if me.cancel.load(Ordering::SeqCst) {
                    watch.store(true, Ordering::SeqCst);
                    return;
                }
                let mut job = me.job.lock().unwrap_or_else(|e| e.into_inner());
                job.files.push(FileRow {
                    name: one.name.clone(),
                    ok: one.ok(),
                    error: one.error.clone(),
                    report_date: one.report_date.clone(),
                    line_text: one.line_text.clone(),
                    line: one.line.clone(),
                    pages: one.pages,
                    rows: one.rows,
                    verify_ok: one.ok() && one.verify.ok(),
                    no_totals: one.verify.no_totals,
                    verify: if one.ok() {
                        one.verify.summary()
                    } else {
                        String::new()
                    },
                    note: one.note.clone(),
                    marks: one.verify.bad().iter().map(|line| line.text()).collect(),
                });
                job.done = at;
                job.current = one.name.clone();
                if at >= total && !dry_run {
                    // **読み終えました。** ここから先は止めません
                    job.phase = PHASE_WRITE.into();
                    job.message = "CSVを書き出しています".into();
                }
            },
        );
        if cancelled.load(Ordering::SeqCst) {
            let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            job.state = STOPPED.into();
            job.phase = PHASE_END.into();
            job.message = format!(
                "中止しました({}/{} 本まで読みました。CSVは書いていません)",
                job.done, job.total
            );
            job.finished_at = Some(SystemTime::now());
            job.current = String::new();
            crate::log::info(format!(
                "[job={}] 中止しました {}/{}",
                job.id, job.done, job.total
            ));
            return;
        }
        if tally_too {
            self.tally_part(root, &books, dry_run);
        }
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        job.written = result.written.len();
        job.state = DONE.into();
        job.phase = PHASE_END.into();
        job.message = summary_text(&job);
        job.finished_at = Some(SystemTime::now());
        job.current = String::new();
        crate::log::info(format!(
            "[job={}] 変換おわり(画面) 状態={} 読めた={}/{} 数が合った={} 書いたCSV={} {}秒",
            job.id,
            job.state,
            job.read_ok(),
            job.files.len(),
            job.verified(),
            job.written,
            job.elapsed()
        ));
    }

    /// VBAと同じ転記を1本のCSVに出す(**変換とは別の出口**)
    fn tally_part(self: &Arc<Self>, root: &Path, books: &[PathBuf], dry_run: bool) {
        {
            let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            job.phase = PHASE_TALLY.into();
            job.message = "機側データ集計を作っています".into();
        }
        let coil = tally::coil_lines(root);
        let names = crate::tally_csv::StopNames::new();
        let found = tally::build(books, false, &coil, &names);
        let out_dir = self
            .job
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .out_dir
            .clone();
        let made = if !dry_run && !found.rows.is_empty() {
            tally::write_csvs(&found.rows, &found.lines, Path::new(&out_dir), &coil)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        job.tally_rows = found.rows.len();
        job.tally_message = found.summary();
        job.tally_path = made
            .first()
            .map(|one| one.display().to_string())
            .unwrap_or_default();
        job.tally_paths = made.iter().map(|one| one.display().to_string()).collect();
        crate::log::info(format!(
            "[job={}] 機側データ集計: {}",
            job.id,
            found.summary()
        ));
    }

    fn run_tally(
        self: &Arc<Self>,
        root: &Path,
        sources: Vec<PathBuf>,
        found: Settings,
        dry_run: bool,
        any_sheet: bool,
    ) {
        let _busy = crate::control::Busy::start();
        let coil = tally::coil_lines(root);
        // 停止の記号→名前は、設定の停止内訳CSV・参照用マスタから引きます
        let names = crate::tally_csv::names_by_code(&crate::stop_reasons::codes(root, &found));
        let built = tally::build(&sources, any_sheet, &coil, &names);
        // **重なった日を間引いたのは読み終えてから**なので、一覧は書き直します
        {
            let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
            job.done = job.total;
            job.files = built
                .sheets
                .iter()
                .map(|one| FileRow {
                    name: if !one.sheet.is_empty() && one.sheet != one.file {
                        format!("{} / {}", one.file, one.sheet)
                    } else if one.file.is_empty() {
                        one.sheet.clone()
                    } else {
                        one.file.clone()
                    },
                    ok: one.taken(),
                    report_date: one.date.clone(),
                    rows: one.rows,
                    error: one.skipped.clone(),
                    note: one.note.clone(),
                    verify: one.kind.clone(),
                    verify_ok: one.taken(),
                    ..FileRow::default()
                })
                .collect();
        }
        let out_dir = self
            .job
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .out_dir
            .clone();
        let made = if !built.rows.is_empty() && !dry_run {
            tally::write_csvs(&built.rows, &built.lines, Path::new(&out_dir), &coil)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut job = self.job.lock().unwrap_or_else(|e| e.into_inner());
        job.tally_rows = built.rows.len();
        job.tally_path = made
            .first()
            .map(|one| one.display().to_string())
            .unwrap_or_default();
        job.tally_paths = made.iter().map(|one| one.display().to_string()).collect();
        job.tally_message = built.summary();
        job.written = made.len();
        job.state = DONE.into();
        job.phase = PHASE_END.into();
        job.message = built.summary()
            + if !made.is_empty() {
                ""
            } else if dry_run {
                " ── 確かめるだけなのでCSVは書いていません"
            } else {
                " ── CSVは書いていません"
            };
        for (name, why) in &built.errors {
            job.files.push(FileRow {
                name: name.clone(),
                ok: false,
                error: why.clone(),
                ..FileRow::default()
            });
        }
        job.finished_at = Some(SystemTime::now());
        job.current = String::new();
        crate::log::info(format!(
            "[job={}] 機側データ集計 おわり {} → {}",
            job.id,
            built.summary(),
            if job.tally_path.is_empty() {
                "(書かず)"
            } else {
                &job.tally_path
            }
        ));
    }

    /// 終わるまで待つ(試験用)
    pub fn wait(&self, limit: Duration) -> bool {
        let end = SystemTime::now() + limit;
        while SystemTime::now() < end {
            if !self.running() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

/// 終わったあとの1行。**合わなかったものを先に言います**
fn summary_text(job: &Job) -> String {
    let mut parts = vec![format!("読めた {}/{} 本", job.read_ok(), job.files.len())];
    if job.bad() > 0 {
        parts.push(format!("読めなかった {} 本", job.bad()));
    }
    if job.suspect() > 0 {
        parts.push(format!(
            "数が合わない {} 本(座標がずれているおそれがあります)",
            job.suspect()
        ));
    }
    if job.dry_run {
        parts.push("確かめただけなので、CSVは書いていません".into());
    } else {
        parts.push(format!("書いたCSV {} 本", job.written));
    }
    if job.tally && !job.tally_message.is_empty() {
        parts.push(format!("機側データ集計 {}", job.tally_message));
    }
    parts.join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 印は読めぐあいで決まる() {
        let bad = FileRow {
            ok: false,
            ..FileRow::default()
        };
        assert_eq!(bad.mark(), "×");
        let 合わない = FileRow {
            ok: true,
            verify_ok: false,
            ..FileRow::default()
        };
        assert_eq!(合わない.mark(), "!");
        let 合った = FileRow {
            ok: true,
            verify_ok: true,
            ..FileRow::default()
        };
        assert_eq!(合った.mark(), "○");
    }

    #[test]
    fn 終わりの1行は合わないものを先に言う() {
        let job = Job {
            files: vec![
                FileRow {
                    ok: true,
                    verify_ok: true,
                    ..FileRow::default()
                },
                FileRow {
                    ok: true,
                    verify_ok: false,
                    ..FileRow::default()
                },
                FileRow {
                    ok: false,
                    ..FileRow::default()
                },
            ],
            written: 4,
            ..Job::default()
        };
        let text = summary_text(&job);
        assert!(text.starts_with("読めた 2/3 本"), "{text}");
        assert!(text.contains("読めなかった 1 本"), "{text}");
        assert!(text.contains("数が合わない 1 本"), "{text}");
        assert!(text.contains("書いたCSV 4 本"), "{text}");
    }

    #[test]
    fn 確かめるだけならcsvは書かないと言う() {
        let job = Job {
            dry_run: true,
            files: vec![FileRow {
                ok: true,
                verify_ok: true,
                ..FileRow::default()
            }],
            ..Job::default()
        };
        assert!(summary_text(&job).contains("確かめただけなので、CSVは書いていません"));
    }

    #[test]
    fn 待機中の様子() {
        let job = Job::default();
        let found = job.as_json();
        assert_eq!(found["state"], READY);
        assert_eq!(found["running"], false);
        assert_eq!(found["percent"], 0);
        assert!(found["remaining"].is_null(), "読み取り中だけ出します");
        assert_eq!(found["counts"]["files"], 0);
    }
}
