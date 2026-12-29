//! 配布設定 ── 1台で決めた設定を、配った先の端末でそのまま使う
//!
//! `converter/distribution.py` の移しです。置き場所・形・言い回しは
//! **そのまま**にしてあります(前の版が書いたものをそのまま読みます)。
//!
//! ```text
//! 配布設定\
//!   設定.json          配る値(選んだ項目だけ)
//!   はじめに読む.txt   何が入っているか・配った先で何が起きるか
//! ```
//!
//! 読み込むときの決まり: **その端末にすでにあるものは読み込みません。**
//! 空の項目だけ埋めます。配り直したときは、前に配ったままの値なら
//! 置き換えます(`data\distribution.json` に覚えています)。

use std::path::{Path, PathBuf};

use crate::settings::{self, Settings};
use crate::{app_config, place};

/// 配るフォルダとファイルの名前。**起動用のファイルと同じ階層**に作ります
pub const DIR_NAME: &str = "配布設定";
pub const SETTINGS_NAME: &str = "設定.json";
pub const README_NAME: &str = "はじめに読む.txt";

/// 配れる項目
pub const ITEMS: [&str; 9] = [
    "input_dir",
    "output_dir",
    "ref_dir",
    "stop_csv",
    "plate_dir",
    "report_db",
    "flash_dir",
    "log_dir",
    "line",
];

/// 既定で選ぶ項目。**ラインは端末ごとに違う**ので外します
pub const DEFAULT_ITEMS: [&str; 7] = [
    "output_dir",
    "ref_dir",
    "stop_csv",
    "plate_dir",
    "report_db",
    "flash_dir",
    "log_dir",
];

/// 書き出した形の版。読むときに見ます(違う版は読みません)
pub const FORMAT: i64 = 1;

/// 起動用のファイルがあるフォルダ(`Start.vbs` と同じ階層)。
///
/// `XLCSV_LAUNCH_DIR` で差し替えられます(**試験が本物のフォルダへ
/// `配布設定\` を作らない**ため)。
pub fn launch_dir(root: &Path) -> PathBuf {
    match std::env::var("XLCSV_LAUNCH_DIR") {
        Ok(found) if !found.trim().is_empty() => PathBuf::from(found),
        _ => root.to_path_buf(),
    }
}

pub fn folder(root: &Path) -> PathBuf {
    launch_dir(root).join(DIR_NAME)
}

/// 設定と控えの置き場所(`<この端末の置き場所>\data`)
pub fn data_dir(root: &Path) -> PathBuf {
    place::local_root(root).join("data")
}

pub fn settings_path(root: &Path) -> PathBuf {
    folder(root).join(SETTINGS_NAME)
}

/// 配布設定から読み込んだ値の控え(端末の置き場所)
pub fn applied_path(root: &Path) -> PathBuf {
    place::local_root(root)
        .join("data")
        .join("distribution.json")
}

fn read_json(path: &Path) -> (serde_json::Value, String) {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(reason) if reason.kind() == std::io::ErrorKind::NotFound => {
            return (serde_json::Value::Null, String::new())
        }
        Err(reason) => return (serde_json::Value::Null, format!("読めません({reason})")),
    };
    // BOM 付きでも読めるように(前の版は `utf-8-sig` で読んでいます)
    let body = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw);
    match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(found) if found.is_object() => (found, String::new()),
        Ok(_) => (serde_json::Value::Null, "形が違います".into()),
        Err(reason) => (serde_json::Value::Null, format!("読めません({reason})")),
    }
}

/// 配布設定の値。`(値, 困っていること)`
pub fn bundle(root: &Path) -> (Vec<(String, String)>, String) {
    let (raw, problem) = read_json(&settings_path(root));
    if !problem.is_empty() {
        return (Vec::new(), problem);
    }
    if raw.is_null() {
        return (Vec::new(), String::new());
    }
    if raw["format"].as_i64().unwrap_or(0) != FORMAT {
        return (Vec::new(), format!("版が違います(この版は {FORMAT} です)"));
    }
    if !raw["settings"].is_object() {
        return (Vec::new(), "設定が入っていません".into());
    }
    let mut out = Vec::new();
    for key in ITEMS {
        let text = raw["settings"][key].as_str().unwrap_or("").to_string();
        if !text.trim().is_empty() {
            out.push((key.to_string(), settings::clean(&text)));
        }
    }
    (out, String::new())
}

