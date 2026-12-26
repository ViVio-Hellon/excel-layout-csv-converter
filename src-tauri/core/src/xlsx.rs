//! Excel(.xlsx)を書く ── **本物のグラフまで**
//!
//! Python 側(`converter/xlsx_out.py`)を移したものです。向こうは
//! 「追加ライブラリを入れられない」から自前で組み立てていました。こちらは
//! クレートを使えますが、**グラフの作りが違うと出るものが変わる**ので、
//! 同じ XML をそのまま組み立てます(zip にするところだけクレートです)。
//!
//! **グラフを画像で貼りません。** グラフは**表のセルを参照**します
//! (`'集計'!$E$2:$E$32`)。値を写さないので、表を直すとグラフが追います ──
//! 受け取った人が期間を絞ったり系列を足したりできます。

use std::io::Write;
use std::path::Path;

/// 1シートに入れる行の上限(**そこまで入れる前に人が読めなくなります**)
pub const MAX_ROWS: usize = 200_000;

/// 系列の色。**自分で指定します**(`a:srgbClr`)。
///
/// テーマを入れていないブックでは色が決まらず、**棒も扇も白く塗られて
/// 見えません**。直の4色は Excel のグラフと同じ 青・赤・緑・紫。
pub const COLORS: [&str; 10] = [
    "1F6FEB", "C0392B", "1F8A4C", "7A4FD6", "B8860B", "0F8E9E", "D2691E", "8A2F6B", "4B6B8A",
    "8A94A3",
];

pub fn color_at(index: usize) -> &'static str {
    COLORS[index % COLORS.len()]
}

/// グラフ1枚の大きさ(EMU。1cm = 360000)と、縦に並べる間隔
const CHART_W: i64 = 16 * 360_000;
const CHART_H: i64 = 9 * 360_000;
const CHART_ROWS: usize = 20;

/// グラフを置くシートの名前
pub const CHART_SHEET: &str = "グラフ";

/// 軸の番号。**左右で別の組**を使います(右は「第2軸」)
const AX_CAT: &str = "111111111";
const AX_VAL: &str = "222222222";
const AX_CAT2: &str = "333333333";
const AX_VAL2: &str = "444444444";

/// XML に入れられる字へ。**制御文字は落とします**(Excel が開けなくなる)
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .chars()
        .filter(|ch| *ch >= ' ' || *ch == '\t' || *ch == '\n')
        .collect()
}

/// 0 → A、25 → Z、26 → AA
pub fn column_letter(index: usize) -> String {
    let mut letters = String::new();
    let mut at = index + 1;
    while at > 0 {
        let rest = (at - 1) % 26;
        at = (at - 1) / 26;
        letters.insert(0, (b'A' + rest as u8) as char);
    }
    letters
}

/// `'集計'!$E$2:$E$32`。**シート名は必ず引用符で囲みます**
pub fn sheet_ref(name: &str, column: usize, row_from: usize, row_to: usize) -> String {
    let letter = column_letter(column);
    let quoted = name.replace('\'', "''");
    format!("'{quoted}'!${letter}${row_from}:${letter}${row_to}")
}

/// セルの中身。**数は数のセルにします**(字で入れると合計も並べ替えも
/// できず、グラフも描けません)
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Empty,
    Int(i64),
    Float(f64),
    Text(String),
}

impl Value {
    fn as_xml(&self) -> Option<String> {
        match self {
            Value::Empty => None,
            Value::Int(n) => Some(format!("<v>{n}</v>")),
            // Python の `str(float)` と同じ見た目に(2.0 は "2.0")
            Value::Float(f) => Some(format!("<v>{f:?}</v>")),
            Value::Text(text) if text.is_empty() => None,
            Value::Text(text) => Some(format!("<is><t>{}</t></is>", escape(text))),
        }
    }

    fn inline(&self) -> bool {
        matches!(self, Value::Text(text) if !text.is_empty())
    }
}

