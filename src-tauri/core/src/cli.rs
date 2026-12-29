//! exe を**窓を出さずに**使う道 ── 変換と、出力の比べ
//!
//! 実物のブックで「いまの版」と「新しい版」を比べるために足しました。
//! **Python も Rust も入れずに、exe だけ**でできます。
//!
//! ```text
//! ExcelCsvConverter.exe --convert --books <ブックのフォルダ> --out <出す先>
//!                       [--line <ライン>] [--stop-csv <停止内訳CSV>]
//! ExcelCsvConverter.exe --compare <フォルダA> <フォルダB>
//! ```
//!
//! **ブックは読むだけ**です。`--compare` は2つのフォルダを1バイトずつ
//! くらべ、**分かっている違い**(日報 4.54.5 で変わったところ)と、
//! **そのほかの違い**を分けて出します。

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// 画面に出しつつ、**メモ帳で読めるファイル**にも溜めるところ
///
/// 窓のアプリ(`windows_subsystem = "windows"`)は、PowerShell から動かしても
/// 文字が出ないことがあります ── **ファイルに必ず残す**のはそのためです。
#[derive(Default)]
pub struct Report {
    lines: Vec<String>,
}

impl Report {
    pub fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        println!("{text}");
        self.lines.push(text);
    }

    /// 書けたら道を返します(書けなくても止めません)
    pub fn save(&self, path: &Path) -> Option<PathBuf> {
        self.write_to(path, false)
    }

    /// 同じファイルの続きに書く(変換のあとに、比べた結果を足すため)
    pub fn append(&self, path: &Path) -> Option<PathBuf> {
        self.write_to(path, true)
    }

    fn write_to(&self, path: &Path, add: bool) -> Option<PathBuf> {
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let adding = add && path.is_file();
        let mut file = if adding {
            std::fs::OpenOptions::new().append(true).open(path).ok()?
        } else {
            std::fs::File::create(path).ok()?
        };
        // メモ帳で読めるように **BOM付きUTF-8・CRLF**
        if !adding {
            file.write_all("\u{feff}".as_bytes()).ok()?;
        }
        for line in &self.lines {
            file.write_all(line.replace('\n', "\r\n").as_bytes()).ok()?;
            file.write_all(b"\r\n").ok()?;
        }
        Some(path.to_path_buf())
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// 画面には出さず、ファイルにだけ残す(画面に出す形と分けたいとき)
    pub fn lines_push(&mut self, text: impl Into<String>) {
        self.lines.push(text.into());
    }
}

/// 日報 4.54.5 で変わったところ。**ここに出る違いは想定内**です
const KNOWN: [(&str, &str); 5] = [
    ("集計明細", "列が 40 → 44(作業停止④⑤が増えました)"),
    ("停止内訳", "列が 14 → 15(休憩の時刻が増えました)"),
    ("集計", "列が 14 → 15(その他(分)が増えました)"),
    (
        "計算内容",
        "日ごと(計算内容_<日付>_<ライン>.csv)→ 年月ごと(計算内容.csv)",
    ),
    (
        "CSVの読み方",
        "日ごとのフォルダ → 年月のフォルダへ(中身も新しい式に)",
    ),
];

/// **ラインの呼び名は日報 4.54.5 で変わりました**(いまの版 → 新しい版)。
/// フォルダ名とファイル名に入るので、**比べるときは同じ名前に読み替えます**
/// ── そうしないと「片方にしかない」ばかりになり、中身がくらべられません。
const RENAMED_LINES: [(&str, &str); 5] = [
    ("LS", "機側"),
    ("L1", "L-1"),
    ("TOT", "トット"),
    ("BALA", "バランサー"),
    ("MARU", "中板"),
];

/// ラインの呼び名そのものを読み替える(`LS` → `機側`)。ほかはそのまま
fn renamed(text: &str) -> &str {
    RENAMED_LINES
        .iter()
        .find(|(old, _)| *old == text)
        .map(|(_, new)| *new)
        .unwrap_or(text)
}

