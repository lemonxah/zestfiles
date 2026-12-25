use crate::Kind;
use crate::apps::paths::Environment;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesRef, Event};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

mod builtin;
pub(crate) mod glob;
mod magic;

use glob::Pattern;
use magic::Section;

const UNKNOWN: &str = "application/octet-stream";
const TEXT: &str = "text/plain";
const FOLDER: &str = "inode/directory";
const EXECUTABLE: &str = "application/x-executable";
const LEAST_SNIFF: usize = 1024;
const MOST_SNIFF: usize = 64 * 1024;

static SYSTEM: LazyLock<Database> = LazyLock::new(|| {
    let folders: Vec<PathBuf> = Environment::current()
        .data_folders()
        .into_iter()
        .map(|folder| folder.join("mime"))
        .collect();
    let mut database = Database::read(&folders);
    database.add_globs(builtin::EXTRA, 1);
    database.finish();
    database
});

#[derive(Clone, Debug)]
struct Glob {
    weight: u32,
    length: usize,
    mime: Arc<str>,
}

type Buckets = HashMap<Box<str>, Vec<Glob>>;

#[derive(Debug, Default)]
struct Globs {
    literals: Buckets,
    extensions: Buckets,
    endings: Vec<(Box<str>, Vec<Glob>)>,
    patterns: Vec<(Pattern, Vec<Glob>)>,
    texts: HashMap<Box<str>, usize>,
}

#[derive(Debug)]
struct Special {
    unknown: Arc<str>,
    folder: Arc<str>,
    fifo: Arc<str>,
    socket: Arc<str>,
    char_device: Arc<str>,
    block_device: Arc<str>,
    link: Arc<str>,
    text: Arc<str>,
}

