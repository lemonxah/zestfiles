use super::{MOST_COLUMNS, MOST_ROWS, Page, note};
use crate::mime::entity;
use crate::preview::markdown::{Body, Line, Look, Run};
use crate::search::office::{Guard, Package, attribute, event, ordered, xml};
use chrono::{Duration, NaiveDate};
use quick_xml::events::Event;
use std::collections::HashSet;
use std::io::{self, BufRead};

const LONGEST_CELL: usize = 500;
const MOST_STRINGS: usize = 1 << 20;

pub(super) fn read(package: &mut Package, guard: &Guard, page: &mut Page) -> io::Result<bool> {
    let strings = match package.read("xl/sharedStrings.xml", guard)? {
        Some(source) => strings(source)?,
        None => Vec::new(),
    };
    let dates = match package.read("xl/styles.xml", guard)? {
        Some(source) => dates(source).unwrap_or_default(),
        None => HashSet::new(),
    };
    let mut sheets = ordered(package, "xl", "workbook.xml", "sheet", guard)?;
    if sheets.is_empty() {
        let files = package.matching("xl/worksheets/sheet");
        sheets.extend(files.into_iter().map(|file| crate::search::office::Part {
            title: String::new(),
            file,
        }));
    }
    let mut known = false;
    for sheet in sheets {
        let Some(source) = package.read(&sheet.file, guard)? else {
            continue;
        };
        known = true;
        if !sheet.title.is_empty() {
            page.block(Body::Paragraph(note(sheet.title)), None, 0);
        }
        rows(source, &strings, &dates, page)?;
        if page.is_full() {
            page.cut = true;
            break;
        }
    }
    Ok(known)
}

fn strings(source: impl BufRead) -> io::Result<Vec<String>> {
    let mut reader = xml(source);
    let mut buffer = Vec::new();
    let mut strings = Vec::new();
    let mut text = String::new();
    let mut inside = false;
    let mut phonetic = false;
    loop {
        match event(&mut reader, &mut buffer)? {
            Event::Start(tag) => match tag.local_name().as_ref() {
                "si" => text.clear(),
                "rPh" => phonetic = true,
                "t" => inside = !phonetic,
                _ => {}
            },
            Event::End(tag) => match tag.local_name().as_ref() {
                "si" => {
                    if strings.len() >= MOST_STRINGS {
                        return Ok(strings);
                    }
                    strings.push(shortened(&text));
                }
                "rPh" => phonetic = false,
                "t" => inside = false,
                _ => {}
            },
            Event::Text(part) if inside => text.push_str(&part.xml10_content()),
            Event::CData(part) if inside => text.push_str(&part.xml10_content()),
            Event::GeneralRef(part) if inside => text.push_str(&entity(&part)),
            Event::Eof => return Ok(strings),
            _ => {}
        }
    }
}

fn shortened(text: &str) -> String {
    match text.char_indices().nth(LONGEST_CELL) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

fn is_date(code: &str) -> bool {
    let mut quoted = false;
    let mut letters = code.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => quoted = !quoted,
            '\\' | '_' | '*' => {
                letters.next();
            }
            '[' => {
                let inner: String = letters
                    .by_ref()
                    .take_while(|letter| *letter != ']')
                    .collect();
                if matches!(
                    inner.to_lowercase().as_str(),
                    "h" | "hh" | "m" | "mm" | "s" | "ss"
                ) {
                    return false;
                }
            }
            'y' | 'Y' | 'd' | 'D' | 'h' | 'H' if !quoted => return true,
            _ => {}
        }
    }
    false
}

fn dates(source: impl BufRead) -> io::Result<HashSet<usize>> {
    let mut reader = xml(source);
    let mut buffer = Vec::new();
    let mut own = HashSet::new();
    let mut dates = HashSet::new();
    let mut inside = false;
    let mut count = 0;
    loop {
        match event(&mut reader, &mut buffer)? {
            Event::Start(tag) => match tag.local_name().as_ref() {
                "numFmt" => {
                    if attribute(&tag, "formatCode").is_some_and(|code| is_date(&code)) {
                        own.extend(attribute(&tag, "numFmtId"));
                    }
                }
                "cellXfs" => inside = true,
                "xf" if inside => {
                    let format = attribute(&tag, "numFmtId").unwrap_or_default();
                    let known = matches!(format.parse(), Ok(14..=22_u32));
                    if known || own.contains(&format) {
                        dates.insert(count);
                    }
                    count += 1;
                }
                _ => {}
            },
            Event::End(tag) if tag.local_name().as_ref() == "cellXfs" => return Ok(dates),
            Event::Eof => return Ok(dates),
            _ => {}
        }
    }
}

