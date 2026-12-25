use crate::common::read_settings;
use crate::{Entry, Error, IoContext, Kind, Result, entry, network};
use chrono::{DateTime, SecondsFormat, Utc};
use quick_xml::escape::escape;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

mod recent;

pub use recent::{clear_recent, move_recent, remove_recent};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub label: String,
    pub path: PathBuf,
    pub icon: String,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".local/share"))
}

pub fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".cache"))
}

pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".local/state"))
}

pub fn system_data_dirs() -> Vec<PathBuf> {
    let configured = std::env::var_os("XDG_DATA_DIRS").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&configured)
        .filter(|path| path.is_absolute())
        .collect();
    if dirs.is_empty() {
        dirs = vec!["/usr/local/share".into(), "/usr/share".into()];
    }
    dirs
}

const FOLDERS: [(&str, &str, &str); 8] = [
    ("DESKTOP", "Desktop", "user-desktop"),
    ("DOCUMENTS", "Documents", "folder-documents"),
    ("DOWNLOAD", "Downloads", "folder-download"),
    ("MUSIC", "Music", "folder-music"),
    ("PICTURES", "Pictures", "folder-pictures"),
    ("VIDEOS", "Videos", "folder-videos"),
    ("PUBLICSHARE", "Public", "folder-publicshare"),
    ("TEMPLATES", "Templates", "folder-templates"),
];

pub fn user_folders() -> Vec<Place> {
    let home = home();
    folders_in(&home, &user_dirs_text(), |path| {
        network::is_remote(path) || path.is_dir()
    })
}

pub fn templates_dir() -> Option<PathBuf> {
    let home = home();
    user_dir(&home, &user_dirs_text(), "TEMPLATES")
}

fn user_dirs_text() -> Vec<u8> {
    let found = read_settings(&config_dir().join("user-dirs.dirs"));
    found.ok().flatten().unwrap_or_default()
}

fn user_dir(home: &Path, text: &[u8], key: &str) -> Option<PathBuf> {
    let configured = user_dirs(text, home)
        .into_iter()
        .find(|(name, _)| name == key)
        .map(|(_, path)| path);
    let path = match configured {
        Some(path) => path,
        None => {
            let (_, folder, _) = FOLDERS.iter().find(|(name, _, _)| *name == key)?;
            home.join(folder)
        }
    };
    (path != home).then_some(path)
}

fn folders_in(home: &Path, text: &[u8], exists: impl Fn(&Path) -> bool) -> Vec<Place> {
    let mut places = vec![Place {
        label: "Home".into(),
        path: home.to_path_buf(),
        icon: "user-home".into(),
    }];
    for (key, _, icon) in FOLDERS {
        let Some(path) = user_dir(home, text, key) else {
            continue;
        };
        if places.iter().any(|place| place.path == path) || !exists(&path) {
            continue;
        }
        places.push(Place {
            label: entry::display_name(&path),
            path,
            icon: icon.into(),
        });
    }
    places
}

pub fn parse_user_dirs(text: &str, home: &Path) -> Vec<(String, PathBuf)> {
    user_dirs(text.as_bytes(), home)
}

fn user_dirs(text: &[u8], home: &Path) -> Vec<(String, PathBuf)> {
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    for line in text.split(|byte| *byte == b'\n') {
        let Some((key, path)) = user_dir_line(line.trim_ascii(), home) else {
            continue;
        };
        match dirs.iter_mut().find(|(name, _)| *name == key) {
            Some(existing) => existing.1 = path,
            None => dirs.push((key, path)),
        }
    }
    dirs
}

fn user_dir_line(line: &[u8], home: &Path) -> Option<(String, PathBuf)> {
    let split = line.iter().position(|byte| *byte == b'=')?;
    let key = std::str::from_utf8(line[..split].trim_ascii()).ok()?;
    let key = key.strip_prefix("XDG_")?.strip_suffix("_DIR")?;
    if key.is_empty() {
        return None;
    }
    let value = shell_value(line[split + 1..].trim_ascii_start());
    let value = value.as_slice();
    let bare = value
        .strip_prefix(b"$HOME")
        .or_else(|| value.strip_prefix(b"${HOME}"));
    let mut path = match bare {
        Some(rest) if rest.is_empty() || rest.starts_with(b"/") => {
            [home.as_os_str().as_bytes(), rest].concat()
        }
        Some(_) => return None,
        None if value.starts_with(b"/") => value.to_vec(),
        None => return None,
    };
    while path.len() > 1 && path.ends_with(b"/") {
        path.pop();
    }
    Some((key.to_string(), PathBuf::from(OsString::from_vec(path))))
}

fn shell_value(text: &[u8]) -> Vec<u8> {
    let (quote, text) = match text.first() {
        Some(quote @ (b'"' | b'\'')) => (Some(*quote), &text[1..]),
        _ => (None, text),
    };
    let mut value = Vec::new();
    let mut bytes = text.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' if quote != Some(b'\'') => value.extend(bytes.next()),
            _ if Some(byte) == quote => break,
            b' ' | b'\t' | b'#' if quote.is_none() => break,
            _ => value.push(byte),
        }
    }
    value
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub uri: String,
    pub label: Option<String>,
}

impl Bookmark {
    pub fn for_path(path: &Path) -> Self {
        Self {
            uri: path_to_uri(path),
            label: None,
        }
    }

    pub fn path(&self) -> Option<PathBuf> {
        uri_to_path(&self.uri)
    }

    pub fn title(&self) -> String {
        if let Some(label) = self.label.as_deref().map(str::trim)
            && !label.is_empty()
        {
            return label.to_string();
        }
        match self.path() {
            Some(path) => entry::display_name(&path),
            None => network::uri_label(&self.uri),
        }
    }
}

pub fn bookmarks_file() -> PathBuf {
    config_dir().join("gtk-3.0/bookmarks")
}

pub fn read_bookmarks(file: &Path) -> Result<Vec<Bookmark>> {
    let bytes = read_settings(file)?.unwrap_or_default();
    Ok(parse_bookmarks(&String::from_utf8_lossy(&bytes)))
}

fn parse_bookmarks(text: &str) -> Vec<Bookmark> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_end_matches('\r').trim_start();
            let (uri, label) = match line.split_once(' ') {
                Some((uri, label)) => (uri, Some(label)),
                None => (line, None),
            };
            (!uri.is_empty()).then(|| Bookmark {
                uri: uri.to_string(),
                label: label
                    .filter(|label| !label.trim().is_empty())
                    .map(str::to_string),
            })
        })
        .collect()
}