/// 道の中のラインの呼び名を、新しい版の字に読み替える
fn fold_line(name: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for (at, part) in name.split('/').enumerate() {
        let mut part = part.to_string();
        if at == 0 {
            // いちばん上はラインのフォルダ
            if let Some((_, new)) = RENAMED_LINES.iter().find(|(old, _)| *old == part) {
                part = new.to_string();
            }
        } else if part.contains('_') {
            // `集計_2026-08-26_LS.csv` のように、名前にも入ります
            let pieces: Vec<String> = part
                .split('_')
                .map(|piece| {
                    let (stem, ext) = match piece.rsplit_once('.') {
                        Some((stem, ext)) => (stem, format!(".{ext}")),
                        None => (piece, String::new()),
                    };
                    match RENAMED_LINES.iter().find(|(old, _)| *old == stem) {
                        Some((_, new)) => format!("{new}{ext}"),
                        None => piece.to_string(),
                    }
                })
                .collect();
            part = pieces.join("_");
        }
        out.push(part);
    }
    out.join("/")
}

/// 比べた1件
#[derive(Debug)]
struct Difference {
    name: String,
    reason: String,
    detail: String,
    known: Option<&'static str>,
}

fn files_in(root: &Path) -> BTreeMap<String, PathBuf> {
    fn walk(base: &Path, root: &Path, found: &mut BTreeMap<String, PathBuf>) {
        let Ok(entries) = std::fs::read_dir(base) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|one| one.ok())
            .map(|one| one.path())
            .collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(&path, root, found);
            } else if let Ok(rest) = path.strip_prefix(root) {
                found.insert(rest.to_string_lossy().replace('\\', "/"), path.clone());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

/// **置き場所が移ったもの**(片方にしか無くてよいもの)だけ
fn moved_of(name: &str) -> Option<&'static str> {
    let file = name.rsplit('/').next().unwrap_or(name);
    if file.starts_with("計算内容") || file.starts_with("CSVの読み方") {
        return known_of(name);
    }
    None
}

/// その名前が「分かっている違い」のどれかなら、その説明
fn known_of(name: &str) -> Option<&'static str> {
    let file = name.rsplit('/').next().unwrap_or(name);
    KNOWN
        .iter()
        .find(|(head, _)| file.starts_with(head))
        .map(|(_, why)| *why)
}

/// CSVを表として読む(BOM付きUTF-8。読めなければ `None`)
fn table(raw: &[u8]) -> Option<Vec<Vec<String>>> {
    let body = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let text = std::str::from_utf8(body).ok()?;
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .has_headers(false)
        .from_reader(text.as_bytes());
    let mut rows = Vec::new();
    for record in reader.records() {
        rows.push(record.ok()?.iter().map(str::to_string).collect());
    }
    Some(rows)
}

/// 列ごとにくらべた答え
enum ByColumn {
    /// 増えた列のほかは同じ(増えた列の名前)
    OnlyNew(Vec<String>),
    /// 共通の列の中身が違う(何行目の、どの列か)
    Differs(String),
    /// 表としてくらべられない(CSVでない・読めない)
    Cannot,
}

/// **共通の列の中身**をくらべる。列が増えただけなのか、数が変わったのか
fn by_column(old: &[u8], new: &[u8]) -> ByColumn {
    let (Some(old), Some(new)) = (table(old), table(new)) else {
        return ByColumn::Cannot;
    };
    let (Some(old_head), Some(new_head)) = (old.first(), new.first()) else {
        return ByColumn::Cannot;
    };
    // いまの版の列が、新しい版に全部あること
    let mut places: Vec<(String, usize, usize)> = Vec::new();
    for (at, name) in old_head.iter().enumerate() {
        match new_head.iter().position(|one| one == name) {
            Some(to) => places.push((name.clone(), at, to)),
            None => return ByColumn::Cannot, // 消えた列がある ── 行ごとに見せます
        }
    }
    if old.len() != new.len() {
        return ByColumn::Differs(format!(
            "行の数が違います({} → {})",
            old.len() - 1,
            new.len() - 1
        ));
    }
    for (number, (a, b)) in old.iter().zip(new.iter()).enumerate().skip(1) {
        for (name, from, to) in &places {
            let (x, y) = (
                a.get(*from).map(String::as_str).unwrap_or(""),
                b.get(*to).map(String::as_str).unwrap_or(""),
            );
            // **ラインの呼び名の読み替えは、違いに数えません**(分かっている違い)
            if x != y && renamed(x) != y {
                return ByColumn::Differs(format!("{number}行目の「{name}」"));
            }
        }
    }
    let added: Vec<String> = new_head
        .iter()
        .filter(|name| !old_head.contains(name))
        .cloned()
        .collect();
    ByColumn::OnlyNew(added)
}