fn date(value: f64) -> Option<String> {
    if !(0.0..2_958_466.0).contains(&value) {
        return None;
    }
    let seconds = (value * 86_400.0).round() as i64;
    let start = NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let time = start.checked_add_signed(Duration::seconds(seconds))?;
    let shown = match (value < 1.0, seconds % 86_400) {
        (true, _) => "%H:%M",
        (_, 0) => "%Y-%m-%d",
        _ => "%Y-%m-%d %H:%M",
    };
    Some(time.format(shown).to_string())
}

fn numeric(text: &str, is_date: bool) -> String {
    let Ok(value) = text.trim().parse::<f64>() else {
        return text.to_string();
    };
    if let Some(date) = is_date.then(|| date(value)).flatten() {
        return date;
    }
    match format!("{value:.14e}").parse::<f64>() {
        Ok(value) if value.abs() < 1e15 && (value == 0.0 || value.abs() >= 1e-6) => {
            format!("{value}")
        }
        _ => text.to_string(),
    }
}

fn column(reference: &str) -> Option<usize> {
    let mut column = 0_usize;
    for letter in reference.bytes().take_while(u8::is_ascii_alphabetic) {
        let digit = usize::from(letter.to_ascii_uppercase() - b'A') + 1;
        column = column.checked_mul(26)?.checked_add(digit)?;
    }
    column.checked_sub(1)
}

fn row(reference: &str) -> Option<usize> {
    reference.parse::<usize>().ok()?.checked_sub(1)
}

#[derive(Default)]
struct Cell {
    column: usize,
    kind: String,
    style: usize,
    text: String,
}

impl Cell {
    fn shown(&self, strings: &[String], dates: &HashSet<usize>) -> String {
        match self.kind.as_str() {
            "s" => self
                .text
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|at| strings.get(at).cloned())
                .unwrap_or_default(),
            "b" => if self.text.trim() == "0" {
                "FALSE"
            } else {
                "TRUE"
            }
            .into(),
            "str" | "inlineStr" | "e" | "d" => shortened(&self.text),
            _ => numeric(&self.text, dates.contains(&self.style)),
        }
    }
}