/// 表1枚
#[derive(Debug, Clone, Default)]
pub struct Sheet {
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    /// 列ごとの幅(字数)。**パスや内訳名が切れないように**
    pub widths: Vec<(usize, usize)>,
    /// 先頭に出す覚え書き(期間・ライン・読めなかったもの)
    pub notes: Vec<String>,
}

impl Sheet {
    /// 見出しの行番号(1から)。覚え書きのぶん下がります
    pub fn header_row(&self) -> usize {
        self.notes.len() + if self.notes.is_empty() { 1 } else { 2 }
    }

    pub fn first_data_row(&self) -> usize {
        self.header_row() + 1
    }

    pub fn last_data_row(&self) -> usize {
        self.header_row() + self.rows.len().min(MAX_ROWS)
    }
}

/// グラフの1本。`column` は表の何列目か(0から)
#[derive(Debug, Clone)]
pub struct Series {
    pub title: String,
    pub column: usize,
    pub kind: String,
    /// `secondary` を渡すと**右の目盛り**(桁が2つ違うものを重ねるため)
    pub axis: String,
}

impl Series {
    pub fn new(title: &str, column: usize, kind: &str) -> Self {
        Self {
            title: title.into(),
            column,
            kind: kind.into(),
            axis: "primary".into(),
        }
    }
}

/// グラフ1枚。**表のどの列を、どの軸で見るか**だけを持ちます
#[derive(Debug, Clone)]
pub struct Chart {
    pub title: String,
    pub source: String,
    pub labels: usize,
    pub series: Vec<Series>,
    pub kind: String,
    pub y_title: String,
    /// 表の一部だけを使うとき(円グラフ)。0 なら表の先頭から・最後まで
    pub row_from: usize,
    pub row_to: usize,
}

impl Default for Chart {
    fn default() -> Self {
        Self {
            title: String::new(),
            source: String::new(),
            labels: 0,
            series: Vec::new(),
            kind: "line".into(),
            y_title: String::new(),
            row_from: 0,
            row_to: 0,
        }
    }
}

fn cell(reference: &str, value: &Value, style: u8) -> String {
    let attr = if style > 0 {
        format!(" s=\"{style}\"")
    } else {
        String::new()
    };
    match value.as_xml() {
        None => format!("<c r=\"{reference}\"{attr}/>"),
        Some(body) if value.inline() => {
            format!("<c r=\"{reference}\" t=\"inlineStr\"{attr}>{body}</c>")
        }
        Some(body) => format!("<c r=\"{reference}\"{attr}>{body}</c>"),
    }
}

/// 1シートぶんの XML。見出しは太字(`s="1"`)
fn sheet_xml(sheet: &Sheet) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut row_no = 1;
    for note in &sheet.notes {
        lines.push(format!(
            "<row r=\"{row_no}\">{}</row>",
            cell(&format!("A{row_no}"), &Value::Text(note.clone()), 0)
        ));
        row_no += 1;
    }
    if !sheet.notes.is_empty() {
        row_no += 1; // 覚え書きと表のあいだを1行空ける
    }
    let head: String = sheet
        .columns
        .iter()
        .enumerate()
        .map(|(at, name)| {
            cell(
                &format!("{}{row_no}", column_letter(at)),
                &Value::Text(name.clone()),
                1,
            )
        })
        .collect();
    lines.push(format!("<row r=\"{row_no}\">{head}</row>"));

    for row in sheet.rows.iter().take(MAX_ROWS) {
        row_no += 1;
        let cells: String = row
            .iter()
            .enumerate()
            .map(|(at, value)| cell(&format!("{}{row_no}", column_letter(at)), value, 0))
            .collect();
        lines.push(format!("<row r=\"{row_no}\">{cells}</row>"));
    }
    if sheet.rows.len() > MAX_ROWS {
        row_no += 2;
        let note = format!(
            "※ ここから下は入れていません(全 {} 行のうち {} 行まで)",
            crate::plate_graph::fixed(sheet.rows.len() as f64, 0),
            crate::plate_graph::fixed(MAX_ROWS as f64, 0)
        );
        lines.push(format!(
            "<row r=\"{row_no}\">{}</row>",
            cell(&format!("A{row_no}"), &Value::Text(note), 0)
        ));
    }

    let cols = if sheet.widths.is_empty() {
        String::new()
    } else {
        let mut widths = sheet.widths.clone();
        widths.sort_by_key(|(at, _)| *at);
        let parts: String = widths
            .iter()
            .map(|(at, width)| {
                format!(
                    "<col min=\"{}\" max=\"{}\" width=\"{width}\" customWidth=\"1\"/>",
                    at + 1,
                    at + 1
                )
            })
            .collect();
        format!("<cols>{parts}</cols>")
    };

    // 見出しの行で**固定**します(下へたどっても列の名前が見える)
    let freeze = format!(
        "<sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"{}\" \
         topLeftCell=\"A{}\" activePane=\"bottomLeft\" state=\"frozen\"/>\
         </sheetView></sheetViews>",
        sheet.header_row(),
        sheet.header_row() + 1
    );
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
         {freeze}{cols}<sheetData>{}</sheetData></worksheet>",
        lines.concat()
    )
}