/// **最初に違うところ**を、場所だけで言う。
///
/// **中身(値)は出しません** ── 出力には作業者名や納入先が入るので、
/// 画面にもファイルにも**ファイル名・行・列の名前だけ**を書きます。
fn where_of(old: &[u8], new: &[u8]) -> String {
    let at = old
        .iter()
        .zip(new.iter())
        .position(|(a, b)| a != b)
        .unwrap_or(old.len().min(new.len()));
    let row = old[..at].iter().filter(|b| **b == b'\n').count() + 1;
    let head = old[..at]
        .iter()
        .rposition(|b| *b == b'\n')
        .map(|p| p + 1)
        .unwrap_or(0);
    let column = at - head + 1;
    format!("{row}行目の{column}文字目から違います")
}

/// 2つのフォルダをくらべ、**画面と `log` のファイル**に書く
pub fn compare(old_dir: &Path, new_dir: &Path, log: Option<&Path>) -> i32 {
    compare_with(old_dir, new_dir, log.map(|path| (path, false)))
}

/// `add` を立てると、同じファイルの**続き**に書きます
pub fn compare_with(old_dir: &Path, new_dir: &Path, log: Option<(&Path, bool)>) -> i32 {
    let mut out = Report::default();
    let code = compare_into(&mut out, old_dir, new_dir);
    if let Some((path, add)) = log {
        let saved = if add {
            out.append(path)
        } else {
            out.save(path)
        };
        match saved {
            Some(path) => println!("結果を書きました: {}", path.display()),
            None => println!("結果を書けませんでした: {}", path.display()),
        }
    }
    code
}