impl Default for Special {
    fn default() -> Self {
        Self {
            unknown: UNKNOWN.into(),
            folder: FOLDER.into(),
            fifo: "inode/fifo".into(),
            socket: "inode/socket".into(),
            char_device: "inode/chardevice".into(),
            block_device: "inode/blockdevice".into(),
            link: "inode/symlink".into(),
            text: TEXT.into(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Database {
    folders: Vec<PathBuf>,
    special: Special,
    any_case: Globs,
    exact_case: Globs,
    magic: Vec<(Arc<str>, Section)>,
    sniff: usize,
    aliases: HashMap<String, String>,
    names: HashMap<String, Vec<String>>,
    parents: HashMap<String, Vec<String>>,
    icons: HashMap<String, String>,
    generic_icons: HashMap<String, String>,
    built_in: bool,
    descriptions: RwLock<HashMap<String, String>>,
}

impl Globs {
    fn add(&mut self, text: &str, glob: Glob) {
        let bucket = match text.strip_prefix('*') {
            Some(ending) if !special(ending) && ending.starts_with('.') => {
                self.extensions.entry(ending.into()).or_default()
            }
            Some(ending) if !special(ending) => {
                let at = *self.texts.entry(text.into()).or_insert_with(|| {
                    self.endings.push((ending.into(), Vec::new()));
                    self.endings.len() - 1
                });
                &mut self.endings[at].1
            }
            None if !special(text) => self.literals.entry(text.into()).or_default(),
            _ => {
                let at = *self.texts.entry(text.into()).or_insert_with(|| {
                    self.patterns.push((Pattern::new(text), Vec::new()));
                    self.patterns.len() - 1
                });
                &mut self.patterns[at].1
            }
        };
        if !bucket.iter().any(|known| known.mime == glob.mime) {
            bucket.push(glob);
        }
    }

    fn sort(&mut self) {
        let buckets = self.literals.values_mut();
        let buckets = buckets.chain(self.extensions.values_mut());
        let buckets = buckets.chain(self.endings.iter_mut().map(|(_, bucket)| bucket));
        let buckets = buckets.chain(self.patterns.iter_mut().map(|(_, bucket)| bucket));
        for bucket in buckets {
            bucket.sort_by_key(|glob| (Reverse(glob.weight), is_generated(&glob.mime)));
        }
        for (text, mime) in builtin::PREFERRED {
            let bucket = text
                .strip_prefix('*')
                .and_then(|ending| self.extensions.get_mut(ending));
            if let Some(bucket) = bucket
                && let Some(at) = bucket.iter().position(|glob| *glob.mime == **mime)
            {
                bucket[at].weight = bucket[0].weight;
                bucket[..=at].rotate_right(1);
            }
        }
    }

    fn find<'a>(&'a self, name: &str, best: &mut Option<&'a [Glob]>) {
        let mut offer = |bucket: &'a [Glob]| {
            let Some(first) = bucket.first() else {
                return;
            };
            let better = best
                .and_then(<[Glob]>::first)
                .is_none_or(|known| (first.weight, first.length) > (known.weight, known.length));
            if better {
                *best = Some(bucket);
            }
        };
        if let Some(bucket) = self.literals.get(name) {
            offer(bucket);
        }
        for (at, _) in name.match_indices('.') {
            if let Some(bucket) = self.extensions.get(&name[at..]) {
                offer(bucket);
            }
        }
        for (ending, bucket) in &self.endings {
            if name.ends_with(&**ending) {
                offer(bucket);
            }
        }
        for (pattern, bucket) in &self.patterns {
            if pattern.matches(name) {
                offer(bucket);
            }
        }
    }
}

impl Database {
    pub fn load(folders: &[PathBuf]) -> Self {
        let mut database = Self::read(folders);
        database.finish();
        database
    }

    pub fn builtin() -> Self {
        Self::load(&[])
    }

    fn read(folders: &[PathBuf]) -> Self {
        let mut database = Self {
            folders: folders.to_vec(),
            ..Self::default()
        };
        let mut found = false;
        let mut replaced_globs = HashSet::new();
        let mut replaced_magic = HashSet::new();
        for folder in folders {
            found |= database.read_globs(folder, &mut replaced_globs);
            database.read_magic(folder, &mut replaced_magic);
            for (alias, mime) in pairs(&folder.join("aliases"), char::is_whitespace) {
                database.aliases.entry(alias).or_insert(mime);
            }
            for (mime, parent) in pairs(&folder.join("subclasses"), char::is_whitespace) {
                let parents = database.parents.entry(mime).or_default();
                if !parents.contains(&parent) {
                    parents.push(parent);
                }
            }
            for (mime, icon) in pairs(&folder.join("icons"), |letter| letter == ':') {
                database.icons.entry(mime).or_insert(icon);
            }
            for (mime, icon) in pairs(&folder.join("generic-icons"), |letter| letter == ':') {
                database.generic_icons.entry(mime).or_insert(icon);
            }
        }
        if !found {
            database.add_builtin();
        }
        database
    }

    fn add_builtin(&mut self) {
        self.built_in = true;
        self.add_globs(builtin::GLOBS, 50);
        self.add_globs(builtin::EXTRA, 1);
        let owned = |(from, to): &(&str, &str)| (from.to_string(), to.to_string());
        for (alias, mime) in builtin::ALIASES.iter().map(owned) {
            self.aliases.entry(alias).or_insert(mime);
        }
        for (mime, parent) in builtin::SUBCLASSES.iter().map(owned) {
            self.parents
                .entry(mime)
                .or_insert_with(|| vec![parent.clone()]);
        }
        for (mime, icon) in builtin::GENERIC_ICONS.iter().map(owned) {
            self.generic_icons.entry(mime).or_insert(icon);
        }
    }

    fn add_globs(&mut self, globs: &[(&str, &str)], weight: u32) {
        for (text, mime) in globs {
            self.any_case.add(
                text,
                Glob {
                    weight,
                    length: text.chars().count(),
                    mime: (*mime).into(),
                },
            );
        }
    }

    fn finish(&mut self) {
        self.any_case.sort();
        self.exact_case.sort();
        self.magic
            .sort_by_key(|(_, section)| Reverse(section.priority));
        self.sniff = self
            .magic
            .iter()
            .map(|(_, section)| section.extent())
            .fold(LEAST_SNIFF, usize::max)
            .min(MOST_SNIFF);
        self.names.clear();
        for (alias, mime) in &self.aliases {
            self.names
                .entry(mime.clone())
                .or_default()
                .push(alias.clone());
        }
        self.names.values_mut().for_each(|aliases| aliases.sort());
    }

    fn read_globs(&mut self, folder: &Path, replaced: &mut HashSet<String>) -> bool {
        let mut lines = Vec::new();
        let mut own_replaced = Vec::new();
        if let Some(text) = read_text(&folder.join("globs2")) {
            for line in text.lines().filter(|line| !line.starts_with('#')) {
                let mut fields = line.splitn(4, ':');
                let (Some(weight), Some(mime), Some(glob)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let Ok(weight) = weight.parse::<u32>() else {
                    continue;
                };
                let exact = fields
                    .next()
                    .is_some_and(|flags| flags.split([':', ',']).any(|flag| flag == "cs"));
                lines.push((weight, mime.to_string(), glob.to_string(), exact));
            }
        } else if let Some(text) = read_text(&folder.join("globs")) {
            for line in text.lines().filter(|line| !line.starts_with('#')) {
                if let Some((mime, glob)) = line.split_once(':') {
                    lines.push((50, mime.to_string(), glob.to_string(), false));
                }
            }
        }
        let mut found = false;
        let mut interned: HashMap<String, Arc<str>> = HashMap::new();
        for (weight, mime, text, exact) in lines {
            if text == "__NOGLOBS__" {
                own_replaced.push(mime);
                continue;
            }
            if text.is_empty() || replaced.contains(&mime) {
                continue;
            }
            found = true;
            let glob = Glob {
                weight,
                length: text.chars().count(),
                mime: interned
                    .entry(mime)
                    .or_insert_with_key(|mime| mime.as_str().into())
                    .clone(),
            };
            if exact {
                self.exact_case.add(&text, glob);
            } else {
                self.any_case.add(&text.to_lowercase(), glob);
            }
        }
        replaced.extend(own_replaced);
        found
    }

    fn read_magic(&mut self, folder: &Path, replaced: &mut HashSet<String>) {
        let Ok(data) = fs::read(folder.join("magic")) else {
            return;
        };
        let mut own_replaced = Vec::new();
        for section in magic::parse(&data) {
            if replaced.contains(&section.mime) {
                continue;
            }
            if section.replaces {
                own_replaced.push(section.mime.clone());
            }
            if section.has_rules() {
                self.magic.push((section.mime.as_str().into(), section));
            }
        }
        replaced.extend(own_replaced);
    }

    fn by_name(&self, name: &str) -> &[Glob] {
        let mut best = None;
        self.exact_case.find(name, &mut best);
        if name
            .chars()
            .any(|letter| !letter.is_ascii() || letter.is_ascii_uppercase())
        {
            self.any_case.find(&name.to_lowercase(), &mut best);
        } else {
            self.any_case.find(name, &mut best);
        }
        best.unwrap_or_default()
    }

    pub fn for_name(&self, name: &str, kind: Kind) -> Arc<str> {
        let special = &self.special;
        let mime = match kind {
            Kind::Directory => &special.folder,
            Kind::Fifo => &special.fifo,
            Kind::Socket => &special.socket,
            Kind::CharDevice => &special.char_device,
            Kind::BlockDevice => &special.block_device,
            Kind::BrokenLink => &special.link,
            Kind::File => match self.by_name(name).first() {
                Some(glob) => &glob.mime,
                None => &special.unknown,
            },
        };
        mime.clone()
    }

    pub fn for_path(&self, path: &Path) -> Arc<str> {
        let name = crate::entry::display_name(path);
        let globs = self.by_name(&name);
        let Ok(metadata) = fs::metadata(path) else {
            let link = fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink());
            let kind = if link { Kind::BrokenLink } else { Kind::File };
            return self.for_name(&name, kind);
        };
        if !metadata.is_file() {
            let kind = crate::entry::read(path).map_or(Kind::File, |entry| entry.kind);
            return self.for_name(&name, kind);
        }
        if let [glob] = globs {
            return glob.mime.clone();
        }
        match read_start(path, self.sniff) {
            Some(data) if globs.is_empty() => self.for_data(&data),
            Some(data) if !data.is_empty() => self.choose(globs, &data),
            _ => self.for_name(&name, Kind::File),
        }
    }

    pub fn for_data(&self, data: &[u8]) -> Arc<str> {
        if let Some(mime) = self.by_magic(data) {
            return mime.clone();
        }
        if is_text(data) {
            self.special.text.clone()
        } else {
            self.special.unknown.clone()
        }
    }

    fn by_magic(&self, data: &[u8]) -> Option<&Arc<str>> {
        let priority = self
            .magic
            .iter()
            .find(|(_, section)| section.matches(data))?
            .1
            .priority;
        let found: Vec<&Arc<str>> = self
            .magic
            .iter()
            .filter(|(_, section)| section.priority == priority && section.matches(data))
            .map(|(mime, _)| mime)
            .collect();
        found
            .iter()
            .find(|mime| {
                !found
                    .iter()
                    .any(|other| other != *mime && self.descends(other, mime))
            })
            .or(found.first())
            .copied()
    }

    fn choose(&self, globs: &[Glob], data: &[u8]) -> Arc<str> {
        let first = |test: &dyn Fn(&Arc<str>) -> bool| {
            globs
                .iter()
                .map(|glob| &glob.mime)
                .find(|mime| test(mime))
                .cloned()
        };
        let text = is_text(data);
        let sniffed = self
            .by_magic(data)
            .filter(|mime| ***mime != *TEXT && ***mime != *UNKNOWN);
        let known = sniffed.and_then(|found| {
            first(&|mime| self.canonical(mime) == self.canonical(found))
                .or_else(|| first(&|mime| self.descends(mime, found)))
                .or_else(|| first(&|mime| self.descends(found, mime)))
        });
        let has_magic = |mime: &str| self.magic.iter().any(|(known, _)| **known == *mime);
        known
            .or_else(|| {
                first(&|mime| self.is_text(mime) == text && !has_magic(mime))
                    .or_else(|| first(&|mime| self.is_text(mime) == text))
            })
            .or_else(|| first(&|_| true))
            .unwrap_or_else(|| self.special.unknown.clone())
    }

    pub fn canonical<'a>(&'a self, mime: &'a str) -> &'a str {
        let mut mime = mime.split(';').next().unwrap_or_default().trim();
        for _ in 0..4 {
            match self.aliases.get(mime) {
                Some(target) => mime = target,
                None => break,
            }
        }
        mime
    }

    pub fn names(&self, mime: &str) -> Vec<String> {
        let canonical = self.canonical(mime);
        let given = mime.split(';').next().unwrap_or_default().trim();
        let mut names = vec![canonical.to_string()];
        if given != canonical {
            names.push(given.to_string());
        }
        for alias in self.names.get(canonical).into_iter().flatten() {
            if !names.contains(alias) {
                names.push(alias.clone());
            }
        }
        names
    }

    pub fn ancestors(&self, mime: &str) -> Vec<String> {
        let start = self.canonical(mime);
        if start.is_empty() || start == UNKNOWN {
            return Vec::new();
        }
        let mut found: Vec<String> = Vec::new();
        let mut queue = VecDeque::from([start]);
        while let Some(current) = queue.pop_front() {
            for parent in self.parents.get(current).into_iter().flatten() {
                let parent = self.canonical(parent);
                if parent != start && !found.iter().any(|known| known == parent) {
                    found.push(parent.to_string());
                    queue.push_back(parent);
                }
            }
        }
        let is_text = |mime: &str| mime.starts_with("text/");
        if start != TEXT
            && !found.iter().any(|known| known == TEXT)
            && (is_text(start) || found.iter().any(|known| is_text(known)))
        {
            found.push(TEXT.to_string());
        }
        let stream = |mime: &str| {
            !["inode/", "x-content/", "x-scheme-handler/"]
                .iter()
                .any(|media| mime.starts_with(media))
        };
        if stream(start)
            && found.iter().all(|known| stream(known))
            && !found.iter().any(|known| known == UNKNOWN)
        {
            found.push(UNKNOWN.to_string());
        }
        found.sort_by_key(|mime| match mime.as_str() {
            TEXT => 1,
            EXECUTABLE => 2,
            UNKNOWN => 3,
            _ => 0,
        });
        found
    }

    fn descends(&self, mime: &str, ancestor: &str) -> bool {
        let ancestor = self.canonical(ancestor);
        self.ancestors(mime).iter().any(|known| known == ancestor)
    }

    pub fn is_text(&self, mime: &str) -> bool {
        let mime = self.canonical(mime);
        mime.starts_with("text/") || self.descends(mime, TEXT)
    }

    pub fn matches(&self, mime: &str, pattern: &str) -> bool {
        let pattern = pattern.split(';').next().unwrap_or_default().trim();
        if pattern.is_empty() {
            return false;
        }
        if pattern == "*" || pattern == "*/*" {
            return true;
        }
        if special(pattern) {
            let pattern = Pattern::new(&pattern.to_lowercase());
            let own = self.names(mime);
            return own.iter().any(|name| pattern.matches(&name.to_lowercase()))
                || self
                    .ancestors(mime)
                    .iter()
                    .filter(|name| !name.starts_with("application/"))
                    .any(|name| pattern.matches(&name.to_lowercase()));
        }
        let pattern = self.canonical(pattern);
        self.canonical(mime).eq_ignore_ascii_case(pattern)
            || self
                .ancestors(mime)
                .iter()
                .any(|name| name.eq_ignore_ascii_case(pattern))
    }

    pub fn icon_names(&self, mime: &str) -> Vec<String> {
        let mime = self.canonical(mime);
        let mut icons: Vec<String> = Vec::new();
        let mut add = |icon: String| {
            if !icon.is_empty() && !icons.contains(&icon) {
                icons.push(icon);
            }
        };
        let ancestors = self.ancestors(mime);
        let generic = self.generic_icons.get(mime);
        if let Some(icon) = self.icons.get(mime) {
            add(icon.clone());
        }
        add(dashed(mime));
        for alias in self.names.get(mime).into_iter().flatten() {
            add(dashed(alias));
        }
        let plain = [TEXT, UNKNOWN, EXECUTABLE];
        let own = |parent: &&String| !plain.contains(&parent.as_str());
        for parent in ancestors.iter().filter(own) {
            if generic.is_some() && self.generic_icons.get(parent) == generic {
                add(dashed(parent));
            }
        }
        if let Some(icon) = generic {
            add(icon.clone());
        }
        match mime.split_once('/') {
            Some(("inode", _)) | None => {}
            Some((media, _)) => add(format!("{media}-x-generic")),
        }
        for parent in ancestors.iter().filter(own) {
            add(dashed(parent));
            if let Some(icon) = self.generic_icons.get(parent) {
                add(icon.clone());
            }
        }
        if mime == FOLDER || ancestors.iter().any(|parent| parent == FOLDER) {
            add("folder".into());
        } else if mime == "inode/symlink" {
            add("emblem-symbolic-link".into());
            add("unknown".into());
        } else if self.is_text(mime) {
            add("text-x-generic".into());
        } else {
            if mime == EXECUTABLE || ancestors.iter().any(|parent| parent == EXECUTABLE) {
                add(dashed(EXECUTABLE));
            }
            add("unknown".into());
        }
        icons
    }

    pub fn description(&self, mime: &str) -> String {
        let mime = self.canonical(mime);
        let known = self
            .descriptions
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(mime)
            .cloned();
        if let Some(known) = known {
            return known;
        }
        let text = self
            .folders
            .iter()
            .filter(|_| is_type_name(mime))
            .filter_map(|folder| read_text(&folder.join(format!("{mime}.xml"))))
            .find_map(|xml| comment(&xml))
            .or_else(|| {
                builtin::DESCRIPTIONS
                    .iter()
                    .find(|(known, _)| *known == mime)
                    .map(|(_, text)| text.to_string())
            })
            .unwrap_or_else(|| describe(mime));
        self.descriptions
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(mime.to_string(), text.clone());
        text
    }

    pub fn is_builtin(&self) -> bool {
        self.built_in
    }
}

fn special(text: &str) -> bool {
    text.contains(['*', '?', '[', '\\'])
}

fn is_generated(mime: &str) -> bool {
    mime.starts_with("application/x-extension-")
        || mime.starts_with("application/x-wine-extension-")
}

fn is_type_name(mime: &str) -> bool {
    mime.split_once('/').is_some_and(|(media, kind)| {
        !media.is_empty() && !kind.is_empty() && !kind.contains('/') && !mime.starts_with('.')
    })
}

fn dashed(mime: &str) -> String {
    mime.replace('/', "-")
}

fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn pairs(path: &Path, separator: impl Fn(char) -> bool) -> Vec<(String, String)> {
    read_text(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (first, second) = line.split_once(&separator)?;
            let (first, second) = (first.trim(), second.trim());
            (!first.is_empty() && !second.is_empty())
                .then(|| (first.to_string(), second.to_string()))
        })
        .collect()
}

fn read_start(path: &Path, limit: usize) -> Option<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let mut data = Vec::new();
    file.take(limit as u64).read_to_end(&mut data).ok()?;
    Some(data)
}

