use crate::Control;
use crate::mime::entity;
use flate2::read::DeflateDecoder;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::time::Instant;

const END: &[u8] = b"PK\x05\x06";
const HEADER: &[u8] = b"PK\x01\x02";
const LOCAL: &[u8] = b"PK\x03\x04";
const TAIL: u64 = 65_557;
const DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;
const TEXT_BYTES: u64 = 64 * 1024 * 1024;
const DEPTH: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Text,
    Sheet,
    Slides,
    Open,
    OpenSlides,
}

impl Format {
    pub(crate) fn of(extension: &str) -> Option<Self> {
        Some(match extension {
            "docx" | "docm" | "dotx" | "dotm" => Self::Text,
            "xlsx" | "xlsm" | "xltx" | "xltm" => Self::Sheet,
            "pptx" | "pptm" | "potx" | "potm" | "ppsx" | "ppsm" => Self::Slides,
            "odt" | "ott" | "ods" | "ots" | "odg" | "otg" => Self::Open,
            "odp" | "otp" => Self::OpenSlides,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Anywhere,
    Slide(usize),
    Notes,
}

impl Place {
    pub(super) fn label(self) -> String {
        match self {
            Self::Anywhere => String::new(),
            Self::Slide(number) => format!("Slide {number}: "),
            Self::Notes => "Notes: ".into(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Guard {
    pub(crate) control: Control,
    pub(crate) until: Instant,
}

impl Guard {
    fn check(&self) -> io::Result<()> {
        if self.control.is_cancelled() || Instant::now() >= self.until {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

struct Guarded<'a, R> {
    inner: R,
    guard: &'a Guard,
    left: &'a mut u64,
}

impl<R: Read> Read for Guarded<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.guard.check()?;
        let count = self.inner.read(buffer)?;
        *self.left = self
            .left
            .checked_sub(count as u64)
            .ok_or(io::ErrorKind::FileTooLarge)?;
        Ok(count)
    }
}

fn broken() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn u16_at(bytes: &[u8], offset: usize) -> io::Result<u16> {
    bytes
        .get(offset..offset + 2)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(broken)
}

fn u32_at(bytes: &[u8], offset: usize) -> io::Result<u32> {
    bytes
        .get(offset..offset + 4)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(broken)
}

struct Member {
    name: String,
    method: u16,
    encrypted: bool,
    packed: u64,
    offset: u64,
}

pub(crate) struct Package {
    file: File,
    members: Vec<Member>,
    left: u64,
}

fn read_at(file: &mut File, offset: u64, length: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(offset))?;
    file.take(length).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != length {
        return Err(broken());
    }
    Ok(bytes)
}

impl Package {
    pub(crate) fn open(mut file: File) -> io::Result<Self> {
        let length = file.metadata()?.len();
        let tail_length = length.min(TAIL);
        let tail = read_at(&mut file, length - tail_length, tail_length)?;
        let end = (0..=tail.len().checked_sub(22).ok_or_else(broken)?)
            .rev()
            .find(|offset| tail[*offset..].starts_with(END))
            .ok_or_else(broken)?;
        let size = u64::from(u32_at(&tail, end + 12)?);
        let offset = u64::from(u32_at(&tail, end + 16)?);
        if size > DIRECTORY_BYTES || offset + size > length {
            return Err(broken());
        }
        let directory = read_at(&mut file, offset, size)?;
        let mut members = Vec::new();
        let mut rest = directory.as_slice();
        while rest.starts_with(HEADER) {
            let name = usize::from(u16_at(rest, 28)?);
            let extra = usize::from(u16_at(rest, 30)?);
            let comment = usize::from(u16_at(rest, 32)?);
            members.push(Member {
                name: String::from_utf8_lossy(rest.get(46..46 + name).ok_or_else(broken)?)
                    .replace('\\', "/"),
                method: u16_at(rest, 10)?,
                encrypted: u16_at(rest, 8)? & 1 != 0,
                packed: u64::from(u32_at(rest, 20)?),
                offset: u64::from(u32_at(rest, 42)?),
            });
            rest = rest.get(46 + name + extra + comment..).ok_or_else(broken)?;
        }
        Ok(Self {
            file,
            members,
            left: TEXT_BYTES,
        })
    }

    pub(crate) fn matching(&self, prefix: &str) -> Vec<String> {
        let number = |name: &str| -> u32 {
            name.chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        };
        let mut names: Vec<String> = self
            .members
            .iter()
            .map(|member| member.name.clone())
            .filter(|name| {
                name.strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(".xml"))
                    .is_some_and(|rest| !rest.contains('/'))
            })
            .collect();
        names.sort_by_key(|name| (number(name), name.clone()));
        names.dedup();
        names
    }

    pub(crate) fn read<'a>(
        &'a mut self,
        name: &str,
        guard: &'a Guard,
    ) -> io::Result<Option<impl BufRead + use<'a>>> {
        guard.check()?;
        let Some(member) = self.members.iter().find(|member| member.name == name) else {
            return Ok(None);
        };
        if member.encrypted {
            return Err(broken());
        }
        let header = read_at(&mut self.file, member.offset, 30)?;
        if !header.starts_with(LOCAL) {
            return Err(broken());
        }
        let start =
            member.offset + 30 + u64::from(u16_at(&header, 26)?) + u64::from(u16_at(&header, 28)?);
        self.file.seek(SeekFrom::Start(start))?;
        let packed = (&mut self.file).take(member.packed);
        let plain: Box<dyn Read + '_> = match member.method {
            0 => Box::new(packed),
            8 => Box::new(DeflateDecoder::new(packed)),
            _ => return Err(broken()),
        };
        Ok(Some(BufReader::new(Guarded {
            inner: plain,
            guard,
            left: &mut self.left,
        })))
    }
}

struct Grammar {
    lines: &'static [&'static str],
    text: Option<&'static [&'static str]>,
    spaces: &'static [&'static str],
    skipped: &'static [&'static str],
}

