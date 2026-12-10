use std::io::{Cursor, Write};
use zip::result::ZipResult;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub const CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

const MAX_TEXT: usize = 32_767;
const MAX_NAME: usize = 31;
const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

const CONTENT_TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#;

const RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;

const BOOK_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;

const STYLES: &str = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font><font><b/><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="6"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="3" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/><xf numFmtId="3" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1" applyNumberFormat="1"/><xf numFmtId="4" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="4" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1" applyNumberFormat="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    Text(String),
    Number(i64),
    Hundredths(i64),
}

impl From<&str> for Cell {
    fn from(value: &str) -> Cell {
        Cell::Text(value.to_string())
    }
}

impl From<i64> for Cell {
    fn from(value: i64) -> Cell {
        Cell::Number(value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub title: String,
    pub width: u32,
}

impl Column {
    pub fn new(title: &str, width: u32) -> Column {
        Column {
            title: title.to_string(),
            width,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    pub total: Option<Vec<Cell>>,
}

impl Sheet {
    pub fn bytes(&self) -> std::io::Result<Vec<u8>> {
        Ok(self.pack()?)
    }

    fn pack(&self) -> ZipResult<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let parts = [
            ("[Content_Types].xml", CONTENT_TYPES.to_string()),
            ("_rels/.rels", RELS.to_string()),
            ("xl/workbook.xml", book(&self.name)),
            ("xl/_rels/workbook.xml.rels", BOOK_RELS.to_string()),
            ("xl/styles.xml", STYLES.to_string()),
            ("xl/worksheets/sheet1.xml", self.sheet()),
        ];
        for (name, body) in parts {
            zip.start_file(name, options)?;
            zip.write_all(HEAD.as_bytes())?;
            zip.write_all(body.as_bytes())?;
        }
        Ok(zip.finish()?.into_inner())
    }

    fn sheet(&self) -> String {
        let mut out = String::from(
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight="15"/><cols>"#,
        );
        for (i, column) in self.columns.iter().enumerate() {
            out.push_str(&format!(
                r#"<col min="{n}" max="{n}" width="{width}" customWidth="1"/>"#,
                n = i + 1,
                width = column.width
            ));
        }
        out.push_str("</cols><sheetData>");
        let head: Vec<Cell> = self
            .columns
            .iter()
            .map(|c| Cell::Text(c.title.clone()))
            .collect();
        let lines = std::iter::once((&head, true))
            .chain(self.rows.iter().map(|r| (r, false)))
            .chain(self.total.iter().map(|r| (r, true)));
        for (i, (cells, bold)) in lines.enumerate() {
            line(&mut out, i + 1, cells, bold);
        }
        out.push_str("</sheetData></worksheet>");
        out
    }
}

fn line(out: &mut String, number: usize, cells: &[Cell], bold: bool) {
    out.push_str(&format!(r#"<row r="{number}">"#));
    for (i, cell) in cells.iter().enumerate() {
        let at = format!("{}{number}", letters(i));
        match cell {
            Cell::Number(value) => {
                let style = if bold { 3 } else { 1 };
                out.push_str(&format!(r#"<c r="{at}" s="{style}"><v>{value}</v></c>"#));
            }
            Cell::Hundredths(value) => {
                let style = if bold { 5 } else { 4 };
                let sign = if *value < 0 { "-" } else { "" };
                let (whole, rest) = (value.unsigned_abs() / 100, value.unsigned_abs() % 100);
                out.push_str(&format!(
                    r#"<c r="{at}" s="{style}"><v>{sign}{whole}.{rest:02}</v></c>"#
                ));
            }
            Cell::Text(text) => {
                let style = if bold { 2 } else { 0 };
                out.push_str(&format!(
                    r#"<c r="{at}" s="{style}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
                    escape(text, MAX_TEXT)
                ));
            }
        }
    }
    out.push_str("</row>");
}

fn letters(index: usize) -> String {
    let mut out = Vec::new();
    let mut n = index + 1;
    while n > 0 {
        out.push(char::from(b'A' + u8::try_from((n - 1) % 26).unwrap_or(0)));
        n = (n - 1) / 26;
    }
    out.into_iter().rev().collect()
}

fn book(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if r"[]:*?/\".contains(c) { ' ' } else { c })
        .collect();
    let clean = clean.trim_matches(['\'', ' ']);
    let name = if clean.is_empty() { "Лист" } else { clean };
    format!(
        r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="{}" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        escape(name, MAX_NAME)
    )
}

fn escape(text: &str, limit: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut units = 0;
    for c in text.chars() {
        units += c.len_utf16();
        if units > limit {
            break;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' => out.push(c),
            c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn part(bytes: &[u8], name: &str) -> String {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut out = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
        out
    }

    fn sheet() -> Sheet {
        Sheet {
            name: "Отчёт [1/2]".into(),
            columns: vec![Column::new("Метка", 20), Column::new("Пришли", 10)],
            rows: vec![
                vec!["=HYPERLINK(\"https://example.test\")".into(), 12.into()],
                vec!["a<b> & \u{1}«в»".into(), 0.into()],
            ],
            total: Some(vec!["Итого".into(), 12.into()]),
        }
    }

    #[test]
    fn числа_остаются_числами_а_формула_из_метки_текстом() {
        let body = part(&sheet().bytes().unwrap(), "xl/worksheets/sheet1.xml");
        assert!(!body.contains("<f>"), "{body}");
        assert!(body.contains(
            r#"<c r="A2" s="0" t="inlineStr"><is><t xml:space="preserve">=HYPERLINK(&quot;https://example.test&quot;)</t></is></c><c r="B2" s="1"><v>12</v></c>"#
        ));
        assert!(body.contains("a&lt;b&gt; &amp; «в»"));
        assert!(body.contains(r#"<c r="B4" s="3"><v>12</v></c></row></sheetData>"#));
    }

    #[test]
    fn книга_содержит_все_части_а_имя_листа_без_запрещённых_знаков() {
        let bytes = sheet().bytes().unwrap();
        let book = part(&bytes, "xl/workbook.xml");
        assert!(book.contains(r#"<sheet name="Отчёт  1 2" sheetId="1" r:id="rId1"/>"#));
        for name in [
            "[Content_Types].xml",
            "_rels/.rels",
            "xl/_rels/workbook.xml.rels",
            "xl/styles.xml",
        ] {
            assert!(part(&bytes, name).starts_with(HEAD), "{name}");
        }
    }

    #[test]
    fn буквы_столбцов_и_длинный_текст() {
        assert_eq!(letters(0), "A");
        assert_eq!(letters(25), "Z");
        assert_eq!(letters(26), "AA");
        assert_eq!(escape("абвг", 2), "аб");
    }
}
