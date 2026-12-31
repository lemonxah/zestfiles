pub(crate) mod disks;
mod documents;
mod form;
mod index;
pub(crate) mod office;
#[cfg(test)]
#[path = "search/tests.rs"]
mod parts;
mod saved;
mod stream;

pub use form::{Form, Period, Scope, is_bad_date, is_bad_size};
pub use index::{NoIndex, Source};
pub use saved::{Change as SearchChange, SavedSearch, change_searches, read_searches};

use crate::network::{PATIENCE, Reach, within};
use crate::{Control, Entry, Error, IoContext, Kind, Result, entry};
use disks::Disks;
use documents::{Reading, Text};
use index::Index;
use regex::bytes::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, FileType, OpenOptions};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use unicode_normalization::UnicodeNormalization;

const MAX_TEXT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_HIDDEN_LIST_BYTES: u64 = 1024 * 1024;
const MAX_LINE_CHARS: usize = 200;
const LEAD_CHARS: usize = 40;
const BATCH: usize = 200;
const INTERVAL: Duration = Duration::from_millis(50);
const CHUNK: usize = 32;
const CHECK_BYTES: usize = 1024 * 1024;
const WAITING_CHUNKS: usize = 512;
const MOST_RESULTS: usize = 100_000;
const FILE_LIMIT: Duration = Duration::from_secs(20);