const WORDS: Grammar = Grammar {
    lines: &["p"],
    text: Some(&["t"]),
    spaces: &["tab", "br", "cr"],
    skipped: &["Fallback"],
};
const STRINGS: Grammar = Grammar {
    lines: &["si", "comment"],
    text: Some(&["t"]),
    spaces: &[],
    skipped: &["rPh"],
};
const CELLS: Grammar = Grammar {
    lines: &["c"],
    text: Some(&["t", "v"]),
    spaces: &[],
    skipped: &["rPh"],
};
const OPEN: Grammar = Grammar {
    lines: &["p", "h"],
    text: None,
    spaces: &["s", "tab", "line-break"],
    skipped: &["tracked-changes", "dc:creator", "dc:date", "binary-data"],
};

type Take<'a> = dyn FnMut(Place, &str) -> bool + 'a;

pub(crate) fn attribute(tag: &BytesStart, name: &str) -> Option<String> {
    tag.attributes()
        .flatten()
        .find(|attribute| attribute.key.as_ref() == name)
        .map(|attribute| attribute.value.into_owned())
}

pub(crate) fn xml<R: BufRead>(source: R) -> Reader<R> {
    let mut reader = Reader::from_reader(source);
    reader.config_mut().expand_empty_elements = true;
    reader
}

pub(crate) fn event<'b, R: BufRead>(
    reader: &mut Reader<R>,
    buffer: &'b mut Vec<u8>,
) -> io::Result<Event<'b>> {
    buffer.clear();
    reader.read_event_into(buffer).map_err(|_| broken())
}