fn format_bookmarks(bookmarks: &[Bookmark]) -> String {
    let mut text = String::new();
    for bookmark in bookmarks {
        let uri = bookmark.uri.trim();
        if uri.is_empty() {
            continue;
        }
        for character in uri.chars() {
            match character {
                ' ' => text.push_str("%20"),
                '\n' => text.push_str("%0A"),
                '\r' => text.push_str("%0D"),
                '\t' => text.push_str("%09"),
                other => text.push(other),
            }
        }
        if let Some(label) = &bookmark.label {
            let label = label.replace(['\n', '\r'], " ");
            if !label.trim().is_empty() {
                text.push(' ');
                text.push_str(&label);
            }
        }
        text.push('\n');
    }
    text
}

pub fn write_bookmarks(file: &Path, bookmarks: &[Bookmark]) -> Result<()> {
    write_atomic(file, format_bookmarks(bookmarks).as_bytes(), None)
}

pub fn change_bookmarks(file: &Path, before: &[Bookmark], after: &[Bookmark]) -> Result<bool> {
    let found = read_bookmarks(file)?;
    let merged = merged_bookmarks(before, after, &found);
    if merged != found {
        write_bookmarks(file, &merged)?;
    }
    Ok(merged != after)
}

fn merged_bookmarks(before: &[Bookmark], after: &[Bookmark], found: &[Bookmark]) -> Vec<Bookmark> {
    let mut merged = after.to_vec();
    if found == before {
        return merged;
    }
    let at = |list: &[Bookmark], uri: &str| list.iter().position(|known| known.uri == uri);
    merged.retain(|known| at(before, &known.uri).is_none() || at(found, &known.uri).is_some());
    let mut previous = None;
    for bookmark in found {
        let known = at(before, &bookmark.uri).map(|place| &before[place]);
        match at(&merged, &bookmark.uri) {
            Some(place) => {
                if known == Some(&merged[place]) {
                    merged[place] = bookmark.clone();
                }
            }
            None if known.is_none() => {
                let place = previous.and_then(|uri| at(&merged, uri));
                merged.insert(place.map_or(0, |place| place + 1), bookmark.clone());
            }
            None => continue,
        }
        previous = Some(bookmark.uri.as_str());
    }
    merged
}

fn follow_links(file: &Path) -> Result<PathBuf> {
    let mut target = file.to_path_buf();
    for _ in 0..40 {
        match fs::read_link(&target) {
            Ok(next) => {
                target = match target.parent() {
                    Some(parent) => parent.join(next),
                    None => next,
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::InvalidInput | io::ErrorKind::NotFound
                ) =>
            {
                return Ok(target);
            }
            Err(error) => return Err(error).at(target),
        }
    }
    Err(Error::Invalid(format!(
        "{} is a link that points to itself",
        file.display()
    )))
}

pub(crate) fn write_atomic(file: &Path, bytes: &[u8], mode: Option<u32>) -> Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let target = follow_links(file)?;
    let folder = match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .at(&folder)?;
    let kept = fs::metadata(&target)
        .ok()
        .map(|metadata| metadata.permissions().mode() & 0o7777);
    let mode = mode.or(kept);
    let temporary = folder.join(format!(
        ".zestfiles-{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode.map_or(0o666, |mode| mode & 0o600))
        .open(&temporary)
        .and_then(|mut output| {
            output.write_all(bytes)?;
            if let Some(mode) = mode {
                output.set_permissions(fs::Permissions::from_mode(mode))?;
            }
            output.sync_all()
        });
    let result = written
        .at(&temporary)
        .and_then(|()| fs::rename(&temporary, &target).at(&target));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub fn recent_file() -> PathBuf {
    data_dir().join("recently-used.xbel")
}

const FREEDESKTOP: &str = "http://freedesktop.org";
const BOOKMARK_NAMESPACE: &str = "http://www.freedesktop.org/standards/desktop-bookmarks";
const MIME_NAMESPACE: &str = "http://www.freedesktop.org/standards/shared-mime-info";
const APPLICATION: &str = "zestfiles";

struct Recent {
    uri: String,
    used: Option<DateTime<Utc>>,
    private: bool,
}

fn damaged(file: &Path) -> Error {
    Error::Invalid(format!("{} is damaged", file.display()))
}

fn attribute(tag: &BytesStart, name: &str) -> Option<String> {
    let attribute = tag.try_get_attribute(name).ok()??;
    attribute
        .normalized_value(XmlVersion::Implicit1_0)
        .ok()
        .map(|value| value.into_owned())
}

fn timestamp(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|time| time.to_utc())
}

fn parse_recent(text: &str) -> (Vec<Recent>, bool) {
    let mut reader = Reader::from_str(text);
    let mut items: Vec<Recent> = Vec::new();
    let mut depth = 0_usize;
    let mut rooted = false;
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) => return (items, false),
        };
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    rooted = tag.local_name().as_ref() == "xbel";
                }
                parse_recent_tag(&tag, depth, &mut items);
                depth += 1;
            }
            Event::Empty(tag) => {
                if depth == 0 {
                    rooted = tag.local_name().as_ref() == "xbel";
                }
                parse_recent_tag(&tag, depth, &mut items);
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Eof => return (items, rooted && depth == 0),
            _ => {}
        }
    }
}

fn parse_recent_tag(tag: &BytesStart, depth: usize, items: &mut Vec<Recent>) {
    match tag.local_name().as_ref() {
        "bookmark" if depth == 1 => {
            let time = |name| attribute(tag, name).as_deref().and_then(timestamp);
            items.push(Recent {
                uri: attribute(tag, "href").unwrap_or_default(),
                used: time("modified").max(time("visited")).or(time("added")),
                private: false,
            });
        }
        "private" if depth > 1 => {
            if let Some(item) = items.last_mut() {
                item.private = true;
            }
        }
        _ => {}
    }
}

fn read_text(file: &Path) -> Result<Option<String>> {
    match fs::read(file) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(|text| Some(text.trim_start_matches('\u{feff}').to_string()))
            .map_err(|_| damaged(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).at(file),
    }
}

pub fn read_recent(file: &Path, limit: usize) -> Result<Vec<Entry>> {
    let Some(text) = read_text(file)? else {
        return Ok(Vec::new());
    };
    if text.trim().is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let (mut items, complete) = parse_recent(&text);
    if items.is_empty() && !complete {
        return Err(damaged(file));
    }
    items.sort_by_key(|item| std::cmp::Reverse(item.used));
    let mut seen = HashSet::new();
    let reach = network::Reach::now();
    Ok(items
        .into_iter()
        .filter(|item| !item.private)
        .filter_map(|item| uri_to_path(&item.uri))
        .filter(|path| seen.insert(path.clone()))
        .filter_map(|path| match reach.root(&path) {
            None => entry::read(path).ok(),
            Some(root) => {
                network::within(&root, network::PATIENCE, move || entry::read(path).ok())?
            }
        })
        .filter(|entry| !matches!(entry.kind, Kind::Directory | Kind::BrokenLink))
        .take(limit)
        .collect())
}

