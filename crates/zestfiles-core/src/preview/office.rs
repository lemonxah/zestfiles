mod sheet;

use super::markdown::{Block, Body, Document, Line, Look, MOST_BLOCKS, Marker, Run};
use crate::Control;
use crate::mime::entity;
use crate::search::office::{self, Format, Guard, Package, attribute, event, xml};
use quick_xml::events::{BytesStart, Event};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead};
use std::time::{Duration, Instant};

const TIME: Duration = Duration::from_secs(3);
const MOST_TEXT: usize = 256 * 1024;
const MOST_ROWS: usize = 100;
const MOST_COLUMNS: usize = 20;
const MOST_CELLS: usize = 2000;
const DEPTH: usize = 64;

pub(super) fn format(name: &str) -> Option<Format> {
    let (_, ending) = name.rsplit_once('.')?;
    Format::of(&ending.to_ascii_lowercase())
}

pub(super) fn read(file: File, format: Format, control: &Control) -> Option<Document> {
    let guard = Guard {
        control: control.clone(),
        until: Instant::now() + TIME,
    };
    let mut package = Package::open(file).ok()?;
    let mut page = Page::default();
    let result = match format {
        Format::Text => words(&mut package, &guard, &mut page),
        Format::Sheet => sheet::read(&mut package, &guard, &mut page),
        Format::Slides => slides(&mut package, &guard, &mut page),
        Format::Open | Format::OpenSlides => open(&mut package, &guard, &mut page),
    };
    match result {
        Ok(true) => {}
        Ok(false) => return None,
        Err(_) if page.blocks.is_empty() => return None,
        Err(_) => page.cut = true,
    }
    page.blocks.truncate(MOST_BLOCKS);
    Some(Document {
        blocks: page.blocks,
        cut: page.cut,
    })
}

fn words(package: &mut Package, guard: &Guard, page: &mut Page) -> io::Result<bool> {
    let headings = match package.read("word/styles.xml", guard)? {
        Some(source) => headings(source).unwrap_or_default(),
        None => HashMap::new(),
    };
    let Some(source) = package.read("word/document.xml", guard)? else {
        return Ok(false);
    };
    walk(source, Kind::Words(&headings), page).map(|()| true)
}

fn slides(package: &mut Package, guard: &Guard, page: &mut Page) -> io::Result<bool> {
    let mut files = office::slides(package, guard)?;
    if files.is_empty() {
        files = package.matching("ppt/slides/slide");
    }
    let mut known = false;
    for file in files {
        let Some(source) = package.read(&file, guard)? else {
            continue;
        };
        known = true;
        page.start_slide();
        walk(source, Kind::Slide, page)?;
        if page.is_full() {
            break;
        }
    }
    Ok(known)
}

fn open(package: &mut Package, guard: &Guard, page: &mut Page) -> io::Result<bool> {
    let Some(source) = package.read("content.xml", guard)? else {
        return Ok(false);
    };
    walk(source, Kind::Open, page).map(|()| true)
}

