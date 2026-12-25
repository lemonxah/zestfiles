use super::office::{self, Format, Guard};
use super::stream::{End, is_missing, stream};
use super::{MAX_TEXT_BYTES, Matcher, Tools, open, search_text, snippet};
use crate::{Control, Entry, Result};
use std::io::{Read, Seek};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

const PACKAGE: &[u8] = b"PK";
const PROTECTED: &[u8] = b"\xd0\xcf\x11\xe0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Reading {
    Found(usize, String),
    Nothing,
    Unread,
    NoProgram,
}

pub(super) struct Text<'a> {
    pub(super) matcher: &'a Matcher,
    pub(super) tools: &'a Tools,
    pub(super) control: &'a Control,
}

impl Text<'_> {
    pub(super) fn search(&self, entry: &Entry) -> Result<Reading> {
        let extension = entry
            .extension()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if extension == "pdf" {
            return match &self.tools.pdftotext {
                Some(program) => self.pdf(program, &entry.path),
                None => Ok(Reading::NoProgram),
            };
        }
        let Ok(mut file) = open(&entry.path) else {
            return Ok(Reading::Nothing);
        };
        if let Some(format) = Format::of(&extension) {
            let mut start = Vec::new();
            if file.by_ref().take(4).read_to_end(&mut start).is_err() || file.rewind().is_err() {
                return Ok(Reading::Unread);
            }
            if start.starts_with(PACKAGE) {
                return self.office(file, format);
            }
            if start.starts_with(PROTECTED) {
                return Ok(Reading::Unread);
            }
        }
        Ok(match search_text(file, self.matcher, self.control)? {
            Some((number, text)) => Reading::Found(number, text),
            None => Reading::Nothing,
        })
    }

    fn office(&self, file: std::fs::File, format: Format) -> Result<Reading> {
        let guard = Guard {
            control: self.control.clone(),
            until: Instant::now() + self.tools.file_limit,
        };
        let mut found = None;
        let read = office::read(file, format, &guard, &mut |place, line| {
            if let Some(start) = self.matcher.find(line.as_bytes()) {
                found = Some(place.label() + &snippet(line.as_bytes(), start));
            }
            found.is_some()
        });
        self.control.check()?;
        Ok(match (found, read) {
            (Some(text), _) => Reading::Found(0, text),
            (None, Ok(_)) => Reading::Nothing,
            (None, Err(_)) => Reading::Unread,
        })
    }

    fn pdf(&self, program: &Path, path: &Path) -> Result<Reading> {
        let mut page = Page::default();
        let mut length = 0;
        let mut found = None;
        let end = stream(
            Command::new(program)
                .args(["-q", "-enc", "UTF-8"])
                .arg(path)
                .arg("-"),
            self.tools.file_limit,
            self.control,
            &mut |piece| {
                length += piece.len() as u64;
                found = page.search(piece, self.matcher);
                Ok(found.is_none() && length < MAX_TEXT_BYTES)
            },
        );
        self.control.check()?;
        let found = found.or_else(|| page.search(b"\n", self.matcher));
        Ok(match (found, end) {
            (Some(text), _) => Reading::Found(0, text),
            (None, Ok(End::Finished { success: true, .. })) => Reading::Nothing,
            (None, Err(error)) if is_missing(&error) => Reading::NoProgram,
            (None, _) => Reading::Unread,
        })
    }
}

#[derive(Default)]
struct Page {
    before: usize,
    line: Vec<u8>,
}