pub fn is_text(data: &[u8]) -> bool {
    let little = data.starts_with(&[0xff, 0xfe]);
    if little || data.starts_with(&[0xfe, 0xff]) {
        let units = data.as_chunks::<2>().0.iter().map(|pair| {
            if little {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        });
        let mut units: Vec<u16> = units.collect();
        if units.last().is_some_and(|unit| unit & 0xfc00 == 0xd800) {
            units.pop();
        }
        return char::decode_utf16(units).all(|letter| letter.is_ok_and(|letter| !binary(letter)));
    }
    let valid = match std::str::from_utf8(data) {
        Ok(text) => return !text.contains(binary),
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        Err(_) => 0,
    };
    if valid > 0 {
        return std::str::from_utf8(&data[..valid]).is_ok_and(|text| !text.contains(binary));
    }
    let high = data.iter().filter(|byte| !byte.is_ascii()).count();
    high * 10 <= data.len() * 3
        && !data
            .iter()
            .any(|byte| byte.is_ascii() && binary(char::from(*byte)))
}

fn binary(letter: char) -> bool {
    letter.is_ascii_control() && !matches!(letter, '\t' | '\n' | '\r' | '\x0c' | '\x08' | '\x1b')
}

fn comment(xml: &str) -> Option<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut open = false;
    let mut text = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Start(start) => {
                open = start.local_name().as_ref() == "comment"
                    && start
                        .attributes()
                        .flatten()
                        .all(|attribute| attribute.key.as_ref() != "xml:lang");
                text.clear();
            }
            Event::Text(part) if open => text.push_str(&part.xml10_content()),
            Event::CData(part) if open => text.push_str(&part.xml10_content()),
            Event::GeneralRef(part) if open => text.push_str(&entity(&part)),
            Event::End(_) if open && !text.trim().is_empty() => {
                return Some(text.trim().to_string());
            }
            Event::End(_) => open = false,
            Event::Eof => return None,
            _ => {}
        }
    }
}