/// グラフを置くシート。**表は入れません**(絵だけのシート)
fn chart_sheet_xml(count: usize) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
         <sheetData/>{}</worksheet>",
        if count > 0 {
            "<drawing r:id=\"rId1\"/>"
        } else {
            ""
        }
    )
}

fn rows_of(chart: &Chart, sheet: &Sheet) -> (usize, usize) {
    let first = if chart.row_from > 0 {
        chart.row_from
    } else {
        sheet.first_data_row()
    };
    let last = if chart.row_to > 0 {
        chart.row_to
    } else {
        sheet.last_data_row()
    };
    (first, last.max(first))
}

/// 系列1本。**値はセルの参照**(写した数ではありません)
fn series_xml(index: usize, chart: &Chart, series: &Series, sheet: &Sheet) -> String {
    let (first, last) = rows_of(chart, sheet);
    let cats = sheet_ref(&sheet.name, chart.labels, first, last);
    let vals = sheet_ref(&sheet.name, series.column, first, last);
    let name = sheet_ref(
        &sheet.name,
        series.column,
        sheet.header_row(),
        sheet.header_row(),
    );
    let pie = chart.kind == "pie";
    // 扇ごとの数を出す(`showVal`)のは、割合だけ見せて終わりにしないため
    let labels = if pie {
        "<c:dLbls><c:showLegendKey val=\"0\"/><c:showVal val=\"1\"/>\
         <c:showCatName val=\"0\"/><c:showSerName val=\"0\"/>\
         <c:showPercent val=\"0\"/><c:showBubbleSize val=\"0\"/></c:dLbls>"
    } else {
        ""
    };
    let kind = if series.kind.is_empty() {
        chart.kind.as_str()
    } else {
        series.kind.as_str()
    };
    let line = kind == "line";
    let color = color_at(index);
    let (paint, spots) = if pie {
        // 扇は1系列なので、**1つずつ色を指します**(指さないと全部同じ色)
        let spots: String = (0..last.saturating_sub(first) + 1)
            .map(|i| {
                format!(
                    "<c:dPt><c:idx val=\"{i}\"/><c:bubble3D val=\"0\"/>\
                     <c:spPr><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>\
                     <a:ln w=\"12700\"><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill></a:ln>\
                     </c:spPr></c:dPt>",
                    color_at(i)
                )
            })
            .collect();
        (String::new(), spots)
    } else if line {
        (
            format!(
                "<c:spPr><a:ln w=\"22225\"><a:solidFill>\
                 <a:srgbClr val=\"{color}\"/></a:solidFill></a:ln></c:spPr>"
            ),
            String::new(),
        )
    } else {
        (
            format!("<c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill></c:spPr>"),
            String::new(),
        )
    };
    let marker = if line && !pie {
        format!(
            "<c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/>\
             <c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill></c:spPr></c:marker>"
        )
    } else {
        String::new()
    };
    format!(
        "<c:ser><c:idx val=\"{index}\"/><c:order val=\"{index}\"/>\
         <c:tx><c:strRef><c:f>{}</c:f></c:strRef></c:tx>{paint}{marker}{spots}{labels}\
         <c:cat><c:strRef><c:f>{}</c:f></c:strRef></c:cat>\
         <c:val><c:numRef><c:f>{}</c:f></c:numRef></c:val>{}</c:ser>",
        escape(&name),
        escape(&cats),
        escape(&vals),
        if line && !pie {
            "<c:smooth val=\"0\"/>"
        } else {
            ""
        }
    )
}