pub fn add_recent(file: &Path, path: &Path, mime: &str) -> Result<()> {
    let path = std::path::absolute(path).at(path)?;
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
    recent::rewrite(file, |text| {
        let text = text.filter(|text| !text.trim().is_empty());
        match text {
            Some(text) => insert_recent(text, &path, mime, &now),
            None => insert_recent(&empty_recent(), &path, mime, &now),
        }
    })
}

fn empty_recent() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\"\n      \
         xmlns:bookmark=\"{BOOKMARK_NAMESPACE}\"\n      xmlns:mime=\"{MIME_NAMESPACE}\"\n>\n</xbel>\n"
    )
}

struct Stamp<'a> {
    mime: &'a str,
    now: &'a str,
    bookmark_namespace: String,
    mime_namespace: String,
}

impl Stamp<'_> {
    fn mime_type(&self) -> String {
        let mime = match self.mime.trim() {
            "" => "application/octet-stream",
            mime => mime,
        };
        format!(
            "<mime:mime-type{} type=\"{}\"/>",
            self.mime_namespace,
            escape(mime)
        )
    }

    fn application(&self) -> String {
        format!(
            "<bookmark:application{} name=\"{APPLICATION}\" exec=\"&apos;{APPLICATION} %u&apos;\" \
             modified=\"{}\" count=\"1\"/>",
            self.bookmark_namespace, self.now
        )
    }

    fn applications(&self) -> String {
        format!(
            "<bookmark:applications{}>\n          {}\n        </bookmark:applications>",
            self.bookmark_namespace,
            self.application()
        )
    }

    fn metadata_content(&self) -> String {
        format!(
            "\n        {}\n        {}\n      ",
            self.mime_type(),
            self.applications()
        )
    }

    fn metadata(&self) -> String {
        format!(
            "<metadata owner=\"{FREEDESKTOP}\">{}</metadata>",
            self.metadata_content()
        )
    }

    fn info(&self) -> String {
        format!("<info>\n      {}\n    </info>", self.metadata())
    }

    fn bookmark(&self, uri: &str) -> String {
        format!(
            "<bookmark href=\"{0}\" added=\"{1}\" modified=\"{1}\" visited=\"{1}\">\n    {2}\n  </bookmark>",
            escape(uri),
            self.now,
            self.info()
        )
    }
}

fn retag(tag: &BytesStart, updates: &[(&str, &str)], closed: bool) -> Option<String> {
    let mut text = format!("<{}", tag.name().as_ref());
    let mut pending: Vec<(&str, &str)> = updates.to_vec();
    for attribute in tag.attributes() {
        let attribute = attribute.ok()?;
        let key = attribute.key.as_ref();
        let value = match pending.iter().position(|(name, _)| *name == key) {
            Some(index) => escape(pending.remove(index).1).into_owned(),
            None => attribute.value.to_string(),
        };
        let quote = if value.contains('"') { '\'' } else { '"' };
        text.push_str(&format!(" {key}={quote}{value}{quote}"));
    }
    for (key, value) in pending {
        text.push_str(&format!(" {key}=\"{}\"", escape(value)));
    }
    text.push_str(if closed { "/>" } else { ">" });
    Some(text)
}

fn position(reader: &Reader<&[u8]>) -> usize {
    usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX)
}