pub(crate) fn entity(reference: &BytesRef<'_>) -> String {
    if let Ok(Some(letter)) = reference.resolve_char_ref() {
        return letter.to_string();
    }
    match resolve_predefined_entity(reference) {
        Some(text) => text.to_string(),
        None => format!("&{};", &**reference),
    }
}

fn describe(mime: &str) -> String {
    let (media, kind) = mime.split_once('/').unwrap_or(("application", mime));
    let kind = kind.split('+').next().unwrap_or_default();
    let mut words = kind;
    for prefix in [
        "x-wine-extension-",
        "x-extension-",
        "x-",
        "x.",
        "vnd.",
        "prs.",
    ] {
        if let Some(rest) = words.strip_prefix(prefix) {
            words = rest;
            break;
        }
    }
    let words = words
        .split(['-', '.', '_', ' '])
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if words.is_empty() {
        return "Unknown".into();
    }
    let short = words.chars().count() <= 4 && words.chars().all(|letter| letter.is_alphanumeric());
    let words = if short {
        words.to_uppercase()
    } else {
        let mut letters = words.chars();
        letters
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .chain(letters)
            .collect()
    };
    let noun = match media {
        "image" => "image",
        "audio" => "audio",
        "video" => "video",
        "text" => "document",
        "font" => "font",
        "model" => "3D model",
        "message" => "message",
        "x-scheme-handler" => "link",
        "inode" | "x-content" => return words,
        _ => "file",
    };
    format!("{words} {noun}")
}

pub fn database() -> &'static Database {
    &SYSTEM
}

