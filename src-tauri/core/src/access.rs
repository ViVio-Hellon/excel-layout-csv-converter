//! Access(`.accdb`)を読む ── **cscript → VBScript → ADODB → ACE**
//!
//! 写し(`vendor/nippou/access_bridge`)と**同じ道**です。Python を外しても
//! この経路は残します(今回の指示: 「Access の読み書き(cscript)は、その
//! まま残す」)。読むだけで、書きません。
//!
//! ```text
//! Rust ──▶ 一時の .vbs を書く ──▶ cscript.exe //nologo //B
//!                                      │
//!                                      ▼
//!                             ADODB.Connection (COM)
//!                                      │
//!                             Microsoft ACE OLE DB
//!                                      │
//!                                      ▼
//!                               Access(.accdb)
//!                                      │
//!                        UTF-8 の CSV を一時ファイルへ
//! ```
//!
//! **Windows 以外では動きません**(`cscript.exe` が無い)。読めない理由を
//! そのまま返し、呼ぶ側は「無し」で続けます ── 停止内訳が読めなくても
//! 変換は止めません。

use std::path::{Path, PathBuf};

/// 繋ぎ方。**写しと同じ字**(`script_gen.CONNECTION_TEMPLATE`)
pub const PROVIDER: &str = "Microsoft.ACE.OLEDB.12.0";

/// VBScript の文字(二重引用符は2つ重ねます)
fn vbs_str(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// 表を1つ CSV に書き出す VBScript。**写しの `build_import_script` と同じ**
pub fn script(accdb: &Path, table: &str, csv_out: &Path) -> String {
    let conn = format!("Provider={PROVIDER};Data Source={};", accdb.display());
    let select = format!("SELECT * FROM [{table}]");
    format!(
        r#"
Option Explicit
On Error Resume Next

Dim conn, rs, stream, i, line, val, rowCount
Set conn = CreateObject("ADODB.Connection")
conn.Open {conn}
If Err.Number <> 0 Then
    WScript.StdOut.WriteLine "ERRCODE=" & Err.Number & "|ERRDESC=" & Err.Description
    WScript.Quit 1
End If

Set rs = CreateObject("ADODB.Recordset")
rs.Open {select}, conn, 0, 1 ' adOpenForwardOnly, adLockReadOnly
If Err.Number <> 0 Then
    WScript.StdOut.WriteLine "ERRCODE=" & Err.Number & "|ERRDESC=" & Err.Description
    conn.Close
    WScript.Quit 1
End If

Set stream = CreateObject("ADODB.Stream")
stream.Type = 2
stream.Charset = "utf-8"
stream.Open

line = ""
For i = 0 To rs.Fields.Count - 1
    If i > 0 Then line = line & ","
    line = line & CsvEscape(rs.Fields(i).Name)
Next
stream.WriteText line & vbCrLf

rowCount = 0
Do While Not rs.EOF
    line = ""
    For i = 0 To rs.Fields.Count - 1
        If i > 0 Then line = line & ","
        val = rs.Fields(i).Value
        If IsNull(val) Then
            line = line & ""
        Else
            line = line & CsvEscape(CStr(val))
        End If
    Next
    stream.WriteText line & vbCrLf
    rowCount = rowCount + 1
    rs.MoveNext
Loop

stream.SaveToFile {out}, 2
stream.Close
rs.Close
conn.Close

If Err.Number <> 0 Then
    WScript.StdOut.WriteLine "ERRCODE=" & Err.Number & "|ERRDESC=" & Err.Description
    WScript.Quit 1
End If

WScript.StdOut.WriteLine "OK:" & rowCount
WScript.Quit 0

Function CsvEscape(s)
    Dim q
    q = Chr(34)
    If InStr(s, q) > 0 Or InStr(s, ",") > 0 Or InStr(s, vbCr) > 0 Or InStr(s, vbLf) > 0 Then
        CsvEscape = q & Replace(s, q, q & q) & q
    Else
        CsvEscape = s
    End If
End Function
"#,
        conn = vbs_str(&conn),
        select = vbs_str(&select),
        out = vbs_str(&csv_out.display().to_string()),
    )
}

/// 一時のファイルを置く場所(この端末の `work\access`)
fn work_dir(root: &Path) -> PathBuf {
    let dir = crate::place::local_root(root).join("work").join("access");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// 表を1つ読む。行は**見出し → 値**の組(どの値も文字です)
pub fn read_table(
    root: &Path,
    accdb: &Path,
    table: &str,
) -> Result<Vec<std::collections::BTreeMap<String, String>>, String> {
    if !accdb.is_file() {
        return Err(format!("ありません: {}", accdb.display()));
    }
    let dir = work_dir(root);
    let stamp = format!("{}_{}", std::process::id(), table.replace(['\\', '/'], "_"));
    let vbs = dir.join(format!("{stamp}.vbs"));
    let csv_out = dir.join(format!("{stamp}.csv"));
    let _ = std::fs::remove_file(&csv_out);
    std::fs::write(&vbs, script(accdb, table, &csv_out))
        .map_err(|e| format!("読み取りの手順を書けません: {e}"))?;

    let found = std::process::Command::new("cscript.exe")
        .args(["//nologo", "//B"])
        .arg(&vbs)
        .output();
    let _ = std::fs::remove_file(&vbs);
    let found = found
        .map_err(|e| format!("cscript.exe を動かせません(Windows 以外か、見つかりません): {e}"))?;
    let said = String::from_utf8_lossy(&found.stdout).to_string();
    if !found.status.success() {
        let _ = std::fs::remove_file(&csv_out);
        return Err(said
            .lines()
            .next()
            .unwrap_or("読めませんでした")
            .to_string());
    }
    let raw = std::fs::read(&csv_out).map_err(|e| format!("書き出しを読めません: {e}"))?;
    let _ = std::fs::remove_file(&csv_out);
    let text = String::from_utf8_lossy(&raw).to_string();
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(text.as_bytes());
    let head: Vec<String> = reader
        .headers()
        .map_err(|e| format!("見出しを読めません: {e}"))?
        .iter()
        .map(str::to_string)
        .collect();
    let mut rows = Vec::new();
    for line in reader.records() {
        let line = line.map_err(|e| format!("行を読めません: {e}"))?;
        let mut row = std::collections::BTreeMap::new();
        for (at, name) in head.iter().enumerate() {
            row.insert(name.clone(), line.get(at).unwrap_or("").to_string());
        }
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 手順は写しと同じ形() {
        let text = script(
            Path::new(r"D:\共有\伝送用ファイル.accdb"),
            "作業停止時間内訳_1",
            Path::new(r"C:\work\out.csv"),
        );
        assert!(text.contains("Provider=Microsoft.ACE.OLEDB.12.0"));
        assert!(text.contains(r"Data Source=D:\共有\伝送用ファイル.accdb;"));
        assert!(text.contains("SELECT * FROM [作業停止時間内訳_1]"));
        assert!(text.contains("ADODB.Connection"));
        assert!(text.contains("ADODB.Recordset"));
        assert!(text.contains(r#"stream.SaveToFile "C:\work\out.csv", 2"#));
        assert!(text.contains("Charset = \"utf-8\""));
        assert!(text.contains("WScript.Quit 0"));
    }

    #[test]
    fn 引用符は二重にする() {
        assert_eq!(vbs_str(r#"a"b"#), r#""a""b""#);
    }

    #[test]
    fn ファイルが無ければ理由を返す() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let got = read_table(&root, Path::new("/ありません/x.accdb"), "表");
        assert!(got.is_err());
        assert!(got.unwrap_err().contains("ありません"));
    }
}