/// グラフの題・軸の名前
fn title_xml(text: &str, sideways: bool) -> String {
    let turn = if sideways {
        " rot=\"-5400000\" vert=\"horz\""
    } else {
        ""
    };
    format!(
        "<c:title><c:tx><c:rich>\
         <a:bodyPr xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"{turn}/>\
         <a:p xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\
         <a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title>",
        escape(text)
    )
}

/// 棒と折れ線を、指された軸の組の上に並べる
fn plots_xml(
    chart: &Chart,
    sheet: &Sheet,
    series: &[&Series],
    cat_id: &str,
    val_id: &str,
    start: usize,
) -> String {
    let kind_of = |one: &Series| {
        if one.kind.is_empty() {
            chart.kind.clone()
        } else {
            one.kind.clone()
        }
    };
    let bars: Vec<&&Series> = series.iter().filter(|one| kind_of(one) == "bar").collect();
    let liner: Vec<&&Series> = series.iter().filter(|one| kind_of(one) == "line").collect();
    let mut out = String::new();
    let mut at = start;
    if !bars.is_empty() {
        let body: String = bars
            .iter()
            .enumerate()
            .map(|(i, one)| series_xml(at + i, chart, one, sheet))
            .collect();
        at += bars.len();
        out.push_str(&format!(
            "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>\
             <c:varyColors val=\"0\"/>{body}<c:gapWidth val=\"60\"/>\
             <c:axId val=\"{cat_id}\"/><c:axId val=\"{val_id}\"/></c:barChart>"
        ));
    }
    if !liner.is_empty() {
        let body: String = liner
            .iter()
            .enumerate()
            .map(|(i, one)| series_xml(at + i, chart, one, sheet))
            .collect();
        out.push_str(&format!(
            "<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{body}\
             <c:marker val=\"1\"/><c:axId val=\"{cat_id}\"/><c:axId val=\"{val_id}\"/></c:lineChart>"
        ));
    }
    out
}

/// 軸。**要素の並びは決まっています** ── 入れ替えると Excel が
/// 「読み取れない内容」と言って開きません(目盛り線 → 軸の名前の順)
fn axes_xml(y_title: &str, secondary: bool) -> String {
    let axes = format!(
        "<c:catAx><c:axId val=\"{AX_CAT}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling>\
         <c:delete val=\"0\"/><c:axPos val=\"b\"/><c:crossAx val=\"{AX_VAL}\"/></c:catAx>\
         <c:valAx><c:axId val=\"{AX_VAL}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling>\
         <c:delete val=\"0\"/><c:axPos val=\"l\"/><c:majorGridlines/>{}\
         <c:crossAx val=\"{AX_CAT}\"/></c:valAx>",
        if y_title.is_empty() {
            String::new()
        } else {
            title_xml(y_title, true)
        }
    );
    if !secondary {
        return axes;
    }
    format!(
        "{axes}<c:valAx><c:axId val=\"{AX_VAL2}\"/><c:scaling>\
         <c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/>\
         <c:axPos val=\"r\"/><c:crossAx val=\"{AX_CAT2}\"/><c:crosses val=\"max\"/></c:valAx>\
         <c:catAx><c:axId val=\"{AX_CAT2}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling>\
         <c:delete val=\"1\"/><c:axPos val=\"b\"/><c:crossAx val=\"{AX_VAL2}\"/></c:catAx>"
    )
}