fn rows(
    source: impl BufRead,
    strings: &[String],
    dates: &HashSet<usize>,
    page: &mut Page,
) -> io::Result<()> {
    let mut reader = xml(source);
    let mut buffer = Vec::new();
    let mut rows: Vec<Vec<Line>> = Vec::new();
    let mut at = 0;
    let mut cell: Option<Cell> = None;
    let mut next = 0;
    let mut inside = false;
    loop {
        match event(&mut reader, &mut buffer)? {
            Event::Start(tag) => match tag.local_name().as_ref() {
                "row" => {
                    at = attribute(&tag, "r")
                        .and_then(|reference| row(&reference))
                        .unwrap_or(rows.len());
                    if at > MOST_ROWS {
                        page.cut = true;
                        break;
                    }
                    next = 0;
                }
                "c" => {
                    let column = attribute(&tag, "r")
                        .and_then(|reference| column(&reference))
                        .unwrap_or(next);
                    next = column.saturating_add(1);
                    cell = Some(Cell {
                        column,
                        kind: attribute(&tag, "t").unwrap_or_default(),
                        style: attribute(&tag, "s")
                            .and_then(|style| style.parse().ok())
                            .unwrap_or(0),
                        text: String::new(),
                    });
                }
                "v" | "t" => inside = true,
                _ => {}
            },
            Event::End(tag) => match tag.local_name().as_ref() {
                "v" | "t" => inside = false,
                "c" => {
                    let Some(cell) = cell.take() else {
                        continue;
                    };
                    let text = cell.shown(strings, dates);
                    if text.is_empty() {
                        continue;
                    }
                    let place = cell.column.min(MOST_COLUMNS);
                    if rows.len() <= at {
                        rows.resize(at + 1, Vec::new());
                    }
                    if rows[at].len() <= place {
                        rows[at].resize(place + 1, Line::new());
                    }
                    page.written += text.len();
                    rows[at][place] = vec![Run {
                        text,
                        look: Look::default(),
                    }];
                }
                "sheetData" => break,
                _ => {}
            },
            Event::Eof => break,
            part => {
                let Some(cell) = cell.as_mut().filter(|_| inside) else {
                    continue;
                };
                match part {
                    Event::Text(part) => cell.text.push_str(&part.xml10_content()),
                    Event::CData(part) => cell.text.push_str(&part.xml10_content()),
                    Event::GeneralRef(part) => cell.text.push_str(&entity(&part)),
                    _ => {}
                }
            }
        }
    }
    page.finish_table(rows);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(rows: &str) -> String {
        format!(r#"<worksheet><sheetData>{rows}</sheetData></worksheet>"#)
    }

    fn shown(parts: &[(&str, &str)]) -> (Vec<Vec<String>>, bool) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.xlsx");
        let bytes = crate::search::office::tests::package(parts);
        std::fs::write(&path, bytes).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let format = super::super::format("a.xlsx").unwrap();
        let document = super::super::read(file, format, &crate::Control::new()).unwrap();
        let mut rows = Vec::new();
        for block in &document.blocks {
            let text = |line: &Line| line.iter().map(|run| run.text.clone()).collect::<String>();
            match &block.body {
                Body::Table(table) => {
                    rows.extend(table.iter().map(|row| row.iter().map(text).collect()));
                }
                Body::Paragraph(line) => rows.push(vec![text(line)]),
                _ => {}
            }
        }
        (rows, document.cut)
    }

    #[test]
    fn cells_are_shown_at_their_place() {
        let body = sheet(
            r#"<row r="1"><c r="A1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is><t>in</t></is></c></row>
               <row r="3"><c r="A3" s="1"><v>46085</v></c><c r="B3" s="2"><v>46085.75</v></c><c r="C3"><f>A1</f><v>0.30000000000000004</v></c></row>
               <row r="4"><c t="b"><v>1</v></c><c t="str"><v>x &amp; y</v></c><c t="e"><v>#REF!</v></c></row>"#,
        );
        let parts = [
            (
                "xl/sharedStrings.xml",
                "<sst><si><t>a</t></si><si><r><t>b </t></r><r><t>c</t></r><rPh><t>no</t></rPh></si></sst>",
            ),
            (
                "xl/styles.xml",
                r#"<s><numFmts><numFmt numFmtId="170" formatCode="dd/mm/yy\ hh:mm"/></numFmts><cellStyleXfs><xf numFmtId="14"/></cellStyleXfs><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="170"/></cellXfs></s>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<R><Relationship Id="r1" Target="worksheets/sheet7.xml"/></R>"#,
            ),
            (
                "xl/workbook.xml",
                r#"<w xmlns:r="r"><sheets><sheet name="Costs" r:id="r1"/></sheets></w>"#,
            ),
            ("xl/worksheets/sheet7.xml", body.as_str()),
        ];
        let (rows, cut) = shown(&parts);
        assert!(!cut);
        assert_eq!(
            rows,
            [
                vec!["Costs"],
                vec!["b c", "", "in"],
                vec!["", "", ""],
                vec!["2026-03-04", "2026-03-04 18:00", "0.3"],
                vec!["TRUE", "x & y", "#REF!"],
            ]
        );
    }

    #[test]
    fn large_sheets_are_cut() {
        let many: String = (1..=500)
            .map(|row| format!(r#"<row r="{row}"><c r="A{row}"><v>{row}</v></c></row>"#))
            .collect();
        let body = sheet(&many);
        let (rows, cut) = shown(&[("xl/worksheets/sheet1.xml", &body)]);
        assert!(cut);
        assert_eq!(rows.len(), MOST_ROWS);
        let far = sheet(
            r#"<row r="1"><c r="A1"><v>1</v></c><c r="XFD1"><v>2</v></c></row><row r="1048576"><c r="A1048576"><v>3</v></c></row>"#,
        );
        let (rows, cut) = shown(&[("xl/worksheets/sheet1.xml", &far)]);
        assert!(cut);
        assert_eq!((rows.len(), rows[0].len()), (1, MOST_COLUMNS));
    }

    #[test]
    fn numbers_and_dates_are_written_like_in_the_program() {
        assert_eq!(numeric("1234.5", false), "1234.5");
        assert_eq!(numeric("1E+3", false), "1000");
        assert_eq!(numeric("1E+300", false), "1E+300");
        assert_eq!(numeric("0.5", true), "12:00");
        assert_eq!(numeric("-1", true), "-1");
        assert_eq!(numeric("abc", true), "abc");
        for (code, wanted) in [
            ("yyyy-mm-dd", true),
            ("[$-409]d/m/yy", true),
            ("0.00\" days\"", false),
            ("[h]:mm", false),
            ("#,##0.00", false),
            ("[Red]0", false),
        ] {
            assert_eq!(is_date(code), wanted, "{code}");
        }
        assert_eq!(column("AA10"), Some(26));
        assert_eq!(column("10"), None);
        assert_eq!(column(&"Z".repeat(40)), None);
    }
}