fn lines(
    source: impl BufRead,
    grammar: &Grammar,
    place: Place,
    take: &mut Take,
) -> io::Result<bool> {
    let mut reader = xml(source);
    let mut buffer = Vec::new();
    let mut open: Vec<String> = Vec::new();
    let mut texts = 0_usize;
    let mut skipped = 0_usize;
    let mut slide = 0;
    let holds_text = |name: &str| {
        grammar
            .text
            .is_some_and(|elements| elements.contains(&name))
    };
    loop {
        match event(&mut reader, &mut buffer)? {
            Event::Start(tag) => {
                let full = tag.name();
                let name = tag.local_name();
                let name = name.as_ref();
                if skipped > 0
                    || grammar.skipped.contains(&name)
                    || grammar.skipped.contains(&full.as_ref())
                    || name == "c" && attribute(&tag, "t").as_deref() == Some("s")
                {
                    skipped += 1;
                    continue;
                }
                if name == "page" && place != Place::Anywhere {
                    slide += 1;
                }
                if grammar.lines.contains(&name) {
                    if open.len() >= DEPTH {
                        return Err(broken());
                    }
                    open.push(String::new());
                }
                if holds_text(name) {
                    texts += 1;
                }
                if grammar.spaces.contains(&name)
                    && let Some(line) = open.last_mut()
                {
                    line.push(' ');
                }
            }
            Event::End(_) if skipped > 0 => skipped -= 1,
            Event::End(tag) => {
                let name = tag.local_name();
                let name = name.as_ref();
                if holds_text(name) {
                    texts = texts.saturating_sub(1);
                }
                if grammar.lines.contains(&name)
                    && let Some(line) = open.pop()
                    && !line.trim().is_empty()
                {
                    let place = match place {
                        Place::Slide(0) if slide > 0 => Place::Slide(slide),
                        Place::Slide(0) => Place::Anywhere,
                        place => place,
                    };
                    if take(place, &line) {
                        return Ok(true);
                    }
                }
            }
            event @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_)) => {
                let wanted = skipped == 0 && (grammar.text.is_none() || texts > 0);
                let Some(line) = open.last_mut().filter(|_| wanted) else {
                    continue;
                };
                match event {
                    Event::Text(part) => {
                        line.push_str(&part.xml10_content().replace(['\n', '\r', '\t'], " "));
                    }
                    Event::CData(part) => line.push_str(&part.xml10_content()),
                    Event::GeneralRef(part) => line.push_str(&entity(&part)),
                    _ => {}
                }
            }
            Event::Eof => return Ok(false),
            _ => {}
        }
    }
}

pub(crate) struct Part {
    pub(crate) title: String,
    pub(crate) file: String,
}

