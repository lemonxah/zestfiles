use crate::entry::display_name;
use crate::{Error, IoContext, Result};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

pub(crate) const NAME_LIMIT: usize = 255;
const EXTENSION_LIMIT: usize = 21;

pub(crate) fn check(name: &str) -> Result<()> {
    let problem = if name.is_empty() {
        "The name is empty"
    } else if name == "." || name == ".." {
        "The names . and .. are reserved"
    } else if name.contains('/') {
        "A name cannot contain /"
    } else if name.contains('\0') {
        "A name cannot contain a NUL character"
    } else if name.len() > NAME_LIMIT {
        "The name is longer than 255 bytes"
    } else {
        return Ok(());
    };
    Err(Error::Invalid(problem.into()))
}

pub(crate) fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

pub(crate) fn tidy(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(Error::Invalid("The path is empty".into()));
    }
    let clean: PathBuf = std::path::absolute(path).at(path)?.components().collect();
    if clean.file_name().is_none() && clean.parent().is_some() {
        return clean.canonicalize().at(path);
    }
    Ok(clean)
}

pub(crate) fn name_of(path: &Path) -> Result<&OsStr> {
    path.file_name()
        .ok_or_else(|| Error::Invalid(format!("{} has no name", path.display())))
}

pub(crate) fn outermost(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut sorted: Vec<&PathBuf> = paths.iter().collect();
    sorted.sort();
    let mut kept: Vec<&PathBuf> = Vec::new();
    for path in sorted {
        if !kept.last().is_some_and(|outer| path.starts_with(outer)) {
            kept.push(path);
        }
    }
    let mut kept: std::collections::HashSet<&PathBuf> = kept.into_iter().collect();
    paths
        .iter()
        .filter(|path| kept.remove(path))
        .cloned()
        .collect()
}

fn cut(bytes: &[u8], limit: usize) -> &[u8] {
    if bytes.len() <= limit {
        return bytes;
    }
    let mut end = limit;
    while end > 0 && limit - end < 3 && bytes[end] & 0xC0 == 0x80 {
        end -= 1;
    }
    &bytes[..end]
}

fn split(name: &[u8], folder: bool) -> (&[u8], &[u8]) {
    if folder {
        return (name, b"");
    }
    let start = name.iter().take_while(|byte| **byte == b'.').count();
    let Some(dot) = name[start..]
        .iter()
        .rposition(|byte| *byte == b'.')
        .map(|dot| dot + start)
        .filter(|dot| *dot > start)
    else {
        return (name, b"");
    };
    let extension = &name[dot..];
    if extension.len() == 1
        || extension.len() > EXTENSION_LIMIT
        || extension.iter().any(u8::is_ascii_whitespace)
    {
        return (name, b"");
    }
    let stem = &name[..dot];
    let outer = stem.len().saturating_sub(4);
    if outer > start && stem[outer..].eq_ignore_ascii_case(b".tar") {
        return name.split_at(outer);
    }
    (stem, extension)
}

fn counter(stem: &[u8]) -> (&[u8], u64) {
    let parsed = || {
        let inner = stem.strip_suffix(b")")?;
        let open = inner.windows(2).rposition(|pair| pair == b" (")?;
        let digits = std::str::from_utf8(&inner[open + 2..]).ok()?;
        let plain = (1..=3).contains(&digits.len())
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && !digits.starts_with('0');
        let number: u64 = digits.parse().ok().filter(|_| plain && open > 0)?;
        Some((&stem[..open], number + 1))
    };
    parsed().unwrap_or((stem, 2))
}

pub(crate) struct Numbered {
    stem: Vec<u8>,
    extension: Vec<u8>,
    pub(crate) next: u64,
    limit: usize,
}

impl Numbered {
    pub(crate) fn new(name: &OsStr, folder: bool, limit: usize) -> Self {
        let (stem, extension) = split(name.as_bytes(), folder);
        let (stem, next) = counter(stem);
        Self {
            stem: stem.to_vec(),
            extension: extension.to_vec(),
            next,
            limit,
        }
    }

    pub(crate) fn name(&self, number: u64) -> OsString {
        let mark = format!(" ({number})");
        let room = self.limit.saturating_sub(mark.len() + self.extension.len());
        let mut name = cut(&self.stem, room).to_vec();
        name.extend_from_slice(mark.as_bytes());
        name.extend_from_slice(&self.extension);
        OsString::from_vec(name)
    }
}

pub(crate) fn fit(name: &OsStr, folder: bool, limit: usize) -> OsString {
    let bytes = name.as_bytes();
    if bytes.len() <= limit {
        return name.to_owned();
    }
    let (stem, extension) = split(bytes, folder);
    let mut fitted = cut(stem, limit.saturating_sub(extension.len())).to_vec();
    fitted.extend_from_slice(extension);
    OsString::from_vec(fitted)
}

pub(crate) fn free(folder: &Path, name: &OsStr, is_folder: bool) -> OsString {
    free_among(name, is_folder, &|name| exists(&folder.join(name)))
}

pub(crate) fn free_among(
    name: &OsStr,
    is_folder: bool,
    taken: &dyn Fn(&OsStr) -> bool,
) -> OsString {
    let fitted = fit(name, is_folder, NAME_LIMIT);
    if !taken(&fitted) {
        return fitted;
    }
    let numbered = Numbered::new(name, is_folder, NAME_LIMIT);
    let mut number = numbered.next;
    loop {
        let candidate = numbered.name(number);
        if !taken(&candidate) {
            return candidate;
        }
        number += 1;
    }
}

pub(crate) fn free_text(folder: &Path, name: &str) -> String {
    let is_folder = fs::symlink_metadata(folder.join(name)).is_ok_and(|found| found.is_dir());
    free(folder, OsStr::new(name), is_folder)
        .into_string()
        .unwrap_or_else(|name| name.to_string_lossy().into_owned())
}

pub(crate) fn hidden(folder: &Path, name: &OsStr, suffix: &str) -> PathBuf {
    let mut number = 1u64;
    loop {
        let tail = if number == 1 {
            suffix.to_string()
        } else {
            format!(".{number}{suffix}")
        };
        let mut hidden = b".".to_vec();
        hidden.extend_from_slice(cut(
            name.as_bytes(),
            NAME_LIMIT.saturating_sub(tail.len() + 1),
        ));
        hidden.extend_from_slice(tail.as_bytes());
        let path = folder.join(OsString::from_vec(hidden));
        if !exists(&path) {
            return path;
        }
        number += 1;
    }
}

pub(crate) fn label(path: &Path) -> String {
    display_name(path)
}