fn applied(data: &Path) -> Vec<(String, String)> {
    let (raw, _problem) = read_json(&data.join("distribution.json"));
    let mut out = Vec::new();
    for key in ITEMS {
        if let Some(found) = raw["values"][key].as_str() {
            out.push((key.to_string(), found.to_string()));
        }
    }
    out
}

/// 読み込んだ値を覚える。**配り直したときに置き換えるため**
fn remember(data: &Path, values: &[(String, String)]) {
    let mut keep: std::collections::BTreeMap<String, String> = applied(data).into_iter().collect();
    for (key, value) in values {
        keep.insert(key.clone(), value.clone());
    }
    let path = data.join("distribution.json");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text =
        serde_json::to_string_pretty(&serde_json::json!({"values": keep})).unwrap_or_default();
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// 起動のときに1回。**埋めた項目の名前**を返します
pub fn apply_on_start(root: &Path) -> Vec<String> {
    apply_on_start_at(root, &data_dir(root))
}

/// 置き場所を名指しして読み込む(試験用)
pub fn apply_on_start_at(root: &Path, data: &Path) -> Vec<String> {
    let (values, problem) = bundle(root);
    if !problem.is_empty() {
        crate::log::warn(format!(
            "配布設定を読めませんでした: {} ({problem})",
            settings_path(root).display()
        ));
        return Vec::new();
    }
    if values.is_empty() {
        return Vec::new();
    }
    let now = settings::load(root);
    let came_from: std::collections::BTreeMap<String, String> = applied(root).into_iter().collect();
    let mut changes: Vec<(String, String)> = Vec::new();
    for (key, value) in values {
        let current = now.get(&key).trim().to_string();
        if current.is_empty() {
            changes.push((key, value)); // まだ決まっていない
        } else if came_from.get(&key).map(String::as_str) == Some(current.as_str())
            && current != value
        {
            changes.push((key, value)); // 前に配ったまま → 置き換える
        }
    }
    if changes.is_empty() {
        return Vec::new();
    }
    let mut payload = serde_json::Map::new();
    for (key, value) in &changes {
        payload.insert(key.clone(), serde_json::json!(value));
    }
    settings::save_to(data, root, &serde_json::Value::Object(payload));
    remember(data, &changes);
    crate::log::info(format!(
        "配布設定から読み込みました: {}",
        changes
            .iter()
            .map(|(key, value)| format!("{}={value}", settings::label(key)))
            .collect::<Vec<_>>()
            .join("／")
    ));
    changes.into_iter().map(|(key, _)| key).collect()
}

/// 「読み込み直す」。**端末で決めた値も上書き**して揃えます
pub fn reload_now(root: &Path) -> serde_json::Value {
    reload_now_at(root, &data_dir(root))
}

/// 置き場所を名指しして読み込み直す(試験用)
pub fn reload_now_at(root: &Path, data: &Path) -> serde_json::Value {
    let (values, problem) = bundle(root);
    if !problem.is_empty() {
        return serde_json::json!({"ok": false, "message": format!("配布設定を{problem}")});
    }
    if values.is_empty() {
        return serde_json::json!({"ok": false, "message": "配布設定がありません"});
    }
    let mut payload = serde_json::Map::new();
    for (key, value) in &values {
        payload.insert(key.clone(), serde_json::json!(value));
    }
    settings::save_to(data, root, &serde_json::Value::Object(payload));
    remember(data, &values);
    let keys: Vec<String> = values.iter().map(|(key, _)| key.clone()).collect();
    crate::log::info(format!("配布設定を読み込み直しました: {}", keys.join("／")));
    serde_json::json!({
        "ok": true, "applied": keys,
        "message": format!("{} 項目を配布設定の値にしました", keys.len()),
    })
}

const README: &str = "このフォルダは「配布設定」です({tool} {version})。

何が入っているか
  設定.json   配る設定の値(下に一覧)

配った先で何が起きるか
  起動したときにこのフォルダを読み、**その端末でまだ決まっていない項目
  だけ**を埋めます。端末で打った値は上書きしません。
  揃えたいときは、設定タブの「配布設定を読み込み直す」を押してください。

配り方
  このフォルダを含めて、ツールのフォルダをまるごとコピーしてください。
  (Start.vbs / ExcelCsvConverter.exe と同じ階層にこのフォルダがあること)

入っている項目
{items}
";

/// この端末の設定を `配布設定\` へ書き出す。**空の項目は書きません**
pub fn export(root: &Path, keys: Option<&[String]>) -> serde_json::Value {
    export_with(root, &settings::load(root), keys)
}

/// 設定を名指しして書き出す(試験用)
pub fn export_with(root: &Path, found: &Settings, keys: Option<&[String]>) -> serde_json::Value {
    let chosen: Vec<String> = match keys {
        Some(given) => given
            .iter()
            .filter(|key| ITEMS.contains(&key.as_str()))
            .cloned()
            .collect(),
        None => DEFAULT_ITEMS.iter().map(|one| one.to_string()).collect(),
    };
    let values: Vec<(String, String)> = chosen
        .into_iter()
        .filter_map(|key| {
            let text = found.get(&key).trim().to_string();
            (!text.is_empty()).then_some((key, text))
        })
        .collect();
    if values.is_empty() {
        return serde_json::json!({
            "ok": false,
            "message": "配る値がありません(先に設定を保存してください)",
        });
    }
    let target = folder(root);
    if let Err(reason) = std::fs::create_dir_all(&target) {
        crate::log::warn(format!("配布設定を書けませんでした: {reason}"));
        return serde_json::json!({"ok": false, "message": format!("書けませんでした({reason})")});
    }
    let mut payload = serde_json::Map::new();
    for (key, value) in &values {
        payload.insert(key.clone(), serde_json::json!(value));
    }
    let body = serde_json::json!({
        "format": FORMAT,
        "tool": app_config::app_id(root),
        "version": app_config::VERSION,
        "settings": serde_json::Value::Object(payload),
    });
    let text = serde_json::to_string_pretty(&body).unwrap_or_default();
    if let Err(reason) = std::fs::write(target.join(SETTINGS_NAME), text) {
        return serde_json::json!({"ok": false, "message": format!("書けませんでした({reason})")});
    }
    let lines = values
        .iter()
        .map(|(key, value)| format!("  {}: {value}", settings::label(key)))
        .collect::<Vec<_>>()
        .join("\n");
    let readme = README
        .replace("{tool}", app_config::DISPLAY_NAME)
        .replace("{version}", app_config::VERSION)
        .replace("{items}", &lines);
    if let Err(reason) = std::fs::write(target.join(README_NAME), readme) {
        return serde_json::json!({"ok": false, "message": format!("書けませんでした({reason})")});
    }
    crate::log::info(format!(
        "配布設定を書き出しました: {} ({} 項目)",
        target.display(),
        values.len()
    ));
    serde_json::json!({
        "ok": true, "path": target.display().to_string(),
        "applied": values.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>(),
        "message": format!("{} に {} 項目を書き出しました", target.display(), values.len()),
    })
}

/// 配布設定を消す(**この端末の設定はそのまま**)
pub fn forget(root: &Path) -> serde_json::Value {
    let target = folder(root);
    if !target.is_dir() {
        return serde_json::json!({"ok": false, "message": "配布設定がありません"});
    }
    let mut removed: Vec<String> = Vec::new();
    for name in [SETTINGS_NAME, README_NAME] {
        let path = target.join(name);
        if path.is_file() {
            if let Err(reason) = std::fs::remove_file(&path) {
                return serde_json::json!({"ok": false, "message": format!("消せませんでした({reason})")});
            }
            removed.push(name.to_string());
        }
    }
    // **こちらが作ったものだけ**消します(人が置いたものは残します)
    if std::fs::read_dir(&target)
        .map(|mut dir| dir.next().is_none())
        .unwrap_or(false)
    {
        let _ = std::fs::remove_dir(&target);
    }
    crate::log::info(format!("配布設定を消しました: {}", target.display()));
    serde_json::json!({"ok": true, "removed": removed, "message": "配布設定を消しました"})
}

/// 設定タブに出すもの。**どの値が配布設定から来たのか**まで
pub fn state(root: &Path, now: &Settings) -> serde_json::Value {
    state_at(root, &data_dir(root), now)
}

/// 置き場所を名指しして様子を出す(試験用)
pub fn state_at(root: &Path, data: &Path, now: &Settings) -> serde_json::Value {
    let (values, problem) = bundle(root);
    let came_from = applied(data);
    let mut bundled = serde_json::Map::new();
    for (key, value) in &values {
        bundled.insert(key.clone(), serde_json::json!(value));
    }
    let from_distribution: Vec<String> = came_from
        .iter()
        .filter(|(key, value)| !value.is_empty() && *value == now.get(key))
        .map(|(key, _)| key.clone())
        .collect();
    serde_json::json!({
        "dir": folder(root).display().to_string(),
        "exists": settings_path(root).is_file(),
        "problem": problem,
        "values": serde_json::Value::Object(bundled),
        "from_distribution": from_distribution,
        "items": ITEMS.iter().map(|key| serde_json::json!({
            "key": key,
            "label": settings::label(key),
            "value": now.get(key),
            "default": DEFAULT_ITEMS.contains(key),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 置き場所も配る先も、**この試しの中だけ**にします
    fn 置き場所(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xlcsv_dist_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        dir
    }

    #[test]
    fn 書き出して_読み込む() {
        let dir = 置き場所("round");
        let data = dir.join("data");
        // この端末の設定(出力先だけ入っている)
        settings::save_to(
            &data,
            &dir,
            &serde_json::json!({"output_dir": r"D:\出力", "line": "機側"}),
        );
        // 書き出し: ラインは既定では配りません
        std::env::set_var("XLCSV_LAUNCH_DIR", &dir);
        let found = export_with(&dir, &settings::load_from(&data, &dir), None);
        std::env::remove_var("XLCSV_LAUNCH_DIR");
        assert_eq!(found["ok"], true, "{found}");
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(DIR_NAME).join(SETTINGS_NAME)).unwrap())
                .unwrap();
        assert_eq!(raw["format"], FORMAT);
        assert_eq!(raw["settings"]["output_dir"], r"D:\出力");
        assert!(
            raw["settings"]["line"].is_null(),
            "ラインは既定では配りません"
        );
        assert!(dir.join(DIR_NAME).join(README_NAME).is_file());

        // 読み込み: **空の項目だけ**埋めます(端末で打った値は残します)
        let 別の端末 = 置き場所("round2");
        let 別のdata = 別の端末.join("data");
        settings::save_to(&別のdata, &別の端末, &serde_json::json!({"line": "HVC"}));
        std::fs::create_dir_all(別の端末.join(DIR_NAME)).unwrap();
        std::fs::copy(
            dir.join(DIR_NAME).join(SETTINGS_NAME),
            別の端末.join(DIR_NAME).join(SETTINGS_NAME),
        )
        .unwrap();
        std::env::set_var("XLCSV_LAUNCH_DIR", &別の端末);
        let 埋めた = apply_on_start_at(&別の端末, &別のdata);
        std::env::remove_var("XLCSV_LAUNCH_DIR");
        assert_eq!(埋めた, vec!["output_dir".to_string()]);
        let 後 = settings::load_from(&別のdata, &別の端末);
        assert_eq!(後.get("output_dir"), r"D:\出力");
        assert_eq!(後.get("line"), "HVC", "端末で打った値は残します");
    }

    #[test]
    fn 版が違えば読まない() {
        let dir = 置き場所("format");
        std::fs::create_dir_all(dir.join(DIR_NAME)).unwrap();
        std::fs::write(
            dir.join(DIR_NAME).join(SETTINGS_NAME),
            br#"{"format": 99, "settings": {"output_dir": "D:\\x"}}"#,
        )
        .unwrap();
        std::env::set_var("XLCSV_LAUNCH_DIR", &dir);
        let (values, problem) = bundle(&dir);
        std::env::remove_var("XLCSV_LAUNCH_DIR");
        assert!(values.is_empty());
        assert!(problem.contains("版が違います"), "{problem}");
    }
}