/// くらべた中身。**値は書きません**(ファイル名・行・列の名前だけ)
pub fn compare_into(out: &mut Report, old_dir: &Path, new_dir: &Path) -> i32 {
    out.say(format!("いまの版: {}", old_dir.display()));
    out.say(format!("新しい版: {}", new_dir.display()));
    out.say("");
    if !old_dir.is_dir() || !new_dir.is_dir() {
        out.say(format!(
            "フォルダがありません: {} / {}",
            old_dir.display(),
            new_dir.display()
        ));
        return 2;
    }
    // **両方とも**新しい版の呼び名に読み替えてから並べます
    // (どちらの版で出したフォルダでも、同じものを突き合わせられるように)
    let fold = |found: BTreeMap<String, PathBuf>| -> BTreeMap<String, PathBuf> {
        found
            .into_iter()
            .map(|(name, path)| (fold_line(&name), path))
            .collect()
    };
    let left = fold(files_in(old_dir));
    let right = fold(files_in(new_dir));
    let mut same = 0usize;
    let mut kept = 0usize; // 増えた列のほかは同じだったもの
    let mut found: Vec<Difference> = Vec::new();
    let mut names: Vec<&String> = left.keys().chain(right.keys()).collect();
    names.sort();
    names.dedup();
    for name in names {
        match (left.get(name), right.get(name)) {
            // **片方にしか無いのは、置き場所が移ったものだけ**が想定内です
            // (計算内容・CSVの読み方)。ほかは分かっていない違いにします
            (Some(_), None) => found.push(Difference {
                name: name.clone(),
                reason: "新しい版にありません".into(),
                detail: String::new(),
                known: moved_of(name),
            }),
            (None, Some(_)) => found.push(Difference {
                name: name.clone(),
                reason: "いまの版にありません(増えています)".into(),
                detail: String::new(),
                known: moved_of(name),
            }),
            (Some(a), Some(b)) => {
                let (old, new) = (
                    std::fs::read(a).unwrap_or_default(),
                    std::fs::read(b).unwrap_or_default(),
                );
                if old == new {
                    same += 1;
                    continue;
                }
                // CSVは**列ごと**に見ます ── 列が増えただけなのか、数が変わったのか
                match by_column(&old, &new) {
                    ByColumn::OnlyNew(added) if !added.is_empty() => {
                        kept += 1;
                        found.push(Difference {
                            name: name.clone(),
                            reason: format!("増えた列: {}(**ほかは同じ**)", added.join(" / ")),
                            detail: String::new(),
                            known: known_of(name)
                                .or(Some("列が増えただけで、前からある列の中身は同じです")),
                        });
                    }
                    ByColumn::Differs(where_) => found.push(Difference {
                        name: name.clone(),
                        reason: format!("共通の列の中身が違います ── {where_}"),
                        detail: String::new(),
                        known: None, // **これは分かっていない違い**
                    }),
                    _ => {
                        let reason = if old.len() == new.len() {
                            "中身が違います".to_string()
                        } else {
                            format!("大きさが違います({} → {} バイト)", old.len(), new.len())
                        };
                        found.push(Difference {
                            name: name.clone(),
                            reason,
                            detail: where_of(&old, &new),
                            known: known_of(name),
                        });
                    }
                }
            }
            (None, None) => {}
        }
    }

    let (known, other): (Vec<&Difference>, Vec<&Difference>) =
        found.iter().partition(|one| one.known.is_some());
    if !other.is_empty() {
        out.say(format!("── 分かっていない違い({}本)", other.len()));
        for one in &other {
            out.say(format!("× {}  {}", one.name, one.reason));
            if !one.detail.is_empty() {
                out.say(format!("     {}", one.detail));
            }
        }
        out.say("");
    }
    if !known.is_empty() {
        out.say(format!(
            "── 分かっている違い({}本。日報 4.54.5 で変わったところ)",
            known.len()
        ));
        for one in &known {
            out.say(format!("△ {}  {}", one.name, one.known.unwrap_or("")));
        }
        out.say("");
    }
    out.say(format!(
        "そっくり同じ: {same}本 / 増えた列のほかは同じ: {kept}本 / 違い: {}本(うち分かっているもの {}本)",
        found.len(),
        known.len()
    ));
    if other.is_empty() {
        out.say("**分かっていない違いはありません。**");
        0
    } else {
        out.say("**分かっていない違いがあります。** 上の場所(ファイル名・行・列の名前)を知らせてください。");
        out.say("**値は書いていません** ── 作業者名や納入先が入るためです。");
        1
    }
}

/// `--convert`。窓を出さずに変換します
/// `--convert` の注文(**前の版の `convert.py` と同じことができます**)
#[derive(Debug, Default, Clone)]
pub struct Order {
    pub books: Vec<PathBuf>,
    pub out: PathBuf,
    pub line: String,
    pub stop_csv: Option<PathBuf>,
    pub log: Option<PathBuf>,
    /// 書かずに、読めるか・数が合うかだけ見る(`--check`)
    pub dry_run: bool,
    /// 機側データ集計(VBAと同じ転記)も出す(`--tally`)
    pub tally: bool,
    /// シート名の `_機側` を問わずに読む(`--any-sheet`)
    pub any_sheet: bool,
}

pub fn convert(
    root: &Path,
    books: &[PathBuf],
    out: &Path,
    line: &str,
    stop_csv: Option<&Path>,
    log: Option<&Path>,
) -> i32 {
    convert_order(
        root,
        &Order {
            books: books.to_vec(),
            out: out.to_path_buf(),
            line: line.to_string(),
            stop_csv: stop_csv.map(Path::to_path_buf),
            log: log.map(Path::to_path_buf),
            ..Order::default()
        },
    )
}