fn insert_recent(text: &str, path: &Path, mime: &str, now: &str) -> Option<String> {
    let mut reader = Reader::from_str(text);
    let mut depth = 0_usize;
    let mut stamp = Stamp {
        mime,
        now,
        bookmark_namespace: String::new(),
        mime_namespace: String::new(),
    };
    let mut found: Option<Range<usize>> = None;
    let mut open = false;
    let mut root: Option<(Range<usize>, Option<String>)> = None;
    loop {
        let start = position(&reader);
        let event = reader.read_event().ok()?;
        let end = position(&reader);
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    declare(&tag, &mut stamp)?;
                } else if depth == 1 && found.is_none() && names(&tag, path) {
                    found = Some(start..end);
                    open = true;
                }
                depth += 1;
            }
            Event::Empty(tag) => {
                if depth == 0 {
                    declare(&tag, &mut stamp)?;
                    root = Some((start..end, Some(retag(&tag, &[], false)?)));
                } else if depth == 1 && found.is_none() && names(&tag, path) {
                    found = Some(start..end);
                }
            }
            Event::End(_) => {
                depth = depth.checked_sub(1)?;
                if depth == 1
                    && open
                    && let Some(range) = &mut found
                {
                    range.end = end;
                    open = false;
                }
                if depth == 0 {
                    root = Some((start..end, None));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let (root, reopened) = root.filter(|_| depth == 0)?;
    if let Some(range) = found {
        let updated = update_recent(text.get(range.clone())?, &stamp)?;
        return Some([text.get(..range.start)?, &updated, text.get(range.end..)?].concat());
    }
    let item = stamp.bookmark(&path_to_uri(path));
    let before = text.get(..root.start)?;
    let after = text.get(root.end..)?;
    Some(match reopened {
        Some(tag) => format!("{before}{tag}\n  {item}\n</xbel>{after}"),
        None => {
            let closing = text.get(root)?;
            let body = before.trim_end_matches([' ', '\t']);
            let gap = if body.ends_with('\n') { "" } else { "\n" };
            format!("{body}{gap}  {item}\n{closing}{after}")
        }
    })
}

fn declare(root: &BytesStart, stamp: &mut Stamp) -> Option<()> {
    if root.name().as_ref() != "xbel" {
        return None;
    }
    if attribute(root, "xmlns:bookmark").is_none() {
        stamp.bookmark_namespace = format!(" xmlns:bookmark=\"{BOOKMARK_NAMESPACE}\"");
    }
    if attribute(root, "xmlns:mime").is_none() {
        stamp.mime_namespace = format!(" xmlns:mime=\"{MIME_NAMESPACE}\"");
    }
    Some(())
}

fn names(tag: &BytesStart, path: &Path) -> bool {
    tag.local_name().as_ref() == "bookmark"
        && attribute(tag, "href")
            .and_then(|uri| uri_to_path(&uri))
            .is_some_and(|found| found == path)
}

#[derive(Default)]
struct Seen {
    info: bool,
    metadata: bool,
    mime: bool,
    applications: bool,
    application: bool,
}

fn update_recent(element: &str, stamp: &Stamp) -> Option<String> {
    let mut reader = Reader::from_str(element);
    let mut output = String::with_capacity(element.len() + 512);
    let mut seen = Seen::default();
    let mut stack: Vec<String> = Vec::new();
    loop {
        let start = position(&reader);
        let event = reader.read_event().ok()?;
        let raw = element.get(start..position(&reader))?;
        let (tag, closed) = match event {
            Event::Start(tag) => (tag, false),
            Event::Empty(tag) => (tag, true),
            Event::End(_) => {
                let name = stack.pop()?;
                let parents: Vec<&str> = stack.iter().map(String::as_str).collect();
                output.push_str(&closing_additions(&parents, &name, &mut seen, stamp));
                output.push_str(raw);
                continue;
            }
            Event::Eof => break,
            _ => {
                output.push_str(raw);
                continue;
            }
        };
        let mut name = tag.local_name().as_ref().to_string();
        let parents: Vec<&str> = stack.iter().map(String::as_str).collect();
        let mut expand = |content: String| -> Option<()> {
            output.push_str(&retag(&tag, &[], false)?);
            output.push_str(&content);
            output.push_str(&format!("</{}>", tag.name().as_ref()));
            Some(())
        };
        match (parents.as_slice(), name.as_str()) {
            ([], "bookmark") => {
                let updates = [("modified", stamp.now), ("visited", stamp.now)];
                output.push_str(&retag(&tag, &updates, false)?);
                if closed {
                    output.push_str(&format!("\n    {}\n  ", stamp.info()));
                    output.push_str(&format!("</{}>", tag.name().as_ref()));
                }
            }
            (["bookmark"], "info") if !seen.info => {
                seen.info = true;
                if closed {
                    seen.metadata = true;
                    expand(format!("\n      {}\n    ", stamp.metadata()))?;
                } else {
                    output.push_str(raw);
                }
            }
            (["bookmark", "info"], "metadata")
                if !seen.metadata && attribute(&tag, "owner").as_deref() == Some(FREEDESKTOP) =>
            {
                seen.metadata = true;
                name = "metadata:freedesktop".into();
                if closed {
                    expand(stamp.metadata_content())?;
                } else {
                    output.push_str(raw);
                }
            }
            (["bookmark", "info", "metadata:freedesktop"], "mime-type") => {
                seen.mime = true;
                match stamp.mime.trim() {
                    "" => output.push_str(raw),
                    mime => output.push_str(&retag(&tag, &[("type", mime)], closed)?),
                }
            }
            (["bookmark", "info", "metadata:freedesktop"], "applications")
                if !seen.applications =>
            {
                seen.applications = true;
                if closed {
                    seen.application = true;
                    expand(format!("\n          {}\n        ", stamp.application()))?;
                } else {
                    output.push_str(raw);
                }
            }
            (["bookmark", "info", "metadata:freedesktop", "applications"], "application")
                if attribute(&tag, "name").as_deref() == Some(APPLICATION) =>
            {
                seen.application = true;
                let count = attribute(&tag, "count")
                    .and_then(|count| count.trim().parse::<u64>().ok())
                    .unwrap_or(0)
                    .saturating_add(1)
                    .to_string();
                let updates = [("modified", stamp.now), ("count", count.as_str())];
                output.push_str(&retag(&tag, &updates, closed)?);
            }
            _ => output.push_str(raw),
        }
        if !closed {
            stack.push(name);
        }
    }
    stack.is_empty().then_some(output)
}

fn closing_additions(parents: &[&str], name: &str, seen: &mut Seen, stamp: &Stamp) -> String {
    match (parents, name) {
        (["bookmark", "info", "metadata:freedesktop"], "applications") if !seen.application => {
            seen.application = true;
            format!("  {}\n        ", stamp.application())
        }
        (["bookmark", "info"], "metadata:freedesktop") => {
            let mut text = String::new();
            if !seen.mime {
                text.push_str(&format!("  {}\n      ", stamp.mime_type()));
            }
            if !seen.applications {
                text.push_str(&format!("  {}\n      ", stamp.applications()));
            }
            text
        }
        (["bookmark"], "info") if !seen.metadata => {
            seen.metadata = true;
            format!("  {}\n    ", stamp.metadata())
        }
        ([], "bookmark") if !seen.info => format!("  {}\n  ", stamp.info()),
        _ => String::new(),
    }
}

pub fn templates(folder: &Path) -> Vec<PathBuf> {
    let (mut files, folders) = template_level(folder);
    for folder in folders {
        files.extend(template_level(&folder).0);
    }
    files
}

fn template_level(folder: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut items: Vec<(String, PathBuf, bool)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|item| !item.file_name().as_bytes().starts_with(b"."))
        .filter_map(|item| {
            let path = item.path();
            let kind = fs::metadata(&path).ok()?;
            let name = item.file_name().to_string_lossy().to_lowercase();
            (kind.is_file() || kind.is_dir()).then(|| (name, path, kind.is_dir()))
        })
        .collect();
    items.sort();
    let (folders, files): (Vec<_>, Vec<_>) = items.into_iter().partition(|item| item.2);
    let paths = |items: Vec<(String, PathBuf, bool)>| {
        items
            .into_iter()
            .map(|(_, path, _)| path)
            .collect::<Vec<_>>()
    };
    (paths(files), paths(folders))
}