/// グラフ1枚ぶんの XML(棒・折れ線 / 2軸 / 円 の3通り)
fn chart_xml(chart: &Chart, sheet: &Sheet) -> String {
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
                <c:chartSpace \
                xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" \
                xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
                xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">";
    if chart.kind == "pie" {
        let body = series_xml(0, chart, &chart.series[0], sheet);
        return format!(
            "{head}<c:chart>{}<c:autoTitleDeleted val=\"0\"/><c:plotArea><c:layout/>\
             <c:pieChart><c:varyColors val=\"1\"/>{body}<c:firstSliceAng val=\"0\"/></c:pieChart>\
             </c:plotArea><c:legend><c:legendPos val=\"r\"/><c:overlay val=\"0\"/></c:legend>\
             <c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart></c:chartSpace>",
            title_xml(&chart.title, false)
        );
    }
    let left: Vec<&Series> = chart
        .series
        .iter()
        .filter(|s| s.axis != "secondary")
        .collect();
    let right: Vec<&Series> = chart
        .series
        .iter()
        .filter(|s| s.axis == "secondary")
        .collect();
    let mut plots = plots_xml(chart, sheet, &left, AX_CAT, AX_VAL, 0);
    if !right.is_empty() {
        plots.push_str(&plots_xml(
            chart,
            sheet,
            &right,
            AX_CAT2,
            AX_VAL2,
            left.len(),
        ));
    }
    format!(
        "{head}<c:chart>{}<c:autoTitleDeleted val=\"0\"/><c:plotArea><c:layout/>{plots}{}\
         </c:plotArea><c:legend><c:legendPos val=\"b\"/><c:overlay val=\"0\"/></c:legend>\
         <c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart></c:chartSpace>",
        title_xml(&chart.title, false),
        axes_xml(&chart.y_title, !right.is_empty())
    )
}