/// 注文どおりに変換する。
///
/// 終了コードは前の版と同じです: **0 = 全部読めて数も合った /
/// 1 = 読めなかったものがある / 2 = 読めたが数がシートと合わない**。
pub fn convert_order(root: &Path, order: &Order) -> i32 {
    let (books, out, line) = (&order.books, order.out.as_path(), order.line.as_str());
    let (stop_csv, log) = (order.stop_csv.as_deref(), order.log.as_deref());
    let dry_run = order.dry_run;
    let mut report = Report::default();
    if books.is_empty() {
        println!("--books にブックのフォルダを渡してください");
        return 2;
    }
    let coil = crate::tally::coil_lines(root);
    let mut said: Vec<String> = Vec::new();
    let found = crate::run::convert(
        books,
        out,
        line,
        dry_run,
        stop_csv,
        &coil,
        |one, at, all| {
            // **画面には検算の中身まで**出します(数が入るので、ファイルには書きません)
            println!(
                "{at}/{all} {} {}",
                one.name,
                if one.ok() {
                    format!(
                        "読めました({}ページ {}行) {}",
                        one.pages,
                        one.rows,
                        one.verify.summary()
                    )
                } else {
                    format!("読めませんでした: {}", one.error)
                }
            );
            said.push(format!(
                "{at}/{all} {} {}",
                one.name,
                if one.ok() {
                    format!("読めました({}ページ {}行)", one.pages, one.rows)
                } else {
                    "読めませんでした".to_string()
                }
            ));
        },
    );
    for text in said {
        report.lines_push(text);
    }
    report.lines_push("");
    report.say(format!(
        "読めた {}冊 / 全部で {}冊。数が合った {}冊。書いたCSV {}本 → {}",
        found.read_ok().len(),
        found.files.len(),
        found.verified().len(),
        found.written.len(),
        if dry_run {
            "(確かめるだけなので書いていません)".to_string()
        } else {
            out.display().to_string()
        }
    ));
    // **機側データ集計も出す**(`--tally`。VBAと同じ転記。変換とは別の出口)
    if order.tally {
        let names = crate::tally_csv::StopNames::new();
        let gathered = crate::run::gather(books);
        let built = crate::tally::build(&gathered, order.any_sheet, &coil, &names);
        let made = if dry_run || built.rows.is_empty() {
            Vec::new()
        } else {
            crate::tally::write_csvs(&built.rows, &built.lines, out, &coil).unwrap_or_default()
        };
        report.say(format!(
            "機側データ集計: {}{}",
            built.summary(),
            match made.len() {
                0 if dry_run => " ── 確かめるだけなのでCSVは書いていません".to_string(),
                0 => " ── CSVは書いていません".to_string(),
                n => format!(" ── CSV {n}本"),
            }
        ));
        for (name, why) in &built.errors {
            report.say(format!("! {name}: {why}"));
        }
    }
    for one in found.suspect() {
        // **ファイルには名前だけ**(どこがいくつ違うかは画面に出します)
        println!(
            "! 数がシートと合いません: {} ── {}",
            one.name,
            one.verify.summary()
        );
        report.lines_push(format!("! 数がシートと合いません: {}", one.name));
    }
    if let Some(path) = log {
        match report.save(path) {
            Some(path) => println!("結果を書きました: {}", path.display()),
            None => println!("結果を書けませんでした: {}", path.display()),
        }
    }
    // 前の版(`convert.py`)と同じ返し方
    if found.read_ok().len() != found.files.len() {
        1
    } else if found.verified().len() != found.files.len() {
        2
    } else {
        0
    }
}