pub(crate) fn ordered(
    package: &mut Package,
    folder: &str,
    index: &str,
    element: &str,
    guard: &Guard,
) -> io::Result<Vec<Part>> {
    let mut targets = Vec::new();
    if let Some(source) = package.read(&format!("{folder}/_rels/{index}.rels"), guard)? {
        let mut reader = xml(source);
        let mut buffer = Vec::new();
        loop {
            match event(&mut reader, &mut buffer)? {
                Event::Start(tag) if tag.local_name().as_ref() == "Relationship" => {
                    if let (Some(id), Some(target)) =
                        (attribute(&tag, "Id"), attribute(&tag, "Target"))
                    {
                        let target = match target.strip_prefix('/') {
                            Some(target) => target.to_string(),
                            None => format!("{folder}/{target}"),
                        };
                        targets.push((id, target));
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    let mut order = Vec::new();
    if let Some(source) = package.read(&format!("{folder}/{index}"), guard)? {
        let mut reader = xml(source);
        let mut buffer = Vec::new();
        loop {
            match event(&mut reader, &mut buffer)? {
                Event::Start(tag) if tag.local_name().as_ref() == element => {
                    let id = attribute(&tag, "r:id");
                    order.extend(
                        targets
                            .iter()
                            .find(|(known, _)| Some(known) == id.as_ref())
                            .map(|(_, target)| Part {
                                title: attribute(&tag, "name").unwrap_or_default(),
                                file: target.clone(),
                            }),
                    );
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    Ok(order)
}

pub(crate) fn slides(package: &mut Package, guard: &Guard) -> io::Result<Vec<String>> {
    let slides = ordered(package, "ppt", "presentation.xml", "sldId", guard)?;
    Ok(slides.into_iter().map(|slide| slide.file).collect())
}

pub(super) fn read(file: File, format: Format, guard: &Guard, take: &mut Take) -> io::Result<bool> {
    let mut package = Package::open(file)?;
    let mut parts: Vec<(String, &Grammar, Place)> = Vec::new();
    match format {
        Format::Text => {
            let single = ["document", "footnotes", "endnotes", "comments"];
            for prefix in [
                "document",
                "header",
                "footer",
                "footnotes",
                "endnotes",
                "comments",
            ] {
                for name in package.matching(&format!("word/{prefix}")) {
                    let exact = name == format!("word/{prefix}.xml");
                    if exact || !single.contains(&prefix) {
                        parts.push((name, &WORDS, Place::Anywhere));
                    }
                }
            }
        }
        Format::Sheet => {
            for (prefix, grammar) in [
                ("xl/sharedStrings", &STRINGS),
                ("xl/worksheets/", &CELLS),
                ("xl/comments", &STRINGS),
            ] {
                let names = package.matching(prefix);
                parts.extend(
                    names
                        .into_iter()
                        .map(|name| (name, grammar, Place::Anywhere)),
                );
            }
        }
        Format::Slides => {
            let order = slides(&mut package, guard)?;
            for (at, name) in order.iter().enumerate() {
                parts.push((name.clone(), &WORDS, Place::Slide(at + 1)));
            }
            for name in package.matching("ppt/slides/") {
                if !order.contains(&name) {
                    parts.push((name, &WORDS, Place::Anywhere));
                }
            }
            for name in package.matching("ppt/notesSlides/") {
                parts.push((name, &WORDS, Place::Notes));
            }
        }
        Format::Open | Format::OpenSlides => {
            let place = match format {
                Format::OpenSlides => Place::Slide(0),
                _ => Place::Anywhere,
            };
            parts.push(("content.xml".into(), &OPEN, place));
            parts.push(("styles.xml".into(), &OPEN, Place::Anywhere));
        }
    }
    let mut known = false;
    for (name, grammar, place) in parts {
        let Some(source) = package.read(&name, guard)? else {
            continue;
        };
        known = true;
        if lines(source, grammar, place, take)? {
            return Ok(true);
        }
    }
    if known { Ok(false) } else { Err(broken()) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    use std::io::Write;
    use std::time::Duration;

    pub(crate) fn package(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut directory = Vec::new();
        for (at, (name, text)) in parts.iter().enumerate() {
            let offset = bytes.len() as u32;
            let (method, data) = if at % 2 == 0 {
                let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
                encoder.write_all(text.as_bytes()).unwrap();
                (8_u16, encoder.finish().unwrap())
            } else {
                (0, text.as_bytes().to_vec())
            };
            let mut shared = Vec::new();
            shared.extend([20, 0, 0, 0]);
            shared.extend(method.to_le_bytes());
            shared.extend([0; 8]);
            shared.extend((data.len() as u32).to_le_bytes());
            shared.extend((text.len() as u32).to_le_bytes());
            shared.extend((name.len() as u16).to_le_bytes());
            bytes.extend(LOCAL);
            bytes.extend(&shared);
            bytes.extend(3_u16.to_le_bytes());
            bytes.extend(name.as_bytes());
            bytes.extend(b"xyz");
            bytes.extend(data);
            directory.extend(HEADER);
            directory.extend([20, 0]);
            directory.extend(&shared);
            directory.extend([0; 12]);
            directory.extend(offset.to_le_bytes());
            directory.extend(name.as_bytes());
        }
        let start = bytes.len() as u32;
        bytes.extend(&directory);
        bytes.extend(END);
        bytes.extend([0; 4]);
        bytes.extend((parts.len() as u16).to_le_bytes());
        bytes.extend((parts.len() as u16).to_le_bytes());
        bytes.extend((directory.len() as u32).to_le_bytes());
        bytes.extend(start.to_le_bytes());
        bytes.extend([0; 2]);
        bytes
    }

    fn guard() -> Guard {
        Guard {
            control: Control::default(),
            until: Instant::now() + Duration::from_secs(60),
        }
    }

    fn read_bytes(bytes: &[u8], format: Format, guard: &Guard) -> io::Result<Vec<String>> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file");
        std::fs::write(&path, bytes).unwrap();
        let mut found = Vec::new();
        read(
            File::open(&path).unwrap(),
            format,
            guard,
            &mut |place, line| {
                found.push(place.label() + line);
                false
            },
        )?;
        Ok(found)
    }

    fn text(parts: &[(&str, &str)], format: Format) -> Vec<String> {
        read_bytes(&package(parts), format, &guard()).unwrap()
    }

    #[test]
    fn a_text_document_gives_its_paragraphs() {
        let found = text(
            &[
                (
                    "word/document.xml",
                    r#"<?xml version="1.0"?><w:document xmlns:w="w" xmlns:mc="mc"><w:body>
                    <w:p><w:pPr><w:pStyle w:val="x"/></w:pPr><w:r><w:t>One </w:t></w:r><w:r><w:t xml:space="preserve">whole &amp; line&#33;</w:t><w:tab/><w:t>end</w:t></w:r></w:p>
                    <w:p/>
                    <w:p><w:r><w:delText>removed</w:delText><w:instrText>PAGE</w:instrText></w:r></w:p>
                    <w:p><w:r><w:t>outer</w:t><mc:AlternateContent><mc:Choice><w:p><w:r><w:t>box</w:t></w:r></w:p></mc:Choice><mc:Fallback><w:p><w:r><w:t>box again</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent></w:r><w:r><w:t> text</w:t></w:r></w:p>
                    </w:body></w:document>"#,
                ),
                ("word/_rels/document.xml.rels", "<x/>"),
                (
                    "word/header2.xml",
                    "<w:hdr><w:p><w:r><w:t>head</w:t></w:r></w:p></w:hdr>",
                ),
                (
                    "word/footnotes.xml",
                    "<w:f><w:p><w:r><w:t>note</w:t></w:r></w:p></w:f>",
                ),
                (
                    "word/styles.xml",
                    "<w:s><w:p><w:r><w:t>style</w:t></w:r></w:p></w:s>",
                ),
            ],
            Format::Text,
        );
        assert_eq!(
            found,
            ["One whole & line! end", "box", "outer text", "head", "note"]
        );
    }

    #[test]
    fn a_table_gives_its_cells() {
        let found = text(
            &[
                ("xl/workbook.xml", "<workbook/>"),
                (
                    "xl/sharedStrings.xml",
                    "<sst><si><t>shared</t></si><si><r><t>two </t></r><r><t>parts</t></r><rPh><t>reading</t></rPh></si></sst>",
                ),
                (
                    "xl/worksheets/sheet1.xml",
                    r#"<worksheet><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="B1"><f>1+1</f><v>1234.5</v></c><c t="inlineStr"><is><t>inline</t></is></c><c t="str"><v>result</v></c></row></sheetData></worksheet>"#,
                ),
                (
                    "xl/comments1.xml",
                    "<comments><commentList><comment><text><t>remark</t></text></comment></commentList></comments>",
                ),
            ],
            Format::Sheet,
        );
        assert_eq!(
            found,
            [
                "shared",
                "two parts",
                "1234.5",
                "inline",
                "result",
                "remark"
            ]
        );
    }

    #[test]
    fn slides_are_numbered_as_they_are_shown() {
        let slide = |text: &str| {
            format!(
                "<p:sld><a:p><a:r><a:t>{text}</a:t></a:r><a:br/><a:r><a:t>more</a:t></a:r></a:p></p:sld>"
            )
        };
        let found = text(
            &[
                (
                    "ppt/presentation.xml",
                    r#"<p:presentation><p:sldIdLst><p:sldId id="256" r:id="rId9"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst></p:presentation>"#,
                ),
                (
                    "ppt/_rels/presentation.xml.rels",
                    r#"<Relationships><Relationship Id="rId2" Target="slides/slide1.xml"/><Relationship Id="rId9" Target="/ppt/slides/slide10.xml"/></Relationships>"#,
                ),
                ("ppt/slides/slide1.xml", &slide("last")),
                ("ppt/slides/slide10.xml", &slide("first")),
                ("ppt/slides/slide3.xml", &slide("loose")),
                ("ppt/notesSlides/notesSlide1.xml", &slide("say")),
            ],
            Format::Slides,
        );
        assert_eq!(
            found,
            [
                "Slide 1: first more",
                "Slide 2: last more",
                "loose more",
                "Notes: say more",
            ]
        );
    }

    #[test]
    fn open_documents_give_paragraphs_and_headings() {
        let content = r#"<office:document-content><office:body><office:text>
            <text:tracked-changes><text:p>deleted</text:p></text:tracked-changes>
            <text:h>Title<text:s text:c="2"/>here</text:h>
            <text:p>one<text:span> two</text:span><text:line-break/>three &lt;<office:annotation><dc:creator>Ann</dc:creator><text:p>remark</text:p></office:annotation></text:p>
            </office:text></office:body></office:document-content>"#;
        let styles = "<office:document-styles><style:footer><text:p>foot</text:p></style:footer></office:document-styles>";
        let found = text(
            &[
                ("mimetype", "application/vnd.oasis.opendocument.text"),
                ("content.xml", content),
                ("styles.xml", styles),
            ],
            Format::Open,
        );
        assert_eq!(found, ["Title here", "remark", "one two three <", "foot"]);
        let slides = "<x><draw:page><text:p>a</text:p></draw:page><draw:page><text:p>b</text:p></draw:page></x>";
        assert_eq!(
            text(
                &[("content.xml", slides), ("styles.xml", styles)],
                Format::OpenSlides
            ),
            ["Slide 1: a", "Slide 2: b", "foot"]
        );
    }

    #[test]
    fn damaged_and_foreign_files_are_errors() {
        let good = package(&[("content.xml", "<x><text:p>a</text:p></x>")]);
        assert_eq!(read_bytes(&good, Format::Open, &guard()).unwrap(), ["a"]);
        assert!(read_bytes(&good, Format::Text, &guard()).is_err());
        for bytes in [
            Vec::new(),
            b"PK".to_vec(),
            good[..good.len() - 30].to_vec(),
            good[20..].to_vec(),
            package(&[("content.xml", "<x><text:p>a</text:q></x>")]),
            package(&[("content.xml", &"<text:p>".repeat(DEPTH + 1))]),
        ] {
            assert!(read_bytes(&bytes, Format::Open, &guard()).is_err());
        }
        let mut locked = good.clone();
        let header = locked.windows(4).position(|bytes| bytes == HEADER).unwrap();
        locked[header + 8] |= 1;
        assert!(read_bytes(&locked, Format::Open, &guard()).is_err());
    }

    #[test]
    fn a_file_that_unpacks_to_too_much_is_given_up() {
        let bomb = " ".repeat(TEXT_BYTES as usize + 10);
        let bytes = package(&[("content.xml", &bomb)]);
        assert!(bytes.len() < 1024 * 1024);
        assert!(read_bytes(&bytes, Format::Open, &guard()).is_err());
    }

    #[test]
    fn a_file_that_takes_too_long_is_given_up() {
        let bytes = package(&[("content.xml", "<x><text:p>a</text:p></x>")]);
        let late = Guard {
            until: Instant::now(),
            ..guard()
        };
        assert!(read_bytes(&bytes, Format::Open, &late).is_err());
        let cancelled = guard();
        cancelled.control.cancel();
        assert!(read_bytes(&bytes, Format::Open, &cancelled).is_err());
    }
}