const DOCUMENT_MIMES: &[&str] = &[
    "application/epub+zip",
    "application/msword",
    "application/pdf",
    "application/postscript",
    "application/rtf",
    "application/vnd.apple.",
    "application/vnd.ms-excel",
    "application/vnd.ms-powerpoint",
    "application/vnd.ms-word",
    "application/vnd.oasis.opendocument.",
    "application/vnd.openxmlformats-officedocument.",
    "application/x-abiword",
    "application/x-fictionbook+xml",
    "application/x-mobipocket-ebook",
    "image/vnd.djvu",
    "text/csv",
    "text/markdown",
    "text/plain",
    "text/richtext",
    "text/rtf",
    "text/tab-separated-values",
    "text/x-log",
    "text/x-readme",
    "text/x-tex",
];
const DOCUMENT_EXTENSIONS: &[&str] = &[
    "abw", "adoc", "azw", "azw3", "csv", "djvu", "doc", "docm", "docx", "dot", "dotx", "epub",
    "fb2", "fodp", "fods", "fodt", "log", "markdown", "md", "mobi", "numbers", "odg", "odp", "ods",
    "odt", "org", "otp", "ots", "ott", "pages", "pdf", "pot", "potx", "pps", "ppsx", "ppt", "pptm",
    "pptx", "ps", "rst", "rtf", "tex", "text", "tsv", "txt", "xls", "xlsb", "xlsm", "xlsx", "xlt",
    "xltx", "xps",
];
const IMAGE_EXTENSIONS: &[&str] = &[
    "ai", "apng", "arw", "avif", "bmp", "cr2", "cr3", "cur", "dds", "dng", "emf", "eps", "exr",
    "gif", "hdr", "heic", "heif", "ico", "jfif", "jp2", "jpe", "jpeg", "jpg", "jxl", "kra", "nef",
    "orf", "pbm", "pcx", "pgm", "png", "pnm", "ppm", "psd", "qoi", "raf", "rw2", "svg", "svgz",
    "tga", "tif", "tiff", "webp", "wmf", "xbm", "xcf", "xpm",
];
const AUDIO_EXTENSIONS: &[&str] = &[
    "aac", "ac3", "aif", "aiff", "alac", "amr", "ape", "au", "caf", "dts", "flac", "m3u", "m3u8",
    "m4a", "m4b", "mid", "midi", "mka", "mp2", "mp3", "mpc", "oga", "ogg", "opus", "pls", "ra",
    "tta", "wav", "wma", "wv",
];
const VIDEO_EXTENSIONS: &[&str] = &[
    "3g2", "3gp", "asf", "avi", "divx", "f4v", "flv", "m2ts", "m2v", "m4v", "mkv", "mov", "mp4",
    "mpe", "mpeg", "mpg", "mts", "mxf", "ogm", "ogv", "rm", "rmvb", "vob", "webm", "wmv",
];
const ARCHIVE_MIMES: &[&str] = &[
    "application/bzip2",
    "application/gzip",
    "application/java-archive",
    "application/vnd.android.package-archive",
    "application/vnd.debian.binary-package",
    "application/vnd.efi.iso",
    "application/vnd.ms-cab-compressed",
    "application/vnd.rar",
    "application/x-7z-compressed",
    "application/x-archive",
    "application/x-bzip",
    "application/x-cd-image",
    "application/x-compress",
    "application/x-cpio",
    "application/x-lha",
    "application/x-lz4",
    "application/x-lzip",
    "application/x-lzma",
    "application/x-rar",
    "application/x-rpm",
    "application/x-tar",
    "application/x-xz",
    "application/zip",
    "application/zlib",
    "application/zstd",
];
const ARCHIVE_EXTENSIONS: &[&str] = &[
    "7z", "ace", "apk", "ar", "arj", "br", "bz", "bz2", "cab", "cbr", "cbz", "cpio", "deb", "gz",
    "iso", "jar", "lha", "lz", "lz4", "lzh", "lzma", "lzo", "rar", "rpm", "squashfs", "tar", "tbz",
    "tbz2", "tgz", "tlz", "txz", "tzst", "war", "xz", "z", "zip", "zst",
];
const CODE_MIMES: &[&str] = &[
    "application/ecmascript",
    "application/javascript",
    "application/json",
    "application/sql",
    "application/toml",
    "application/typescript",
    "application/x-awk",
    "application/x-csh",
    "application/x-perl",
    "application/x-php",
    "application/x-ruby",
    "application/x-shellscript",
    "application/x-yaml",
    "application/xml",
    "application/yaml",
    "text/css",
    "text/html",
    "text/javascript",
    "text/rust",
    "text/vnd.trolltech.linguist",
    "text/x-c++",
    "text/x-chdr",
    "text/x-cmake",
    "text/x-common-lisp",
    "text/x-crystal",
    "text/x-csharp",
    "text/x-csrc",
    "text/x-dart",
    "text/x-dsrc",
    "text/x-elixir",
    "text/x-emacs-lisp",
    "text/x-erlang",
    "text/x-fortran",
    "text/x-go",
    "text/x-groovy",
    "text/x-haskell",
    "text/x-java",
    "text/x-kotlin",
    "text/x-lua",
    "text/x-makefile",
    "text/x-matlab",
    "text/x-meson",
    "text/x-nim",
    "text/x-objc",
    "text/x-ocaml",
    "text/x-pascal",
    "text/x-patch",
    "text/x-python",
    "text/x-qml",
    "text/x-sass",
    "text/x-scala",
    "text/x-scheme",
    "text/x-scss",
    "text/x-sql",
    "text/x-swift",
    "text/x-tcl",
    "text/x-vala",
    "text/x-verilog",
    "text/x-vhdl",
    "text/xml",
];
const CODE_EXTENSIONS: &[&str] = &[
    "asm", "awk", "bash", "bat", "c", "cc", "cfg", "clj", "cmake", "cmd", "conf", "cpp", "cr",
    "cs", "css", "cts", "cu", "cxx", "d", "dart", "diff", "ebuild", "el", "erl", "ex", "exs",
    "f90", "fish", "frag", "fs", "gd", "glsl", "go", "gradle", "groovy", "h", "hcl", "hh", "hlsl",
    "hpp", "hs", "htm", "html", "hxx", "ini", "ino", "ipynb", "java", "jl", "js", "json", "json5",
    "jsx", "kt", "kts", "less", "lisp", "lock", "lua", "m", "mjs", "ml", "mli", "mm", "nim", "nix",
    "pas", "patch", "php", "pl", "pm", "proto", "ps1", "py", "pyi", "qml", "r", "rb", "rkt", "rs",
    "s", "sass", "scala", "scm", "scss", "sh", "sql", "sv", "svelte", "swift", "tcl", "tf", "toml",
    "ts", "tsx", "v", "vala", "vb", "vert", "vhd", "vim", "vue", "wgsl", "xml", "yaml", "yml",
    "zig", "zsh",
];
const CODE_NAMES: &[&str] = &[
    "cmakelists.txt",
    "containerfile",
    "dockerfile",
    "gemfile",
    "jenkinsfile",
    "justfile",
    "makefile",
    "meson.build",
    "pkgbuild",
    "rakefile",
    "vagrantfile",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TypeFilter {
    #[default]
    Any,
    Folders,
    Files,
    Documents,
    Images,
    Audio,
    Video,
    Archives,
    Code,
    Endings,
}

impl TypeFilter {
    pub fn accepts(self, entry: &Entry) -> bool {
        let extension = entry
            .extension()
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let of_type = |mimes: &[&str], extensions: &[&str]| {
            entry.kind == Kind::File
                && (mimes.iter().any(|prefix| entry.mime.starts_with(prefix))
                    || extensions.contains(&extension.as_str()))
        };
        match self {
            Self::Any | Self::Endings => true,
            Self::Folders => entry.is_dir(),
            Self::Files => !entry.is_dir(),
            Self::Documents => of_type(DOCUMENT_MIMES, DOCUMENT_EXTENSIONS),
            Self::Images => {
                of_type(&["image/"], IMAGE_EXTENSIONS) && !entry.mime.starts_with("image/vnd.djvu")
            }
            Self::Audio => of_type(&["audio/"], AUDIO_EXTENSIONS),
            Self::Video => of_type(&["video/"], VIDEO_EXTENSIONS),
            Self::Archives => of_type(ARCHIVE_MIMES, ARCHIVE_EXTENSIONS),
            Self::Code => {
                of_type(CODE_MIMES, CODE_EXTENSIONS)
                    || entry.kind == Kind::File
                        && CODE_NAMES.contains(&entry.name.to_ascii_lowercase().as_str())
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub name: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub contents: bool,
    pub hidden: bool,
    pub recursive: bool,
    pub kind: TypeFilter,
    pub endings: Vec<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub modified_after: Option<SystemTime>,
    pub modified_before: Option<SystemTime>,
}

impl Query {
    pub fn has_text(&self) -> bool {
        !self.text.is_empty() || self.contents && !self.name.is_empty()
    }

    pub fn has_filters(&self) -> bool {
        let kind = match self.kind {
            TypeFilter::Any => false,
            TypeFilter::Endings => !self.endings.is_empty(),
            _ => true,
        };
        kind || self.min_size.is_some()
            || self.max_size.is_some()
            || self.modified_after.is_some()
            || self.modified_before.is_some()
    }

    fn accepts_ending(&self, entry: &Entry) -> bool {
        if self.kind != TypeFilter::Endings || self.endings.is_empty() {
            return true;
        }
        let name = normalized(&entry.name).to_lowercase();
        !entry.is_dir()
            && self
                .endings
                .iter()
                .any(|ending| name.len() > ending.len() && name.ends_with(ending))
    }

    fn accepts(&self, entry: &Entry) -> bool {
        let size = || {
            !entry.is_dir()
                && self.min_size.is_none_or(|least| entry.size >= least)
                && self.max_size.is_none_or(|most| entry.size <= most)
        };
        let time = || {
            entry.modified.is_some_and(|modified| {
                self.modified_after.is_none_or(|after| modified >= after)
                    && self.modified_before.is_none_or(|before| modified <= before)
            })
        };
        self.kind.accepts(entry)
            && self.accepts_ending(entry)
            && (self.min_size.is_none() && self.max_size.is_none() || size())
            && (self.modified_after.is_none() && self.modified_before.is_none() || time())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub entry: Entry,
    pub line: Option<(usize, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Area {
    Folder(PathBuf),
    Disks { index: bool },
}

#[derive(Clone, Debug)]
pub struct Tools {
    pub mountinfo: PathBuf,
    pub plocate: Option<PathBuf>,
    pub database: PathBuf,
    pub pdftotext: Option<PathBuf>,
    pub file_limit: Duration,
    pub most: usize,
}

impl Tools {
    pub fn bare() -> Self {
        Self {
            mountinfo: "/proc/self/mountinfo".into(),
            plocate: None,
            database: "/var/lib/plocate/plocate.db".into(),
            pdftotext: None,
            file_limit: FILE_LIMIT,
            most: MOST_RESULTS,
        }
    }

    pub fn system() -> Self {
        Self {
            plocate: crate::process::find_program("plocate"),
            pdftotext: crate::process::find_program("pdftotext"),
            ..Self::bare()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    Source(Source),
    Hits(Vec<Hit>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub found: usize,
    pub unread: usize,
    pub skipped_pdfs: usize,
    pub silent: usize,
    pub limited: bool,
}

pub(crate) fn pattern_error(source: &regex::Error) -> Error {
    let text = source.to_string();
    let reason = match text.rsplit_once("error: ") {
        Some((_, reason)) => reason.trim(),
        None => text.trim(),
    };
    Error::Invalid(format!("The pattern is not valid: {reason}"))
}

fn compile(pattern: &str, case_sensitive: bool) -> Result<Regex> {
    RegexBuilder::new(pattern)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|source| pattern_error(&source))
}

fn normalized(name: &str) -> Cow<'_, str> {
    if name.is_ascii() {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.nfc().collect())
    }
}

fn push_literal(pattern: &mut String, letter: char) {
    if letter.is_ascii_punctuation() && !matches!(letter, '<' | '>') {
        pattern.push('\\');
    }
    pattern.push(letter);
}

fn glob_pattern(glob: &str) -> Option<String> {
    let mut pattern = String::from(r"(?s)\A(?:");
    let mut letters = glob.chars();
    let mut grouped = false;
    while let Some(letter) = letters.next() {
        match letter {
            '*' => pattern.push_str(".*"),
            '?' => pattern.push('.'),
            '\\' => push_literal(&mut pattern, letters.next().unwrap_or('\\')),
            '{' if !grouped && letters.as_str().contains('}') => {
                grouped = true;
                pattern.push_str("(?:");
            }
            ',' if grouped => pattern.push('|'),
            '}' if grouped => {
                grouped = false;
                pattern.push(')');
            }
            '[' => {
                pattern.push('[');
                let mut letter = letters.next()?;
                if matches!(letter, '!' | '^') {
                    pattern.push('^');
                    letter = letters.next()?;
                }
                loop {
                    match letter {
                        '-' => pattern.push('-'),
                        '\\' => push_literal(&mut pattern, letters.next()?),
                        letter => push_literal(&mut pattern, letter),
                    }
                    letter = letters.next()?;
                    if letter == ']' {
                        break;
                    }
                }
                pattern.push(']');
            }
            letter => push_literal(&mut pattern, letter),
        }
    }
    pattern.push_str(r")\z");
    Some(pattern)
}

#[derive(Debug, Default)]
struct Matcher {
    patterns: Vec<Regex>,
    glob: Option<Regex>,
}

impl Matcher {
    fn new(query: &Query) -> Result<Self> {
        Self::build(&query.text, query, !query.contents)
    }

    fn for_names(query: &Query) -> Result<Self> {
        let text = if query.contents {
            &query.name
        } else {
            &query.text
        };
        Self::build(text, query, true)
    }

    fn build(text: &str, query: &Query, globs: bool) -> Result<Self> {
        let text = normalized(text);
        if query.regex {
            let patterns = if text.is_empty() {
                Vec::new()
            } else {
                vec![compile(&text, query.case_sensitive)?]
            };
            return Ok(Self {
                patterns,
                glob: None,
            });
        }
        let patterns = text
            .split_whitespace()
            .map(|word| compile(&regex::escape(word), query.case_sensitive))
            .collect::<Result<_>>()?;
        let glob = (globs && text.contains(['*', '?', '[']))
            .then(|| glob_pattern(text.trim()))
            .flatten()
            .and_then(|pattern| compile(&pattern, query.case_sensitive).ok());
        Ok(Self { patterns, glob })
    }

    fn matches_everything(&self) -> bool {
        self.patterns.is_empty()
    }

    fn matches_name(&self, name: &OsStr) -> bool {
        let name = name.to_string_lossy();
        let name = normalized(&name);
        self.find(name.as_bytes()).is_some()
            || self
                .glob
                .as_ref()
                .is_some_and(|glob| glob.is_match(name.as_bytes()))
    }

    fn find(&self, text: &[u8]) -> Option<usize> {
        let Some((first, rest)) = self.patterns.split_first() else {
            return Some(0);
        };
        let start = first.find(text)?.start();
        rest.iter()
            .all(|pattern| pattern.is_match(text))
            .then_some(start)
    }
}

fn snippet(line: &[u8], start: usize) -> String {
    let (before, after) = line.split_at(start.min(line.len()));
    let before = String::from_utf8_lossy(before);
    let after = String::from_utf8_lossy(after);
    let before = before.trim_start();
    let lead = before.chars().count();
    let shown = after.trim_end().chars().take(LEAD_CHARS).count();
    let text: String = if lead + shown <= MAX_LINE_CHARS {
        before.chars().chain(after.chars()).collect()
    } else {
        std::iter::once('…')
            .chain(before.chars().skip(lead.saturating_sub(LEAD_CHARS)))
            .chain(after.chars())
            .take(MAX_LINE_CHARS)
            .collect()
    };
    let text: String = text
        .trim()
        .chars()
        .take(MAX_LINE_CHARS)
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect();
    text.trim_end().to_string()
}

fn search_text(
    source: impl Read,
    matcher: &Matcher,
    control: &Control,
) -> Result<Option<(usize, String)>> {
    let mut reader = BufReader::with_capacity(64 * 1024, source.take(MAX_TEXT_BYTES));
    match reader.fill_buf() {
        Ok(start) if !start.contains(&0) => {}
        _ => return Ok(None),
    }
    let mut line = Vec::new();
    let mut unchecked = 0;
    for number in 1.. {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(count) => unchecked += count,
        }
        if unchecked >= CHECK_BYTES {
            unchecked = 0;
            control.check()?;
        }
        let mut text = line.strip_suffix(b"\n").unwrap_or(&line);
        text = text.strip_suffix(b"\r").unwrap_or(text);
        if number == 1 {
            text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
        }
        if let Some(start) = matcher.find(text) {
            return Ok((!text.contains(&0)).then(|| (number, snippet(text, start))));
        }
    }
    Ok(None)
}

fn excluded(root: &Path, real_root: &Path, system: &[&str]) -> Vec<PathBuf> {
    system
        .iter()
        .filter_map(|folder| Path::new(folder).strip_prefix(real_root).ok())
        .filter(|inside| !inside.as_os_str().is_empty())
        .map(|inside| root.join(inside))
        .collect()
}

fn listed_as_hidden(folder: &Path) -> HashSet<Vec<u8>> {
    let mut bytes = Vec::new();
    if let Ok(file) = open(&folder.join(".hidden")) {
        let _ = file.take(MAX_HIDDEN_LIST_BYTES).read_to_end(&mut bytes);
    }
    bytes
        .split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line).to_vec())
        .collect()
}

fn open(path: &Path) -> std::io::Result<fs::File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

#[derive(Debug)]
struct Candidate {
    path: PathBuf,
    hidden: bool,
    listed: bool,
}

#[derive(Debug)]
enum Job {
    Folder(PathBuf),
    Files(Vec<Candidate>),
    Index(Index),
}

#[derive(Debug, Default)]
struct Queue {
    index: Option<Index>,
    files: Vec<Vec<Candidate>>,
    folders: VecDeque<PathBuf>,
    active: usize,
    closed: bool,
}

struct Search {
    root: PathBuf,
    real_root: PathBuf,
    reach: Option<Reach>,
    query: Query,
    matcher: Matcher,
    names: Matcher,
    excluded: HashSet<PathBuf>,
    foreign: HashSet<PathBuf>,
    disks: Option<Disks>,
    walked: HashSet<PathBuf>,
    tools: Tools,
    hidden_lists: Mutex<HashMap<PathBuf, Arc<HashSet<Vec<u8>>>>>,
    sent: AtomicUsize,
    unread: AtomicUsize,
    skipped_pdfs: AtomicUsize,
    silent: Mutex<HashSet<PathBuf>>,
    limited: AtomicBool,
    control: Control,
    queue: Mutex<Queue>,
    changed: Condvar,
}

struct Active<'a>(&'a Search);

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.update(|queue| queue.active -= 1);
    }
}

type Found = Result<Hit>;

impl Search {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut Queue)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    fn next(&self) -> Option<(Job, Active<'_>)> {
        let mut queue = self.lock();
        loop {
            if queue.closed {
                return None;
            }
            let job = if let Some(index) = queue.index.take() {
                Some(Job::Index(index))
            } else {
                match queue.files.pop() {
                    Some(files) => Some(Job::Files(files)),
                    None => queue.folders.pop_front().map(Job::Folder),
                }
            };
            if let Some(job) = job {
                queue.active += 1;
                return Some((job, Active(self)));
            }
            if queue.active == 0 {
                return None;
            }
            queue = self
                .changed
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn work(&self, found: &SyncSender<Found>) {
        while let Some((job, active)) = self.next() {
            let result = match job {
                Job::Folder(folder) => self.scan(&folder, found),
                Job::Files(files) => self.examine(files, found),
                Job::Index(index) => self.look_up(&index, found),
            };
            if result.is_err() {
                self.update(|queue| queue.closed = true);
            }
            drop(active);
        }
    }

    fn reads_contents(&self) -> bool {
        self.query.contents && !self.matcher.matches_everything()
    }

    fn new(root: PathBuf, query: &Query, tools: &Tools, control: &Control) -> Result<Self> {
        Ok(Self {
            matcher: Matcher::new(query)?,
            names: Matcher::for_names(query)?,
            query: query.clone(),
            excluded: HashSet::new(),
            foreign: HashSet::new(),
            disks: None,
            walked: HashSet::new(),
            tools: tools.clone(),
            hidden_lists: Mutex::default(),
            sent: AtomicUsize::new(0),
            unread: AtomicUsize::new(0),
            skipped_pdfs: AtomicUsize::new(0),
            silent: Mutex::default(),
            limited: AtomicBool::new(false),
            control: control.clone(),
            queue: Mutex::default(),
            changed: Condvar::new(),
            real_root: root.clone(),
            reach: None,
            root,
        })
    }

    fn within(root: PathBuf, query: &Query, tools: &Tools, control: &Control) -> Result<Self> {
        let real_root = fs::canonicalize(&root).at(&root)?;
        let mut search = Self::new(root, query, tools, control)?;
        search.excluded = excluded(&search.root, &real_root, &["/proc", "/sys"])
            .into_iter()
            .collect();
        let reach = Reach::of(&fs::read(&tools.mountinfo).unwrap_or_default());
        let far = reach.is_everything_near() || reach.is_far(&real_root);
        search.reach = (!far).then_some(reach);
        search.real_root = real_root;
        Ok(search)
    }

    fn on_disks(query: &Query, tools: &Tools, control: &Control) -> Result<Self> {
        let disks = Disks::read(&fs::read(&tools.mountinfo).at(&tools.mountinfo)?);
        if disks.local.is_empty() {
            return Err(Error::Invalid("No local disk was found".into()));
        }
        let mut search = Self::new(PathBuf::from("/"), query, tools, control)?;
        search.query.recursive = true;
        search.excluded = disks.mounts.clone();
        search.foreign = disks.foreign();
        search.disks = Some(disks);
        Ok(search)
    }

    fn hidden_in(&self, folder: &Path) -> Arc<HashSet<Vec<u8>>> {
        let lists = || {
            self.hidden_lists
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(list) = lists().get(folder) {
            return list.clone();
        }
        let list = Arc::new(listed_as_hidden(folder));
        lists().insert(folder.to_path_buf(), list.clone());
        list
    }

    fn reaches(&self, path: &Path) -> Option<bool> {
        let start = match &self.disks {
            Some(disks) => {
                let disk = disks.of(path)?;
                if self.walked.contains(disk) {
                    return None;
                }
                disk
            }
            None => &self.root,
        };
        let inside = path.strip_prefix(start).ok()?;
        let depth = inside.components().count();
        if depth == 0 || depth > 1 && !self.query.recursive {
            return None;
        }
        let mut folder = start.to_path_buf();
        let mut hidden = false;
        for part in inside.iter() {
            hidden = self.hidden_in(&folder).contains(part.as_bytes());
            if !self.query.hidden && (hidden || part.as_bytes().starts_with(b".")) {
                return None;
            }
            folder.push(part);
        }
        Some(hidden)
    }

    fn is_silent(&self, path: &Path, kind: Option<FileType>) -> bool {
        let far = self.reach.as_ref().and_then(|reach| {
            let place = self.real_root.join(path.strip_prefix(&self.root).ok()?);
            match kind? {
                kind if kind.is_symlink() => reach.root(&place),
                kind if kind.is_dir() => reach.place(&place).filter(|root| *root == place),
                _ => None,
            }
        });
        let Some(root) = far else {
            return false;
        };
        let place = root.clone();
        let answers = within(&root, PATIENCE, move || {
            fs::read_dir(&place).map(|mut items| items.next().is_some())
        });
        if answers.is_none() {
            let mut silent = self.silent.lock().unwrap_or_else(PoisonError::into_inner);
            silent.insert(root);
        }
        answers.is_none()
    }

    fn is_full(&self) -> bool {
        self.lock().closed
    }

    fn look_up(&self, index: &Index, found: &SyncSender<Found>) -> Result<()> {
        let mut chunk = Vec::new();
        let looked = index.names(&self.control, &mut |path| {
            if path
                .file_name()
                .is_some_and(|name| self.names.matches_name(name))
            {
                chunk.push(Candidate {
                    path,
                    hidden: false,
                    listed: true,
                });
            }
            if chunk.len() >= CHUNK {
                let files = std::mem::take(&mut chunk);
                if self.lock().files.len() < WAITING_CHUNKS {
                    self.update(|queue| queue.files.push(files));
                } else {
                    self.examine(files, found)?;
                }
            }
            Ok(!self.is_full())
        });
        match looked {
            Ok(()) => self.examine(chunk, found),
            Err(Error::Cancelled) => Err(Error::Cancelled),
            Err(error) => {
                let _ = found.send(Err(error));
                Err(Error::Cancelled)
            }
        }
    }

    fn scan(&self, folder: &Path, found: &SyncSender<Found>) -> Result<()> {
        self.control.check()?;
        let listing = match fs::read_dir(folder) {
            Ok(listing) => listing,
            Err(source) if folder == self.root => {
                let _ = found.send(Err(source).at(folder));
                return Err(Error::Cancelled);
            }
            Err(_) => return Ok(()),
        };
        let mut items = Vec::new();
        for item in listing.flatten() {
            self.control.check()?;
            let kind = item.file_type().ok();
            items.push((item.file_name(), kind));
        }
        let listed = if items
            .iter()
            .any(|(name, kind)| name == ".hidden" && kind.is_some_and(|kind| kind.is_file()))
        {
            listed_as_hidden(folder)
        } else {
            HashSet::new()
        };
        let mut folders = Vec::new();
        let mut candidates = Vec::new();
        for (name, kind) in items {
            let hidden = listed.contains(name.as_bytes());
            if !self.query.hidden && (hidden || name.as_bytes().starts_with(b".")) {
                continue;
            }
            let path = folder.join(&name);
            if self.foreign.contains(&path) || self.is_silent(&path, kind) {
                continue;
            }
            let is_folder = kind.is_some_and(|kind| kind.is_dir());
            if is_folder && self.query.recursive && !self.excluded.contains(&path) {
                folders.push(path.clone());
            }
            if !(is_folder && self.reads_contents()) && self.names.matches_name(&name) {
                candidates.push(Candidate {
                    path,
                    hidden,
                    listed: false,
                });
            }
        }
        let rest = candidates.split_off(candidates.len().min(CHUNK));
        if !folders.is_empty() || !rest.is_empty() {
            let mut rest = rest.into_iter();
            let chunks: Vec<Vec<Candidate>> = std::iter::from_fn(|| {
                let chunk: Vec<_> = rest.by_ref().take(CHUNK).collect();
                (!chunk.is_empty()).then_some(chunk)
            })
            .collect();
            self.update(|queue| {
                queue.folders.extend(folders);
                queue.files.extend(chunks);
            });
        }
        self.examine(candidates, found)
    }

    fn examine(&self, candidates: Vec<Candidate>, found: &SyncSender<Found>) -> Result<()> {
        for mut candidate in candidates {
            self.control.check()?;
            if candidate.listed {
                match self.reaches(&candidate.path) {
                    Some(hidden) => candidate.hidden = hidden,
                    None => continue,
                }
            }
            let Ok(mut entry) = entry::read(&candidate.path) else {
                continue;
            };
            entry.hidden |= candidate.hidden;
            if !self.query.accepts(&entry) {
                continue;
            }
            let mut line = None;
            if self.reads_contents() {
                if entry.kind != Kind::File {
                    continue;
                }
                let text = Text {
                    matcher: &self.matcher,
                    tools: &self.tools,
                    control: &self.control,
                };
                match text.search(&entry)? {
                    Reading::Found(number, text) => line = Some((number, text)),
                    Reading::Nothing => continue,
                    Reading::Unread => {
                        self.unread.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    Reading::NoProgram => {
                        self.skipped_pdfs.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                }
            }
            if self.sent.fetch_add(1, Ordering::Relaxed) >= self.tools.most {
                self.limited.store(true, Ordering::Relaxed);
                return Err(Error::Cancelled);
            }
            found
                .send(Ok(Hit { entry, line }))
                .map_err(|_| Error::Cancelled)?;
        }
        Ok(())
    }
}

fn collect(
    incoming: &Receiver<Found>,
    control: &Control,
    found: &(dyn Fn(Vec<Hit>) + Sync),
) -> Result<usize> {
    let mut pending = Vec::new();
    let mut total = 0;
    let mut sent: Option<Instant> = None;
    loop {
        let interval = INTERVAL + Duration::from_micros(10) * u32::try_from(total).unwrap_or(0);
        let batch = BATCH.max(total / 8);
        let wait = match sent {
            Some(sent) if !pending.is_empty() => interval.saturating_sub(sent.elapsed()),
            _ => INTERVAL,
        };
        let received = incoming.recv_timeout(wait);
        if control.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let finished = matches!(received, Err(RecvTimeoutError::Disconnected));
        if let Ok(hit) = received {
            pending.push(hit?);
            if pending.len() < batch && sent.is_some_and(|sent| sent.elapsed() < interval) {
                continue;
            }
        }
        if !pending.is_empty() {
            total += pending.len();
            found(std::mem::take(&mut pending));
            sent = Some(Instant::now());
        }
        if finished {
            return Ok(total);
        }
    }
}

impl Search {
    fn start(self, control: &Control, found: &(dyn Fn(Vec<Hit>) + Sync)) -> Result<Outcome> {
        let search = Arc::new(self);
        let (sender, receiver) = sync_channel(BATCH * 4);
        let workers = thread::available_parallelism().map_or(4, |count| count.get().clamp(2, 8));
        let mut started = Ok(());
        let mut running = 0;
        for _ in 0..workers {
            let (search, sender) = (search.clone(), sender.clone());
            match thread::Builder::new()
                .name("search".into())
                .spawn(move || search.work(&sender))
            {
                Ok(_) => running += 1,
                Err(source) => started = Err(source),
            }
        }
        drop(sender);
        if running == 0 {
            started.at(&search.root)?;
        }
        Ok(Outcome {
            found: collect(&receiver, control, found)?,
            unread: search.unread.load(Ordering::Relaxed),
            skipped_pdfs: search.skipped_pdfs.load(Ordering::Relaxed),
            silent: {
                let silent = search.silent.lock();
                silent.unwrap_or_else(PoisonError::into_inner).len()
            },
            limited: search.limited.load(Ordering::Relaxed),
        })
    }
}

pub fn search(
    area: &Area,
    query: &Query,
    tools: &Tools,
    control: &Control,
    news: &(dyn Fn(News) + Sync),
) -> Result<Outcome> {
    control.check()?;
    let mut search = match area {
        Area::Folder(root) => Search::within(root.clone(), query, tools, control)?,
        Area::Disks { .. } => Search::on_disks(query, tools, control)?,
    };
    let mut queue = Queue::default();
    match (&search.disks, area) {
        (Some(disks), Area::Disks { index }) => {
            let source = match Index::prepare(query, *index, disks, tools, control)? {
                Ok(indexed) => {
                    queue.folders.extend(indexed.missing.iter().cloned());
                    queue.index = Some(indexed.index);
                    search.walked.extend(indexed.missing);
                    Source::Index(indexed.written)
                }
                Err(reason) => {
                    queue.folders.extend(disks.local.iter().cloned());
                    Source::Disks(reason)
                }
            };
            news(News::Source(source));
        }
        _ => queue.folders.push_back(search.root.clone()),
    }
    search.queue = Mutex::new(queue);
    search.start(control, &|hits| news(News::Hits(hits)))
}

pub fn recheck(
    area: &Area,
    query: &Query,
    tools: &Tools,
    paths: Vec<PathBuf>,
    mut folders: Vec<PathBuf>,
    contents: bool,
    control: &Control,
) -> Result<Vec<Hit>> {
    control.check()?;
    let mut search = match area {
        Area::Folder(root) => Search::new(root.clone(), query, tools, control)?,
        Area::Disks { .. } => Search::on_disks(query, tools, control)?,
    };
    search.tools.most = usize::MAX;
    if !contents {
        search.matcher = Matcher::default();
    }
    let mut wanted: Vec<Candidate> = paths
        .into_iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| search.names.matches_name(name))
        })
        .map(|path| Candidate {
            path,
            hidden: false,
            listed: true,
        })
        .collect();
    let mut files = Vec::new();
    while !wanted.is_empty() {
        files.push(wanted.split_off(wanted.len().saturating_sub(CHUNK)));
    }
    folders.retain(|folder| {
        search.query.recursive
            && search.reaches(folder).is_some()
            && fs::symlink_metadata(folder).is_ok_and(|folder| folder.is_dir())
    });
    folders.sort();
    folders.dedup_by(|inner, outer| inner.starts_with(outer));
    search.queue = Mutex::new(Queue {
        files,
        folders: folders.into(),
        ..Queue::default()
    });
    let hits = Mutex::new(Vec::new());
    search.start(control, &|batch| {
        hits.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(batch);
    })?;
    Ok(hits.into_inner().unwrap_or_else(PoisonError::into_inner))
}

pub fn run(
    root: PathBuf,
    query: &Query,
    control: &Control,
    found: &(dyn Fn(Vec<Hit>) + Sync),
) -> Result<usize> {
    search(
        &Area::Folder(root),
        query,
        &Tools {
            most: usize::MAX,
            ..Tools::bare()
        },
        control,
        &|news| {
            if let News::Hits(hits) = news {
                found(hits);
            }
        },
    )
    .map(|outcome| outcome.found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::UNIX_EPOCH;
    use tempfile::TempDir;

    fn tree(files: &[(&str, &str)]) -> TempDir {
        let root = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = root.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if name.ends_with('/') {
                fs::create_dir_all(path).unwrap();
            } else {
                fs::write(path, text).unwrap();
            }
        }
        root
    }

    fn query(text: &str) -> Query {
        Query {
            text: text.into(),
            recursive: true,
            ..Query::default()
        }
    }

    fn hits_in(root: &Path, query: &Query) -> Vec<Hit> {
        let hits = Mutex::new(Vec::new());
        let count = run(root.to_path_buf(), query, &Control::default(), &|batch| {
            hits.lock().unwrap().extend(batch)
        })
        .unwrap();
        let mut hits = hits.into_inner().unwrap();
        assert_eq!(count, hits.len());
        hits.sort_by(|a, b| a.entry.path.cmp(&b.entry.path));
        hits
    }

    fn names_in(root: &Path, query: &Query) -> Vec<String> {
        hits_in(root, query)
            .into_iter()
            .map(|hit| {
                let path = hit.entry.path.strip_prefix(root).unwrap().to_path_buf();
                path.to_string_lossy().into_owned()
            })
            .collect()
    }

    fn matches(text: &str, name: &str) -> bool {
        Matcher::new(&query(text))
            .unwrap()
            .matches_name(OsStr::new(name))
    }

    fn sample(name: &str, kind: Kind, mime: &str) -> Entry {
        Entry {
            path: Path::new("/x").join(name),
            name: name.into(),
            kind,
            link_target: None,
            hidden: false,
            size: 0,
            modified: None,
            accessed: None,
            created: None,
            mode: 0o644,
            uid: 0,
            gid: 0,
            device: 0,
            inode: 0,
            links: 1,
            mime: mime.into(),
        }
    }

    #[test]
    fn plain_text_is_a_case_insensitive_substring() {
        assert!(matches("port", "Annual REPORT.pdf"));
        assert!(matches("REPORT", "report"));
        assert!(!matches("reports", "report"));
        assert!(matches("a.b", "a.b"));
        assert!(!matches("a.b", "axb"));
        assert!(matches("(1)", "copy (1).txt"));
        assert!(matches("ÜBER", "über uns"));
    }

    #[test]
    fn every_word_must_match_in_any_order() {
        assert!(matches("2024 invoice", "Invoice March 2024.pdf"));
        assert!(!matches("2024 invoice", "Invoice March 2023.pdf"));
        assert!(matches("2024 invoice march", "Invoice March 2024.pdf"));
        assert!(!matches("2024 invoice april", "Invoice March 2024.pdf"));
        assert!(matches("  invoice   ", "Invoice"));
        assert!(matches("", "anything"));
        assert!(matches("   ", "anything"));
    }

    #[test]
    fn composed_and_decomposed_letters_are_equal() {
        assert!(matches("caf\u{e9}", "cafe\u{301}.txt"));
        assert!(matches("cafe\u{301}", "caf\u{e9}.txt"));
    }

    #[test]
    fn case_sensitive_queries_respect_case() {
        for (regex, text) in [(false, "Read"), (false, "Read*"), (true, "^Read")] {
            let query = Query {
                case_sensitive: true,
                regex,
                ..query(text)
            };
            let matcher = Matcher::new(&query).unwrap();
            assert!(matcher.matches_name(OsStr::new("Readme")), "{text}");
            assert!(!matcher.matches_name(OsStr::new("readme")), "{text}");
        }
    }

    #[test]
    fn globs_match_the_whole_name() {
        assert!(matches("*.rs", "main.rs"));
        assert!(matches("*.RS", "main.rs"));
        assert!(!matches("*.rs", "main.rs.bak"));
        assert!(matches("ma?n.*", "main.rs"));
        assert!(!matches("ma?n", "man"));
        assert!(matches("?.txt", "\u{e9}.txt"));
        assert!(!matches("??.txt", "\u{e9}.txt"));
        assert!(matches("img[0-9].png", "img4.png"));
        assert!(!matches("img[0-9].png", "imgx.png"));
        assert!(matches("img[!0-9].png", "imgx.png"));
        assert!(!matches("img[^0-9].png", "img4.png"));
        assert!(matches("[]x]*", "]a"));
        assert!(matches("[a-]*", "-a"));
        assert!(matches("*.{jpg,png}", "a.png"));
        assert!(!matches("*.{jpg,png}", "a.gif"));
        assert!(matches("*{*", "a{b"));
        assert!(matches("*,*", "a,b"));
        assert!(matches(r"\*?", "*a"));
        assert!(!matches(r"\*?", "ba"));
        assert!(matches("my *.txt", "my own file.txt"));
        assert!(matches("*<a>&~.txt", "<a>&~.txt"));
        assert!(matches("a*b", "a\nb"));
    }

    #[test]
    fn brackets_also_match_literally() {
        assert!(matches("[2024]", "Report [2024].pdf"));
        assert!(matches("photo [1", "Photo [1].png"));
        assert!(!matches("photo [1", "Photo 1.png"));
        assert!(matches("[z-a]", "x[z-a]x"));
    }

    #[test]
    fn regex_is_unanchored() {
        let query = |text: &str| Query {
            regex: true,
            ..query(text)
        };
        let matcher = Matcher::new(&query(r"\d{4}-\d\d")).unwrap();
        assert!(matcher.matches_name(OsStr::new("log 2024-05.txt")));
        assert!(!matcher.matches_name(OsStr::new("log 24-05.txt")));
        assert!(
            Matcher::new(&query(""))
                .unwrap()
                .matches_name(OsStr::new("x"))
        );
    }

    #[test]
    fn invalid_regex_is_an_error_with_one_readable_line() {
        let root = tree(&[]);
        let query = Query {
            regex: true,
            ..query("(a")
        };
        let error = run(root.path().into(), &query, &Control::default(), &|_| {
            panic!("no hits expected")
        })
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "The pattern is not valid: unclosed group"
        );
        let huge = Query {
            text: r"\w{1000}{1000}".into(),
            ..query
        };
        let error = Matcher::new(&huge).unwrap_err().to_string();
        assert!(!error.contains('\n'), "{error}");
    }

    #[test]
    fn searches_subfolders_only_when_recursive() {
        let root = tree(&[("a.txt", ""), ("sub/a.txt", ""), ("sub/deep/a.txt", "")]);
        assert_eq!(
            names_in(root.path(), &query("a.txt")),
            ["a.txt", "sub/a.txt", "sub/deep/a.txt"]
        );
        let flat = Query {
            recursive: false,
            ..query("a.txt")
        };
        assert_eq!(names_in(root.path(), &flat), ["a.txt"]);
        let everything = Query {
            recursive: false,
            ..query("")
        };
        assert_eq!(names_in(root.path(), &everything), ["a.txt", "sub"]);
    }

    #[test]
    fn folders_and_files_are_both_found() {
        let root = tree(&[("music/", ""), ("other/music.txt", "")]);
        let hits = hits_in(root.path(), &query("music"));
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].entry.kind, Kind::Directory);
        assert_eq!(hits[1].entry.kind, Kind::File);
        assert!(hits.iter().all(|hit| hit.line.is_none()));
    }

    #[test]
    fn hidden_items_are_skipped_unless_asked_for() {
        let root = tree(&[
            (".hidden", "listed.txt\nlisted folder\r\n"),
            (".config/x.txt", ""),
            ("listed folder/x.txt", ""),
            ("listed.txt", ""),
            ("x.txt", ""),
        ]);
        assert_eq!(names_in(root.path(), &query("")), ["x.txt"]);
        let all = Query {
            hidden: true,
            ..query("")
        };
        let hits = hits_in(root.path(), &all);
        assert_eq!(hits.len(), 7);
        for hit in hits {
            let name = hit.entry.name.as_str();
            assert_eq!(hit.entry.hidden, name != "x.txt", "{name}");
        }
        assert_eq!(
            names_in(&root.path().join(".config"), &query("")),
            ["x.txt"]
        );
    }

    #[test]
    fn symlinked_folders_are_listed_but_not_entered() {
        let root = tree(&[("real/a.txt", "")]);
        symlink(root.path(), root.path().join("real/loop")).unwrap();
        symlink("real", root.path().join("link")).unwrap();
        symlink("missing", root.path().join("broken")).unwrap();
        assert_eq!(
            names_in(root.path(), &query("")),
            ["broken", "link", "real", "real/a.txt", "real/loop"]
        );
        assert_eq!(
            names_in(&root.path().join("link"), &query("")),
            ["a.txt", "loop"]
        );
    }

    #[test]
    fn unreadable_folders_are_skipped() {
        let root = tree(&[("locked/a.txt", ""), ("open/a.txt", "")]);
        let locked = root.path().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&locked).is_ok();
        let names = names_in(root.path(), &query("a.txt"));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if !readable {
            assert_eq!(names, ["open/a.txt"]);
        }
    }

    #[test]
    fn missing_and_unusable_roots_are_errors() {
        let root = tree(&[("file", "")]);
        for name in ["missing", "file"] {
            let path = root.path().join(name);
            let error = run(path.clone(), &query(""), &Control::default(), &|_| {
                panic!("no hits expected")
            })
            .unwrap_err();
            assert!(matches!(error, Error::Io { path: at, .. } if at == path));
        }
    }

    #[test]
    fn unusual_names_are_found() {
        let root = tree(&[("-rf needle", ""), ("new\nline needle", "")]);
        let broken = OsString::from_vec(b"\xff needle \xfe".to_vec());
        fs::write(root.path().join(&broken), "").unwrap();
        for text in ["needle", "*needle*", "?*needle*"] {
            let hits = hits_in(root.path(), &query(text));
            assert_eq!(hits.len(), 3, "{text}");
            assert!(
                hits.iter()
                    .any(|hit| hit.entry.path.file_name() == Some(&broken))
            );
        }
    }

    #[test]
    fn size_filters_are_inclusive_and_leave_out_folders() {
        let root = tree(&[("a", "1"), ("b", "12"), ("c", "123"), ("folder/", "")]);
        let sized = |min_size, max_size| {
            names_in(
                root.path(),
                &Query {
                    min_size,
                    max_size,
                    ..query("")
                },
            )
        };
        assert_eq!(sized(Some(2), None), ["b", "c"]);
        assert_eq!(sized(None, Some(2)), ["a", "b"]);
        assert_eq!(sized(Some(2), Some(2)), ["b"]);
        assert_eq!(sized(Some(3), Some(2)), Vec::<String>::new());
        assert_eq!(sized(None, None), ["a", "b", "c", "folder"]);
    }

    #[test]
    fn date_filters_are_inclusive() {
        let root = tree(&[("a", ""), ("b", ""), ("c", "")]);
        let day = |days: u64| UNIX_EPOCH + Duration::from_secs(days * 86400);
        for (name, days) in [("a", 1), ("b", 2), ("c", 3)] {
            let file = fs::File::options()
                .write(true)
                .open(root.path().join(name))
                .unwrap();
            file.set_modified(day(days)).unwrap();
        }
        let dated = |modified_after, modified_before| {
            names_in(
                root.path(),
                &Query {
                    modified_after,
                    modified_before,
                    ..query("")
                },
            )
        };
        assert_eq!(dated(Some(day(2)), None), ["b", "c"]);
        assert_eq!(dated(None, Some(day(2))), ["a", "b"]);
        assert_eq!(dated(Some(day(2)), Some(day(2))), ["b"]);
        assert!(
            !Query {
                modified_after: Some(day(0)),
                ..Query::default()
            }
            .accepts(&sample("a", Kind::File, ""))
        );
    }

    #[test]
    fn type_filters_work_from_the_extension_alone() {
        let accepted = |name: &str| {
            let entry = sample(name, Kind::File, "application/octet-stream");
            [
                TypeFilter::Documents,
                TypeFilter::Images,
                TypeFilter::Audio,
                TypeFilter::Video,
                TypeFilter::Archives,
                TypeFilter::Code,
            ]
            .into_iter()
            .filter(|kind| kind.accepts(&entry))
            .collect::<Vec<_>>()
        };
        assert_eq!(accepted("a.PDF"), [TypeFilter::Documents]);
        assert_eq!(accepted("a.docx"), [TypeFilter::Documents]);
        assert_eq!(accepted("a.jpg"), [TypeFilter::Images]);
        assert_eq!(accepted("a.flac"), [TypeFilter::Audio]);
        assert_eq!(accepted("a.mkv"), [TypeFilter::Video]);
        assert_eq!(accepted("a.tar.gz"), [TypeFilter::Archives]);
        assert_eq!(accepted("a.rs"), [TypeFilter::Code]);
        assert_eq!(accepted("Makefile"), [TypeFilter::Code]);
        assert!(accepted("pdf").is_empty());
        assert!(accepted(".pdf").is_empty());
        assert!(accepted("unknown.zzz").is_empty());
        assert!(accepted("noextension").is_empty());
    }

    #[test]
    fn type_filters_work_from_the_mime_type_alone() {
        for (mime, kind) in [
            ("application/pdf", TypeFilter::Documents),
            (
                "application/vnd.oasis.opendocument.text",
                TypeFilter::Documents,
            ),
            ("text/plain", TypeFilter::Documents),
            ("image/png", TypeFilter::Images),
            ("audio/mpeg", TypeFilter::Audio),
            ("video/mp4", TypeFilter::Video),
            ("application/zip", TypeFilter::Archives),
            ("application/x-compressed-tar", TypeFilter::Archives),
            ("text/x-python", TypeFilter::Code),
        ] {
            assert!(
                kind.accepts(&sample("name", Kind::File, mime)),
                "{mime} {kind:?}"
            );
            assert!(!kind.accepts(&sample("name", Kind::File, "application/octet-stream")));
        }
        let book = sample("a", Kind::File, "image/vnd.djvu");
        assert!(TypeFilter::Documents.accepts(&book));
        assert!(!TypeFilter::Images.accepts(&book));
    }

    #[test]
    fn type_filters_separate_folders_files_and_special_files() {
        let folder = sample("a.png", Kind::Directory, "inode/directory");
        assert!(TypeFilter::Any.accepts(&folder));
        assert!(TypeFilter::Folders.accepts(&folder));
        assert!(!TypeFilter::Files.accepts(&folder));
        assert!(!TypeFilter::Images.accepts(&folder));
        for kind in [Kind::File, Kind::Fifo, Kind::BrokenLink] {
            let entry = sample("a.png", kind, "application/octet-stream");
            assert!(TypeFilter::Files.accepts(&entry));
            assert!(!TypeFilter::Folders.accepts(&entry));
            assert_eq!(TypeFilter::Images.accepts(&entry), kind == Kind::File);
        }
    }

    #[test]
    fn empty_text_returns_everything_that_passes_the_filters() {
        let root = tree(&[("a.png", "x"), ("sub/b.png", "x"), ("sub/c.txt", "x")]);
        for contents in [false, true] {
            let query = Query {
                kind: TypeFilter::Images,
                contents,
                ..query("")
            };
            assert_eq!(names_in(root.path(), &query), ["a.png", "sub/b.png"]);
        }
    }

    #[test]
    fn contents_return_the_first_matching_line() {
        let root = tree(&[
            ("a.txt", "one\r\n  Two needles \r\nneedle three"),
            ("needle.txt", "nothing here"),
            ("needle folder/", ""),
            ("sub/b.txt", "needle"),
        ]);
        let hits = hits_in(
            root.path(),
            &Query {
                contents: true,
                ..query("needle")
            },
        );
        let found: Vec<_> = hits
            .iter()
            .map(|hit| (hit.entry.name.as_str(), hit.line.clone().unwrap()))
            .collect();
        assert_eq!(
            found,
            [
                ("a.txt", (2, "Two needles".to_string())),
                ("b.txt", (1, "needle".to_string())),
            ]
        );
    }

    fn line_in(text: &[u8], query: Query) -> Option<(usize, String)> {
        search_text(text, &Matcher::new(&query).unwrap(), &Control::default()).unwrap()
    }

    fn contents(text: &str) -> Query {
        Query {
            contents: true,
            ..query(text)
        }
    }

    #[test]
    fn content_words_must_share_a_line_and_wildcards_are_literal() {
        let text = b"alpha\nbeta\nbeta int *ptr alpha\n";
        assert_eq!(line_in(text, contents("alpha BETA")).unwrap().0, 3);
        assert_eq!(line_in(text, contents("int *ptr")).unwrap().0, 3);
        assert_eq!(line_in(text, contents("al*a")), None);
        assert_eq!(line_in(text, contents("gamma")), None);
        let exact = Query {
            case_sensitive: true,
            ..contents("BETA")
        };
        assert_eq!(line_in(text, exact), None);
    }

    #[test]
    fn content_regex_sees_one_line_without_its_ending() {
        let regex = |text: &str| Query {
            regex: true,
            ..contents(text)
        };
        assert_eq!(
            line_in(b"\xef\xbb\xbffoo\r\nbar\r\n", regex("^foo$")),
            Some((1, "foo".into()))
        );
        assert_eq!(line_in(b"foo\nbar", regex(r"foo\sbar")), None);
        assert_eq!(line_in(b"foo\n\nbar", regex("^$")).unwrap().0, 2);
    }

    #[test]
    fn binary_data_is_skipped() {
        assert_eq!(line_in(b"needle\0", contents("needle")), None);
        assert_eq!(line_in(b"\0\nneedle\n", contents("needle")), None);
        let mut late = vec![b'x'; 200_000];
        late.extend(b"\nneedle\0binary\n");
        assert_eq!(line_in(&late, contents("needle")), None);
        assert_eq!(line_in(b"", contents("needle")), None);
        assert_eq!(
            line_in(b"\xff needle \xfe", contents("needle")),
            Some((1, "\u{fffd} needle \u{fffd}".into()))
        );
    }

    #[test]
    fn long_lines_are_cut_around_the_match() {
        let after = format!("needle{}", "\u{e9}".repeat(500));
        let line = line_in(after.as_bytes(), contents("needle")).unwrap().1;
        assert_eq!(line.chars().count(), 200);
        assert!(line.starts_with("needle\u{e9}"));
        let middle = format!("{}needle{}", "\u{e9}".repeat(500), "b".repeat(500));
        let line = line_in(middle.as_bytes(), contents("needle")).unwrap().1;
        assert_eq!(line.chars().count(), 200);
        assert!(line.starts_with("…\u{e9}"));
        assert!(line.contains("needleb"));
        assert_eq!(snippet(b"\ta\tb\x07c  ", 0), "a b c");
        assert_eq!(snippet(b"abc", 99), "abc");
    }

    #[test]
    fn content_search_ignores_pipes_and_broken_links() {
        let root = tree(&[("a.txt", "needle")]);
        rustix::fs::mknodat(
            rustix::fs::CWD,
            root.path().join("pipe"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RWXU,
            0,
        )
        .unwrap();
        symlink("missing", root.path().join("broken")).unwrap();
        symlink("a.txt", root.path().join("link")).unwrap();
        assert_eq!(
            names_in(root.path(), &contents("needle")),
            ["a.txt", "link"]
        );
    }

    #[test]
    fn many_files_arrive_in_limited_batches() {
        let root = tree(&[]);
        for index in 0..1100 {
            fs::write(root.path().join(format!("file{index}")), "").unwrap();
        }
        let sizes = Mutex::new(Vec::new());
        let count = run(
            root.path().into(),
            &query("file"),
            &Control::default(),
            &|batch| sizes.lock().unwrap().push(batch.len()),
        )
        .unwrap();
        let sizes = sizes.into_inner().unwrap();
        assert_eq!(count, 1100);
        assert_eq!(sizes.iter().sum::<usize>(), 1100);
        assert!(sizes.iter().all(|size| (1..=BATCH).contains(size)));
    }

    #[test]
    fn hits_do_not_wait_for_the_end_of_the_search() {
        let (sender, receiver) = sync_channel(4);
        let (seen, batches) = std::sync::mpsc::channel();
        let hit = || Hit {
            entry: sample("a", Kind::File, ""),
            line: None,
        };
        let worker = thread::spawn(move || {
            collect(&receiver, &Control::default(), &move |batch| {
                seen.send(batch.len()).unwrap();
            })
        });
        for _ in 0..3 {
            sender.send(Ok(hit())).unwrap();
            assert_eq!(batches.recv_timeout(Duration::from_secs(10)), Ok(1));
        }
        drop(sender);
        assert_eq!(worker.join().unwrap().unwrap(), 3);
    }

    #[test]
    fn cancelling_stops_the_search() {
        let root = tree(&[]);
        for index in 0..600 {
            fs::write(root.path().join(format!("file{index}")), "").unwrap();
        }
        let control = Control::default();
        let calls = Mutex::new(0);
        let result = run(root.path().into(), &query(""), &control, &|_| {
            *calls.lock().unwrap() += 1;
            control.cancel();
        });
        assert!(matches!(result, Err(Error::Cancelled)));
        assert_eq!(*calls.lock().unwrap(), 1);
        let result = run(root.path().into(), &query(""), &control, &|_| {
            panic!("no hits expected")
        });
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn cancelling_interrupts_a_long_file() {
        struct Endless(Control);
        impl Read for Endless {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                self.0.cancel();
                buffer.fill(b'\n');
                Ok(buffer.len())
            }
        }
        let control = Control::default();
        let matcher = Matcher::new(&contents("needle")).unwrap();
        let result = search_text(Endless(control.clone()), &matcher, &control);
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn a_paused_search_waits() {
        let root = tree(&[("a", ""), ("b", "")]);
        let control = Control::default();
        let path = root.path().to_path_buf();
        control.pause();
        let other = control.clone();
        let worker = thread::spawn(move || run(path, &query(""), &other, &|_| {}));
        thread::sleep(Duration::from_millis(40));
        assert!(!worker.is_finished());
        control.resume();
        assert_eq!(worker.join().unwrap().unwrap(), 2);
    }

    #[test]
    fn system_folders_are_left_out_unless_the_search_starts_there() {
        let system = ["/proc", "/sys"];
        let excluded = |root: &str, real: &str| excluded(Path::new(root), Path::new(real), &system);
        assert_eq!(
            excluded("/", "/"),
            [PathBuf::from("/proc"), PathBuf::from("/sys")]
        );
        assert_eq!(
            excluded("/home/user/z:", "/"),
            [
                PathBuf::from("/home/user/z:/proc"),
                PathBuf::from("/home/user/z:/sys")
            ]
        );
        assert!(excluded("/home", "/home").is_empty());
        assert!(excluded("/proc", "/proc").iter().all(|p| p == "/sys"));
        assert!(excluded("/proc/self", "/proc/self").is_empty());
        let everywhere = Search::within(
            PathBuf::from("/"),
            &query("x"),
            &Tools::bare(),
            &Control::default(),
        )
        .unwrap();
        assert_eq!(
            everywhere.excluded,
            HashSet::from(["/proc".into(), "/sys".into()])
        );
    }

    #[test]
    fn a_silent_server_below_the_folder_is_left_out() {
        let root = tree(&[("dead/a", ""), ("alive/a", ""), ("here/a", "")]);
        let home = fs::canonicalize(root.path()).unwrap();
        symlink("dead/a", home.join("link a")).unwrap();
        let table = home.join("here/mounts");
        let place = home.display();
        let mounts = format!(
            "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:1 / {place}/dead rw - nfs a:/ rw\n3 1 0:2 / {place}/alive rw - cifs //b/c rw\n"
        );
        fs::write(&table, mounts).unwrap();
        let tools = Tools {
            mountinfo: table,
            ..Tools::bare()
        };
        let look = |folder: &Path| {
            let hits = Mutex::new(Vec::new());
            let outcome = super::search(
                &Area::Folder(folder.to_path_buf()),
                &query("a"),
                &tools,
                &Control::default(),
                &|news| {
                    if let News::Hits(batch) = news {
                        hits.lock().unwrap().extend(batch);
                    }
                },
            );
            let mut names: Vec<PathBuf> = hits
                .into_inner()
                .unwrap()
                .into_iter()
                .map(|hit| hit.entry.path.strip_prefix(folder).unwrap().into())
                .collect();
            names.sort();
            (names, outcome.unwrap().silent)
        };
        let all = ["alive", "alive/a", "dead", "dead/a", "here/a", "link a"].map(PathBuf::from);
        assert_eq!(look(&home), (all.to_vec(), 0));
        let (sender, held) = std::sync::mpsc::channel::<()>();
        within(&home.join("dead"), Duration::ZERO, move || {
            let _ = held.recv();
        });
        let near = ["alive", "alive/a", "here/a"].map(PathBuf::from);
        assert_eq!(look(&home), (near.to_vec(), 1));
        let outside = tempfile::tempdir().unwrap();
        let link = outside.path().join("way");
        symlink(&home, &link).unwrap();
        assert_eq!(look(&link), (near.to_vec(), 1));
        drop(sender);
    }

    #[test]
    fn excluded_folders_are_not_entered() {
        let root = tree(&[("skip/a", ""), ("keep/a", "")]);
        let search = Search {
            excluded: HashSet::from([root.path().join("skip")]),
            ..Search::new(
                root.path().into(),
                &query("a"),
                &Tools::bare(),
                &Control::default(),
            )
            .unwrap()
        };
        let (sender, _receiver) = sync_channel(4);
        search.scan(root.path(), &sender).unwrap();
        assert_eq!(search.lock().folders, [root.path().join("keep")]);
    }

    #[test]
    fn deep_and_wide_trees_are_searched_completely() {
        let root = tree(&[]);
        let mut folder = root.path().to_path_buf();
        for depth in 0..60 {
            folder.push(format!("d{depth}"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("leaf"), "needle").unwrap();
        }
        for index in 0..60 {
            let folder = root.path().join(format!("w{index}"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("leaf"), "needle").unwrap();
        }
        assert_eq!(hits_in(root.path(), &query("leaf")).len(), 120);
        assert_eq!(hits_in(root.path(), &contents("needle")).len(), 120);
    }
}