fn headings(source: impl BufRead) -> io::Result<HashMap<String, u8>> {
    let mut reader = xml(source);
    let mut buffer = Vec::new();
    let mut headings = HashMap::new();
    let mut style = String::new();
    loop {
        match event(&mut reader, &mut buffer)? {
            Event::Start(tag) => match tag.local_name().as_ref() {
                "style" => style = attribute(&tag, "w:styleId").unwrap_or_default(),
                "name" => {
                    let name = attribute(&tag, "w:val").unwrap_or_default().to_lowercase();
                    let level = match name.strip_prefix("heading ") {
                        Some(level) => level.parse().ok(),
                        None => (name == "title").then_some(1),
                    };
                    if let Some(level) = level {
                        headings.insert(std::mem::take(&mut style), level);
                    }
                }
                _ => {}
            },
            Event::Eof => return Ok(headings),
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
enum Kind<'a> {
    Words(&'a HashMap<String, u8>),
    Slide,
    Open,
}

#[derive(Default)]
struct Paragraph {
    line: Line,
    heading: Option<u8>,
    marker: Option<Marker>,
    depth: usize,
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<Line>>,
    cell: Option<Line>,
    repeated: usize,
    repeated_rows: usize,
    inner: usize,
}

#[derive(Default)]
struct Page {
    blocks: Vec<Block>,
    cut: bool,
    written: usize,
    slides: usize,
    paragraphs: Vec<Paragraph>,
    table: Option<Table>,
    look: Look,
    texts: usize,
    runs: usize,
    lists: usize,
    item: bool,
    title: bool,
    placeholder: bool,
    sheets: bool,
    styles: HashMap<String, Look>,
    titles: HashSet<String>,
    style: String,
    spans: Vec<Look>,
}

fn is_on(tag: &BytesStart, name: &str) -> bool {
    attribute(tag, name).is_none_or(|value| !matches!(value.as_str(), "0" | "false" | "none"))
}

fn number(tag: &BytesStart, name: &str) -> usize {
    attribute(tag, name)
        .and_then(|value| value.parse().ok())
        .unwrap_or(1)
}

fn is_empty(line: &Line) -> bool {
    line.iter().all(|run| run.text.trim().is_empty())
}

fn note(text: String) -> Line {
    vec![Run {
        text,
        look: Look {
            picture: true,
            ..Look::default()
        },
    }]
}

fn append(line: &mut Line, text: &str, look: Look) {
    match line.last_mut() {
        Some(last) if last.look == look => last.text.push_str(text),
        _ => line.push(Run {
            text: text.to_string(),
            look,
        }),
    }
}

impl Page {
    fn is_full(&self) -> bool {
        self.blocks.len() >= MOST_BLOCKS || self.written >= MOST_TEXT
    }

    fn block(&mut self, body: Body, marker: Option<Marker>, depth: usize) {
        self.blocks.push(Block {
            depth,
            quotes: 0,
            marker,
            body,
        });
    }

    fn start_slide(&mut self) {
        self.slides += 1;
        if self.slides > 1 {
            self.block(Body::Rule, None, 0);
        }
        let title = note(format!("Slide {}", self.slides));
        self.block(Body::Paragraph(title), None, 0);
    }

    fn write(&mut self, text: &str) {
        let look = self.spans.last().copied().unwrap_or(self.look);
        if let Some(paragraph) = self.paragraphs.last_mut() {
            self.written += text.len();
            append(&mut paragraph.line, text, look);
        }
    }

    fn end_paragraph(&mut self) {
        let Some(paragraph) = self.paragraphs.pop() else {
            return;
        };
        if is_empty(&paragraph.line) {
            return;
        }
        if let Some(cell) = self.table.as_mut().and_then(|table| table.cell.as_mut()) {
            if !cell.is_empty() {
                append(cell, "\n", Look::default());
            }
            cell.extend(paragraph.line);
            return;
        }
        match paragraph.heading {
            Some(level) => self.block(Body::Heading(level.clamp(1, 6), paragraph.line), None, 0),
            None => self.block(
                Body::Paragraph(paragraph.line),
                paragraph.marker,
                paragraph.depth.min(DEPTH),
            ),
        }
    }

    fn start_table(&mut self) {
        match &mut self.table {
            Some(table) => table.inner += 1,
            None => self.table = Some(Table::default()),
        }
    }

    fn outer(&mut self) -> Option<&mut Table> {
        self.table.as_mut().filter(|table| table.inner == 0)
    }

    fn end_table(&mut self) {
        match self.table.take() {
            Some(mut table) if table.inner > 0 => {
                table.inner -= 1;
                self.table = Some(table);
            }
            Some(table) => self.finish_table(table.rows),
            None => {}
        }
    }

    fn finish_table(&mut self, mut rows: Vec<Vec<Line>>) {
        while rows.last().is_some_and(|row| row.iter().all(is_empty)) {
            rows.pop();
        }
        let columns = rows
            .iter()
            .filter_map(|row| row.iter().rposition(|cell| !is_empty(cell)))
            .max()
            .map_or(0, |last| last + 1);
        if columns == 0 {
            return;
        }
        let shown = columns.min(MOST_COLUMNS);
        let most = MOST_ROWS.min(MOST_CELLS / shown);
        self.cut |= columns > shown || rows.len() > most;
        rows.truncate(most);
        for row in &mut rows {
            row.resize(shown, Line::new());
        }
        self.block(Body::Table(rows), None, 0);
    }
}

fn walk(source: impl BufRead, kind: Kind, page: &mut Page) -> io::Result<()> {
    let mut reader = xml(source);
    let mut buffer = Vec::new();
    let mut skipped = 0_usize;
    loop {
        if page.is_full() {
            page.cut = true;
            return Ok(());
        }
        match event(&mut reader, &mut buffer)? {
            Event::Start(tag) => {
                if skipped > 0 || is_left_out(&tag, kind) {
                    skipped += 1;
                    continue;
                }
                match kind {
                    Kind::Words(headings) => page.start_word(&tag, headings),
                    Kind::Slide => page.start_shape(&tag),
                    Kind::Open => page.start_open(&tag),
                }
            }
            Event::End(_) if skipped > 0 => skipped -= 1,
            Event::End(tag) => {
                let name = tag.local_name();
                match kind {
                    Kind::Open => page.end_open(name.as_ref()),
                    _ => page.end_office(name.as_ref()),
                }
            }
            Event::Eof => return Ok(()),
            _ if skipped > 0 || page.texts == 0 && !matches!(kind, Kind::Open) => {}
            Event::Text(part) => {
                page.write(&part.xml10_content().replace(['\n', '\r', '\t'], " "));
            }
            Event::CData(part) => page.write(&part.xml10_content()),
            Event::GeneralRef(part) => page.write(&entity(&part)),
            _ => {}
        }
        if page.paragraphs.len() > DEPTH || page.spans.len() > DEPTH * 4 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
}

fn is_left_out(tag: &BytesStart, kind: Kind) -> bool {
    let name = tag.local_name();
    let name = name.as_ref();
    match kind {
        Kind::Words(_) => matches!(name, "Fallback" | "del" | "moveFrom"),
        Kind::Slide => matches!(name, "Fallback" | "fld"),
        Kind::Open => matches!(
            name,
            "tracked-changes" | "annotation" | "notes" | "binary-data" | "forms" | "note-citation"
        ),
    }
}

impl Page {
    fn start_common(&mut self, name: &str) {
        match name {
            "p" => self.paragraphs.push(Paragraph::default()),
            "r" => {
                self.runs += 1;
                self.look = Look::default();
            }
            "t" => self.texts += 1,
            "br" | "cr" if !self.paragraphs.is_empty() => self.write("\n"),
            "tbl" => self.start_table(),
            "tr" => {
                if let Some(table) = self.outer() {
                    table.rows.push(Vec::new());
                }
            }
            "tc" => {
                if let Some(table) = self.outer() {
                    table.cell = Some(Line::new());
                }
            }
            _ => {}
        }
    }

    fn start_word(&mut self, tag: &BytesStart, headings: &HashMap<String, u8>) {
        let name = tag.local_name();
        let name = name.as_ref();
        let in_run = self.runs > 0;
        match name {
            "pStyle" => {
                let style = attribute(tag, "w:val").unwrap_or_default();
                if let Some(paragraph) = self.paragraphs.last_mut() {
                    paragraph.heading = headings.get(&style).copied();
                }
            }
            "numPr" => {
                if let Some(paragraph) = self.paragraphs.last_mut() {
                    paragraph.marker = Some(Marker::Bullet);
                    paragraph.depth = 1;
                }
            }
            "ilvl" => {
                if let Some(paragraph) = self.paragraphs.last_mut() {
                    let level = attribute(tag, "w:val").and_then(|level| level.parse().ok());
                    paragraph.depth = 1 + level.unwrap_or(0_usize).min(DEPTH);
                }
            }
            "b" if in_run => self.look.strong = is_on(tag, "w:val"),
            "i" if in_run => self.look.emphasis = is_on(tag, "w:val"),
            "strike" if in_run => self.look.struck = is_on(tag, "w:val"),
            "tab" if in_run => self.write(" "),
            _ => self.start_common(name),
        }
    }

    fn start_shape(&mut self, tag: &BytesStart) {
        let name = tag.local_name();
        let name = name.as_ref();
        match name {
            "sp" => (self.title, self.placeholder) = (false, false),
            "ph" => {
                let kind = attribute(tag, "type");
                self.title = matches!(kind.as_deref(), Some("title" | "ctrTitle"));
                self.placeholder = matches!(kind.as_deref(), None | Some("body" | "obj"));
            }
            "p" => self.paragraphs.push(Paragraph {
                heading: self.title.then_some(1),
                marker: self.placeholder.then_some(Marker::Bullet),
                depth: usize::from(self.placeholder),
                ..Paragraph::default()
            }),
            "pPr" => {
                if let Some(paragraph) = self.paragraphs.last_mut().filter(|_| self.placeholder) {
                    let level = attribute(tag, "lvl").and_then(|level| level.parse().ok());
                    paragraph.depth = 1 + level.unwrap_or(0_usize).min(DEPTH);
                }
            }
            "buNone" => {
                if let Some(paragraph) = self.paragraphs.last_mut() {
                    paragraph.marker = None;
                }
            }
            "rPr" if self.runs > 0 => {
                let on = |name: &str| attribute(tag, name).is_some() && is_on(tag, name);
                self.look.strong = on("b");
                self.look.emphasis = on("i");
            }
            _ => self.start_common(name),
        }
    }

    fn end_office(&mut self, name: &str) {
        match name {
            "p" => self.end_paragraph(),
            "r" => self.runs = self.runs.saturating_sub(1),
            "t" => self.texts = self.texts.saturating_sub(1),
            "sp" => (self.title, self.placeholder) = (false, false),
            "tc" => {
                if let Some(table) = self.outer()
                    && let Some(cell) = table.cell.take()
                    && let Some(row) = table.rows.last_mut()
                {
                    row.push(cell);
                }
            }
            "tbl" => self.end_table(),
            _ => {}
        }
    }

    fn start_open(&mut self, tag: &BytesStart) {
        let name = tag.local_name();
        match name.as_ref() {
            "style" => {
                self.style = attribute(tag, "style:name").unwrap_or_default();
                if attribute(tag, "style:parent-style-name").as_deref() == Some("Title") {
                    self.titles.insert(self.style.clone());
                }
            }
            "spreadsheet" => self.sheets = true,
            "frame" => {
                self.title = attribute(tag, "presentation:class").as_deref() == Some("title");
            }
            "text-properties" if !self.style.is_empty() => {
                let look = Look {
                    strong: attribute(tag, "fo:font-weight").as_deref() == Some("bold"),
                    emphasis: attribute(tag, "fo:font-style").as_deref() == Some("italic"),
                    ..Look::default()
                };
                self.styles.insert(std::mem::take(&mut self.style), look);
            }
            "page" if self.paragraphs.is_empty() => self.start_slide(),
            "table" => {
                let title =
                    attribute(tag, "table:name").filter(|_| self.sheets && self.table.is_none());
                if let Some(title) = title {
                    self.block(Body::Paragraph(note(title)), None, 0);
                }
                self.start_table();
            }
            "table-row" => {
                let repeated = number(tag, "table:number-rows-repeated");
                if let Some(table) = self.outer() {
                    table.repeated_rows = repeated;
                    table.rows.push(Vec::new());
                }
            }
            "table-cell" | "covered-table-cell" => {
                let repeated = number(tag, "table:number-columns-repeated");
                if let Some(table) = self.outer() {
                    table.repeated = repeated;
                    table.cell = Some(Line::new());
                }
            }
            "list" => self.lists += 1,
            "list-item" => self.item = true,
            name @ ("p" | "h") => {
                let style = attribute(tag, "text:style-name").unwrap_or_default();
                let heading = if name == "h" {
                    Some(u8::try_from(number(tag, "text:outline-level")).unwrap_or(6))
                } else {
                    (self.title || style == "Title" || self.titles.contains(&style)).then_some(1)
                };
                let marker =
                    (self.lists > 0 && std::mem::take(&mut self.item)).then_some(Marker::Bullet);
                self.spans.clear();
                self.paragraphs.push(Paragraph {
                    line: Line::new(),
                    heading,
                    marker,
                    depth: self.lists,
                });
            }
            "span" => {
                let look = attribute(tag, "text:style-name")
                    .and_then(|style| self.styles.get(&style).copied());
                let outer = self.spans.last().copied().unwrap_or_default();
                self.spans.push(look.unwrap_or(outer));
            }
            "a" => {
                let outer = self.spans.last().copied().unwrap_or_default();
                self.spans.push(Look {
                    link: true,
                    ..outer
                });
            }
            "s" => self.write(&" ".repeat(number(tag, "text:c").min(100))),
            "tab" => self.write(" "),
            "line-break" => self.write("\n"),
            _ => {}
        }
    }

    fn end_open(&mut self, name: &str) {
        match name {
            "style" => self.style.clear(),
            "frame" => self.title = false,
            "p" | "h" => self.end_paragraph(),
            "span" | "a" => {
                self.spans.pop();
            }
            "list" => self.lists = self.lists.saturating_sub(1),
            "table-cell" | "covered-table-cell" => {
                if let Some(table) = self.outer()
                    && let Some(cell) = table.cell.take()
                    && let Some(row) = table.rows.last_mut()
                {
                    let room = (MOST_COLUMNS + 1).saturating_sub(row.len());
                    row.extend(std::iter::repeat_n(cell, table.repeated.min(room)));
                }
            }
            "table-row" => {
                if let Some(table) = self.outer()
                    && let Some(row) = table.rows.last().cloned()
                {
                    let room = (MOST_ROWS + 1).saturating_sub(table.rows.len());
                    let more = table.repeated_rows.saturating_sub(1).min(room);
                    table.rows.extend(std::iter::repeat_n(row, more));
                    if table.rows.len() > MOST_ROWS + 1 {
                        table.rows.truncate(MOST_ROWS + 1);
                    }
                }
            }
            "table" => self.end_table(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::office::tests::package;

    fn document(name: &str, parts: &[(&str, &str)]) -> Option<Document> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        std::fs::write(&path, package(parts)).unwrap();
        let file = File::open(&path).unwrap();
        read(file, format(name).unwrap(), &Control::new())
    }

    fn plain(line: &Line) -> String {
        line.iter().map(|run| run.text.as_str()).collect()
    }

    fn shown(name: &str, parts: &[(&str, &str)]) -> Vec<String> {
        let document = document(name, parts).unwrap();
        assert!(!document.cut);
        document
            .blocks
            .iter()
            .map(|block| {
                let text = match &block.body {
                    Body::Heading(level, line) => format!("{level}# {}", plain(line)),
                    Body::Paragraph(line) => plain(line),
                    Body::Code(code, _) => code.clone(),
                    Body::Table(rows) => rows
                        .iter()
                        .map(|row| row.iter().map(plain).collect::<Vec<_>>().join("|"))
                        .collect::<Vec<_>>()
                        .join("/"),
                    Body::Rule => "---".into(),
                };
                match block.marker {
                    Some(_) => format!("{}* {text}", " ".repeat(block.depth)),
                    None => text,
                }
            })
            .collect()
    }

    const STYLES: &str = r#"<w:styles xmlns:w="w"><w:style w:styleId="berschrift2"><w:name w:val="heading 2"/></w:style><w:style w:styleId="Titel"><w:name w:val="Title"/></w:style></w:styles>"#;

    #[test]
    fn text_documents_keep_headings_lists_and_tables() {
        let body = r#"<w:document xmlns:w="w"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Titel"/></w:pPr><w:r><w:t>Report</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="berschrift2"/></w:pPr><w:r><w:t>Part</w:t></w:r></w:p>
            <w:p><w:pPr><w:tabs><w:tab w:val="left"/></w:tabs><w:rPr><w:b/></w:rPr></w:pPr><w:r><w:t xml:space="preserve">a &amp; </w:t></w:r><w:r><w:rPr><w:b/><w:i w:val="0"/></w:rPr><w:t>b</w:t><w:br/><w:t>c</w:t></w:r><w:del><w:r><w:delText>x</w:delText></w:r></w:del></w:p>
            <w:p/>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>point</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>1</w:t></w:r></w:p><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr><w:tr><w:tc><w:tbl><w:tr><w:tc><w:p><w:r><w:t>in</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:tc><w:tc><w:p><w:r><w:t>3</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:body></w:document>"#;
        let parts = [("word/styles.xml", STYLES), ("word/document.xml", body)];
        assert_eq!(
            shown("a.docx", &parts),
            [
                "1# Report",
                "2# Part",
                "a & b\nc",
                "  * point",
                "1\n2|/in|3"
            ]
        );
        let read = document("a.docx", &parts).unwrap();
        let Body::Paragraph(line) = &read.blocks[2].body else {
            panic!("{read:?}");
        };
        assert!(!line[0].look.strong && line[1].look.strong && !line[1].look.emphasis);
    }

    #[test]
    fn slides_are_shown_in_their_order() {
        let slide = |title: &str, point: &str| {
            format!(
                r#"<p:sld xmlns:a="a" xmlns:p="p"><p:sp><p:nvPr><p:ph type="title"/></p:nvPr><p:txBody><a:p><a:r><a:rPr b="1"/><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:nvPr><p:ph idx="1"/></p:nvPr><p:txBody><a:p><a:pPr lvl="1"/><a:r><a:t>{point}</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:txBody><a:p><a:fld><a:t>7</a:t></a:fld><a:r><a:t>free</a:t></a:r></a:p></p:txBody></p:sp></p:sld>"#
            )
        };
        let (first, second) = (slide("One", "x"), slide("Two", "y"));
        let parts = [
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<R><Relationship Id="r1" Target="slides/slide2.xml"/><Relationship Id="r2" Target="/ppt/slides/slide1.xml"/></R>"#,
            ),
            (
                "ppt/presentation.xml",
                r#"<p xmlns:r="r"><sldId r:id="r1"/><sldId r:id="r2"/></p>"#,
            ),
            ("ppt/slides/slide1.xml", first.as_str()),
            ("ppt/slides/slide2.xml", second.as_str()),
        ];
        assert_eq!(
            shown("a.pptx", &parts),
            [
                "Slide 1", "1# Two", "  * y", "free", "---", "Slide 2", "1# One", "  * x", "free"
            ]
        );
    }

    #[test]
    fn open_documents_are_read() {
        let body = r#"<o:c xmlns:style="s" xmlns:fo="f" xmlns:text="t" xmlns:table="b" xmlns:office="o" xmlns:draw="d">
            <style:style style:name="T1"><style:text-properties fo:font-weight="bold"/></style:style>
            <style:style style:name="P1" style:parent-style-name="Title"/>
            <text:p text:style-name="P1">Report</text:p>
            <text:tracked-changes><text:p>gone</text:p></text:tracked-changes>
            <text:h text:outline-level="2">Part</text:h>
            <text:p>a<text:s text:c="2"/><text:span text:style-name="T1">b</text:span><text:line-break/><text:a>c</text:a> &lt;</text:p>
            <text:list><text:list-item><text:p>one</text:p><text:list><text:list-item><text:p>two</text:p></text:list-item></text:list></text:list-item></text:list>
            <table:table table:name="Costs"><table:table-row><table:table-cell table:number-columns-repeated="2"><text:p>x</text:p></table:table-cell><table:table-cell table:number-columns-repeated="16000"/></table:table-row><table:table-row table:number-rows-repeated="1048000"><table:table-cell/></table:table-row></table:table>
        </o:c>"#;
        let parts = [("content.xml", body)];
        assert_eq!(
            shown("a.odt", &parts),
            [
                "1# Report",
                "2# Part",
                "a  b\nc <",
                " * one",
                "  * two",
                "x|x"
            ]
        );
        let read = document("a.ods", &parts).unwrap();
        let Body::Paragraph(line) = &read.blocks[2].body else {
            panic!("{read:?}");
        };
        assert!(line.iter().any(|run| run.look.strong && run.text == "b"));
        assert!(line.iter().any(|run| run.look.link && run.text == "c"));
        let slides = r#"<x xmlns:draw="d" xmlns:text="t" xmlns:presentation="p"><draw:page><draw:frame presentation:class="title"><text:p>a</text:p></draw:frame><presentation:notes><text:p>n</text:p></presentation:notes></draw:page><draw:page><text:p>b</text:p></draw:page></x>"#;
        assert_eq!(
            shown("a.odp", &[("content.xml", slides)]),
            ["Slide 1", "1# a", "---", "Slide 2", "b"]
        );
        let sheet = r#"<x xmlns:office="o" xmlns:table="b" xmlns:text="t"><office:spreadsheet><table:table table:name="Costs"><table:table-row><table:table-cell><text:p>1</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></x>"#;
        assert_eq!(shown("a.ods", &[("content.xml", sheet)]), ["Costs", "1"]);
    }

    #[test]
    fn long_documents_are_cut() {
        let many = |count: usize| {
            let body = "<text:p>x</text:p>".repeat(count);
            format!(r#"<x xmlns:text="t">{body}</x>"#)
        };
        let long = many(MOST_BLOCKS + 5);
        let read = document("a.odt", &[("content.xml", &long)]).unwrap();
        assert_eq!((read.blocks.len(), read.cut), (MOST_BLOCKS, true));
        let deep = format!("<x>{}", "<p>".repeat(DEPTH + 5));
        assert!(document("a.odt", &[("content.xml", &deep)]).is_none());
        let broken = "<x><p>good</p><p>x</y>";
        let read = document("a.odt", &[("content.xml", broken)]).unwrap();
        assert_eq!((read.blocks.len(), read.cut), (1, true));
    }

    #[test]
    fn other_packages_have_no_preview() {
        assert!(format("a.zip").is_none() && format("docx").is_none());
        assert!(document("a.docx", &[("x", "y")]).is_none());
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.docx");
        std::fs::write(&path, "no package").unwrap();
        let file = File::open(&path).unwrap();
        assert!(read(file, Format::Text, &Control::new()).is_none());
    }
}