/// 変換と比べを**1回で**やる(`--compare-books`)。
///
/// 窓のアプリは `start /wait` でも待ってもらえないので、bat から2回
/// 呼ぶと順番が狂います ── **1つのプロセスで最後まで**やります。
/// 終わったら `<結果のファイル>.done` を置き、bat はそれを待ちます。
pub fn compare_books(root: &Path, books: &Path, old_dir: &Path, new_dir: &Path, log: &Path) -> i32 {
    let done = log.with_extension("done");
    let _ = std::fs::remove_file(&done);

    // (1) 新しい版で変換する
    let found = crate::run::gather(std::slice::from_ref(&books.to_path_buf()));
    let mut out = Report::default();
    out.say(format!("ブック: {}", books.display()));
    let code = convert(root, &found, new_dir, "", None, None);
    out.lines_push(format!("読めたか: 終了コード {code}"));
    out.say("");

    // (2) くらべる
    let code = compare_into(&mut out, old_dir, new_dir);
    match out.save(log) {
        Some(path) => println!("結果を書きました: {}", path.display()),
        None => println!("結果を書けませんでした: {}", log.display()),
    }
    // **終わった印**(bat はこれを待ちます)
    let _ = std::fs::write(&done, "おわりました\r\n");
    code
}

/// 引数を見て、窓を出さずに済ませる仕事があればやる。
///
/// 戻りが `Some(終了コード)` なら、呼ぶ側はそのまま終わります。
pub fn run(root: &Path, args: &[String]) -> Option<i32> {
    let first = args.first().map(String::as_str)?;
    match first {
        "--compare-books" => {
            if args.len() < 4 {
                println!(
                    "使い方: ExcelCsvConverter.exe --compare-books <ブック> <いまの版> \
                     <新しい版> [--log <結果のファイル>]"
                );
                return Some(2);
            }
            let log = args
                .iter()
                .position(|one| one == "--log")
                .and_then(|at| args.get(at + 1))
                .map(PathBuf::from)
                .unwrap_or_else(|| Path::new(&args[2]).with_file_name("比べた結果.txt"));
            Some(compare_books(
                root,
                Path::new(&args[1]),
                Path::new(&args[2]),
                Path::new(&args[3]),
                &log,
            ))
        }
        "--compare" => {
            if args.len() < 3 {
                println!(
                    "使い方: ExcelCsvConverter.exe --compare <フォルダA> <フォルダB> \
                     [--log <結果のファイル> | --log-add <結果のファイル>]"
                );
                return Some(2);
            }
            // `--log <ファイル>` を付けると、結果をメモ帳で読める形で残します
            let log = args
                .iter()
                .position(|one| one == "--log")
                .and_then(|at| args.get(at + 1));
            Some(compare(
                Path::new(&args[1]),
                Path::new(&args[2]),
                log.map(Path::new),
            ))
        }
        "--convert" => {
            let mut order = Order::default();
            let mut at = 1;
            while at < args.len() {
                let value = args.get(at + 1).cloned().unwrap_or_default();
                match args[at].as_str() {
                    "--books" => {
                        order.books.push(PathBuf::from(value));
                        at += 1;
                    }
                    "--out" => {
                        order.out = PathBuf::from(value);
                        at += 1;
                    }
                    "--line" => {
                        order.line = value;
                        at += 1;
                    }
                    "--stop-csv" => {
                        order.stop_csv = Some(PathBuf::from(value));
                        at += 1;
                    }
                    // 参照用マスタの置き場所。**停止内訳CSVを名指ししないとき**に、
                    // その中の `停止内訳.csv` を読みます(前の版の `--ref` と同じ)
                    "--ref" => {
                        if order.stop_csv.is_none() && !value.is_empty() {
                            order.stop_csv =
                                Some(PathBuf::from(value).join(crate::settings::STOP_CSV_NAME));
                        }
                        at += 1;
                    }
                    "--log" => {
                        order.log = Some(PathBuf::from(value));
                        at += 1;
                    }
                    "--check" => order.dry_run = true,
                    "--tally" => order.tally = true,
                    "--any-sheet" => {
                        order.tally = true;
                        order.any_sheet = true;
                    }
                    other => println!("知らない指定です: {other}"),
                }
                at += 1;
            }
            if order.out.as_os_str().is_empty() && !order.dry_run {
                println!(
                    "使い方: ExcelCsvConverter.exe --convert --books <ブックのフォルダ> \
                     --out <出す先> [--line <ライン>] [--stop-csv <停止内訳CSV>] \
                     [--ref <参照用マスタ>] [--check] [--tally] [--any-sheet] \
                     [--log <結果のファイル>]"
                );
                return Some(2);
            }
            Some(convert_order(root, &order))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_cli_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 同じフォルダなら違いは出ない() {
        let dir = 置き場所("same");
        for side in ["A", "B"] {
            let folder = dir.join(side).join("LS/集計/2026.08/26");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("集計_2026-08-26_LS.csv"), "日付,枚数\r\n").unwrap();
        }
        assert_eq!(compare(&dir.join("A"), &dir.join("B"), None), 0);
    }

    #[test]
    fn 分かっている違いは分けて出す() {
        let dir = 置き場所("known");
        let a = dir.join("A/LS/集計/2026.08/26");
        let b = dir.join("B/LS/集計/2026.08/26");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        // 集計明細は列が増える(分かっている違い)
        std::fs::write(a.join("集計明細_2026-08-26_LS.csv"), "日付,ライン\r\n").unwrap();
        std::fs::write(
            b.join("集計明細_2026-08-26_LS.csv"),
            "日付,ライン,作業停止④ 記号\r\n",
        )
        .unwrap();
        assert_eq!(
            compare(&dir.join("A"), &dir.join("B"), None),
            0,
            "分かっている違いだけなら 0"
        );

        // 集計に列が増えただけなら想定内
        std::fs::write(
            a.join("集計_2026-08-26_LS.csv"),
            "日付,枚数\r\n2026-08-26,10\r\n",
        )
        .unwrap();
        std::fs::write(
            b.join("集計_2026-08-26_LS.csv"),
            "日付,枚数,その他(分)\r\n2026-08-26,10,0\r\n",
        )
        .unwrap();
        assert_eq!(
            compare(&dir.join("A"), &dir.join("B"), None),
            0,
            "列が増えただけなら 0"
        );

        // **数が変わっていれば、分かっていない違い**(ここが要です)
        std::fs::write(
            b.join("集計_2026-08-26_LS.csv"),
            "日付,枚数,その他(分)\r\n2026-08-26,11,0\r\n",
        )
        .unwrap();
        assert_eq!(
            compare(&dir.join("A"), &dir.join("B"), None),
            1,
            "数が変わったら言います"
        );
        std::fs::write(
            b.join("集計_2026-08-26_LS.csv"),
            "日付,枚数,その他(分)\r\n2026-08-26,10,0\r\n",
        )
        .unwrap();

        // ぜんぜん別のファイルなら分かっていない違い
        std::fs::write(a.join("なにか.txt"), "あ").unwrap();
        std::fs::write(b.join("なにか.txt"), "い").unwrap();
        assert_eq!(compare(&dir.join("A"), &dir.join("B"), None), 1);
    }

    #[test]
    fn 列が増えただけなら中身は同じと言う() {
        let old = "\u{feff}日付,ライン,枚数\r\n2026-08-26,LS,10\r\n".as_bytes();
        let new = "\u{feff}日付,ライン,枚数,その他(分)\r\n2026-08-26,機側,10,0\r\n".as_bytes();
        match by_column(old, new) {
            ByColumn::OnlyNew(added) => assert_eq!(added, ["その他(分)"]),
            _ => panic!("増えた列だけのはずです"),
        }
        // 数が変わっていれば、そこを言います
        let changed = "\u{feff}日付,ライン,枚数,その他(分)\r\n2026-08-26,機側,11,0\r\n".as_bytes();
        match by_column(old, changed) {
            ByColumn::Differs(where_) => assert!(where_.contains("枚数"), "{where_}"),
            _ => panic!("中身の違いを見つけるはずです"),
        }
    }

    #[test]
    fn ラインの呼び名を読み替えて並べる() {
        assert_eq!(
            fold_line("LS/集計/2026.08/26/集計_2026-08-26_LS.csv"),
            "機側/集計/2026.08/26/集計_2026-08-26_機側.csv"
        );
        assert_eq!(
            fold_line("HVC/集計/2026.08/26/集計_2026-08-26_HVC.csv"),
            "HVC/集計/2026.08/26/集計_2026-08-26_HVC.csv",
            "変わらない呼び名はそのまま"
        );
    }

    #[test]
    fn 片方にしか無いファイルは移ったものだけ許す() {
        let dir = 置き場所("missing");
        std::fs::create_dir_all(dir.join("A")).unwrap();
        std::fs::create_dir_all(dir.join("B")).unwrap();
        // 置き場所が移るもの(計算内容)は想定内
        std::fs::write(dir.join("A").join("計算内容_2026-08-26_LS.csv"), "x").unwrap();
        assert_eq!(compare(&dir.join("A"), &dir.join("B"), None), 0);
        // 集計が片方に無いのは**分かっていない違い**
        std::fs::write(dir.join("A").join("集計_2026-08-26_LS.csv"), "x").unwrap();
        assert_eq!(compare(&dir.join("A"), &dir.join("B"), None), 1);
    }

    /// 前の版(`convert.py`)と同じことができるか
    #[test]
    fn 注文の読み取り() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let books = root.join("tests").join("golden").join("books");
        let out = 置き場所("order");
        // `--check` は書きません(出す先が無くても通ります)
        let code = run(
            &root,
            &[
                "--convert".into(),
                "--books".into(),
                books.display().to_string(),
                "--check".into(),
            ],
        );
        assert_eq!(code, Some(0), "2冊とも読めて、数も合います");
        // `--tally` と `--any-sheet` は機側データ集計も出します
        let code = run(
            &root,
            &[
                "--convert".into(),
                "--books".into(),
                books.display().to_string(),
                "--out".into(),
                out.display().to_string(),
                "--line".into(),
                "HVC".into(),
                "--tally".into(),
            ],
        );
        assert_eq!(code, Some(0));
        assert!(out.join("HVC").join("集計").is_dir(), "4本組は出ます");
        // 出す先が無ければ使い方を出して 2
        assert_eq!(
            run(
                &root,
                &[
                    "--convert".into(),
                    "--books".into(),
                    books.display().to_string()
                ]
            ),
            Some(2)
        );
    }

    #[test]
    fn 結果をメモ帳で読めるファイルに書く() {
        let dir = 置き場所("log");
        for side in ["A", "B"] {
            let folder = dir.join(side);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(
                folder.join("集計_2026-08-26_LS.csv"),
                "日付,枚数\r\n2026-08-26,10\r\n",
            )
            .unwrap();
        }
        // 片方だけ値を変える(**値は書かれないこと**を見ます)
        std::fs::write(
            dir.join("B").join("集計_2026-08-26_LS.csv"),
            "日付,枚数\r\n2026-08-26,99999\r\n",
        )
        .unwrap();
        let log = dir.join("比べた結果.txt");
        assert_eq!(compare(&dir.join("A"), &dir.join("B"), Some(&log)), 1);
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(
            text.starts_with('\u{feff}'),
            "メモ帳で読めるように BOM 付き"
        );
        assert!(text.contains("集計_2026-08-26_LS.csv"), "{text}");
        assert!(text.contains("「枚数」"), "行と列の名前は書きます: {text}");
        assert!(!text.contains("99999"), "**値は書きません**: {text}");
        assert!(text.contains("\r\n"), "改行は CRLF");

        // 続きに足せること(変換の記録のあとに、比べた結果を足すため)
        assert_eq!(
            compare_with(&dir.join("A"), &dir.join("B"), Some((&log, true))),
            1
        );
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text.matches("いまの版:").count(), 2, "2回ぶん入っています");
    }

    #[test]
    fn 使い方が足りなければ案内を出す() {
        let root = Path::new(".");
        assert_eq!(run(root, &["--compare".to_string()]), Some(2));
        assert_eq!(run(root, &["--convert".to_string()]), Some(2));
        assert_eq!(
            run(root, &["--なにか".to_string()]),
            None,
            "知らない指定は窓を出します"
        );
        assert_eq!(run(root, &[]), None);
    }
}
