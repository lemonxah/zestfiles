use super::{
    Result, attribute, damaged, parse_recent, path_to_uri, position, read_text, retag, uri_to_path,
    write_atomic,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

const ATTEMPTS: usize = 5;

struct Item {
    range: Range<usize>,
    path: Option<PathBuf>,
    private: bool,
    tag: Range<usize>,
}

enum Edit {
    Keep,
    Remove,
    Rename(String),
}

pub(super) fn rewrite(file: &Path, change: impl Fn(Option<&str>) -> Option<String>) -> Result<()> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _guard = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let version = || {
        fs::metadata(file)
            .ok()
            .map(|data| (data.ino(), data.len(), data.mtime(), data.mtime_nsec()))
    };
    let mut attempt = 0;
    loop {
        attempt += 1;
        let before = version();
        let text = read_text(file)?;
        let updated = change(text.as_deref())
            .filter(|updated| parse_recent(updated).1)
            .ok_or_else(|| damaged(file))?;
        if version() == before || attempt == ATTEMPTS {
            if text.as_deref() == Some(updated.as_str()) {
                return Ok(());
            }
            return write_atomic(file, updated.as_bytes(), Some(0o600));
        }
    }
}

fn items(text: &str) -> Option<Vec<Item>> {
    let mut reader = Reader::from_str(text);
    let mut items: Vec<Item> = Vec::new();
    let mut depth = 0_usize;
    let mut open = false;
    loop {
        let start = position(&reader);
        let event = reader.read_event().ok()?;
        let end = position(&reader);
        let (tag, closed) = match event {
            Event::Start(tag) => (tag, false),
            Event::Empty(tag) => (tag, true),
            Event::End(_) => {
                depth = depth.checked_sub(1)?;
                if depth == 1
                    && std::mem::take(&mut open)
                    && let Some(item) = items.last_mut()
                {
                    item.range.end = end;
                }
                continue;
            }
            Event::Eof => return (depth == 0).then_some(items),
            _ => continue,
        };
        match tag.local_name().as_ref() {
            "bookmark" if depth == 1 => {
                items.push(Item {
                    range: start..end,
                    path: attribute(&tag, "href").and_then(|uri| uri_to_path(&uri)),
                    private: false,
                    tag: start..end,
                });
                open = !closed;
            }
            "private" if open => {
                if let Some(item) = items.last_mut() {
                    item.private = true;
                }
            }
            _ => {}
        }
        if !closed {
            depth += 1;
        }
    }
}

fn renamed(tag: &str, uri: &str) -> Option<String> {
    let mut reader = Reader::from_str(tag);
    match reader.read_event().ok()? {
        Event::Start(tag) => retag(&tag, &[("href", uri)], false),
        Event::Empty(tag) => retag(&tag, &[("href", uri)], true),
        _ => None,
    }
}

fn edit(text: &str, decide: impl Fn(&Item) -> Edit) -> Option<String> {
    let mut output = String::with_capacity(text.len());
    let mut from = 0;
    for item in items(text)? {
        match decide(&item) {
            Edit::Keep => {}
            Edit::Remove => {
                output.push_str(text.get(from..item.range.start)?);
                output.truncate(output.trim_end_matches([' ', '\t']).len());
                from = item.range.end;
                if output.ends_with('\n') && text.get(from..)?.starts_with('\n') {
                    from += 1;
                }
            }
            Edit::Rename(uri) => {
                output.push_str(text.get(from..item.tag.start)?);
                output.push_str(&renamed(text.get(item.tag.clone())?, &uri)?);
                from = item.tag.end;
            }
        }
    }
    output.push_str(text.get(from..)?);
    Some(output)
}

fn edit_file(file: &Path, decide: impl Fn(&Item) -> Edit) -> Result<()> {
    let holds_items = read_text(file)?.is_some_and(|text| !text.trim().is_empty());
    if !holds_items {
        return Ok(());
    }
    rewrite(file, |text| edit(text?, &decide))
}

pub fn remove_recent(file: &Path, paths: &[PathBuf]) -> Result<()> {
    let paths: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
    edit_file(file, |item| match &item.path {
        Some(path) if paths.contains(path.as_path()) => Edit::Remove,
        _ => Edit::Keep,
    })
}

