//! xlsx のセルを読む ── **共通部品(`nippou-core`)に寄せました**
//!
//! 読み方(ふりがな `rPh` を値に混ぜない・シートの並び順・共有文字列)は
//! 日報と1つにしてあります ── 同じブックを2通りに読むと、**同じシートなのに
//! 答えが変わる**からです(`docs/Rust移行_設計.md` §2)。
//!
//! ここに残すのは、このツールだけが使う足し(セルを**書き換えた**ものを
//! 作る、など)です。

pub use nippou_core::xlsx::{read_sheets as read_all, split_ref, NotXlsx, Sheet};

use std::path::Path;

/// ブックの中の全シートを、**ブックに並んでいる順**で返す
pub fn read_sheets(path: &Path) -> Result<Vec<Sheet>, NotXlsx> {
    let raw = std::fs::read(path).map_err(|reason| NotXlsx(format!("開けません({reason})")))?;
    read_all(&raw)
}

/// 先頭のシート1枚(日報が見るのはここだけ)
pub fn first_sheet(path: &Path) -> Result<Sheet, NotXlsx> {
    let mut sheets = read_sheets(path)?;
    if sheets.is_empty() {
        return Err(NotXlsx("シートが1枚もありません".into()));
    }
    Ok(sheets.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 共通部品の読み方をそのまま使う() {
        // 読み方そのものの試験は共通部品側にあります。ここは**繋がっていること**だけ
        let sheet = Sheet {
            name: "2026年8月23日_機側".into(),
            cells: [("A1".to_string(), "集計".to_string())]
                .into_iter()
                .collect(),
        };
        assert_eq!(sheet.cell("A1"), "集計");
        assert_eq!(split_ref("AA12"), Some(("AA", 12)));
    }
}