pub fn for_name(name: &str, kind: Kind) -> Arc<str> {
    SYSTEM.for_name(name, kind)
}

pub fn for_path(path: &Path) -> Arc<str> {
    SYSTEM.for_path(path)
}

pub fn for_data(data: &[u8]) -> Arc<str> {
    SYSTEM.for_data(data)
}

pub fn description(mime: &str) -> String {
    SYSTEM.description(mime)
}

pub fn icon_names(mime: &str) -> Vec<String> {
    SYSTEM.icon_names(mime)
}

pub fn ancestors(mime: &str) -> Vec<String> {
    SYSTEM.ancestors(mime)
}

pub fn matches(mime: &str, pattern: &str) -> bool {
    SYSTEM.matches(mime, pattern)
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic::tests::{file as magic_file, line};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::{TempDir, tempdir};

    const GLOBS: &str = "# header\n\
        80:text/html:*.html\n\
        60:application/x-sharedlib:*.so.[0-9]*\n\
        50:application/x-extension-html:*.html\n\
        50:application/x-extension-foo:*.foo\n\
        50:application/x-foo:*.foo\n\
        50:image/png:*.png\n\
        50:application/gzip:*.gz\n\
        50:application/x-compressed-tar:*.tar.gz\n\
        50:text/plain:*.txt\n\
        50:text/plain:*,v\n\
        50:text/x-makefile:makefile\n\
        10:text/x-makefile:makefile.*\n\
        10:text/x-readme:readme*\n\
        50:text/markdown:*.md\n\
        50:text/x-csrc:*.c:cs\n\
        50:text/x-c++src:*.C:cs\n\
        50:application/x-core:core:cs\n\
        50:application/x-trash:*~\n\
        50:application/x-troff-man:*.[1-9]\n\
        50:video/mp2t:*.ts\n\
        50:text/vnd.linguist:*.ts\n\
        40:application/typescript:*.ts\n\
        50:video/one:*.dup\n\
        50:text/two:*.dup\n\
        50:model/first:*.bin3\n\
        50:model/second:*.bin3\n\
        50:image/unusual:*.\u{e9}t\u{e9}\n\
        broken line\n\
        x:a/b:*.x\n\
        0:model/nothing:__NOGLOBS__\n";

    fn write(folder: &Path, name: &str, data: impl AsRef<[u8]>) {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn fixture() -> (TempDir, Database) {
        let root = tempdir().unwrap();
        let folder = root.path();
        write(folder, "globs2", GLOBS);
        write(
            folder,
            "aliases",
            "image/x-png image/png\napplication/x-gzip application/gzip\ntext/x-c++ text/x-c++src\n",
        );
        write(
            folder,
            "subclasses",
            "image/svg+xml application/xml\napplication/xml text/plain\n\
             text/x-python application/x-executable\ntext/x-python3 text/x-python\n\
             application/x-foo application/zip\napplication/x-compressed-tar application/x-gzip\n\
             application/typescript text/plain\nloop/a loop/b\nloop/b loop/a\nloop/b loop/b\n\
             inode/mount-point inode/directory\nimage/zpng image/png\n",
        );
        write(folder, "icons", "text/x-special:special-icon\n");
        write(
            folder,
            "generic-icons",
            "inode/directory:folder\ntext/x-python:text-x-script\ntext/x-python3:text-x-script\n\
             application/x-compressed-tar:package-x-generic\napplication/x-foo:x-office-document\n\
             application/zip:package-x-generic\n",
        );
        write(
            folder,
            "magic",
            magic_file(&[
                ("80:text/vnd.linguist", vec![line("", 0, b"<TS", b"")]),
                ("50:image/png", vec![line("", 0, b"\x89PNG", b"")]),
                (
                    "50:image/zpng",
                    vec![line("", 0, b"\x89PNG", b""), line("1", 4, b"z", b"")],
                ),
                ("50:application/zip", vec![line("", 0, b"PK\x03\x04", b"")]),
                ("50:model/second", vec![line("", 0, b"SECOND\0", b"")]),
                ("40:application/xml", vec![line("", 0, b"<?xml", b"")]),
                ("50:video/mp2t", vec![line("", 0, b"G", b"")]),
                (
                    "50:text/x-python",
                    vec![line("", 0, b"#!/usr/bin/python", b"+20")],
                ),
                ("50:text/plain", vec![]),
            ]),
        );
        write(
            folder,
            "image/png.xml",
            "<?xml version=\"1.0\"?>\n<mime-type type=\"image/png\"><!-- x -->\
             <comment xml:lang=\"de\">PNG-Bild</comment><comment> PNG &amp; image </comment>\
             <comment>Second</comment></mime-type>",
        );
        write(folder, "image/bad.xml", "<mime-type><comment>");
        let database = Database::load(&[folder.to_path_buf()]);
        (root, database)
    }

    fn name(database: &Database, name: &str) -> String {
        database.for_name(name, Kind::File).to_string()
    }

    #[test]
    fn extensions_ignore_case_and_the_longest_wins() {
        let (_root, data) = fixture();
        for (file, mime) in [
            ("a.png", "image/png"),
            ("A.PNG", "image/png"),
            ("a.b.png", "image/png"),
            (".png", "image/png"),
            ("a.gz", "application/gzip"),
            ("a.tar.gz", "application/x-compressed-tar"),
            ("A.Tar.GZ", "application/x-compressed-tar"),
            ("a.\u{c9}T\u{c9}", "image/unusual"),
            ("new\nline.png", "image/png"),
            ("-rf.png", "image/png"),
            ("page.html", "text/html"),
            ("png", UNKNOWN),
            ("a.png.", UNKNOWN),
            ("a.png ", UNKNOWN),
            ("a.unknown", UNKNOWN),
            ("a.x", UNKNOWN),
            ("", UNKNOWN),
            (".", UNKNOWN),
            ("...", UNKNOWN),
        ] {
            assert_eq!(name(&data, file), mime, "{file:?}");
        }
    }

    #[test]
    fn whole_names_and_wildcards() {
        let (_root, data) = fixture();
        for (file, mime) in [
            ("Makefile", "text/x-makefile"),
            ("makefile.am", "text/x-makefile"),
            ("Makefile2", UNKNOWN),
            ("README", "text/x-readme"),
            ("readme.md", "text/markdown"),
            ("notes.txt~", "application/x-trash"),
            ("file,v", "text/plain"),
            ("ls.1", "application/x-troff-man"),
            ("ls.0", UNKNOWN),
            ("libx.so.6", "application/x-sharedlib"),
        ] {
            assert_eq!(name(&data, file), mime, "{file:?}");
        }
    }

    #[test]
    fn some_patterns_depend_on_case() {
        let (_root, data) = fixture();
        assert_eq!(name(&data, "a.c"), "text/x-csrc");
        assert_eq!(name(&data, "a.C"), "text/x-c++src");
        assert_eq!(name(&data, "core"), "application/x-core");
        assert_eq!(name(&data, "Core"), UNKNOWN);
    }

    #[test]
    fn generated_and_rare_types_lose_against_common_ones() {
        let (_root, data) = fixture();
        assert_eq!(name(&data, "a.foo"), "application/x-foo");
        assert_eq!(name(&data, "a.ts"), "application/typescript");
        assert_eq!(name(&data, "a.dup"), "video/one");
    }

    #[test]
    fn every_kind_has_a_type() {
        let (_root, data) = fixture();
        for (kind, mime) in [
            (Kind::Directory, "inode/directory"),
            (Kind::File, "image/png"),
            (Kind::Fifo, "inode/fifo"),
            (Kind::Socket, "inode/socket"),
            (Kind::CharDevice, "inode/chardevice"),
            (Kind::BlockDevice, "inode/blockdevice"),
            (Kind::BrokenLink, "inode/symlink"),
        ] {
            assert_eq!(*data.for_name("x.png", kind), *mime);
        }
    }

    #[test]
    fn earlier_folders_come_first_and_can_replace_globs_and_magic() {
        let (own, shared) = (tempdir().unwrap(), tempdir().unwrap());
        write(
            own.path(),
            "globs2",
            "0:a/replaced:__NOGLOBS__\n50:a/replaced:*.new\n50:a/own:*.both\n",
        );
        write(
            shared.path(),
            "globs2",
            "50:a/replaced:*.old\n50:a/shared:*.both\n50:a/shared:*.rest\n",
        );
        let mut replacing = magic_file(&[("50:a/replaced", vec![])]);
        replacing.extend(b">0=__NOMAGIC__\n");
        replacing.extend(line("", 0, b"NEW\0", b""));
        write(own.path(), "magic", replacing);
        write(
            shared.path(),
            "magic",
            magic_file(&[
                ("50:a/replaced", vec![line("", 0, b"OLD\0", b"")]),
                ("50:a/shared", vec![line("", 0, b"REST\0", b"")]),
            ]),
        );
        let data = Database::load(&[own.path().into(), shared.path().into()]);
        assert_eq!(name(&data, "x.new"), "a/replaced");
        assert_eq!(name(&data, "x.old"), UNKNOWN);
        assert_eq!(name(&data, "x.both"), "a/own");
        assert_eq!(name(&data, "x.rest"), "a/shared");
        assert_eq!(*data.for_data(b"NEW\0"), *"a/replaced");
        assert_eq!(*data.for_data(b"OLD\0"), *UNKNOWN);
        assert_eq!(*data.for_data(b"REST\0"), *"a/shared");
        assert!(!data.is_builtin());
    }

    #[test]
    fn the_old_glob_file_is_a_fallback() {
        let root = tempdir().unwrap();
        write(root.path(), "globs", "# x\na/b:*.b\na/c:*.B2\n");
        let data = Database::load(&[root.path().into()]);
        assert_eq!(name(&data, "x.b"), "a/b");
        assert_eq!(name(&data, "x.b2"), "a/c");
        assert!(!data.is_builtin());
    }

    #[test]
    fn contents_decide_when_the_name_says_nothing() {
        let (_root, data) = fixture();
        let root = tempdir().unwrap();
        for (file, contents, mime) in [
            ("picture", &b"\x89PNG...."[..], "image/png"),
            ("special", b"\x89PNGz", "image/zpng"),
            ("script", b"#!/usr/bin/python3\n", "text/x-python"),
            ("notes", b"some words\n", "text/plain"),
            ("umlaut", "\u{e9}\u{20ac}".as_bytes(), "text/plain"),
            ("empty", b"", "text/plain"),
            ("binary", b"\0\x01\x02", UNKNOWN),
            ("named.png", b"just text", "image/png"),
        ] {
            write(root.path(), file, contents);
            assert_eq!(*data.for_path(&root.path().join(file)), *mime, "{file}");
        }
    }

    #[test]
    fn contents_settle_names_with_several_types() {
        let (_root, data) = fixture();
        let root = tempdir().unwrap();
        for (contents, mime) in [
            (&b"import x from 'y';\n"[..], "application/typescript"),
            (b"<TS version=\"2\">", "text/vnd.linguist"),
            (b"G\x40\0\x10", "video/mp2t"),
            (b"\0\0\0", "video/mp2t"),
            (b"", "application/typescript"),
        ] {
            write(root.path(), "a.ts", contents);
            assert_eq!(*data.for_path(&root.path().join("a.ts")), *mime);
        }
        write(root.path(), "a.dup", "text");
        assert_eq!(*data.for_path(&root.path().join("a.dup")), *"text/two");
        write(root.path(), "a.bin3", b"SECOND\0");
        assert_eq!(*data.for_path(&root.path().join("a.bin3")), *"model/second");
        write(root.path(), "b.bin3", b"\0");
        assert_eq!(*data.for_path(&root.path().join("b.bin3")), *"model/first");
        write(root.path(), "a.foo", b"PK\x03\x04\0");
        assert_eq!(
            *data.for_path(&root.path().join("a.foo")),
            *"application/x-foo"
        );
    }

    #[test]
    fn special_paths() {
        let (_root, data) = fixture();
        let root = tempdir().unwrap();
        let at = |name: &str| root.path().join(name);
        assert_eq!(*data.for_path(root.path()), *"inode/directory");
        assert_eq!(*data.for_path(Path::new("/")), *"inode/directory");
        assert_eq!(*data.for_path(&at("missing.png")), *"image/png");
        assert_eq!(*data.for_path(&at("missing")), *UNKNOWN);
        symlink("missing", at("broken.png")).unwrap();
        assert_eq!(*data.for_path(&at("broken.png")), *"inode/symlink");
        write(root.path(), "target", b"\x89PNG");
        symlink("target", at("link")).unwrap();
        assert_eq!(*data.for_path(&at("link")), *"image/png");
        rustix::fs::mkfifoat(rustix::fs::CWD, at("pipe"), rustix::fs::Mode::RUSR).unwrap();
        assert_eq!(*data.for_path(&at("pipe")), *"inode/fifo");
        let _socket = std::os::unix::net::UnixListener::bind(at("socket")).unwrap();
        assert_eq!(*data.for_path(&at("socket")), *"inode/socket");
        assert_eq!(*data.for_path(Path::new("/dev/null")), *"inode/chardevice");
        write(root.path(), "secret", b"\x89PNG");
        fs::set_permissions(at("secret"), fs::Permissions::from_mode(0o0)).unwrap();
        if fs::read(at("secret")).is_err() {
            assert_eq!(*data.for_path(&at("secret")), *UNKNOWN);
        }
    }

    #[test]
    fn text_is_told_apart_from_binary_data() {
        for text in [
            &b""[..],
            b"plain\r\n\ttext\x0c",
            b"\x1b[31mred\x1b[0m",
            "\u{feff}bom \u{e9}".as_bytes(),
            b"cut short \xe2\x82",
            b"latin caf\xe9 au lait",
            b"\xff\xfea\0b\0\n\0",
            b"\xfe\xff\0a\0b",
        ] {
            assert!(is_text(text), "{text:?}");
        }
        for binary in [
            &b"\0"[..],
            b"text\0text",
            b"\x7f",
            b"\x01\x02",
            b"\xff\xff\xff\xff",
            b"\xff\xfe\0\0",
            b"\xe9\0",
        ] {
            assert!(!is_text(binary), "{binary:?}");
        }
    }

    #[test]
    fn descriptions_come_from_the_database() {
        let (_root, data) = fixture();
        assert_eq!(data.description("image/png"), "PNG & image");
        assert_eq!(data.description("image/png"), "PNG & image");
        assert_eq!(data.description("image/x-png"), "PNG & image");
        assert_eq!(data.description("image/bad"), "BAD image");
        assert_eq!(data.description("application/pdf"), "PDF document");
    }

    #[test]
    fn unknown_types_are_described_by_their_name() {
        let (_root, data) = fixture();
        for (mime, text) in [
            ("application/x-foo-bar", "Foo bar file"),
            ("application/vnd.acme.thing+xml", "Acme thing file"),
            ("application/x-wine-extension-hmi", "HMI file"),
            ("image/x-abc", "ABC image"),
            ("audio/x-something", "Something audio"),
            ("video/x-something", "Something video"),
            ("text/x-something", "Something document"),
            ("font/something", "Something font"),
            ("model/something", "Something 3D model"),
            ("message/something", "Something message"),
            ("x-scheme-handler/steam", "Steam link"),
            ("inode/something", "Something"),
            ("something", "Something file"),
            ("../../etc/passwd", "/etc/passwd file"),
            ("application/x-", "Unknown"),
            ("", "Unknown"),
        ] {
            assert_eq!(data.description(mime), text, "{mime}");
        }
    }

    #[test]
    fn ancestors_go_from_near_to_far() {
        let (_root, data) = fixture();
        let text = |mime: &str| data.ancestors(mime);
        assert_eq!(
            text("image/svg+xml"),
            ["application/xml", "text/plain", UNKNOWN]
        );
        assert_eq!(
            text("text/x-python3"),
            [
                "text/x-python",
                "text/plain",
                "application/x-executable",
                UNKNOWN
            ]
        );
        assert_eq!(text("text/x-anything"), ["text/plain", UNKNOWN]);
        assert_eq!(text("text/plain"), [UNKNOWN]);
        assert_eq!(text("image/png"), [UNKNOWN]);
        assert_eq!(text("image/x-png"), [UNKNOWN]);
        assert_eq!(
            text("application/x-compressed-tar"),
            ["application/gzip", UNKNOWN]
        );
        assert_eq!(text("loop/a"), ["loop/b", UNKNOWN]);
        assert_eq!(text("inode/mount-point"), ["inode/directory"]);
        for none in [
            UNKNOWN,
            "inode/directory",
            "x-content/audio-cdda",
            "x-scheme-handler/http",
            "",
        ] {
            assert!(text(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn types_match_patterns() {
        let (_root, data) = fixture();
        for (mime, pattern) in [
            ("image/png", "image/png"),
            ("image/png", "image/*"),
            ("image/png", "IMAGE/PNG"),
            ("image/png", "Image/*"),
            ("image/png", " image/* "),
            ("image/png", "*"),
            ("image/png", "*/*"),
            ("image/png", "*/png"),
            ("image/png", "image/x-png"),
            ("image/x-png", "image/png"),
            ("image/png", "image/x-*"),
            ("image/png", UNKNOWN),
            ("image/svg+xml", "text/plain"),
            ("image/svg+xml", "text/*"),
            ("image/svg+xml", "application/xml"),
            ("application/x-compressed-tar", "application/x-gzip"),
            ("text/plain; charset=utf-8", "text/plain"),
            ("inode/directory", "inode/directory"),
            ("inode/directory", "*"),
            ("inode/mount-point", "inode/directory"),
        ] {
            assert!(data.matches(mime, pattern), "{mime} {pattern}");
        }
        for (mime, pattern) in [
            ("image/png", "image/jpeg"),
            ("image/png", "image"),
            ("image/png", "text/*"),
            ("image/png", "application/*"),
            ("image/svg+xml", "application/*"),
            ("text/plain", "image/svg+xml"),
            ("inode/directory", UNKNOWN),
            ("image/png", ""),
            ("", "image/*"),
        ] {
            assert!(!data.matches(mime, pattern), "{mime} {pattern}");
        }
    }

    #[test]
    fn icons_go_from_exact_to_general() {
        let (_root, data) = fixture();
        for (mime, icons) in [
            (
                "image/png",
                &["image-png", "image-x-png", "image-x-generic", "unknown"][..],
            ),
            (
                "text/x-special",
                &["special-icon", "text-x-special", "text-x-generic"],
            ),
            (
                "text/x-python3",
                &[
                    "text-x-python3",
                    "text-x-python",
                    "text-x-script",
                    "text-x-generic",
                ],
            ),
            (
                "application/x-foo",
                &[
                    "application-x-foo",
                    "x-office-document",
                    "application-x-generic",
                    "application-zip",
                    "package-x-generic",
                    "unknown",
                ],
            ),
            (
                "application/xml",
                &["application-xml", "application-x-generic", "text-x-generic"],
            ),
            ("inode/directory", &["inode-directory", "folder"]),
            (
                "inode/mount-point",
                &["inode-mount-point", "inode-directory", "folder"],
            ),
            (
                "inode/symlink",
                &["inode-symlink", "emblem-symbolic-link", "unknown"],
            ),
            ("inode/fifo", &["inode-fifo", "unknown"]),
            (
                UNKNOWN,
                &[
                    "application-octet-stream",
                    "application-x-generic",
                    "unknown",
                ],
            ),
            (
                "application/x-executable",
                &[
                    "application-x-executable",
                    "application-x-generic",
                    "unknown",
                ],
            ),
            ("", &["unknown"]),
        ] {
            assert_eq!(data.icon_names(mime), icons, "{mime}");
        }
    }

    #[test]
    fn names_hold_the_type_and_its_aliases() {
        let (_root, data) = fixture();
        assert_eq!(data.names("image/png"), ["image/png", "image/x-png"]);
        assert_eq!(data.names("image/x-png"), ["image/png", "image/x-png"]);
        assert_eq!(data.names("a/b"), ["a/b"]);
        assert_eq!(data.canonical("image/x-png; q=1"), "image/png");
    }

    #[test]
    fn a_missing_database_falls_back_to_common_types() {
        let root = tempdir().unwrap();
        for data in [
            Database::builtin(),
            Database::load(&[root.path().join("missing")]),
            Database::load(&[root.path().into()]),
        ] {
            assert!(data.is_builtin());
            for (file, mime) in [
                ("a.TXT", "text/plain"),
                ("a.tar.gz", "application/x-compressed-tar"),
                ("Makefile", "text/x-makefile"),
                (".bashrc", "text/x-shellscript"),
                ("a.conf", "text/plain"),
                ("a.unknown", UNKNOWN),
            ] {
                assert_eq!(name(&data, file), mime, "{file}");
            }
            assert_eq!(data.description("image/png"), "PNG image");
            assert_eq!(data.description("application/zip"), "Zip archive");
            assert_eq!(
                data.icon_names("application/zip")[..2],
                ["application-zip", "application-x-zip"]
            );
            assert!(data.matches("application/json", "text/plain"));
            assert!(data.matches("audio/mpeg", "audio/x-mp3"));
        }
    }

    #[test]
    fn builtin_tables_are_consistent() {
        let data = Database::builtin();
        for (glob, mime) in builtin::GLOBS {
            let file = glob.replace('*', "file");
            assert_eq!(name(&data, &file), *mime);
            assert!(!data.aliases.contains_key(*mime), "{mime}");
            assert!(!data.description(mime).is_empty());
        }
        for (alias, mime) in builtin::ALIASES {
            assert!(!data.aliases.contains_key(*mime), "{alias}");
        }
        for (glob, _) in builtin::EXTRA {
            assert!(!builtin::GLOBS.iter().any(|(known, _)| known == glob));
            assert_eq!(*glob, glob.to_lowercase());
        }
        for (glob, _) in builtin::PREFERRED {
            assert!(glob.starts_with("*."), "{glob}");
        }
    }

    #[test]
    fn broken_database_files_are_tolerated() {
        let root = tempdir().unwrap();
        write(
            root.path(),
            "globs2",
            b"50:a/b:*.b\n\xff\xfe\n50\n50:\n50:x\n::::\n",
        );
        write(root.path(), "aliases", "single\n\na/loop a/loop\n");
        write(root.path(), "subclasses", "single\n");
        write(root.path(), "icons", ":\nx:\n");
        write(root.path(), "magic", "nonsense");
        let data = Database::load(&[root.path().into()]);
        assert_eq!(name(&data, "x.b"), "a/b");
        assert_eq!(data.canonical("a/loop"), "a/loop");
        assert_eq!(data.names("a/loop"), ["a/loop"]);
    }

    #[test]
    fn the_shared_database_answers_through_the_plain_functions() {
        assert_eq!(*for_name("a.png", Kind::File), *"image/png");
        assert_eq!(*for_name("a", Kind::Directory), *"inode/directory");
        assert_eq!(*for_path(Path::new("/")), *"inode/directory");
        assert_eq!(*for_data(b"words"), *"text/plain");
        assert!(!description("image/png").is_empty());
        assert!(icon_names("image/png").contains(&"image-x-generic".to_string()));
        assert_eq!(ancestors("text/plain"), [UNKNOWN]);
        assert!(matches("image/png", "image/*"));
        assert_eq!(database().canonical("image/png"), "image/png");
    }

    #[test]
    fn damaged_data_and_tables_are_read_without_a_crash() {
        let database = Database::builtin();
        let magic: &[u8] =
            b"MIME-Magic\0\n[50:image/x-a]\n>0=\0\x02ab&\xff\xff+3\n1>2=\0\x01c~2+9\n[x:y]\n";
        let samples: Vec<&[u8]> = vec![
            magic,
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR",
            b"%PDF-1.7\n%\xe2\xe3",
            "text äöü\n".as_bytes(),
            b"#!/usr/bin/env python3\n",
        ];
        crate::damage::damaged(&samples, 5000, |bytes| {
            assert!(!database.for_data(bytes).is_empty());
            is_text(bytes);
            for section in magic::parse(bytes) {
                section.extent();
                section.matches(b"abc");
                section.matches(b"");
            }
        });
        crate::damage::damaged_text(
            &["*.tar.gz", "[0-9]?.[!a-c]*", "a[", "*.[é-z]"],
            5000,
            |text| {
                for name in ["", "a.b", "9x.é", text] {
                    database.for_name(name, Kind::File);
                }
                let glob = glob::Pattern::new(text);
                glob.matches("a.tar.gz");
                glob.matches(text);
                database.matches(text, "image/*");
                database.icon_names(text);
            },
        );
    }
}