pub fn move_recent(file: &Path, moves: &[(PathBuf, PathBuf)]) -> Result<()> {
    let targets: HashMap<&PathBuf, &PathBuf> = moves.iter().map(|(from, to)| (from, to)).collect();
    let taken: HashSet<&PathBuf> = targets.values().copied().collect();
    edit_file(file, |item| match &item.path {
        Some(path) => match targets.get(path) {
            Some(to) => Edit::Rename(path_to_uri(to)),
            None if taken.contains(path) => Edit::Remove,
            None => Edit::Keep,
        },
        None => Edit::Keep,
    })
}

pub fn clear_recent(file: &Path) -> Result<()> {
    edit_file(file, |item| {
        if item.path.is_some() && !item.private {
            Edit::Remove
        } else {
            Edit::Keep
        }
    })
}

#[cfg(test)]
mod tests {
    use super::super::{add_recent, empty_recent, read_recent};
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use tempfile::tempdir;

    const LIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- kept -->
<xbel version="1.0"
      xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks"
      xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info"
>
  <bookmark href="file:///data/a%20b.txt" added="2020-01-01T00:00:00Z" id='say "hi"'>
    <title>Title &amp; more</title>
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="text/plain"/></metadata></info>
  </bookmark>
  <bookmark href="file:///data/other" added="2020-01-01T00:00:00Z"/>
  <bookmark href="https://example.org/page" added="2020-01-01T00:00:00Z"/>
  <bookmark href="file:///data/secret" added="2020-01-01T00:00:00Z">
    <info><metadata owner="http://freedesktop.org"><bookmark:private/></metadata></info>
  </bookmark>
</xbel>
"#;

    fn list_in(folder: &Path) -> PathBuf {
        let file = folder.join("recent.xbel");
        fs::write(&file, LIST).unwrap();
        file
    }

    fn move_one(file: &Path, from: &Path, to: &Path) -> Result<()> {
        move_recent(file, &[(from.into(), to.into())])
    }

    fn text(file: &Path) -> String {
        fs::read_to_string(file).unwrap()
    }

    fn without(text: &str, start: &str, end: &str) -> String {
        let from = text.find(start).unwrap();
        let to = from + text[from..].find(end).unwrap() + end.len();
        format!("{}{}", &text[..from], &text[to..])
    }

    #[test]
    fn only_the_named_files_are_removed() {
        let folder = tempdir().unwrap();
        let file = list_in(folder.path());
        remove_recent(&file, &["/data/other".into(), "/data/unknown".into()]).unwrap();
        let expected = without(LIST, "  <bookmark href=\"file:///data/other\"", "/>\n");
        assert_eq!(text(&file), expected);
        remove_recent(&file, &["/data/a b.txt".into()]).unwrap();
        let expected = without(
            &expected,
            "  <bookmark href=\"file:///data/a%20b.txt\"",
            "</bookmark>\n",
        );
        assert_eq!(text(&file), expected);
        let names: Vec<_> = fs::read_dir(folder.path()).unwrap().collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn nothing_is_written_when_nothing_matches() {
        let folder = tempdir().unwrap();
        let file = list_in(folder.path());
        let before = fs::metadata(&file).unwrap().ino();
        remove_recent(&file, &["/data".into()]).unwrap();
        move_one(&file, Path::new("/data"), Path::new("/moved")).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().ino(), before);
        assert_eq!(text(&file), LIST);
    }

    #[test]
    fn clearing_keeps_addresses_and_private_entries() {
        let folder = tempdir().unwrap();
        let file = list_in(folder.path());
        clear_recent(&file).unwrap();
        let left = text(&file);
        assert!(!left.contains("/data/a%20b.txt") && !left.contains("/data/other"));
        assert!(left.contains("https://example.org/page"));
        assert!(left.contains("/data/secret") && left.contains("<bookmark:private/>"));
        assert!(left.contains("<!-- kept -->"));
        assert_eq!(items(&left).unwrap().len(), 2);
    }