impl Page {
    fn search(&mut self, piece: &[u8], matcher: &Matcher) -> Option<String> {
        for byte in piece {
            if !matches!(byte, b'\n' | b'\x0c') {
                self.line.push(*byte);
                continue;
            }
            if !self.line.is_empty()
                && let Some(start) = matcher.find(&self.line)
            {
                let text = snippet(&self.line, start);
                return Some(format!("Page {}: {text}", self.before + 1));
            }
            self.line.clear();
            if *byte == b'\x0c' {
                self.before += 1;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::office::tests::package;
    use super::super::stream::tests::script;
    use super::super::{Hit, News, Outcome, Query, search};
    use super::*;
    use crate::search::Area;
    use std::fs;
    use std::sync::Mutex;
    use std::time::Duration;

    fn tools(folder: &Path, pdftotext: Option<&str>) -> Tools {
        Tools {
            pdftotext: pdftotext.map(|text| {
                let program = folder.join("pdftotext");
                script(&program, text);
                program
            }),
            ..Tools::bare()
        }
    }

    fn found(root: &Path, text: &str, tools: &Tools) -> (Vec<(String, usize, String)>, Outcome) {
        let query = Query {
            text: text.into(),
            contents: true,
            recursive: true,
            ..Query::default()
        };
        let hits = Mutex::new(Vec::new());
        let outcome = search(
            &Area::Folder(root.into()),
            &query,
            tools,
            &Control::default(),
            &|news| {
                if let News::Hits(found) = news {
                    hits.lock().unwrap().extend(found);
                }
            },
        )
        .unwrap();
        let mut hits: Vec<_> = hits
            .into_inner()
            .unwrap()
            .into_iter()
            .map(|Hit { entry, line }| {
                let (number, text) = line.unwrap();
                (entry.name, number, text)
            })
            .collect();
        hits.sort();
        (hits, outcome)
    }

    #[test]
    fn office_files_are_found_by_their_text() {
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name);
        let letter = package(&[(
            "word/document.xml",
            "<w:d><w:p><w:r><w:t>Dear </w:t></w:r><w:r><w:t>needle</w:t></w:r></w:p></w:d>",
        )]);
        fs::write(at("letter.DOCX"), &letter).unwrap();
        fs::write(at("letter.zip"), &letter).unwrap();
        fs::write(at("cut.docx"), &letter[..60]).unwrap();
        fs::write(at("locked.docx"), b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1").unwrap();
        fs::write(at("plain.odt"), "a needle\n").unwrap();
        fs::write(at("empty.odt"), "").unwrap();
        fs::write(
            at("other.ods"),
            package(&[("content.xml", "<x><text:p>hay</text:p></x>")]),
        )
        .unwrap();
        let (hits, outcome) = found(root.path(), "dear needle", &Tools::bare());
        assert_eq!(hits, [("letter.DOCX".into(), 0, "Dear needle".into())]);
        assert_eq!((outcome.found, outcome.unread), (1, 2));
        let (hits, _) = found(root.path(), "a needle", &Tools::bare());
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1], ("plain.odt".into(), 1, "a needle".into()));
    }

    #[test]
    fn pdf_files_are_read_with_pdftotext() {
        let root = tempfile::tempdir().unwrap();
        let programs = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("-a b\n.pdf"),
            "one\ntwo\x0cthree needle\nend",
        )
        .unwrap();
        fs::write(root.path().join("last.PDF"), "\x0c\x0cneedle").unwrap();
        fs::write(root.path().join("none.pdf"), "nothing").unwrap();
        fs::write(root.path().join("needle.txt"), "nothing").unwrap();
        let tools = tools(
            programs.path(),
            Some("#!/bin/sh\n[ \"$1 $2 $3 $5\" = '-q -enc UTF-8 -' ] && exec cat \"$4\"\n"),
        );
        let (hits, outcome) = found(root.path(), "needle", &tools);
        assert_eq!(
            hits,
            [
                ("-a b\n.pdf".into(), 0, "Page 2: three needle".into()),
                ("last.PDF".into(), 0, "Page 3: needle".into()),
            ]
        );
        assert_eq!((outcome.unread, outcome.skipped_pdfs), (0, 0));
    }

    #[test]
    fn pdf_files_that_cannot_be_read_are_counted() {
        let root = tempfile::tempdir().unwrap();
        let programs = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.pdf"), "needle").unwrap();
        fs::write(root.path().join("b.txt"), "needle").unwrap();
        let bare = tools(programs.path(), None);
        let (hits, outcome) = found(root.path(), "needle", &bare);
        assert_eq!(hits.len(), 1);
        assert_eq!((outcome.unread, outcome.skipped_pdfs), (0, 1));
        let removed = Tools {
            pdftotext: Some(programs.path().join("removed")),
            ..Tools::bare()
        };
        let (_, outcome) = found(root.path(), "needle", &removed);
        assert_eq!((outcome.unread, outcome.skipped_pdfs), (0, 1));
        let failing = tools(programs.path(), Some("#!/bin/sh\nexit 1\n"));
        let (hits, outcome) = found(root.path(), "needle", &failing);
        assert_eq!(hits.len(), 1);
        assert_eq!((outcome.unread, outcome.skipped_pdfs), (1, 0));
    }

    #[test]
    fn a_file_that_takes_too_long_does_not_hold_up_the_search() {
        let root = tempfile::tempdir().unwrap();
        let programs = tempfile::tempdir().unwrap();
        fs::write(root.path().join("slow.pdf"), "").unwrap();
        fs::write(root.path().join("b.txt"), "needle").unwrap();
        let slow = Tools {
            file_limit: Duration::from_millis(80),
            ..tools(programs.path(), Some("#!/bin/sh\nsleep 100\n"))
        };
        let started = Instant::now();
        let (hits, outcome) = found(root.path(), "needle", &slow);
        assert_eq!((hits.len(), outcome.unread), (1, 1));
        assert!(started.elapsed() < Duration::from_secs(50));
    }
}