pub fn path_to_uri(path: &Path) -> String {
    let absolute = std::path::absolute(path);
    let path = match &absolute {
        Ok(absolute) if !path.is_absolute() => absolute.as_path(),
        _ => path,
    };
    format!(
        "file://{}",
        network::escape_path(path.as_os_str().as_bytes())
    )
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let scheme = uri.get(..5)?;
    if !scheme.eq_ignore_ascii_case("file:") {
        return None;
    }
    let rest = &uri[5..];
    let path = match rest.strip_prefix("//") {
        Some(rest) => {
            let (host, path) = rest.split_at(rest.find('/')?);
            if !is_this_computer(host) {
                return None;
            }
            path
        }
        None => rest,
    };
    let path = path.split(['?', '#']).next()?;
    if !path.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((byte, tail)) = rest.split_first() {
        rest = tail;
        let byte = if *byte == b'%' {
            let code = std::str::from_utf8(rest.get(..2)?).ok()?;
            if !code.bytes().all(|digit| digit.is_ascii_hexdigit()) {
                return None;
            }
            rest = &rest[2..];
            match u8::from_str_radix(code, 16).ok()? {
                b'/' => return None,
                byte => byte,
            }
        } else {
            *byte
        };
        if byte == 0 {
            return None;
        }
        bytes.push(byte);
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

fn is_this_computer(host: &str) -> bool {
    host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || fs::read_to_string("/proc/sys/kernel/hostname")
            .is_ok_and(|name| name.trim().eq_ignore_ascii_case(host))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::thread;
    use tempfile::tempdir;

    fn odd(bytes: &[u8]) -> PathBuf {
        PathBuf::from(OsString::from_vec(bytes.to_vec()))
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn user_dirs_handles_home_quotes_escapes_and_comments() {
        let text = r#"
# comment
XDG_DESKTOP_DIR="$HOME/Desktop"
  XDG_DOWNLOAD_DIR = "$HOME/My \"odd\" \$folder"
XDG_MUSIC_DIR="/srv/music/"
XDG_PICTURES_DIR='${HOME}/Pic tures'
XDG_VIDEOS_DIR=$HOME/Videos # trailing
XDG_TEMPLATES_DIR="$HOME/"
XDG_DOCUMENTS_DIR="relative/path"
XDG_PUBLICSHARE_DIR="$HOMEBREW/x"
XDG__DIR="/x"
NOT_A_DIR="/x"
garbage
XDG_DESKTOP_DIR="$HOME/Later"
"#;
        let dirs = parse_user_dirs(text, Path::new("/home/me"));
        let expected = [
            ("DESKTOP", "/home/me/Later"),
            ("DOWNLOAD", "/home/me/My \"odd\" $folder"),
            ("MUSIC", "/srv/music"),
            ("PICTURES", "/home/me/Pic tures"),
            ("VIDEOS", "/home/me/Videos"),
            ("TEMPLATES", "/home/me"),
        ]
        .map(|(key, path)| (key.to_string(), PathBuf::from(path)));
        assert_eq!(dirs, expected);
        assert!(parse_user_dirs("", Path::new("/home/me")).is_empty());
    }

    #[test]
    fn user_dirs_keep_raw_bytes() {
        let dirs = user_dirs(
            b"XDG_MUSIC_DIR=\"$HOME/m\xffusic\"\nXDG_VIDEOS_DIR=\"unclosed",
            Path::new("/h"),
        );
        assert_eq!(dirs, [("MUSIC".to_string(), odd(b"/h/m\xffusic"))]);
    }

    #[test]
    fn folders_are_ordered_labelled_and_skip_missing_or_home() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        for name in [
            "Desktop",
            "Dokumente",
            "Music",
            "Videos",
            "Public",
            "Templates",
        ] {
            fs::create_dir(home.join(name)).unwrap();
        }
        fs::write(home.join("Pictures"), "").unwrap();
        let text = b"XDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\nXDG_TEMPLATES_DIR=\"$HOME/\"\nXDG_VIDEOS_DIR=\"$HOME/Music\"\n";
        let places = folders_in(home, text, |path| path.is_dir());
        let found: Vec<(&str, &str)> = places
            .iter()
            .map(|place| (place.label.as_str(), place.icon.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("Home", "user-home"),
                ("Desktop", "user-desktop"),
                ("Dokumente", "folder-documents"),
                ("Music", "folder-music"),
                ("Public", "folder-publicshare"),
            ]
        );
        assert_eq!(places[0].path, home);
        assert_eq!(places[2].path, home.join("Dokumente"));
    }

    #[test]
    fn every_known_folder_has_its_icon() {
        let places = folders_in(Path::new("/h"), b"", |_| true);
        let icons: Vec<&str> = places.iter().map(|place| place.icon.as_str()).collect();
        assert_eq!(
            icons,
            [
                "user-home",
                "user-desktop",
                "folder-documents",
                "folder-download",
                "folder-music",
                "folder-pictures",
                "folder-videos",
                "folder-publicshare",
                "folder-templates"
            ]
        );
        assert_eq!(places[3].path, Path::new("/h/Downloads"));
    }

    #[test]
    fn a_disabled_folder_is_none() {
        let home = Path::new("/h");
        assert_eq!(
            user_dir(home, b"XDG_TEMPLATES_DIR=\"$HOME\"", "TEMPLATES"),
            None
        );
        assert_eq!(
            user_dir(home, b"", "TEMPLATES"),
            Some(PathBuf::from("/h/Templates"))
        );
        assert_eq!(user_dir(home, b"", "UNKNOWN"), None);
    }

    #[test]
    fn uris_match_glib_escaping() {
        let plain = "/!$&'()*+,-./0123456789:=@AZ_az~";
        assert_eq!(path_to_uri(Path::new(plain)), format!("file://{plain}"));
        assert_eq!(
            path_to_uri(Path::new("/ \"#%;<>?[\\]^`{|}\u{e9}\n\t")),
            "file:///%20%22%23%25%3B%3C%3E%3F%5B%5C%5D%5E%60%7B%7C%7D%C3%A9%0A%09"
        );
        assert_eq!(path_to_uri(&odd(b"/a\xff\x01")), "file:///a%FF%01");
        assert_eq!(path_to_uri(Path::new("/")), "file:///");
    }

    #[test]
    fn every_byte_survives_the_round_trip() {
        let bytes: Vec<u8> = std::iter::once(b'/').chain(1..=255).collect();
        let path = odd(&bytes);
        assert_eq!(uri_to_path(&path_to_uri(&path)), Some(path));
    }

    #[test]
    fn relative_paths_become_absolute_uris() {
        let uri = path_to_uri(Path::new("some file"));
        assert!(uri.starts_with("file:///") && uri.ends_with("/some%20file"));
    }

    #[test]
    fn uri_to_path_accepts_and_rejects_like_glib() {
        for (uri, path) in [
            ("file:///a%20b", "/a b"),
            ("file:///a b", "/a b"),
            ("file:/a", "/a"),
            ("FILE:///a", "/a"),
            ("file://localhost/a", "/a"),
            ("file://LOCALHOST/a", "/a"),
            ("file:////a", "//a"),
            ("file:///a?query", "/a"),
            ("file:///a#fragment", "/a"),
            ("file:///\u{e9}", "/\u{e9}"),
            ("file:///a//b/", "/a//b/"),
            ("file:///%c3%A9", "/\u{e9}"),
        ] {
            let found = uri_to_path(uri).unwrap();
            assert_eq!(found.as_os_str(), path, "{uri}");
        }
        for uri in [
            "",
            "file",
            "file:",
            "file://",
            "file:a",
            "file://host",
            "file://some.other.host.invalid/a",
            "file:///a%",
            "file:///a%2",
            "file:///a%zz",
            "file:///a%+1",
            "file:///a%00",
            "file:///a%2Fb",
            "http:///a",
            "sftp://box/a",
            "/plain/path",
            "\u{e9}\u{e9}\u{e9}",
        ] {
            assert_eq!(uri_to_path(uri), None, "{uri}");
        }
    }

    #[test]
    fn bookmarks_keep_order_and_labels() {
        let text = "file:///home/me/A%20b My label with spaces\n\nsftp://box/srv\r\nfile:///c   \nsmb://nas/media Media\n";
        let bookmarks = parse_bookmarks(text);
        let found: Vec<(&str, Option<&str>)> = bookmarks
            .iter()
            .map(|bookmark| (bookmark.uri.as_str(), bookmark.label.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                ("file:///home/me/A%20b", Some("My label with spaces")),
                ("sftp://box/srv", None),
                ("file:///c", None),
                ("smb://nas/media", Some("Media")),
            ]
        );
        assert_eq!(parse_bookmarks(&format_bookmarks(&bookmarks)), bookmarks);
    }

    #[test]
    fn bookmark_titles_and_paths() {
        let bookmark = |uri: &str, label: Option<&str>| Bookmark {
            uri: uri.into(),
            label: label.map(str::to_string),
        };
        assert_eq!(
            Bookmark::for_path(Path::new("/srv/My files")),
            bookmark("file:///srv/My%20files", None)
        );
        let named = bookmark("file:///srv/My%20files", Some("Work"));
        assert_eq!(named.title(), "Work");
        assert_eq!(named.path(), Some(PathBuf::from("/srv/My files")));
        assert_eq!(bookmark("file:///srv/My%20files", None).title(), "My files");
        assert_eq!(bookmark("file:///srv/x", Some("  ")).title(), "x");
        assert_eq!(bookmark("file:///", None).title(), "/");
        let remote = bookmark("sftp://me@box/srv/data", None);
        assert_eq!(remote.path(), None);
        assert_eq!(remote.title(), "data on box");
        assert_eq!(bookmark("sftp://box/", None).title(), "box");
    }

    #[test]
    fn bookmark_file_round_trips_through_missing_folders() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("config/gtk-3.0/bookmarks");
        assert_eq!(read_bookmarks(&file).unwrap(), []);
        let bookmarks = vec![
            Bookmark::for_path(&odd(b"/a \n\xff")),
            Bookmark {
                uri: "smb://nas/two words".into(),
                label: Some("line\nbreak".into()),
            },
            Bookmark {
                uri: "  ".into(),
                label: Some("ignored".into()),
            },
        ];
        write_bookmarks(&file, &bookmarks).unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "file:///a%20%0A%FF\nsmb://nas/two%20words line break\n"
        );
        let read = read_bookmarks(&file).unwrap();
        assert_eq!(read[0].path(), Some(odd(b"/a \n\xff")));
        assert_eq!(names(file.parent().unwrap()), ["bookmarks"]);
        write_bookmarks(&file, &[]).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"");
    }

    #[test]
    fn bookmarks_changed_by_another_program_survive_a_change() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("bookmarks");
        let list = |text: &str| parse_bookmarks(&text.replace(';', "\n"));
        for (before, after, found, expected) in [
            ("/a;/b", "/a;/b;/c", "/a;/b", "/a;/b;/c"),
            ("/a;/b", "/a;/b;/c", "/a;/x;/b;/y", "/a;/x;/b;/y;/c"),
            ("/a;/b", "/b", "/x;/a;/b", "/x;/b"),
            ("/a;/b", "/b;/a", "/b", "/b"),
            ("/a;/b", "/a;/b;/c", "/a A;/b", "/a A;/b;/c"),
            ("/a;/b", "/a Mine;/b", "/a Other;/b", "/a Mine;/b"),
            ("/a;/b", "/b", "/a Other;/b", "/b"),
            ("/a;/a A", "/a;/a A;/b", "/a;/a A", "/a;/a A;/b"),
            ("", "/c", "/c C;/d", "/c;/d"),
        ] {
            write_bookmarks(&file, &list(found)).unwrap();
            let more = change_bookmarks(&file, &list(before), &list(after)).unwrap();
            let read = read_bookmarks(&file).unwrap();
            assert_eq!(read, list(expected), "{before} {after} {found}");
            assert_eq!(more, list(expected) != list(after));
        }
        assert!(change_bookmarks(dir.path(), &[], &list("/a")).is_err());
    }

    #[test]
    fn unreadable_bookmarks_are_an_error_not_an_empty_list() {
        let dir = tempdir().unwrap();
        assert!(matches!(read_bookmarks(dir.path()), Err(Error::Io { .. })));
        let pipe = dir.path().join("bookmarks");
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, rustix::fs::Mode::RUSR).unwrap();
        assert!(matches!(read_bookmarks(&pipe), Err(Error::Io { .. })));
    }

    #[test]
    fn atomic_writes_follow_links_and_keep_the_mode() {
        let dir = tempdir().unwrap();
        let real = dir.path().join("dotfiles/bookmarks");
        fs::create_dir(dir.path().join("dotfiles")).unwrap();
        fs::write(&real, "old").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        let middle = dir.path().join("middle");
        symlink("dotfiles/bookmarks", &middle).unwrap();
        let link = dir.path().join("link");
        symlink(&middle, &link).unwrap();
        write_atomic(&link, b"new", None).unwrap();
        assert_eq!(fs::read(&real).unwrap(), b"new");
        assert_eq!(mode(&real), 0o640);
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(fs::symlink_metadata(&middle).unwrap().is_symlink());
        assert_eq!(names(&dir.path().join("dotfiles")), ["bookmarks"]);

        let dangling = dir.path().join("dangling");
        symlink("made/later", &dangling).unwrap();
        write_atomic(&dangling, b"x", Some(0o600)).unwrap();
        assert_eq!(fs::read(dir.path().join("made/later")).unwrap(), b"x");
        assert_eq!(mode(&dir.path().join("made/later")), 0o600);

        let circle = dir.path().join("circle");
        symlink("circle", &circle).unwrap();
        assert!(matches!(
            write_atomic(&circle, b"x", None),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn a_failed_write_keeps_the_old_file_and_leaves_nothing_behind() {
        let dir = tempdir().unwrap();
        let taken = dir.path().join("taken");
        fs::create_dir(&taken).unwrap();
        fs::write(taken.join("inside"), "keep").unwrap();
        assert!(write_atomic(&taken, b"x", None).is_err());
        assert_eq!(names(dir.path()), ["taken"]);
        assert_eq!(fs::read(taken.join("inside")).unwrap(), b"keep");
        assert!(write_atomic(&taken.join("inside/deeper"), b"x", None).is_err());
        assert_eq!(fs::read(taken.join("inside")).unwrap(), b"keep");
    }

    fn xbel(items: &str) -> String {
        empty_recent().replace("</xbel>", &format!("{items}</xbel>"))
    }

    #[test]
    fn recent_files_are_newest_first_existing_and_unique() {
        let dir = tempdir().unwrap();
        for name in ["a b", "c", "d", "private", "bad-date"] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        fs::create_dir(dir.path().join("folder")).unwrap();
        symlink("nowhere", dir.path().join("broken")).unwrap();
        let uri = |name: &str| path_to_uri(&dir.path().join(name));
        let item = |name: &str, added: &str, modified: &str, visited: &str, extra: &str| {
            format!(
                "<bookmark href=\"{}\" added=\"{added}\" modified=\"{modified}\" visited=\"{visited}\">{extra}</bookmark>\n",
                uri(name)
            )
        };
        let old = "2020-01-01T00:00:00Z";
        let file = dir.path().join("recent.xbel");
        let text = xbel(
            &[
                item("a b", old, "2021-01-01T00:00:00.500000Z", old, ""),
                item("c", old, old, "2023-01-01T00:00:00Z", "<title>C &amp; co</title>"),
                item("d", old, "2022-01-01T02:00:00+02:00", old, ""),
                item("c", old, "2019-01-01T00:00:00Z", old, ""),
                item("gone", old, "2025-01-01T00:00:00Z", old, ""),
                item("broken", old, "2025-01-01T00:00:00Z", old, ""),
                item("folder", old, "2025-01-01T00:00:00Z", old, ""),
                item(
                    "private",
                    old,
                    "2025-01-01T00:00:00Z",
                    old,
                    "<info><metadata owner=\"http://freedesktop.org\"><bookmark:private/></metadata></info>",
                ),
                item("bad-date", "x", "yesterday", "", ""),
                "<bookmark href=\"https://example.com/\" modified=\"2025-01-01T00:00:00Z\"/>".into(),
                "<bookmark/>".into(),
            ]
            .concat(),
        );
        fs::write(&file, text).unwrap();
        let list = |limit| -> Vec<String> {
            read_recent(&file, limit)
                .unwrap()
                .into_iter()
                .map(|entry| entry.name)
                .collect()
        };
        assert_eq!(list(10), ["c", "d", "a b", "bad-date"]);
        assert_eq!(list(2), ["c", "d"]);
        assert!(list(0).is_empty());
    }

    #[test]
    fn missing_empty_and_damaged_recent_files() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("recent.xbel");
        assert!(read_recent(&file, 5).unwrap().is_empty());
        fs::write(&file, "").unwrap();
        assert!(read_recent(&file, 5).unwrap().is_empty());
        fs::write(&file, empty_recent()).unwrap();
        assert!(read_recent(&file, 5).unwrap().is_empty());
        for bad in [
            &b"not xml"[..],
            b"<html></html>",
            b"<xbel",
            b"<xbel>\xff</xbel>",
        ] {
            fs::write(&file, bad).unwrap();
            assert!(read_recent(&file, 5).is_err());
            assert!(add_recent(&file, Path::new("/a"), "text/plain").is_err());
            assert_eq!(fs::read(&file).unwrap(), bad);
        }
    }

    #[test]
    fn a_cut_off_recent_file_still_lists_what_is_there() {
        let dir = tempdir().unwrap();
        let known = dir.path().join("known");
        fs::write(&known, "").unwrap();
        let file = dir.path().join("recent.xbel");
        let text = format!(
            "<xbel><bookmark href=\"{}\" modified=\"2020-01-01T00:00:00Z\"/><bookmark hr",
            path_to_uri(&known)
        );
        fs::write(&file, &text).unwrap();
        assert_eq!(read_recent(&file, 5).unwrap().len(), 1);
        assert!(add_recent(&file, &known, "text/plain").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn adding_creates_the_file_and_counts_repeated_use() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("share/recent.xbel");
        let path = dir.path().join("it's & <odd>.txt");
        fs::write(&path, "").unwrap();
        add_recent(&file, &path, "text/plain").unwrap();
        assert_eq!(mode(&file), 0o600);
        let first = fs::read_to_string(&file).unwrap();
        assert!(first.contains("count=\"1\""));
        assert!(first.contains("<mime:mime-type type=\"text/plain\"/>"));
        assert!(first.contains("exec=\"&apos;zestfiles %u&apos;\""));
        assert!(first.contains("it&apos;s%20&amp;%20%3Codd%3E.txt"));
        add_recent(&file, &path, "text/markdown").unwrap();
        let second = fs::read_to_string(&file).unwrap();
        assert!(second.contains("count=\"2\""));
        assert!(second.contains("type=\"text/markdown\""));
        assert!(!second.contains("text/plain"));
        assert_eq!(second.matches("<bookmark ").count(), 1);
        let other = dir.path().join("other");
        fs::write(&other, "").unwrap();
        add_recent(&file, &other, "").unwrap();
        assert!(
            fs::read_to_string(&file)
                .unwrap()
                .contains("application/octet-stream")
        );
        let recent = read_recent(&file, 9).unwrap();
        assert_eq!(recent[0].path, other);
        assert_eq!(recent[1].path, path);
    }

    const FOREIGN: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- kept -->
<xbel version="1.0"
      xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks"
      xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info"
>
  <bookmark href="file:///data/a%20b.txt" added="2020-01-01T00:00:00Z" modified="2020-01-01T00:00:00Z" visited="2020-01-01T00:00:00Z" id='say "hi"'>
    <title>Title &amp; more</title>
    <desc><![CDATA[raw <text>]]></desc>
    <info>
      <metadata owner="http://example.org"><own:thing xmlns:own="urn:x"/></metadata>
      <metadata owner="http://freedesktop.org">
        <mime:mime-type type="text/x-old"/>
        <bookmark:groups>
          <bookmark:group>Office</bookmark:group>
        </bookmark:groups>
        <bookmark:applications>
          <bookmark:application name="gedit" exec="&apos;gedit %u&apos;" modified="2020-01-01T00:00:00Z" count="7"/>
        </bookmark:applications>
      </metadata>
    </info>
  </bookmark>
  <bookmark href="file:///data/other" added="2020-01-01T00:00:00Z" modified="2020-01-01T00:00:00Z" visited="2020-01-01T00:00:00Z"/>
</xbel>
"#;

    const NOW: &str = "2026-02-03T04:05:06.000000Z";

    #[test]
    fn updating_changes_only_the_matching_bookmark() {
        let updated =
            insert_recent(FOREIGN, Path::new("/data/a b.txt"), "text/plain", NOW).unwrap();
        let expected = FOREIGN
            .replacen(
                "modified=\"2020-01-01T00:00:00Z\" visited=\"2020-01-01T00:00:00Z\" id",
                &format!("modified=\"{NOW}\" visited=\"{NOW}\" id"),
                1,
            )
            .replace("text/x-old", "text/plain")
            .replace(
                "count=\"7\"/>\n        </bookmark:applications>",
                &format!(
                    "count=\"7\"/>\n          <bookmark:application name=\"zestfiles\" exec=\"&apos;zestfiles %u&apos;\" modified=\"{NOW}\" count=\"1\"/>\n        </bookmark:applications>"
                ),
            );
        assert_eq!(updated, expected);
        assert!(parse_recent(&updated).1);
        let kept = insert_recent(&updated, Path::new("/data/a b.txt"), "", NOW).unwrap();
        assert_eq!(kept, updated.replace("count=\"1\"", "count=\"2\""));
    }

    #[test]
    fn adding_a_new_bookmark_keeps_every_other_byte() {
        let updated = insert_recent(FOREIGN, Path::new("/data/new"), "text/plain", NOW).unwrap();
        let split = FOREIGN.find("</xbel>").unwrap();
        assert!(updated.starts_with(&FOREIGN[..split]));
        assert!(updated.ends_with("  </bookmark>\n</xbel>\n"));
        let (items, complete) = parse_recent(&updated);
        assert!(complete);
        assert_eq!(items.len(), 3);
        assert_eq!(items[2].uri, "file:///data/new");
    }

    #[test]
    fn missing_parts_of_a_bookmark_are_filled_in() {
        let path = Path::new("/x");
        let owner = "owner=\"http://freedesktop.org\"";
        for content in [
            "<bookmark href=\"file:///x\"/>".to_string(),
            "<bookmark href=\"file:///x\"></bookmark>".to_string(),
            "<bookmark href=\"file:///x\"><title>t</title></bookmark>".to_string(),
            "<bookmark href=\"file:///x\"><info/></bookmark>".to_string(),
            "<bookmark href=\"file:///x\"><info></info></bookmark>".to_string(),
            "<bookmark href=\"file:///x\"><info><metadata owner=\"other\"/></info></bookmark>"
                .to_string(),
            format!("<bookmark href=\"file:///x\"><info><metadata {owner}/></info></bookmark>"),
            format!(
                "<bookmark href=\"file:///x\"><info><metadata {owner}></metadata></info></bookmark>"
            ),
            format!(
                "<bookmark href=\"file:///x\"><info><metadata {owner}><bookmark:applications/></metadata></info></bookmark>"
            ),
            format!(
                "<bookmark href=\"file:///x\"><info><metadata {owner}><mime:mime-type type=\"a/b\"/><bookmark:applications></bookmark:applications></metadata></info></bookmark>"
            ),
            format!(
                "<bookmark href=\"file:///x\"><info><metadata {owner}><mime:mime-type type=\"a/b\"></mime:mime-type><bookmark:applications><bookmark:application name=\"zestfiles\" count=\"junk\"></bookmark:application></bookmark:applications></metadata></info></bookmark>"
            ),
        ] {
            let updated = insert_recent(&xbel(&content), path, "text/plain", NOW).unwrap();
            let (items, complete) = parse_recent(&updated);
            assert!(complete, "{updated}");
            assert_eq!(items.len(), 1, "{updated}");
            assert_eq!(items[0].used, timestamp(NOW));
            for part in [
                "<info>",
                owner,
                "type=\"text/plain\"",
                "name=\"zestfiles\"",
                "count=\"1\"",
                "<mime:mime-type",
                "<bookmark:applications>",
            ] {
                assert_eq!(updated.matches(part).count(), 1, "{part} in {updated}");
            }
        }
    }

    #[test]
    fn a_root_without_content_or_namespaces_is_completed() {
        let updated =
            insert_recent("<xbel version=\"1.0\"/>", Path::new("/x"), "a/b", NOW).unwrap();
        assert!(updated.starts_with("<xbel version=\"1.0\">"));
        assert!(updated.contains("<mime:mime-type xmlns:mime="));
        assert!(updated.contains("<bookmark:applications xmlns:bookmark="));
        assert_eq!(parse_recent(&updated).0.len(), 1);
        assert!(parse_recent(&updated).1);
        assert_eq!(insert_recent("<other/>", Path::new("/x"), "a/b", NOW), None);
        assert_eq!(insert_recent("<xbel>", Path::new("/x"), "a/b", NOW), None);
        assert_eq!(
            insert_recent(
                "<xbel><bookmark href=\"file:///x\" added=\"1\" added=\"2\"/></xbel>",
                Path::new("/x"),
                "a/b",
                NOW
            ),
            None
        );
    }

    #[test]
    fn odd_names_are_recorded_exactly() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("recent.xbel");
        let path = dir.path().join(odd(b"-n\xff\n\"'&%"));
        fs::write(&path, "").unwrap();
        add_recent(&file, &path, "text/\"x\"").unwrap();
        add_recent(&file, &path, "text/\"x\"").unwrap();
        let recent = read_recent(&file, 5).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].path, path);
    }

    #[test]
    fn parallel_additions_lose_nothing() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("recent.xbel");
        thread::scope(|scope| {
            for index in 0..12 {
                let file = &file;
                let path = dir.path().join(index.to_string());
                scope.spawn(move || {
                    fs::write(&path, "").unwrap();
                    add_recent(file, &path, "text/plain").unwrap();
                });
            }
        });
        assert_eq!(read_recent(&file, 50).unwrap().len(), 12);
    }

    #[test]
    fn clearing_empties_the_list_and_ignores_a_missing_file() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("recent.xbel");
        clear_recent(&file).unwrap();
        assert!(!file.exists());
        fs::write(&file, FOREIGN).unwrap();
        clear_recent(&file).unwrap();
        assert_eq!(mode(&file), 0o600);
        let (items, complete) = parse_recent(&fs::read_to_string(&file).unwrap());
        assert!(items.is_empty() && complete);
        assert_eq!(parse_recent(&empty_recent()).0.len(), 0);
        assert!(parse_recent(&empty_recent()).1);
    }

    #[test]
    fn templates_are_sorted_files_from_two_levels() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("office/deeper")).unwrap();
        fs::create_dir(root.join(".hidden-folder")).unwrap();
        for name in [
            "b.txt",
            "A.md",
            ".hidden",
            "office/sheet.ods",
            "office/.secret",
            "office/deeper/too-deep",
            ".hidden-folder/x",
        ] {
            fs::write(root.join(name), "").unwrap();
        }
        symlink(root.join("b.txt"), root.join("link.txt")).unwrap();
        symlink("nowhere", root.join("broken")).unwrap();
        assert_eq!(
            templates(root),
            ["A.md", "b.txt", "link.txt", "office/sheet.ods"].map(|name| root.join(name))
        );
        assert!(templates(&root.join("missing")).is_empty());
        assert!(templates(&root.join("b.txt")).is_empty());
    }
}