    #[test]
    fn a_renamed_file_keeps_its_entry() {
        let folder = tempdir().unwrap();
        let file = list_in(folder.path());
        let odd = Path::new(OsStr::from_bytes(b"/data/\xff & <new>"));
        move_one(&file, Path::new("/data/a b.txt"), odd).unwrap();
        assert_eq!(items(&text(&file)).unwrap()[0].path.as_deref(), Some(odd));
        assert!(text(&file).contains("<title>Title &amp; more</title>"));
        assert!(text(&file).contains("id='say \"hi\"'"));
        move_one(&file, odd, Path::new("/data/other")).unwrap();
        let left = items(&text(&file)).unwrap();
        assert_eq!(left.len(), 3);
        assert_eq!(left[0].path.as_deref(), Some(Path::new("/data/other")));
        move_one(&file, Path::new("/data/other"), Path::new("/data/a b.txt")).unwrap();
        let expected = without(LIST, "  <bookmark href=\"file:///data/other\"", "/>\n");
        assert_eq!(text(&file), expected);
    }

    #[test]
    fn files_that_swap_names_keep_their_entries() {
        let folder = tempdir().unwrap();
        let file = list_in(folder.path());
        let (a, b) = (PathBuf::from("/data/a b.txt"), PathBuf::from("/data/other"));
        move_recent(&file, &[(a.clone(), b.clone()), (b.clone(), a.clone())]).unwrap();
        let left = items(&text(&file)).unwrap();
        assert_eq!(left.len(), 4);
        assert_eq!((&left[0].path, &left[1].path), (&Some(b), &Some(a)));
    }

    #[test]
    fn an_entry_that_another_program_adds_meanwhile_is_kept() {
        let folder = tempdir().unwrap();
        let file = list_in(folder.path());
        let new = "<bookmark href=\"file:///data/new\" added=\"2020-01-01T00:00:00Z\"/>\n</xbel>";
        let written = std::cell::Cell::new(false);
        rewrite(&file, |text| {
            if !written.replace(true) {
                fs::write(&file, LIST.replace("</xbel>", new)).unwrap();
            }
            edit(text?, |item| match &item.path {
                Some(path) if path == Path::new("/data/other") => Edit::Remove,
                _ => Edit::Keep,
            })
        })
        .unwrap();
        let left = text(&file);
        assert!(left.contains("file:///data/new") && !left.contains("file:///data/other"));
    }

    #[test]
    fn missing_and_empty_lists_stay_as_they_are() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("recent.xbel");
        remove_recent(&file, &["/a".into()]).unwrap();
        move_one(&file, Path::new("/a"), Path::new("/b")).unwrap();
        clear_recent(&file).unwrap();
        assert!(!file.exists());
        for kept in ["", "\n", &empty_recent()] {
            fs::write(&file, kept).unwrap();
            remove_recent(&file, &["/a".into()]).unwrap();
            clear_recent(&file).unwrap();
            assert_eq!(text(&file), kept);
        }
    }

    #[test]
    fn a_damaged_list_is_reported_and_kept() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("recent.xbel");
        for bad in [
            &b"not xml"[..],
            b"<html></html>",
            b"<xbel><bookmark href=\"file:///a\"/>",
            b"<xbel>\xff</xbel>",
        ] {
            fs::write(&file, bad).unwrap();
            assert!(remove_recent(&file, &["/a".into()]).is_err());
            assert!(clear_recent(&file).is_err());
            assert_eq!(fs::read(&file).unwrap(), bad);
        }
    }

    #[test]
    fn a_link_to_the_list_stays_a_link() {
        let folder = tempdir().unwrap();
        let real = list_in(folder.path());
        let link = folder.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        remove_recent(&link, &["/data/other".into()]).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(!text(&real).contains("/data/other"));
    }

    #[test]
    fn removing_and_adding_at_once_loses_nothing() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("recent.xbel");
        let path = |index: usize| folder.path().join(index.to_string());
        for index in 0..8 {
            fs::write(path(index), "").unwrap();
            fs::write(path(index + 8), "").unwrap();
            add_recent(&file, &path(index), "text/plain").unwrap();
        }
        std::thread::scope(|scope| {
            for index in 0..8 {
                let (file, path) = (&file, &path);
                scope.spawn(move || remove_recent(file, &[path(index)]).unwrap());
                scope.spawn(move || add_recent(file, &path(index + 8), "text/plain").unwrap());
            }
        });
        let mut left: Vec<_> = read_recent(&file, 50)
            .unwrap()
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        left.sort();
        let mut expected: Vec<_> = (8..16).map(path).collect();
        expected.sort();
        assert_eq!(left, expected);
    }
}