/// グラフの置き場所。**縦に並べます**(横に並べると印刷で切れます)
fn drawing_xml(count: usize) -> String {
    let parts: String = (0..count)
        .map(|i| {
            let top = i * CHART_ROWS;
            format!(
                "<xdr:twoCellAnchor editAs=\"oneCell\">\
                 <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff>\
                 <xdr:row>{top}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>\
                 <xdr:to><xdr:col>10</xdr:col><xdr:colOff>0</xdr:colOff>\
                 <xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>\
                 <xdr:graphicFrame><xdr:nvGraphicFramePr>\
                 <xdr:cNvPr id=\"{}\" name=\"グラフ {}\"/>\
                 <xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>\
                 <xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{CHART_W}\" cy=\"{CHART_H}\"/></xdr:xfrm>\
                 <a:graphic><a:graphicData \
                 uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\">\
                 <c:chart xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" \
                 xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
                 r:id=\"rId{}\"/></a:graphicData></a:graphic></xdr:graphicFrame>\
                 <xdr:clientData/></xdr:twoCellAnchor>",
                top + CHART_ROWS - 1,
                i + 2,
                i + 1,
                i + 1
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <xdr:wsDr \
         xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">{parts}</xdr:wsDr>"
    )
}

/// 見出しの太字だけ入れた最小の書式
const STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
    <styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
    <fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Yu Gothic\"/></font>\
    <font><b/><sz val=\"11\"/><name val=\"Yu Gothic\"/></font></fonts>\
    <fills count=\"1\"><fill><patternFill patternType=\"none\"/></fill></fills>\
    <borders count=\"1\"><border/></borders>\
    <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\"/></cellStyleXfs>\
    <cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" xfId=\"0\"/>\
    <xf numFmtId=\"0\" fontId=\"1\" xfId=\"0\" applyFont=\"1\"/></cellXfs></styleSheet>";

/// 中に入れるものを全部組み立てます(名前 → 中身)。**zip にする前の形**で、
/// 試験はここをくらべます
pub fn parts(sheets: &[Sheet], charts: &[Chart]) -> Vec<(String, String)> {
    let charts: Vec<&Chart> = charts
        .iter()
        .filter(|one| sheets.iter().any(|s| s.name == one.source) && !one.series.is_empty())
        .collect();

    let mut order: Vec<(String, String)> = Vec::new();
    if !charts.is_empty() {
        order.push((CHART_SHEET.into(), chart_sheet_xml(charts.len())));
    }
    for sheet in sheets {
        order.push((sheet.name.clone(), sheet_xml(sheet)));
    }

    let mut out: Vec<(String, String)> = Vec::new();
    let mut overrides = vec![
        "<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>".to_string(),
        "<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>".to_string(),
    ];
    for i in 0..order.len() {
        overrides.push(format!(
            "<Override PartName=\"/xl/worksheets/sheet{}.xml\" \
             ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>",
            i + 1
        ));
    }
    for i in 0..charts.len() {
        overrides.push(format!(
            "<Override PartName=\"/xl/charts/chart{}.xml\" \
             ContentType=\"application/vnd.openxmlformats-officedocument.drawingml.chart+xml\"/>",
            i + 1
        ));
    }
    if !charts.is_empty() {
        overrides.push(
            "<Override PartName=\"/xl/drawings/drawing1.xml\" \
             ContentType=\"application/vnd.openxmlformats-officedocument.drawing+xml\"/>"
                .into(),
        );
    }
    out.push((
        "[Content_Types].xml".into(),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>{}</Types>",
            overrides.concat()
        ),
    ));
    out.push((
        "_rels/.rels".into(),
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"rId1\" \
         Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" \
         Target=\"xl/workbook.xml\"/></Relationships>"
            .into(),
    ));
    let tabs: String = order
        .iter()
        .enumerate()
        .map(|(i, (name, _))| {
            format!(
                "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
                escape(name),
                i + 1,
                i + 1
            )
        })
        .collect();
    out.push((
        "xl/workbook.xml".into(),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
             <sheets>{tabs}</sheets></workbook>"
        ),
    ));
    let mut rels: Vec<String> = (0..order.len())
        .map(|i| {
            format!(
                "<Relationship Id=\"rId{}\" \
                 Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" \
                 Target=\"worksheets/sheet{}.xml\"/>",
                i + 1,
                i + 1
            )
        })
        .collect();
    rels.push(format!(
        "<Relationship Id=\"rId{}\" \
         Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" \
         Target=\"styles.xml\"/>",
        order.len() + 1
    ));
    out.push((
        "xl/_rels/workbook.xml.rels".into(),
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             {}</Relationships>",
            rels.concat()
        ),
    ));
    out.push(("xl/styles.xml".into(), STYLES.into()));
    for (i, (_, body)) in order.iter().enumerate() {
        out.push((format!("xl/worksheets/sheet{}.xml", i + 1), body.clone()));
    }
    if !charts.is_empty() {
        out.push((
            "xl/worksheets/_rels/sheet1.xml.rels".into(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" \
             Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing\" \
             Target=\"../drawings/drawing1.xml\"/></Relationships>"
                .into(),
        ));
        out.push(("xl/drawings/drawing1.xml".into(), drawing_xml(charts.len())));
        let chart_rels: String = (0..charts.len())
            .map(|i| {
                format!(
                    "<Relationship Id=\"rId{}\" \
                     Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart\" \
                     Target=\"../charts/chart{}.xml\"/>",
                    i + 1,
                    i + 1
                )
            })
            .collect();
        out.push((
            "xl/drawings/_rels/drawing1.xml.rels".into(),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
                 <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
                 {chart_rels}</Relationships>"
            ),
        ));
        for (i, chart) in charts.iter().enumerate() {
            let sheet = sheets
                .iter()
                .find(|one| one.name == chart.source)
                .expect("表があります");
            out.push((
                format!("xl/charts/chart{}.xml", i + 1),
                chart_xml(chart, sheet),
            ));
        }
    }
    out
}

