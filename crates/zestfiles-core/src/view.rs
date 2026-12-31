use crate::{Entry, format, mime, properties};
use chrono::{DateTime, Datelike, Days, Local, NaiveDate, TimeZone};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;
use std::time::SystemTime;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
const VIRAMA: u8 = 9;

type Section = (u8, i64);
const START: u8 = 0;
const MIDDLE: u8 = 1;
const END: u8 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
    Created,
    Accessed,
    Type,
    Extension,
    Owner,
    Group,
    Permissions,
    Dimensions,
    Duration,
    Taken,
    Artist,
    Title,
    Album,
    Deleted,
}

impl SortKey {
    pub fn is_media(self) -> bool {
        matches!(
            self,
            Self::Dimensions
                | Self::Duration
                | Self::Taken
                | Self::Artist
                | Self::Title
                | Self::Album
        )
    }

    pub fn starts_descending(self) -> bool {
        matches!(
            self,
            Self::Size
                | Self::Modified
                | Self::Created
                | Self::Accessed
                | Self::Dimensions
                | Self::Taken
                | Self::Deleted
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Number(i128),
    Text(String),
}

impl From<SystemTime> for Value {
    fn from(time: SystemTime) -> Self {
        Self::Number(nanos(time))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
    pub folders_first: bool,
    pub natural: bool,
    pub case_sensitive: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            descending: false,
            folders_first: true,
            natural: true,
            case_sensitive: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GroupKey {
    #[default]
    None,
    Name,
    Type,
    Modified,
    Size,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub show_hidden: bool,
    pub pattern: String,
}

impl Filter {
    pub fn matches(&self, entry: &Entry) -> bool {
        self.accepts(&Pattern::new(&self.pattern), entry)
    }

    fn accepts(&self, pattern: &Pattern, entry: &Entry) -> bool {
        (self.show_hidden || !entry.hidden) && (pattern.is_empty() || pattern.matches(&entry.name))
    }
}

fn glob_regex(glob: &str) -> Option<Regex> {
    if !glob.contains(['*', '?', '[']) {
        return None;
    }
    let mut text = String::from("(?s)^");
    let mut depth = 0;
    let mut rest = glob.chars();
    let literal = |character: char| regex::escape(character.encode_utf8(&mut [0; 4]));
    while let Some(character) = rest.next() {
        match character {
            '*' => text.push_str(".*"),
            '?' => text.push('.'),
            '[' => {
                let class = rest.as_str();
                let negated = class.starts_with(['!', '^']);
                let class = &class[usize::from(negated)..];
                let first = class.chars().next()?.len_utf8();
                let end = first + class[first..].find(']')?;
                text.push_str(if negated { "[^" } else { "[" });
                for member in class[..end].chars() {
                    if matches!(member, '\\' | '[' | ']' | '^' | '&' | '~') {
                        text.push('\\');
                    }
                    text.push(member);
                }
                text.push(']');
                rest = class[end + 1..].chars();
            }
            '{' => {
                depth += 1;
                text.push_str("(?:");
            }
            '}' if depth > 0 => {
                depth -= 1;
                text.push(')');
            }
            ',' if depth > 0 => text.push('|'),
            '\\' => text.push_str(&literal(rest.next()?)),
            character => text.push_str(&literal(character)),
        }
    }
    text.push('$');
    Regex::new(&text).ok()
}

#[derive(Clone, Debug)]
struct Part {
    text: String,
    glob: Option<Regex>,
}

#[derive(Clone, Debug, Default)]
pub struct Pattern(Vec<Part>);

impl Pattern {
    pub fn new(text: &str) -> Self {
        let parts = text
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| {
                let text = fold(part, false);
                Part {
                    glob: glob_regex(&text),
                    text,
                }
            })
            .collect();
        Self(parts)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn matches(&self, name: &str) -> bool {
        if self.is_empty() {
            return false;
        }
        let name = fold(name, false);
        self.0.iter().any(|part| {
            name.contains(part.text.as_str())
                || part.glob.as_ref().is_some_and(|glob| glob.is_match(&name))
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub label: String,
    pub range: Range<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrangement {
    pub order: Vec<usize>,
    pub groups: Vec<Group>,
}

impl Arrangement {
    pub fn keeping(mut self, mut wanted: impl FnMut(usize) -> bool) -> Self {
        let kept: Vec<bool> = self.order.iter().map(|index| wanted(*index)).collect();
        if kept.iter().all(|kept| *kept) {
            return self;
        }
        let before = |end: usize| kept[..end].iter().filter(|kept| **kept).count();
        for group in &mut self.groups {
            group.range = before(group.range.start)..before(group.range.end);
        }
        self.groups.retain(|group| !group.range.is_empty());
        let mut place = kept.iter();
        self.order
            .retain(|_| place.next().copied().unwrap_or_default());
        self
    }
}

pub fn fold(text: &str, case_sensitive: bool) -> String {
    if text.is_ascii() {
        return if case_sensitive {
            text.to_string()
        } else {
            text.to_ascii_lowercase()
        };
    }
    let plain = text
        .nfd()
        .filter(|character| matches!(canonical_combining_class(*character), 0 | VIRAMA));
    if case_sensitive {
        plain.nfc().collect()
    } else {
        plain
            .flat_map(char::to_lowercase)
            .filter(|character| matches!(canonical_combining_class(*character), 0 | VIRAMA))
            .nfc()
            .collect()
    }
}

fn write_key(text: &str, natural: bool, case_sensitive: bool, key: &mut Vec<u8>) {
    let folded = fold(text, case_sensitive);
    let mut rest = folded.as_bytes();
    if !natural {
        key.extend_from_slice(rest);
        return;
    }
    while !rest.is_empty() {
        let text = rest
            .iter()
            .position(u8::is_ascii_digit)
            .unwrap_or(rest.len());
        key.extend_from_slice(&rest[..text]);
        rest = &rest[text..];
        let digits = rest
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .unwrap_or(rest.len());
        if digits == 0 {
            continue;
        }
        let zeros = rest[..digits]
            .iter()
            .position(|byte| *byte != b'0')
            .unwrap_or(digits);
        let number = &rest[zeros..digits];
        key.push(b'0');
        match u8::try_from(number.len()) {
            Ok(length) if length < u8::MAX => key.push(length),
            _ => {
                key.push(u8::MAX);
                key.extend_from_slice(&(number.len() as u64).to_be_bytes());
            }
        }
        key.extend_from_slice(number);
        rest = &rest[digits..];
    }
}

pub fn natural_key(text: &str, case_sensitive: bool) -> Vec<u8> {
    let mut key = Vec::with_capacity(text.len() + 8);
    write_key(text, true, case_sensitive, &mut key);
    key
}

pub fn natural_cmp(a: &str, b: &str, case_sensitive: bool) -> Ordering {
    natural_key(a, case_sensitive)
        .cmp(&natural_key(b, case_sensitive))
        .then_with(|| a.cmp(b))
}

struct Lookup<'a> {
    type_name: &'a dyn Fn(&str) -> String,
    user: &'a dyn Fn(u32) -> String,
    group: &'a dyn Fn(u32) -> String,
    known: &'a dyn Fn(&Entry) -> Option<Value>,
}

struct Row<'a> {
    entry: &'a Entry,
    index: usize,
    section: Section,
    missing: bool,
    value: i128,
    key: Range<usize>,
}

pub fn arrange(
    entries: &[Entry],
    filter: &Filter,
    sort: &Sort,
    group: GroupKey,
    now: SystemTime,
    known: &dyn Fn(&Entry) -> Option<Value>,
) -> Arrangement {
    let lookup = Lookup {
        type_name: &mime::description,
        user: &properties::user_name,
        group: &properties::group_name,
        known,
    };
    arrange_with(entries, filter, sort, group, now, &Local, &lookup)
}

fn arrange_with<Zone: TimeZone>(
    entries: &[Entry],
    filter: &Filter,
    sort: &Sort,
    group: GroupKey,
    now: SystemTime,
    zone: &Zone,
    lookup: &Lookup,
) -> Arrangement {
    let pattern = Pattern::new(&filter.pattern);
    let mut keys = Vec::with_capacity(entries.len() * 24);
    let mut rows: Vec<Row> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| filter.accepts(&pattern, entry))
        .map(|(index, entry)| {
            let start = keys.len();
            write_key(&entry.name, sort.natural, sort.case_sensitive, &mut keys);
            Row {
                entry,
                index,
                section: (START, 0),
                missing: false,
                value: 0,
                key: start..keys.len(),
            }
        })
        .collect();
    fill_values(&mut rows, sort, lookup);
    let labels = fill_sections(&mut rows, sort, group, now, zone, lookup);
    let by_name = sort.key == SortKey::Name;
    let directed = |order: Ordering| {
        if sort.descending {
            order.reverse()
        } else {
            order
        }
    };
    rows.sort_unstable_by(|a, b| {
        let names = || keys[a.key.clone()].cmp(&keys[b.key.clone()]);
        a.section
            .cmp(&b.section)
            .then_with(|| {
                if sort.folders_first {
                    b.entry.is_dir().cmp(&a.entry.is_dir())
                } else {
                    Ordering::Equal
                }
            })
            .then(a.missing.cmp(&b.missing))
            .then_with(|| {
                directed(if by_name {
                    names()
                } else {
                    a.value.cmp(&b.value)
                })
            })
            .then_with(names)
            .then_with(|| a.entry.name.cmp(&b.entry.name))
            .then_with(|| a.entry.path.cmp(&b.entry.path))
            .then(a.index.cmp(&b.index))
    });
    let mut groups: Vec<Group> = Vec::new();
    if group != GroupKey::None {
        let mut current = None;
        for (position, row) in rows.iter().enumerate() {
            if current != Some(row.section) {
                current = Some(row.section);
                groups.push(Group {
                    label: labels.get(&row.section).cloned().unwrap_or_default(),
                    range: position..position,
                });
            }
            if let Some(group) = groups.last_mut() {
                group.range.end = position + 1;
            }
        }
    }
    Arrangement {
        order: rows.into_iter().map(|row| row.index).collect(),
        groups,
    }
}

fn ranks<'a, Key: Copy + Eq + Hash>(
    rows: &[Row<'a>],
    sort: &Sort,
    key: impl Fn(&'a Entry) -> Key,
    name: impl Fn(Key) -> String,
) -> HashMap<Key, (i64, String)> {
    let mut names: HashMap<Key, String> = HashMap::new();
    for row in rows {
        let key = key(row.entry);
        names.entry(key).or_insert_with(|| name(key));
    }
    let mut sorted: Vec<(Vec<u8>, String, Key)> = names
        .into_iter()
        .map(|(key, name)| (natural_key(&name, sort.case_sensitive), name, key))
        .collect();
    sorted.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let mut ranks = HashMap::with_capacity(sorted.len());
    let mut rank = 0;
    let mut previous: Option<String> = None;
    for (_, name, key) in sorted {
        if previous.as_ref().is_some_and(|previous| *previous != name) {
            rank += 1;
        }
        previous = Some(name.clone());
        ranks.insert(key, (rank, name));
    }
    ranks
}

fn fill_ranks<'a, Key: Copy + Eq + Hash>(
    rows: &mut [Row<'a>],
    sort: &Sort,
    key: impl Fn(&'a Entry) -> Key,
    name: impl Fn(Key) -> String,
) {
    let ranks = ranks(rows, sort, &key, name);
    for row in rows {
        row.value = ranks
            .get(&key(row.entry))
            .map_or(0, |(rank, _)| i128::from(*rank));
    }
}

fn entry_extension(entry: &Entry) -> &str {
    if entry.is_dir() {
        ""
    } else {
        entry.extension().unwrap_or_default()
    }
}

fn nanos(time: SystemTime) -> i128 {
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => i128::try_from(after.as_nanos()).unwrap_or(i128::MAX),
        Err(before) => {
            i128::try_from(before.duration().as_nanos()).map_or(i128::MIN, |nanos| -nanos)
        }
    }
}

fn fill_values(rows: &mut [Row], sort: &Sort, lookup: &Lookup) {
    let mut dates = |date: fn(&Entry) -> Option<SystemTime>| {
        for row in &mut *rows {
            let date = date(row.entry);
            row.missing = date.is_none();
            row.value = date.map_or(0, nanos);
        }
    };
    match sort.key {
        SortKey::Name => {}
        SortKey::Modified => dates(|entry| entry.modified),
        SortKey::Created => dates(|entry| entry.created),
        SortKey::Accessed => dates(|entry| entry.accessed),
        SortKey::Size => fill_sizes(rows, lookup),
        SortKey::Permissions => rows
            .iter_mut()
            .for_each(|row| row.value = row.entry.mode.into()),
        SortKey::Type => fill_ranks(
            rows,
            sort,
            |entry| &*entry.mime,
            |mime| (lookup.type_name)(mime),
        ),
        SortKey::Extension => fill_ranks(rows, sort, entry_extension, |extension| {
            fold(extension, sort.case_sensitive)
        }),
        SortKey::Owner => fill_ranks(rows, sort, |entry| entry.uid, lookup.user),
        SortKey::Group => fill_ranks(rows, sort, |entry| entry.gid, lookup.group),
        SortKey::Dimensions
        | SortKey::Duration
        | SortKey::Taken
        | SortKey::Artist
        | SortKey::Title
        | SortKey::Album
        | SortKey::Deleted => fill_known(rows, sort, lookup),
    }
}

fn fill_sizes(rows: &mut [Row], lookup: &Lookup) {
    let mut measured = false;
    for row in &mut *rows {
        row.value = row.entry.size.into();
        if row.entry.is_dir() {
            match (lookup.known)(row.entry) {
                Some(Value::Number(size)) => {
                    measured = true;
                    row.value = size;
                }
                _ => row.missing = true,
            }
        }
    }
    if !measured {
        rows.iter_mut().for_each(|row| row.missing = false);
    }
}

fn fill_known(rows: &mut [Row], sort: &Sort, lookup: &Lookup) {
    let mut texts: Vec<(Vec<u8>, usize)> = Vec::new();
    for (at, row) in rows.iter_mut().enumerate() {
        match (lookup.known)(row.entry) {
            Some(Value::Number(number)) => row.value = number,
            Some(Value::Text(text)) => {
                texts.push((natural_key(&text, sort.case_sensitive), at));
            }
            None => row.missing = true,
        }
    }
    texts.sort_unstable();
    let mut rank = 0;
    let mut previous: Option<&[u8]> = None;
    for (key, at) in &texts {
        if previous.is_some_and(|previous| previous != key.as_slice()) {
            rank += 1;
        }
        previous = Some(key);
        rows[*at].value = rank;
    }
}

fn fill_sections<Zone: TimeZone>(
    rows: &mut [Row],
    sort: &Sort,
    group: GroupKey,
    now: SystemTime,
    zone: &Zone,
    lookup: &Lookup,
) -> HashMap<Section, String> {
    let mut labels: HashMap<Section, String> = HashMap::new();
    let mut assign = |row: &mut Row, section: Section, label: String| {
        row.section = section;
        labels.entry(section).or_insert(label);
    };
    let directed = |rank: i64, reverse: bool| (MIDDLE, if reverse { -rank } else { rank });
    match group {
        GroupKey::None => {}
        GroupKey::Name => {
            let reverse = sort.key == SortKey::Name && sort.descending;
            for row in rows {
                let (rank, label) = initial(&row.entry.name);
                assign(row, directed(rank, reverse), label);
            }
        }
        GroupKey::Type => {
            let reverse = sort.key == SortKey::Type && sort.descending;
            let ranks = ranks(
                rows,
                sort,
                |entry| &*entry.mime,
                |mime| (lookup.type_name)(mime),
            );
            for row in rows {
                if let Some((rank, label)) = ranks.get(&*row.entry.mime) {
                    assign(row, directed(*rank, reverse), label.clone());
                }
            }
        }
        GroupKey::Modified => {
            let reverse = sort.key == SortKey::Modified && !sort.descending;
            let today = local_date(now, zone);
            for row in rows {
                match (
                    row.entry.modified.and_then(|time| local_date(time, zone)),
                    today,
                ) {
                    (Some(date), Some(today)) => {
                        let (rank, label) = age(date, today);
                        assign(row, directed(rank, reverse), label);
                    }
                    _ => assign(row, (END, 0), "Unknown date".into()),
                }
            }
        }
        GroupKey::Size => {
            let reverse = sort.key == SortKey::Size && sort.descending;
            for row in rows {
                if row.entry.is_dir() {
                    assign(row, (START, 0), "Folders".into());
                    continue;
                }
                let (rank, label) = match row.entry.size {
                    0 => (0, "Empty"),
                    1..MIB => (1, "Under 1 MiB"),
                    size if size < 100 * MIB => (2, "1–100 MiB"),
                    size if size < GIB => (3, "100 MiB–1 GiB"),
                    _ => (4, "Over 1 GiB"),
                };
                assign(row, directed(rank, reverse), label.into());
            }
        }
    }
    labels
}

fn initial(name: &str) -> (i64, String) {
    let first = fold(name, false).chars().next();
    match first {
        Some(first) if first.is_alphabetic() => (
            2 + i64::from(u32::from(first)),
            first.to_uppercase().collect(),
        ),
        Some(first) if first.is_numeric() => (1, "0–9".into()),
        _ => (0, "#".into()),
    }
}

fn local_date<Zone: TimeZone>(time: SystemTime, zone: &Zone) -> Option<NaiveDate> {
    let time: DateTime<Zone> = format::utc(time)?.with_timezone(zone);
    Some(time.date_naive())
}

fn age(date: NaiveDate, today: NaiveDate) -> (i64, String) {
    let week = today
        .checked_sub_days(Days::new(today.weekday().num_days_from_monday().into()))
        .unwrap_or(today);
    let label = |rank, text: &str| (rank, text.to_string());
    if date > today {
        label(0, "Future")
    } else if date == today {
        label(1, "Today")
    } else if Some(date) == today.pred_opt() {
        label(2, "Yesterday")
    } else if date >= week {
        label(3, "This week")
    } else if (date.year(), date.month()) == (today.year(), today.month()) {
        label(4, "This month")
    } else if date.year() == today.year() {
        label(5, "This year")
    } else {
        let years = i64::from(today.year()) - i64::from(date.year());
        (5 + years, date.year().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use chrono::FixedOffset;
    use std::path::PathBuf;
    use std::time::Duration;

    const NOW: &str = "2026-06-18T15:00:00+02:00";

    fn at(text: &str) -> SystemTime {
        DateTime::parse_from_rfc3339(text).unwrap().into()
    }

    fn entry(name: &str) -> Entry {
        Entry {
            path: PathBuf::from("/data").join(name),
            name: name.to_string(),
            kind: Kind::File,
            link_target: None,
            hidden: name.starts_with('.'),
            size: 1,
            modified: Some(at(NOW)),
            accessed: Some(at(NOW)),
            created: Some(at(NOW)),
            mode: 0o644,
            uid: 1,
            gid: 1,
            device: 1,
            inode: 1,
            links: 1,
            mime: "text/plain".into(),
        }
    }

    fn folder(name: &str) -> Entry {
        Entry {
            kind: Kind::Directory,
            size: 0,
            mime: "inode/directory".into(),
            ..entry(name)
        }
    }

    fn sort(key: SortKey) -> Sort {
        Sort {
            key,
            ..Sort::default()
        }
    }

    fn run(entries: &[Entry], filter: &Filter, sort: &Sort, group: GroupKey) -> Arrangement {
        let lookup = Lookup {
            type_name: &|mime| {
                match mime {
                    "inode/directory" => "Folder",
                    "image/png" | "image/x-png" => "PNG image",
                    "image/jpeg" => "JPEG image",
                    _ => "Plain text",
                }
                .into()
            },
            user: &|uid| if uid == 7 { "alice" } else { "Bob" }.into(),
            group: &|gid| format!("group{gid}"),
            known: &|_| None,
        };
        let zone = FixedOffset::east_opt(2 * 3600).unwrap();
        arrange_with(entries, filter, sort, group, at(NOW), &zone, &lookup)
    }

    fn names<'a>(entries: &'a [Entry], arrangement: &Arrangement) -> Vec<&'a str> {
        arrangement
            .order
            .iter()
            .map(|index| entries[*index].name.as_str())
            .collect()
    }

    fn sorted<'a>(entries: &'a [Entry], sort: &Sort) -> Vec<&'a str> {
        names(
            entries,
            &run(entries, &Filter::default(), sort, GroupKey::None),
        )
    }

    fn grouped(entries: &[Entry], sort: &Sort, group: GroupKey) -> Vec<(String, Vec<String>)> {
        let arrangement = run(entries, &Filter::default(), sort, group);
        let mut next = 0;
        for group in &arrangement.groups {
            assert_eq!(group.range.start, next);
            assert!(!group.range.is_empty());
            next = group.range.end;
        }
        assert_eq!(next, arrangement.order.len());
        arrangement
            .groups
            .iter()
            .map(|group| {
                (
                    group.label.clone(),
                    arrangement.order[group.range.clone()]
                        .iter()
                        .map(|index| entries[*index].name.clone())
                        .collect(),
                )
            })
            .collect()
    }

    fn labels(groups: &[(String, Vec<String>)]) -> Vec<&str> {
        groups.iter().map(|(label, _)| label.as_str()).collect()
    }

    fn naturally(mut names: Vec<&str>, case_sensitive: bool) -> Vec<&str> {
        names.sort_by(|a, b| natural_cmp(a, b, case_sensitive));
        names
    }

    #[test]
    fn numbers_compare_by_value() {
        assert_eq!(
            naturally(
                vec![
                    "file10",
                    "file9",
                    "file1",
                    "file",
                    "file100",
                    "file2.txt",
                    "file2"
                ],
                false
            ),
            [
                "file",
                "file1",
                "file2",
                "file2.txt",
                "file9",
                "file10",
                "file100"
            ]
        );
        assert_eq!(
            naturally(vec!["v1.10.2", "v1.9.10", "v1.9.9", "v1.10"], false),
            ["v1.9.9", "v1.9.10", "v1.10", "v1.10.2"]
        );
    }

    #[test]
    fn leading_zeros_do_not_change_the_value() {
        assert_eq!(natural_cmp("a007", "a8", false), Ordering::Less);
        assert_eq!(natural_cmp("a010", "a9", false), Ordering::Greater);
        assert_eq!(natural_cmp("a0", "a00b", false), Ordering::Less);
        assert_ne!(natural_cmp("a01", "a1", false), Ordering::Equal);
        assert_eq!(
            naturally(vec!["a1b", "a01a", "a001c"], false),
            ["a01a", "a1b", "a001c"]
        );
        assert_eq!(natural_cmp("0", "1", false), Ordering::Less);
        assert_eq!(natural_cmp("000", "0", false), Ordering::Greater);
    }

    #[test]
    fn very_long_numbers_compare_by_value() {
        let small = format!("x{}", "9".repeat(400));
        let large = format!("x1{}", "0".repeat(400));
        assert_eq!(natural_cmp(&small, &large, false), Ordering::Less);
        let padded = format!("x{}{}", "0".repeat(300), "5");
        assert_eq!(natural_cmp(&padded, "x6", false), Ordering::Less);
        assert_eq!(natural_cmp(&small, "x77", false), Ordering::Greater);
        for length in [253, 254, 255, 256, 257] {
            let shorter = "9".repeat(length);
            let longer = format!("1{}", "0".repeat(length));
            assert_eq!(natural_cmp(&shorter, &longer, false), Ordering::Less);
        }
    }

    #[test]
    fn case_is_ignored_with_a_stable_tie_break() {
        assert_eq!(
            naturally(vec!["b", "a", "B", "A", "c"], false),
            ["A", "a", "B", "b", "c"]
        );
        assert_eq!(
            naturally(vec!["b", "a", "B", "A"], true),
            ["A", "B", "a", "b"]
        );
        assert_eq!(natural_cmp("same", "same", false), Ordering::Equal);
    }

    #[test]
    fn accents_sort_with_their_letter() {
        assert_eq!(
            naturally(
                vec!["zebra", "élan", "echo", "Éclair", "fox", "ecru"],
                false
            ),
            ["echo", "Éclair", "ecru", "élan", "fox", "zebra"]
        );
        assert_eq!(natural_cmp("e", "é", false), Ordering::Less);
        assert_eq!(natural_cmp("éa", "eb", true), Ordering::Less);
        assert_eq!(natural_key("e\u{301}", false), natural_key("é", false));
    }

    #[test]
    fn fold_keeps_scripts_that_depend_on_their_marks() {
        assert_eq!(fold("İstanbul ÅÉ", false), "istanbul ae");
        assert_eq!(fold("ÅÉ", true), "AE");
        assert_eq!(fold("한글", false), "한글");
        assert_eq!(fold("कि", false), "कि");
        assert_ne!(fold("कि", false), fold("का", false));
    }

    #[test]
    fn comparison_is_a_total_order() {
        let names = [
            "", " ", "0", "00", "1", "01", "10", "a", "A", "á", "a1", "a01", "a1b", "a10", ".a",
            "_a", "~", "é", "e\u{301}", "日本", "日本2", "日本10", "a b", "a-b", "a.b", "٣",
        ];
        for a in names {
            for b in names {
                assert_eq!(natural_cmp(a, b, false), natural_cmp(b, a, false).reverse());
                assert_eq!(natural_cmp(a, b, false) == Ordering::Equal, a == b);
                for c in names {
                    if natural_cmp(a, b, false).is_le() && natural_cmp(b, c, false).is_le() {
                        assert!(natural_cmp(a, c, false).is_le(), "{a:?} {b:?} {c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn plain_sorting_compares_digits_as_text() {
        let entries = [entry("a10"), entry("a9"), entry("a1")];
        assert_eq!(sorted(&entries, &Sort::default()), ["a1", "a9", "a10"]);
        let plain = Sort {
            natural: false,
            ..Sort::default()
        };
        assert_eq!(sorted(&entries, &plain), ["a1", "a10", "a9"]);
    }

    #[test]
    fn case_sensitive_sorting() {
        let entries = [entry("b"), entry("a"), entry("B")];
        assert_eq!(sorted(&entries, &Sort::default()), ["a", "B", "b"]);
        let sensitive = Sort {
            case_sensitive: true,
            ..Sort::default()
        };
        assert_eq!(sorted(&entries, &sensitive), ["B", "a", "b"]);
    }

    #[test]
    fn folders_stay_first_in_both_directions() {
        let entries = [entry("a"), folder("z"), entry("c"), folder("b")];
        let mut order = Sort::default();
        assert_eq!(sorted(&entries, &order), ["b", "z", "a", "c"]);
        order.descending = true;
        assert_eq!(sorted(&entries, &order), ["z", "b", "c", "a"]);
        order.folders_first = false;
        assert_eq!(sorted(&entries, &order), ["z", "c", "b", "a"]);
        order.descending = false;
        assert_eq!(sorted(&entries, &order), ["a", "b", "c", "z"]);
    }

    fn check(key: SortKey, change: impl Fn(&mut Entry, u64)) {
        let mut entries = [entry("c"), entry("b10"), entry("b9"), entry("a")];
        change(&mut entries[0], 1);
        change(&mut entries[1], 2);
        change(&mut entries[2], 2);
        change(&mut entries[3], 3);
        let mut order = sort(key);
        assert_eq!(sorted(&entries, &order), ["c", "b9", "b10", "a"], "{key:?}");
        order.descending = true;
        assert_eq!(sorted(&entries, &order), ["a", "b9", "b10", "c"], "{key:?}");
    }

    #[test]
    fn every_key_sorts_with_ascending_names_as_tie_break() {
        let time = |value| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(value));
        check(SortKey::Size, |entry, value| entry.size = value);
        check(SortKey::Modified, |entry, value| {
            entry.modified = time(value)
        });
        check(SortKey::Created, |entry, value| entry.created = time(value));
        check(SortKey::Accessed, |entry, value| {
            entry.accessed = time(value)
        });
        check(SortKey::Permissions, |entry, value| {
            entry.mode = value as u32
        });
        check(SortKey::Group, |entry, value| entry.gid = value as u32 * 5);
        check(SortKey::Type, |entry, value| {
            entry.mime = ["image/jpeg", "text/plain", "image/png"][value as usize - 1].into()
        });
    }

    #[test]
    fn owners_sort_by_name() {
        let mut entries = [entry("a"), entry("b")];
        entries[0].uid = 3;
        entries[1].uid = 7;
        assert_eq!(sorted(&entries, &sort(SortKey::Owner)), ["b", "a"]);
    }

    #[test]
    fn extensions_sort_without_case_and_ignore_folders() {
        let entries = [
            entry("b.ZIP"),
            entry("a.zip"),
            entry("c.txt"),
            entry("plain"),
            folder("d.app"),
            entry("n.mp10"),
            entry("n.mp3"),
        ];
        let mut order = sort(SortKey::Extension);
        order.folders_first = false;
        assert_eq!(
            sorted(&entries, &order),
            [
                "d.app", "plain", "n.mp3", "n.mp10", "c.txt", "a.zip", "b.ZIP"
            ]
        );
    }

    #[test]
    fn types_with_one_description_are_mixed() {
        let mut entries = [entry("b"), entry("a"), entry("c")];
        entries[0].mime = "image/png".into();
        entries[1].mime = "image/x-png".into();
        entries[2].mime = "image/png".into();
        assert_eq!(sorted(&entries, &sort(SortKey::Type)), ["a", "b", "c"]);
        assert_eq!(
            grouped(&entries, &Sort::default(), GroupKey::Type),
            [(
                "PNG image".to_string(),
                vec!["a".to_string(), "b".into(), "c".into()]
            )]
        );
    }

    #[test]
    fn missing_dates_are_last_in_both_directions() {
        let mut entries = [entry("none"), entry("old"), entry("new"), entry("before")];
        entries[0].modified = None;
        entries[1].modified = Some(at("2001-01-01T00:00:00Z"));
        entries[3].modified = Some(at("1950-01-01T00:00:00Z"));
        let mut order = sort(SortKey::Modified);
        assert_eq!(sorted(&entries, &order), ["before", "old", "new", "none"]);
        order.descending = true;
        assert_eq!(sorted(&entries, &order), ["new", "old", "before", "none"]);
    }

    #[test]
    fn equal_names_keep_a_fixed_order() {
        let mut entries = [entry("same"), entry("same"), entry("same")];
        entries[0].path = "/z/same".into();
        entries[1].path = "/a/same".into();
        entries[2].path = "/a/same".into();
        let arrangement = run(
            &entries,
            &Filter::default(),
            &Sort::default(),
            GroupKey::None,
        );
        assert_eq!(arrangement.order, [1, 2, 0]);
        assert!(arrangement.groups.is_empty());
    }

    fn sorted_with(
        entries: &[Entry],
        sort: &Sort,
        known: &dyn Fn(&Entry) -> Option<Value>,
    ) -> Vec<String> {
        let arrangement = arrange(
            entries,
            &Filter::default(),
            sort,
            GroupKey::None,
            at(NOW),
            known,
        );
        names(entries, &arrangement)
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn known_values_are_sorted_with_unknown_ones_last() {
        let entries = ["a", "b", "c", "d"].map(entry);
        let numbers = |entry: &Entry| match entry.name.as_str() {
            "a" => Some(Value::Number(5)),
            "c" => Some(Value::Number(-3)),
            "d" => Some(Value::Number(5)),
            _ => None,
        };
        let mut wanted = sort(SortKey::Taken);
        assert_eq!(
            sorted_with(&entries, &wanted, &numbers),
            ["c", "a", "d", "b"]
        );
        wanted.descending = true;
        assert_eq!(
            sorted_with(&entries, &wanted, &numbers),
            ["a", "d", "c", "b"]
        );
        let texts = |entry: &Entry| match entry.name.as_str() {
            "a" => Some(Value::Text("track 10".into())),
            "b" => Some(Value::Text("Track 9".into())),
            "d" => Some(Value::Text("track 9".into())),
            _ => None,
        };
        let mut wanted = sort(SortKey::Title);
        assert_eq!(sorted_with(&entries, &wanted, &texts), ["b", "d", "a", "c"]);
        wanted.descending = true;
        assert_eq!(sorted_with(&entries, &wanted, &texts), ["a", "b", "d", "c"]);
    }

    #[test]
    fn measured_folders_are_sorted_among_files() {
        let mut entries = vec![folder("big"), folder("new"), folder("small"), entry("file")];
        entries[3].size = 500;
        let sizes = |entry: &Entry| match entry.name.as_str() {
            "big" => Some(Value::Number(9000)),
            "small" => Some(Value::Number(10)),
            _ => None,
        };
        let mut wanted = Sort {
            folders_first: false,
            descending: true,
            ..sort(SortKey::Size)
        };
        assert_eq!(
            sorted_with(&entries, &wanted, &sizes),
            ["big", "file", "small", "new"]
        );
        assert_eq!(
            sorted_with(&entries, &wanted, &|_| None),
            ["file", "big", "new", "small"]
        );
        wanted.folders_first = true;
        assert_eq!(
            sorted_with(&entries, &wanted, &sizes),
            ["big", "small", "new", "file"]
        );
    }

    #[test]
    fn nothing_to_arrange() {
        for group in [
            GroupKey::None,
            GroupKey::Name,
            GroupKey::Type,
            GroupKey::Modified,
            GroupKey::Size,
        ] {
            assert_eq!(
                run(&[], &Filter::default(), &Sort::default(), group),
                Arrangement::default()
            );
        }
    }

    fn matching(pattern: &str, names: &[&str]) -> Vec<String> {
        let filter = Filter {
            show_hidden: false,
            pattern: pattern.into(),
        };
        let entries: Vec<Entry> = names.iter().map(|name| entry(name)).collect();
        let arrangement = run(&entries, &filter, &Sort::default(), GroupKey::None);
        for (index, entry) in entries.iter().enumerate() {
            assert_eq!(filter.matches(entry), arrangement.order.contains(&index));
        }
        arrangement
            .order
            .iter()
            .map(|index| entries[*index].name.clone())
            .collect()
    }

    #[test]
    fn hidden_files_need_the_setting() {
        let mut listed = entry("listed");
        listed.hidden = true;
        let entries = [entry(".dot"), listed, entry("shown")];
        assert_eq!(sorted(&entries, &Sort::default()), ["shown"]);
        let filter = Filter {
            show_hidden: true,
            pattern: String::new(),
        };
        let all = run(&entries, &filter, &Sort::default(), GroupKey::None);
        assert_eq!(names(&entries, &all), [".dot", "listed", "shown"]);
        let filter = Filter {
            show_hidden: true,
            pattern: "dot".into(),
        };
        assert!(filter.matches(&entries[0]) && !filter.matches(&entries[1]));
    }

    #[test]
    fn substrings_match_without_case_or_accents() {
        let names = ["Report.pdf", "my report", "résumé.txt", "other"];
        assert_eq!(matching("REPORT", &names), ["my report", "Report.pdf"]);
        assert_eq!(matching("resume", &names), ["résumé.txt"]);
        assert_eq!(matching("Résu", &names), ["résumé.txt"]);
        assert_eq!(matching("  other ", &names), ["other"]);
        assert_eq!(matching("", &names).len(), 4);
        assert_eq!(matching(" ; ", &names).len(), 4);
        assert!(matching("absent", &names).is_empty());
    }

    #[test]
    fn globs_match_the_whole_name() {
        let names = ["a1.jpg", "a10.JPG", "b2.png", "x.jpg.txt", "two\nlines.jpg"];
        assert_eq!(
            matching("*.jpg", &names),
            ["a1.jpg", "a10.JPG", "two\nlines.jpg"]
        );
        assert_eq!(matching("a?.jpg", &names), ["a1.jpg"]);
        assert_eq!(matching("[ab][0-9].*", &names), ["a1.jpg", "b2.png"]);
        assert_eq!(matching("*.{png,txt}", &names), ["b2.png", "x.jpg.txt"]);
        assert_eq!(matching("?.txt", &["é.txt", "한.txt", "ab.txt"]).len(), 2);
        assert_eq!(matching("[!ab]*", &["a", "b", "c"]), ["c"]);
        assert_eq!(matching("[^ab]*", &["a", "^", "c"]), ["^", "c"]);
        assert_eq!(matching("[]x]*", &["]", "x1", "y"]), ["]", "x1"]);
        assert_eq!(matching("[!]x]*", &["]", "x1", "y"]), ["y"]);
        assert_eq!(matching("[é]?", &["e1", "é2", "a3"]), ["e1", "é2"]);
        assert_eq!(matching("[a&&b]*", &["a", "b", "&", "c"]), ["&", "a", "b"]);
        assert_eq!(matching("\\*a?", &["*ab", "xab"]), ["*ab"]);
        assert_eq!(matching("a.*", &["a.b", "axb"]), ["a.b"]);
        assert_eq!(matching("}*,", &["}a,", "a"]), ["}a,"]);
    }

    #[test]
    fn several_patterns_are_joined_by_semicolons() {
        let names = ["a.jpg", "b.png", "notes one", "z"];
        assert_eq!(
            matching("*.jpg; *.png ;one", &names),
            ["a.jpg", "b.png", "notes one"]
        );
        assert_eq!(matching("notes one", &names), ["notes one"]);
        assert!(matching("notes z", &names).is_empty());
    }

    #[test]
    fn unfinished_globs_are_plain_text() {
        let names = ["[draft] a", "[1", "b", "what?"];
        assert_eq!(matching("[1", &names), ["[1"]);
        assert_eq!(matching("[draft]", &names), ["[draft] a"]);
        assert_eq!(matching("what?", &names), ["what?"]);
        assert_eq!(matching("[z-a]", &["[z-a]", "z"]), ["[z-a]"]);
        assert_eq!(matching("*{a", &["x*{a", "xa"]), ["x*{a"]);
        assert_eq!(matching("[]", &["[]", "a"]), ["[]"]);
        assert_eq!(matching("a*\\", &["a*\\", "ab"]), ["a*\\"]);
        assert!(Pattern::new("").is_empty());
        assert!(!Pattern::new("").matches("a"));
    }

    #[test]
    fn name_groups() {
        let entries = [
            entry("beta"),
            entry("Bravo"),
            entry("éclair"),
            entry("echo"),
            entry("7up"),
            entry("10"),
            entry("_x"),
            entry("(copy)"),
            folder("Books"),
            entry("жук"),
        ];
        let groups = grouped(&entries, &Sort::default(), GroupKey::Name);
        assert_eq!(labels(&groups), ["#", "0–9", "B", "E", "Ж"]);
        assert_eq!(groups[1].1, ["7up", "10"]);
        assert_eq!(groups[2].1, ["Books", "beta", "Bravo"]);
        assert_eq!(groups[3].1, ["echo", "éclair"]);
        let order = Sort {
            descending: true,
            ..Sort::default()
        };
        let groups = grouped(&entries, &order, GroupKey::Name);
        assert_eq!(labels(&groups), ["Ж", "E", "B", "0–9", "#"]);
        assert_eq!(groups[2].1, ["Books", "Bravo", "beta"]);
    }

    #[test]
    fn groups_keep_the_chosen_sort_inside() {
        let mut entries = [entry("a1"), entry("a2"), entry("b1"), entry("a3")];
        entries[0].size = 10;
        entries[1].size = 30;
        entries[2].size = 40;
        entries[3].size = 20;
        let mut order = sort(SortKey::Size);
        order.descending = true;
        let groups = grouped(&entries, &order, GroupKey::Name);
        assert_eq!(labels(&groups), ["A", "B"]);
        assert_eq!(groups[0].1, ["a2", "a3", "a1"]);
    }

    #[test]
    fn type_groups() {
        let mut entries = [entry("a"), entry("b"), entry("c"), folder("d")];
        entries[0].mime = "image/png".into();
        entries[1].mime = "image/jpeg".into();
        let groups = grouped(&entries, &Sort::default(), GroupKey::Type);
        assert_eq!(
            labels(&groups),
            ["Folder", "JPEG image", "Plain text", "PNG image"]
        );
        let mut order = sort(SortKey::Type);
        order.descending = true;
        let groups = grouped(&entries, &order, GroupKey::Type);
        assert_eq!(
            labels(&groups),
            ["PNG image", "Plain text", "JPEG image", "Folder"]
        );
    }

    #[test]
    fn modified_groups() {
        let dates = [
            ("future", "2026-06-20T10:00:00+02:00"),
            ("later today", "2026-06-18T23:00:00+02:00"),
            ("today", "2026-06-18T00:00:00+02:00"),
            ("yesterday", "2026-06-17T23:59:59+02:00"),
            ("monday", "2026-06-15T00:00:00+02:00"),
            ("sunday", "2026-06-14T23:59:59+02:00"),
            ("first", "2026-06-01T00:00:00+02:00"),
            ("may", "2026-05-31T23:59:59+02:00"),
            ("january", "2026-01-01T00:00:00+02:00"),
            ("last year", "2025-12-31T23:59:59+02:00"),
            ("old", "1999-05-05T00:00:00+02:00"),
        ];
        let mut entries: Vec<Entry> = dates
            .iter()
            .map(|(name, date)| Entry {
                modified: Some(at(date)),
                ..entry(name)
            })
            .collect();
        entries.push(Entry {
            modified: None,
            ..entry("none")
        });
        let groups = grouped(&entries, &Sort::default(), GroupKey::Modified);
        let expected = [
            ("Future", vec!["future"]),
            ("Today", vec!["later today", "today"]),
            ("Yesterday", vec!["yesterday"]),
            ("This week", vec!["monday"]),
            ("This month", vec!["first", "sunday"]),
            ("This year", vec!["january", "may"]),
            ("2025", vec!["last year"]),
            ("1999", vec!["old"]),
            ("Unknown date", vec!["none"]),
        ];
        for (group, (label, names)) in groups.iter().zip(&expected) {
            assert_eq!(group.0, *label);
            assert_eq!(&group.1, names, "{label}");
        }
        assert_eq!(groups.len(), expected.len());

        let mut order = sort(SortKey::Modified);
        order.descending = true;
        let groups = grouped(&entries, &order, GroupKey::Modified);
        assert_eq!(labels(&groups)[..2], ["Future", "Today"]);
        order.descending = false;
        let groups = grouped(&entries, &order, GroupKey::Modified);
        assert_eq!(
            labels(&groups),
            [
                "1999",
                "2025",
                "This year",
                "This month",
                "This week",
                "Yesterday",
                "Today",
                "Future",
                "Unknown date"
            ]
        );
    }

    #[test]
    fn a_week_can_begin_in_the_last_year() {
        let day = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
        let today = day(2026, 1, 3);
        assert_eq!(age(day(2026, 1, 1), today).1, "This week");
        assert_eq!(age(day(2025, 12, 29), today).1, "This week");
        assert_eq!(age(day(2025, 12, 28), today).1, "2025");
        assert_eq!(age(day(2026, 6, 14), day(2026, 6, 15)).1, "Yesterday");
    }

    #[test]
    fn size_groups() {
        let sizes = [
            ("empty", 0),
            ("one", 1),
            ("below", MIB - 1),
            ("mib", MIB),
            ("hundred", 100 * MIB),
            ("under", 100 * MIB - 1),
            ("big", GIB - 1),
            ("gib", GIB),
        ];
        let mut entries: Vec<Entry> = sizes
            .iter()
            .map(|(name, size)| Entry {
                size: *size,
                ..entry(name)
            })
            .collect();
        entries.push(folder("folder"));
        let groups = grouped(&entries, &Sort::default(), GroupKey::Size);
        assert_eq!(
            labels(&groups),
            [
                "Folders",
                "Empty",
                "Under 1 MiB",
                "1–100 MiB",
                "100 MiB–1 GiB",
                "Over 1 GiB"
            ]
        );
        assert_eq!(groups[2].1, ["below", "one"]);
        assert_eq!(groups[3].1, ["mib", "under"]);
        assert_eq!(groups[4].1, ["big", "hundred"]);
        let mut order = sort(SortKey::Size);
        order.descending = true;
        let groups = grouped(&entries, &order, GroupKey::Size);
        assert_eq!(
            labels(&groups),
            [
                "Folders",
                "Over 1 GiB",
                "100 MiB–1 GiB",
                "1–100 MiB",
                "Under 1 MiB",
                "Empty"
            ]
        );
    }

    #[test]
    fn large_folders_are_ordered_completely() {
        let entries: Vec<Entry> = (0..20_000_u64)
            .map(|index| {
                entry(&format!(
                    "File {:x}.txt",
                    index.wrapping_mul(0x9E37_79B9) % 65_521
                ))
            })
            .collect();
        for key in [SortKey::Name, SortKey::Extension, SortKey::Size] {
            let arrangement = run(&entries, &Filter::default(), &sort(key), GroupKey::Modified);
            assert_eq!(arrangement.groups.len(), 1);
            assert!(arrangement.order.is_sorted_by(|a, b| {
                natural_cmp(&entries[*a].name, &entries[*b].name, false).is_le()
            }));
            let mut seen = arrangement.order.clone();
            seen.sort_unstable();
            assert!(seen.into_iter().eq(0..entries.len()));
        }
    }
}