/// `.xlsx` を1つ書く。**グラフは先頭のシート**に置きます
/// (開いたときに**絵から入れる**ため)。
pub fn write(path: &Path, sheets: &[Sheet], charts: &[Chart]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(path)?;
    let mut zip = zip::ZipWriter::new(file);
    let how = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, body) in parts(sheets, charts) {
        zip.start_file(name, how)?;
        zip.write_all(body.as_bytes())?;
    }
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn 表() -> Sheet {
        Sheet {
            name: "集計".into(),
            columns: vec!["日付".into(), "合計(枚)".into()],
            rows: vec![
                vec![Value::Text("2026-11-17".into()), Value::Int(40)],
                vec![Value::Text("2026-11-18".into()), Value::Float(2.5)],
            ],
            widths: vec![(0, 14)],
            notes: vec!["板集計  期間 2026-11-17 〜 2026-11-18".into()],
        }
    }

    #[test]
    fn 列の名前と参照の書き方() {
        assert_eq!(column_letter(0), "A");
        assert_eq!(column_letter(25), "Z");
        assert_eq!(column_letter(26), "AA");
        assert_eq!(sheet_ref("集計", 4, 2, 32), "'集計'!$E$2:$E$32");
        // 引用符の入ったシート名も壊れません
        assert_eq!(sheet_ref("a'b", 0, 1, 1), "'a''b'!$A$1:$A$1");
    }

    #[test]
    fn 覚え書きのぶん見出しが下がる() {
        let sheet = 表();
        assert_eq!(sheet.header_row(), 3, "覚え書き1行 + 空行");
        assert_eq!(sheet.first_data_row(), 4);
        assert_eq!(sheet.last_data_row(), 5);
    }

    #[test]
    fn 数は数のセルに字は文字のセルに() {
        let xml = sheet_xml(&表());
        assert!(xml.contains("<c r=\"B4\"><v>40</v></c>"), "{xml}");
        assert!(xml.contains("<c r=\"B5\"><v>2.5</v></c>"), "{xml}");
        assert!(xml.contains("t=\"inlineStr\""), "字は inlineStr で入れます");
        assert!(xml.contains("state=\"frozen\""), "見出しの行で固定します");
    }

    #[test]
    fn 書いたxlsxは中身の分かるzip() {
        let dir = std::env::temp_dir().join(format!("xlcsv_xlsx_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("試し.xlsx");
        let sheet = 表();
        let chart = Chart {
            title: "日別の重量".into(),
            source: "集計".into(),
            labels: 0,
            series: vec![Series::new("合計", 1, "bar")],
            y_title: "t".into(),
            ..Chart::default()
        };
        write(&path, std::slice::from_ref(&sheet), &[chart]).unwrap();
        assert!(path.is_file());

        let names: Vec<String> = parts(&[sheet], &[])
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert!(names.contains(&"[Content_Types].xml".to_string()));
        assert!(names.contains(&"xl/worksheets/sheet1.xml".to_string()));
    }

    #[test]
    fn グラフは表のセルを指す() {
        let sheet = 表();
        let chart = Chart {
            title: "日別の重量".into(),
            source: "集計".into(),
            labels: 0,
            series: vec![Series::new("合計", 1, "bar")],
            y_title: "t".into(),
            ..Chart::default()
        };
        let xml = chart_xml(&chart, &sheet);
        assert!(xml.contains("'集計'!$B$4:$B$5"), "値はセルの参照: {xml}");
        assert!(xml.contains("c:barChart"));
        assert!(
            xml.contains("a:srgbClr val=\"1F6FEB\""),
            "色は自分で指します"
        );
    }

    #[test]
    fn 第2軸は右の目盛りになる() {
        let sheet = 表();
        let mut right = Series::new("累積", 1, "line");
        right.axis = "secondary".into();
        let chart = Chart {
            title: "直枚数・累積枚数推移".into(),
            source: "集計".into(),
            labels: 0,
            series: vec![Series::new("枚数", 1, "bar"), right],
            ..Chart::default()
        };
        let xml = chart_xml(&chart, &sheet);
        assert!(xml.contains("c:axPos val=\"r\""), "右の目盛り");
        assert!(xml.contains("c:crosses val=\"max\""));
        assert!(xml.contains(&format!("c:axId val=\"{AX_VAL2}\"")));
    }
}
