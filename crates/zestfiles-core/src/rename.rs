use crate::ops::{RENAMED, hidden, hold, name_of};
use crate::search::pattern_error;
use crate::undo::Change;
use crate::{Entry, Error, IoContext, Result, entry};
use chrono::format::{Item, StrftimeItems};
use chrono::{DateTime, Datelike, FixedOffset, Local, Offset, TimeDelta, TimeZone, Utc};
use regex::{Captures, Regex, RegexBuilder};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_normalization::char::is_combining_mark;

pub mod media;

use media::{Found, Song, Trouble, Wanted};

const MAX_NAME_BYTES: usize = 255;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Name,
    Extension,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Lower,
    Upper,
    Title,
    Sentence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Start,
    End,
    At(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateSource {
    Modified,
    Created,
    Now,
    Taken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    Replace {
        find: String,
        with: String,
        regex: bool,
        case_sensitive: bool,
    },
    Insert {
        text: String,
        place: Place,
    },
    Remove {
        start: usize,
        count: usize,
    },
    Number {
        start: i64,
        step: i64,
        width: usize,
        place: Place,
        separator: String,
    },
    Date {
        source: DateSource,
        format: String,
        place: Place,
        separator: String,
    },
    Case(Case),
    Template(String),
    Trim,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Invalid(String),
    Duplicate,
    Exists,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    Unread,
    Digitised,
    Changed(Option<Trouble>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub path: PathBuf,
    pub old: String,
    pub new: String,
    pub problem: Option<Problem>,
    pub note: Option<Note>,
}

impl Preview {
    pub fn changed(&self) -> bool {
        self.old != self.new
    }

    fn target(&self) -> Option<PathBuf> {
        let target = self.path.parent()?.join(&self.new);
        (self.changed() && target != self.path).then_some(target)
    }
}

#[derive(Debug)]
enum Piece {
    Text(String),
    Group(usize),
}

#[derive(Debug)]
enum Field {
    Text(String),
    Name,
    Extension,
    Number(usize),
    Date,
    Parent,
    Taken,
    Title,
    Artist,
    Album,
    Track(usize),
}

#[derive(Debug)]
enum Step<'a> {
    Replace(Regex, Vec<Piece>),
    Insert(&'a str, Place),
    Remove(usize, usize),
    Number {
        start: i64,
        step: i64,
        width: usize,
        place: Place,
        separator: &'a str,
    },
    Date {
        source: DateSource,
        items: Vec<Item<'a>>,
        place: Place,
        separator: &'a str,
    },
    Case(Case),
    Template(Vec<Field>),
    Trim,
}

struct Subject<'a> {
    entry: &'a Entry,
    index: usize,
    part: Part,
    stem: &'a str,
    extension: &'a str,
    now: DateTime<Local>,
    found: &'a Found,
    note: Cell<Option<Note>>,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

fn byte_index(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(index, _)| index)
}

fn placed(text: &str, added: &str, place: Place, separator: &str) -> String {
    if added.is_empty() {
        return text.to_string();
    }
    let at = match place {
        Place::Start => 0,
        Place::End => text.len(),
        Place::At(chars) => byte_index(text, chars),
    };
    let (before, after) = text.split_at(at);
    [before, added, after]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

fn padded(value: i128, width: usize) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let width = width.min(MAX_NAME_BYTES);
    format!("{sign}{:0>width$}", value.unsigned_abs())
}

fn title_case(text: &str) -> String {
    let mut inside = false;
    let mut result = String::with_capacity(text.len());
    for letter in text.chars() {
        if letter.is_alphanumeric() {
            if inside {
                result.extend(letter.to_lowercase());
            } else {
                result.extend(letter.to_uppercase());
            }
            inside = true;
        } else {
            result.push(letter);
            inside &= is_combining_mark(letter) || matches!(letter, '\'' | '\u{2019}');
        }
    }
    result
}

fn sentence_case(text: &str) -> String {
    let lower = text.to_lowercase();
    match lower
        .char_indices()
        .find(|(_, letter)| letter.is_alphabetic())
    {
        Some((index, letter)) => {
            let (before, after) = lower.split_at(index);
            let first: String = letter.to_uppercase().collect();
            format!("{before}{first}{}", &after[letter.len_utf8()..])
        }
        None => lower,
    }
}

fn local_time(time: SystemTime) -> Option<DateTime<Local>> {
    let utc: DateTime<Utc> = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => DateTime::UNIX_EPOCH.checked_add_signed(TimeDelta::from_std(after).ok()?),
        Err(before) => {
            DateTime::UNIX_EPOCH.checked_sub_signed(TimeDelta::from_std(before.duration()).ok()?)
        }
    }?;
    (0..=9999)
        .contains(&utc.year())
        .then(|| utc.with_timezone(&Local))
}

fn wall_time(time: chrono::NaiveDateTime) -> DateTime<FixedOffset> {
    let offset = Local
        .offset_from_local_datetime(&time)
        .earliest()
        .unwrap_or_else(|| Local.offset_from_utc_datetime(&time))
        .fix();
    DateTime::from_naive_utc_and_offset(time - offset, offset)
}

fn format_date(time: DateTime<FixedOffset>, items: &[Item<'_>]) -> Option<String> {
    let mut text = String::new();
    write!(text, "{}", time.format_with_items(items.iter())).ok()?;
    Some(text)
}

fn parse_date_format(format: &str) -> Result<Vec<Item<'_>>> {
    StrftimeItems::new(format)
        .parse()
        .ok()
        .filter(|items| format_date(Local::now().fixed_offset(), items).is_some())
        .ok_or_else(|| invalid(format!("The date format \"{format}\" is not valid")))
}

fn parse_replacement(text: &str, pattern: &Regex) -> Result<Vec<Piece>> {
    let mut pieces = Vec::new();
    let mut literal = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        literal.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some(remaining) = after.strip_prefix('$') {
            literal.push('$');
            rest = remaining;
            continue;
        }
        let (name, remaining) = match after
            .strip_prefix('{')
            .and_then(|text| text.split_once('}'))
        {
            Some(found) => found,
            None => {
                let digits = after
                    .find(|letter: char| !letter.is_ascii_digit())
                    .unwrap_or(after.len());
                after.split_at(digits)
            }
        };
        if name.is_empty() {
            literal.push('$');
            rest = after;
            continue;
        }
        let group = match name.parse::<usize>() {
            Ok(number) => Some(number).filter(|number| *number < pattern.captures_len()),
            Err(_) => pattern
                .capture_names()
                .position(|known| known == Some(name)),
        }
        .ok_or_else(|| invalid(format!("The pattern has no group \"{name}\"")))?;
        pieces.push(Piece::Text(std::mem::take(&mut literal)));
        pieces.push(Piece::Group(group));
        rest = remaining;
    }
    literal.push_str(rest);
    pieces.push(Piece::Text(literal));
    Ok(pieces)
}

fn parse_template(template: &str) -> Result<Vec<Field>> {
    let mut fields = Vec::new();
    let mut literal = String::new();
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        literal.push_str(&rest[..at]);
        let (brace, after) = rest[at..].split_at(1);
        if let Some(remaining) = after.strip_prefix(brace) {
            literal.push_str(brace);
            rest = remaining;
            continue;
        }
        let (name, remaining) = (brace == "{")
            .then(|| after.split_once('}'))
            .flatten()
            .ok_or_else(|| invalid(format!("The template has an unmatched {brace}")))?;
        let field = match name {
            "name" => Field::Name,
            "ext" => Field::Extension,
            "date" => Field::Date,
            "parent" => Field::Parent,
            "n" => Field::Number(0),
            "taken" => Field::Taken,
            "title" => Field::Title,
            "artist" => Field::Artist,
            "album" => Field::Album,
            "track" => Field::Track(0),
            _ => name
                .split_once(':')
                .and_then(|(name, width)| match name {
                    "n" => width.parse().ok().map(Field::Number),
                    "track" => width.parse().ok().map(Field::Track),
                    _ => None,
                })
                .ok_or_else(|| invalid(format!("The template has an unknown field {{{name}}}")))?,
        };
        fields.push(Field::Text(std::mem::take(&mut literal)));
        fields.push(field);
        rest = remaining;
    }
    literal.push_str(rest);
    fields.push(Field::Text(literal));
    Ok(fields)
}

fn compile(rule: &Rule) -> Result<Option<Step<'_>>> {
    Ok(Some(match rule {
        Rule::Replace { find, .. } if find.is_empty() => return Ok(None),
        Rule::Replace {
            find,
            with,
            regex,
            case_sensitive,
        } => {
            let pattern = if *regex {
                Cow::Borrowed(find.as_str())
            } else {
                Cow::Owned(regex::escape(find))
            };
            let pattern = RegexBuilder::new(&pattern)
                .case_insensitive(!case_sensitive)
                .build()
                .map_err(|source| pattern_error(&source))?;
            let with = if *regex {
                parse_replacement(with, &pattern)?
            } else {
                vec![Piece::Text(with.clone())]
            };
            Step::Replace(pattern, with)
        }
        Rule::Insert { text, place } => Step::Insert(text, *place),
        Rule::Remove { start, count } => Step::Remove(*start, *count),
        Rule::Number {
            start,
            step,
            width,
            place,
            separator,
        } => Step::Number {
            start: *start,
            step: *step,
            width: *width,
            place: *place,
            separator,
        },
        Rule::Date {
            source,
            format,
            place,
            separator,
        } => Step::Date {
            source: *source,
            items: parse_date_format(format)?,
            place: *place,
            separator,
        },
        Rule::Case(case) => Step::Case(*case),
        Rule::Template(template) => Step::Template(parse_template(template)?),
        Rule::Trim => Step::Trim,
    }))
}

pub fn wanted(rule: &Rule) -> Wanted {
    match rule {
        Rule::Date { source, .. } => Wanted {
            photos: *source == DateSource::Taken,
            songs: false,
        },
        Rule::Template(template) => {
            let fields = parse_template(template).unwrap_or_default();
            Wanted {
                photos: fields.iter().any(|field| matches!(field, Field::Taken)),
                songs: fields.iter().any(|field| {
                    matches!(
                        field,
                        Field::Title | Field::Artist | Field::Album | Field::Track(_)
                    )
                }),
            }
        }
        _ => Wanted::default(),
    }
}

impl Subject<'_> {
    fn date(&self, source: DateSource) -> std::result::Result<DateTime<FixedOffset>, String> {
        match source {
            DateSource::Now => Ok(self.now.fixed_offset()),
            DateSource::Modified => self
                .entry
                .modified
                .and_then(local_time)
                .map(|time| time.fixed_offset())
                .ok_or_else(|| "The date of the last change is not known".into()),
            DateSource::Created => self
                .entry
                .created
                .and_then(local_time)
                .map(|time| time.fixed_offset())
                .ok_or_else(|| "The creation date is not known".into()),
            DateSource::Taken => self.taken(),
        }
    }

    fn taken(&self) -> std::result::Result<DateTime<FixedOffset>, String> {
        let photo = self.found.photos.get(&self.entry.path);
        if let Some(time) = photo.and_then(|photo| photo.original) {
            return Ok(wall_time(time));
        }
        if let Some(time) = photo.and_then(|photo| photo.digitised) {
            self.note.set(Some(Note::Digitised));
            return Ok(wall_time(time));
        }
        let trouble = photo.and_then(|photo| photo.trouble);
        self.note.set(Some(Note::Changed(trouble)));
        self.date(DateSource::Modified)
    }

    fn tag<'a, T>(
        &'a self,
        name: &str,
        value: impl Fn(&'a Song) -> Option<T>,
    ) -> std::result::Result<T, String> {
        let song = self.found.songs.get(&self.entry.path);
        song.and_then(value)
            .ok_or_else(|| match song.and_then(|song| song.trouble) {
                Some(Trouble::NoProgram) => {
                    format!("ffprobe is not installed, it reads the {name}")
                }
                _ => format!("The {name} is not known"),
            })
    }

    fn words<'a>(
        &'a self,
        name: &str,
        value: impl Fn(&'a Song) -> Option<&'a String>,
    ) -> std::result::Result<String, String> {
        Ok(self.tag(name, value)?.replace('/', "-"))
    }

    fn fill(&self, fields: &[Field], text: &str) -> std::result::Result<String, String> {
        let (name, extension) = match self.part {
            Part::Name => (text, self.extension),
            Part::Extension => (self.stem, text),
            Part::Both => split(self.entry, text),
        };
        let mut filled = String::new();
        for field in fields {
            match field {
                Field::Text(text) => filled.push_str(text),
                Field::Name => filled.push_str(name),
                Field::Extension => filled.push_str(extension),
                Field::Number(width) => filled.push_str(&padded(self.index as i128 + 1, *width)),
                Field::Date => {
                    let date = self.date(DateSource::Modified)?;
                    filled.push_str(&date.format("%Y-%m-%d").to_string());
                }
                Field::Parent => {
                    if let Some(folder) = self.entry.path.parent().and_then(Path::file_name) {
                        filled.push_str(&folder.to_string_lossy());
                    }
                }
                Field::Taken => {
                    let date = self.taken()?;
                    filled.push_str(&date.format("%Y-%m-%d").to_string());
                }
                Field::Title => {
                    filled.push_str(&self.words("title", |song| song.title.as_ref())?);
                }
                Field::Artist => {
                    filled.push_str(&self.words("artist", |song| song.artist.as_ref())?);
                }
                Field::Album => {
                    filled.push_str(&self.words("album", |song| song.album.as_ref())?);
                }
                Field::Track(width) => {
                    let track = self.tag("track number", |song| song.track)?;
                    filled.push_str(&padded(track.into(), *width));
                }
            }
        }
        Ok(filled)
    }

    fn run(&self, step: &Step<'_>, text: &str) -> std::result::Result<String, String> {
        Ok(match step {
            Step::Replace(pattern, with) => pattern
                .replace_all(text, |captures: &Captures<'_>| {
                    with.iter()
                        .map(|piece| match piece {
                            Piece::Text(text) => text.as_str(),
                            Piece::Group(group) => {
                                captures.get(*group).map_or("", |group| group.as_str())
                            }
                        })
                        .collect::<String>()
                })
                .into_owned(),
            Step::Insert(added, place) => placed(text, added, *place, ""),
            Step::Remove(start, count) => {
                let from = byte_index(text, *start);
                let to = byte_index(text, start.saturating_add(*count));
                format!("{}{}", &text[..from], &text[to..])
            }
            Step::Number {
                start,
                step,
                width,
                place,
                separator,
            } => {
                let value = i128::from(*start) + i128::from(*step) * self.index as i128;
                placed(text, &padded(value, *width), *place, separator)
            }
            Step::Date {
                source,
                items,
                place,
                separator,
            } => {
                let date = format_date(self.date(*source)?, items)
                    .ok_or("The date cannot be written in this format")?;
                placed(text, &date, *place, separator)
            }
            Step::Case(Case::Lower) => text.to_lowercase(),
            Step::Case(Case::Upper) => text.to_uppercase(),
            Step::Case(Case::Title) => title_case(text),
            Step::Case(Case::Sentence) => sentence_case(text),
            Step::Template(fields) => self.fill(fields, text)?,
            Step::Trim => text.split_whitespace().collect::<Vec<_>>().join(" "),
        })
    }
}

fn split<'a>(entry: &Entry, name: &'a str) -> (&'a str, &'a str) {
    match entry::extension(name) {
        Some(extension) if !entry.is_dir() => {
            (&name[..name.len() - extension.len() - 1], extension)
        }
        _ => (name, ""),
    }
}

fn rewrite(
    entry: &Entry,
    old: &str,
    index: usize,
    steps: &[Step<'_>],
    part: Part,
    now: DateTime<Local>,
    found: &Found,
) -> std::result::Result<(String, Option<Note>), String> {
    if entry.is_dir() && part == Part::Extension {
        return Ok((old.to_string(), None));
    }
    let (stem, extension) = split(entry, old);
    let subject = Subject {
        entry,
        index,
        part,
        stem,
        extension,
        now,
        found,
        note: Cell::default(),
    };
    let start = match part {
        Part::Name => stem,
        Part::Extension => extension,
        Part::Both => old,
    };
    let text = steps
        .iter()
        .try_fold(start.to_string(), |text, step| subject.run(step, &text))?;
    let (stem, extension) = match part {
        Part::Name if text.is_empty() => return Err("The name is empty".into()),
        Part::Name => (text.as_str(), extension),
        Part::Extension => (stem, text.as_str()),
        Part::Both => return Ok((text, subject.note.get())),
    };
    let new = if extension.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{extension}")
    };
    Ok((new, subject.note.get()))
}

fn name_problem(path: &Path, new: &str) -> Option<String> {
    let Some(old) = path.file_name() else {
        return Some("This folder cannot be renamed".into());
    };
    let message = if new.is_empty() {
        "The name is empty"
    } else if new == "." || new == ".." {
        "This name is reserved"
    } else if new.contains('/') {
        "The name contains a slash"
    } else if new.contains('\0') {
        "The name contains a null character"
    } else if new.len() > MAX_NAME_BYTES {
        "The name is too long"
    } else if old.to_str().is_none() && new.contains(char::REPLACEMENT_CHARACTER) {
        "The name contains unreadable characters that would be lost"
    } else {
        return None;
    };
    Some(message.into())
}

fn is_listed(path: &Path) -> bool {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return true;
    };
    match fs::read_dir(folder) {
        Ok(items) => items.flatten().any(|item| item.file_name() == name),
        Err(_) => true,
    }
}

fn is_other_spelling(source: &Path, target: &Path) -> bool {
    let identity = |path| {
        let metadata = fs::symlink_metadata(path).ok()?;
        Some((metadata.dev(), metadata.ino()))
    };
    identity(source).is_some_and(|own| identity(target) == Some(own)) && !is_listed(target)
}

fn blocks(source: &Path, target: &Path) -> bool {
    fs::symlink_metadata(target).is_ok() && !is_other_spelling(source, target)
}

fn find_problems(previews: &mut [Preview], in_the_way: &dyn Fn(&Path, &Path) -> bool) {
    for preview in previews.iter_mut() {
        if preview.problem.is_none() && preview.changed() {
            preview.problem = name_problem(&preview.path, &preview.new).map(Problem::Invalid);
        }
    }
    let targets: Vec<Option<PathBuf>> = previews
        .iter()
        .map(|preview| match preview.problem {
            None => Some(preview.target().unwrap_or_else(|| preview.path.clone())),
            Some(_) => None,
        })
        .collect();
    let mut results: HashMap<&Path, (usize, bool)> = HashMap::new();
    let mut sources: HashMap<PathBuf, usize> = HashMap::new();
    let mut leaving = HashSet::new();
    for (preview, target) in previews.iter().zip(&targets) {
        let Some(target) = target else { continue };
        let changed = *target != preview.path;
        let result = results.entry(target).or_default();
        result.0 += 1;
        result.1 |= changed;
        *sources.entry(preview.path.clone()).or_default() += 1;
        if changed {
            leaving.insert(preview.path.clone());
        }
    }
    for (preview, target) in previews.iter_mut().zip(&targets) {
        let Some(target) = target else { continue };
        let changed = *target != preview.path;
        let clashes = results
            .get(target.as_path())
            .is_some_and(|(count, any_changed)| *count > 1 && *any_changed);
        let repeated = changed && sources.get(&preview.path).is_some_and(|count| *count > 1);
        if clashes || repeated {
            preview.problem = Some(Problem::Duplicate);
        } else if changed && !leaving.contains(target) && in_the_way(&preview.path, target) {
            preview.problem = Some(Problem::Exists);
        }
    }
}

pub fn preview(entries: &[Entry], rules: &[Rule], part: Part) -> Result<Vec<Preview>> {
    preview_with(entries, rules, part, &Found::default())
}

pub fn preview_with(
    entries: &[Entry],
    rules: &[Rule],
    part: Part,
    found: &Found,
) -> Result<Vec<Preview>> {
    previews(entries, rules, part, found, &blocks)
}

pub fn preview_among(
    known: &HashSet<PathBuf>,
    entries: &[Entry],
    rules: &[Rule],
    part: Part,
    found: &Found,
) -> Result<Vec<Preview>> {
    previews(entries, rules, part, found, &|_, target| {
        known.contains(target)
    })
}

fn previews(
    entries: &[Entry],
    rules: &[Rule],
    part: Part,
    found: &Found,
    in_the_way: &dyn Fn(&Path, &Path) -> bool,
) -> Result<Vec<Preview>> {
    let wanted = rules
        .iter()
        .map(wanted)
        .fold(Wanted::default(), Wanted::with);
    let now = Local::now();
    let steps: Vec<Step<'_>> = rules
        .iter()
        .filter_map(|rule| compile(rule).transpose())
        .collect::<Result<_>>()?;
    let mut previews: Vec<Preview> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let old = entry::display_name(&entry.path);
            let (new, note, problem) = if found.has(&entry.path, wanted) {
                match rewrite(entry, &old, index, &steps, part, now, found) {
                    Ok((new, note)) => (new, note, None),
                    Err(message) => (old.clone(), None, Some(Problem::Invalid(message))),
                }
            } else {
                (old.clone(), Some(Note::Unread), None)
            };
            Preview {
                path: entry.path.clone(),
                old,
                new,
                problem,
                note,
            }
        })
        .collect();
    find_problems(&mut previews, in_the_way);
    Ok(previews)
}

fn rename_new(from: &Path, to: &Path) -> Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Err(Errno::EXIST) => Err(Error::Exists(to.to_path_buf())),
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => rename_checked(from, to),
        result => result.at(from),
    }
}

fn rename_checked(from: &Path, to: &Path) -> Result<()> {
    match fs::symlink_metadata(to) {
        Ok(_) => Err(Error::Exists(to.to_path_buf())),
        Err(source) if source.kind() == io::ErrorKind::NotFound => fs::rename(from, to).at(from),
        Err(source) => Err(source).at(to),
    }
}

#[derive(Debug, Default)]
struct Moves(Vec<(PathBuf, PathBuf)>);

impl Moves {
    fn direct(&mut self, from: &Path, to: &Path) -> Result<()> {
        rename_new(from, to)?;
        self.0.push((from.to_path_buf(), to.to_path_buf()));
        Ok(())
    }

    fn aside(&mut self, from: &Path) -> Result<PathBuf> {
        let folder = from.parent().unwrap_or(Path::new("/"));
        loop {
            let to = hidden(folder, name_of(from)?, RENAMED);
            match self.direct(from, &to) {
                Ok(()) => return Ok(to),
                Err(Error::Exists(_)) => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn rename(&mut self, from: &Path, to: &Path) -> Result<()> {
        match self.direct(from, to) {
            Err(Error::Exists(_)) if is_other_spelling(from, to) => {
                let aside = self.aside(from)?;
                self.direct(&aside, to)
            }
            result => result,
        }
    }

    fn all(&mut self, wanted: &[(PathBuf, PathBuf)]) -> Result<()> {
        let sources: HashMap<&Path, usize> = wanted
            .iter()
            .enumerate()
            .map(|(index, (from, _))| (from.as_path(), index))
            .collect();
        let mut order: Vec<usize> = (0..wanted.len()).collect();
        order.sort_by_key(|index| std::cmp::Reverse(wanted[*index].0.components().count()));
        let mut taken = vec![false; wanted.len()];
        for first in order {
            if taken[first] {
                continue;
            }
            taken[first] = true;
            let mut chain = vec![first];
            let mut blocker = sources.get(wanted[first].1.as_path()).copied();
            while let Some(index) = blocker.filter(|index| !taken[*index]) {
                taken[index] = true;
                chain.push(index);
                blocker = sources.get(wanted[index].1.as_path()).copied();
            }
            let (from, to) = &wanted[first];
            let swaps = blocker == Some(first);
            let _lock = swaps.then(|| hold(from));
            let aside = if swaps { Some(self.aside(from)?) } else { None };
            for index in chain[1..].iter().rev() {
                let (from, to) = &wanted[*index];
                self.rename(from, to)?;
            }
            self.rename(aside.as_deref().unwrap_or(from), to)?;
        }
        Ok(())
    }

    fn roll_back(&self, cause: Error) -> Error {
        let stuck: Vec<String> = self
            .0
            .iter()
            .rev()
            .filter(|(from, to)| rename_new(to, from).is_err())
            .map(|(from, to)| format!("{} is now {}", from.display(), to.display()))
            .collect();
        if stuck.is_empty() {
            cause
        } else {
            invalid(format!(
                "{cause}. Some names could not be put back: {}",
                stuck.join(", ")
            ))
        }
    }
}

pub fn apply(previews: &[Preview]) -> Result<Vec<Change>> {
    let mut checked = previews.to_vec();
    find_problems(&mut checked, &blocks);
    for preview in &checked {
        match &preview.problem {
            None => {}
            Some(Problem::Invalid(message)) => {
                return Err(invalid(format!("{}: {message}", preview.old)));
            }
            Some(Problem::Duplicate) => {
                return Err(invalid(format!(
                    "More than one item would be called {}",
                    preview.new
                )));
            }
            Some(Problem::Exists) => {
                return Err(Error::Exists(
                    preview.target().unwrap_or_else(|| preview.path.clone()),
                ));
            }
        }
    }
    let wanted: Vec<(PathBuf, PathBuf)> = checked
        .into_iter()
        .filter_map(|preview| Some((preview.target()?, preview.path)))
        .map(|(to, from)| (from, to))
        .collect();
    let mut moves = Moves::default();
    if let Err(error) = moves.all(&wanted) {
        return Err(moves.roll_back(error));
    }
    Ok(moves
        .0
        .into_iter()
        .map(|(from, to)| Change::Moved { from, to })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::symlink;
    use std::time::Duration;
    use tempfile::TempDir;

    fn sample(name: &str, kind: Kind) -> Entry {
        Entry {
            path: Path::new("/nonexistent-folder/album").join(name),
            name: name.into(),
            kind,
            link_target: None,
            hidden: false,
            size: 0,
            modified: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
            accessed: None,
            created: None,
            mode: 0o644,
            uid: 0,
            gid: 0,
            device: 0,
            inode: 0,
            links: 1,
            mime: "application/octet-stream".into(),
        }
    }

    fn previews(names: &[&str], rules: &[Rule], part: Part) -> Vec<Preview> {
        let entries: Vec<_> = names.iter().map(|name| sample(name, Kind::File)).collect();
        preview(&entries, rules, part).unwrap()
    }

    #[test]
    fn names_that_are_known_to_be_taken_are_not_looked_up() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("unseen.txt"), "").unwrap();
        let at = |name: &str| Entry {
            path: folder.path().join(name),
            ..sample(name, Kind::File)
        };
        let known = HashSet::from([folder.path().join("a.txt"), folder.path().join("b.txt")]);
        let problem = |with: &str| {
            let rules = [replace("a", with, false, true)];
            preview_among(
                &known,
                &[at("a.txt")],
                &rules,
                Part::Name,
                &Found::default(),
            )
            .unwrap()[0]
                .problem
                .clone()
        };
        assert_eq!(problem("b"), Some(Problem::Exists));
        assert_eq!(problem("c"), None);
        assert_eq!(problem("unseen"), None);
    }

    fn renamed(names: &[&str], rules: &[Rule], part: Part) -> Vec<String> {
        previews(names, rules, part)
            .into_iter()
            .map(|preview| {
                assert_eq!(preview.problem, None, "{}", preview.old);
                preview.new
            })
            .collect()
    }

    fn one(name: &str, rule: Rule) -> String {
        renamed(&[name], &[rule], Part::Name).remove(0)
    }

    fn replace(find: &str, with: &str, regex: bool, case_sensitive: bool) -> Rule {
        Rule::Replace {
            find: find.into(),
            with: with.into(),
            regex,
            case_sensitive,
        }
    }

    fn number(start: i64, step: i64, width: usize, place: Place, separator: &str) -> Rule {
        Rule::Number {
            start,
            step,
            width,
            place,
            separator: separator.into(),
        }
    }

    fn date(source: DateSource, format: &str, place: Place, separator: &str) -> Rule {
        Rule::Date {
            source,
            format: format.into(),
            place,
            separator: separator.into(),
        }
    }

    fn insert(text: &str, place: Place) -> Rule {
        Rule::Insert {
            text: text.into(),
            place,
        }
    }

    fn template(text: &str) -> Rule {
        Rule::Template(text.into())
    }

    fn message(result: Result<Vec<Preview>>) -> String {
        result.unwrap_err().to_string()
    }

    fn reason(name: &str, rule: Rule, part: Part) -> String {
        match previews(&[name], &[rule], part).remove(0).problem {
            Some(Problem::Invalid(message)) => message,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn no_rules_change_nothing() {
        for part in [Part::Name, Part::Extension, Part::Both] {
            for name in ["a.txt", ".bashrc", "a.", "a..b", "noext", " ", "a.b.c"] {
                let preview = previews(&[name], &[], part).remove(0);
                assert_eq!(preview.new, name);
                assert!(!preview.changed());
                assert_eq!(preview.problem, None);
            }
        }
        assert_eq!(preview(&[], &[Rule::Trim], Part::Name).unwrap(), []);
    }

    #[test]
    fn literal_replace_is_not_a_pattern() {
        assert_eq!(
            one("a.b(1).txt", replace("b(1)", "$1", false, true)),
            "a.$1.txt"
        );
        assert_eq!(one("aXbx.txt", replace("x", "-", false, false)), "a-b-.txt");
        assert_eq!(one("aXbx.txt", replace("x", "-", false, true)), "aXb-.txt");
        assert_eq!(one("ÄÖ.txt", replace("äö", "ao", false, false)), "ao.txt");
        assert_eq!(one("abc.txt", replace("", "-", false, true)), "abc.txt");
        assert_eq!(one("abc.txt", replace("", "-", true, true)), "abc.txt");
    }

    #[test]
    fn regex_replace_supports_capture_groups() {
        let rule = |find: &str, with: &str| replace(find, with, true, true);
        assert_eq!(
            one("Artist - Song.mp3", rule(r"(.+) - (.+)", "$2_$1")),
            "Song_Artist.mp3"
        );
        assert_eq!(one("ab.txt", rule("(?<x>a)", "${x}${1}2")), "aa2b.txt");
        assert_eq!(one("ab.txt", rule("a", "$0$0")), "aab.txt");
        assert_eq!(
            one("5.txt", rule("5", "$$5 US$ $x ${}")),
            "$5 US$ $x ${}.txt"
        );
        assert_eq!(one("ab.txt", rule("(x)?a", "[$1]")), "[]b.txt");
        assert_eq!(one("ABC.txt", replace("b", "", true, false)), "AC.txt");
        assert_eq!(one("ABC.txt", replace("b", "", true, true)), "ABC.txt");
    }

    #[test]
    fn broken_regex_rules_are_errors() {
        let entries = [sample("a", Kind::File)];
        assert_eq!(
            message(preview(
                &entries,
                &[replace("(a", "", true, true)],
                Part::Name
            )),
            "The pattern is not valid: unclosed group"
        );
        assert_eq!(
            message(preview(
                &entries,
                &[replace("a", "$1", true, true)],
                Part::Name
            )),
            "The pattern has no group \"1\""
        );
        assert_eq!(
            message(preview(
                &entries,
                &[replace("a", "${who}", true, true)],
                Part::Name
            )),
            "The pattern has no group \"who\""
        );
    }

    #[test]
    fn insert_counts_characters() {
        assert_eq!(one("日本.txt", insert("-", Place::Start)), "-日本.txt");
        assert_eq!(one("日本.txt", insert("-", Place::End)), "日本-.txt");
        assert_eq!(one("日本.txt", insert("é", Place::At(1))), "日é本.txt");
        assert_eq!(one("日本.txt", insert("-", Place::At(0))), "-日本.txt");
        assert_eq!(one("日本.txt", insert("-", Place::At(99))), "日本-.txt");
        assert_eq!(one("a.txt", insert("", Place::At(1))), "a.txt");
    }

    #[test]
    fn remove_counts_characters_and_stops_at_the_end() {
        let remove = |start, count| Rule::Remove { start, count };
        assert_eq!(one("日本語.txt", remove(1, 1)), "日語.txt");
        assert_eq!(one("日本語.txt", remove(1, 99)), "日.txt");
        assert_eq!(one("日本語.txt", remove(9, 1)), "日本語.txt");
        assert_eq!(one("日本語.txt", remove(1, 0)), "日本語.txt");
        assert_eq!(one("日本語.txt", remove(2, usize::MAX)), "日本.txt");
    }

    #[test]
    fn numbers_step_and_pad() {
        let names = ["a.txt", "b.txt", "c.txt"];
        assert_eq!(
            renamed(&names, &[number(8, 1, 2, Place::End, "_")], Part::Name),
            ["a_08.txt", "b_09.txt", "c_10.txt"]
        );
        assert_eq!(
            renamed(&names, &[number(1, -1, 3, Place::Start, " ")], Part::Name),
            ["001 a.txt", "000 b.txt", "-001 c.txt"]
        );
        assert_eq!(
            one("abcd.txt", number(7, 1, 0, Place::At(2), "-")),
            "ab-7-cd.txt"
        );
        assert_eq!(
            one("ab.txt", number(7, 1, 0, Place::At(0), "-")),
            "7-ab.txt"
        );
    }

    #[test]
    fn extreme_numbers_do_not_overflow() {
        assert_eq!(padded(i128::from(i64::MIN), 0), "-9223372036854775808");
        assert_eq!(padded(0, 0), "0");
        assert_eq!(padded(5, usize::MAX).len(), MAX_NAME_BYTES);
        let names = ["a", "b"];
        assert_eq!(
            renamed(
                &names,
                &[number(i64::MAX, i64::MAX, 0, Place::End, "")],
                Part::Name
            ),
            ["a9223372036854775807", "b18446744073709551614"]
        );
    }

    #[test]
    fn dates_use_the_chosen_source() {
        let mut entry = sample("a.txt", Kind::File);
        let day = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        entry.modified = Some(day(1_686_830_400));
        entry.created = Some(day(1_592_222_400));
        let new = |source, format, place| {
            preview(
                std::slice::from_ref(&entry),
                &[date(source, format, place, "_")],
                Part::Name,
            )
            .unwrap()
            .remove(0)
            .new
        };
        assert_eq!(
            new(DateSource::Modified, "%Y-%m", Place::Start),
            "2023-06_a.txt"
        );
        assert_eq!(new(DateSource::Created, "%Y", Place::End), "a_2020.txt");
        assert_eq!(new(DateSource::Modified, "", Place::End), "a.txt");
        let year = Local::now().year();
        let this_year: i32 = new(DateSource::Now, "%Y", Place::End)
            .trim_start_matches("a_")
            .trim_end_matches(".txt")
            .parse()
            .unwrap();
        assert!((year..=year + 1).contains(&this_year));
    }

    #[test]
    fn missing_and_absurd_dates_are_reported_per_file() {
        assert_eq!(
            reason(
                "a",
                date(DateSource::Created, "%Y", Place::End, ""),
                Part::Name
            ),
            "The creation date is not known"
        );
        let mut entry = sample("a", Kind::File);
        entry.modified = None;
        let rule = date(DateSource::Modified, "%Y", Place::End, "");
        for modified in [
            None,
            Some(UNIX_EPOCH + Duration::from_secs(1 << 62)),
            Some(UNIX_EPOCH + Duration::from_secs(8_210_266_876_799)),
            UNIX_EPOCH.checked_sub(Duration::from_secs(1 << 61)),
        ] {
            entry.modified = modified;
            let result = preview(
                std::slice::from_ref(&entry),
                std::slice::from_ref(&rule),
                Part::Name,
            )
            .unwrap();
            assert_eq!(
                result[0].problem,
                Some(Problem::Invalid(
                    "The date of the last change is not known".into()
                ))
            );
        }
        entry.modified = UNIX_EPOCH.checked_sub(Duration::from_secs(20 * 86400));
        let result = preview(&[entry], &[rule], Part::Name).unwrap();
        assert_eq!(result[0].new, "a1969");
    }

    #[test]
    fn invalid_date_formats_are_errors() {
        let entries = [sample("a", Kind::File)];
        for format in ["%", "%Q", "%Y-%", "%5"] {
            assert_eq!(
                message(preview(
                    &entries,
                    &[date(DateSource::Now, format, Place::End, "")],
                    Part::Name
                )),
                format!("The date format \"{format}\" is not valid")
            );
        }
        assert_eq!(
            reason("a", date(DateSource::Now, "%D", Place::End, ""), Part::Name),
            "The name contains a slash"
        );
    }

    #[test]
    fn case_rules() {
        let case = |name, case| one(name, Rule::Case(case));
        assert_eq!(case("Ärger IST.TXT", Case::Lower), "ärger ist.TXT");
        assert_eq!(case("ärger ist.txt", Case::Upper), "ÄRGER IST.txt");
        assert_eq!(case("straße.txt", Case::Upper), "STRASSE.txt");
        assert_eq!(
            case("the qUICK_brown-fox.txt", Case::Title),
            "The Quick_Brown-Fox.txt"
        );
        assert_eq!(
            case("don't stop 2nd.txt", Case::Title),
            "Don't Stop 2nd.txt"
        );
        assert_eq!(case("e\u{301}cole.txt", Case::Title), "E\u{301}cole.txt");
        assert_eq!(
            case("01 the QUICK fox.txt", Case::Sentence),
            "01 The quick fox.txt"
        );
        assert_eq!(case("élan VITAL.txt", Case::Sentence), "Élan vital.txt");
        assert_eq!(case("123.txt", Case::Sentence), "123.txt");
    }

    #[test]
    fn templates_fill_every_field() {
        let names = ["one.txt", "two.jpg"];
        let day = DateTime::from_timestamp(1_700_000_000, 0)
            .unwrap()
            .with_timezone(&Local)
            .format("%Y-%m-%d");
        assert_eq!(
            renamed(
                &names,
                &[template("{parent} {name}-{ext}-{n}-{n:3}-{date}")],
                Part::Name
            ),
            [
                format!("album one-txt-1-001-{day}.txt"),
                format!("album two-jpg-2-002-{day}.jpg")
            ]
        );
        assert_eq!(
            renamed(&["a.txt"], &[template("{n}.{name}.{ext}")], Part::Both),
            ["1.a.txt"]
        );
        assert_eq!(
            renamed(&["a.txt"], &[template("{ext}{n}")], Part::Extension),
            ["a.txt1"]
        );
        assert_eq!(
            renamed(&["a.txt"], &[template("{name}")], Part::Extension),
            ["a.a"]
        );
        assert_eq!(one("a.txt", template("{{{name}}}{{n}}")), "{a}{n}.txt");
    }

    #[test]
    fn templates_see_the_result_of_earlier_rules() {
        assert_eq!(
            renamed(
                &["a b.TXT"],
                &[
                    Rule::Case(Case::Upper),
                    template("{name}!"),
                    insert("x", Place::End)
                ],
                Part::Name
            ),
            ["A B!x.TXT"]
        );
    }

    #[test]
    fn broken_templates_are_errors() {
        let entries = [sample("a", Kind::File)];
        for (text, expected) in [
            ("{name", "The template has an unmatched {"),
            ("name}", "The template has an unmatched }"),
            ("{what}", "The template has an unknown field {what}"),
            ("{}", "The template has an unknown field {}"),
            ("{n:}", "The template has an unknown field {n:}"),
            ("{n:-1}", "The template has an unknown field {n:-1}"),
        ] {
            assert_eq!(
                message(preview(&entries, &[template(text)], Part::Name)),
                expected
            );
        }
    }

    #[test]
    fn trim_collapses_every_kind_of_space() {
        assert_eq!(
            one("  a \t\n b\u{a0}\u{a0}c  .txt", Rule::Trim),
            "a b c.txt"
        );
    }

    #[test]
    fn the_part_limits_what_changes() {
        let upper = [Rule::Case(Case::Upper)];
        assert_eq!(renamed(&["a.b.txt"], &upper, Part::Name), ["A.B.txt"]);
        assert_eq!(renamed(&["a.b.txt"], &upper, Part::Extension), ["a.b.TXT"]);
        assert_eq!(renamed(&["a.b.txt"], &upper, Part::Both), ["A.B.TXT"]);
        assert_eq!(renamed(&[".bashrc"], &upper, Part::Name), [".BASHRC"]);
        assert_eq!(renamed(&[".bashrc"], &upper, Part::Extension), [".bashrc"]);
    }

    #[test]
    fn extensions_can_be_added_and_removed() {
        assert_eq!(
            renamed(&["README"], &[insert("md", Place::End)], Part::Extension),
            ["README.md"]
        );
        assert_eq!(
            renamed(
                &["a.txt"],
                &[replace("txt", "", false, true)],
                Part::Extension
            ),
            ["a"]
        );
    }

    #[test]
    fn folders_have_no_extension() {
        let folder = [sample("v1.2", Kind::Directory)];
        let new = |rule: Rule, part| preview(&folder, &[rule], part).unwrap().remove(0).new;
        assert_eq!(new(insert("x", Place::End), Part::Name), "v1.2x");
        assert_eq!(new(insert("x", Place::End), Part::Extension), "v1.2");
        assert_eq!(new(insert("x", Place::End), Part::Both), "v1.2x");
        assert_eq!(new(template("{name}+{ext}"), Part::Both), "v1.2+");
    }

    #[test]
    fn unusable_names_are_reported() {
        let both = |new: &str| reason("a.txt", replace("a.txt", new, false, true), Part::Both);
        assert_eq!(both(""), "The name is empty");
        assert_eq!(both("."), "This name is reserved");
        assert_eq!(both(".."), "This name is reserved");
        assert_eq!(both("a/b"), "The name contains a slash");
        assert_eq!(both("a\0b"), "The name contains a null character");
        assert_eq!(both(&"é".repeat(128)), "The name is too long");
        assert_eq!(
            reason("a.txt", replace("a", "", false, true), Part::Name),
            "The name is empty"
        );
        let longest = "é".repeat(127);
        assert_eq!(
            renamed(&["a"], &[replace("a", &longest, false, true)], Part::Name),
            [longest]
        );
        let mut root = sample("x", Kind::Directory);
        root.path = "/".into();
        let result = preview(&[root], &[insert("x", Place::End)], Part::Name).unwrap();
        assert_eq!(
            result[0].problem,
            Some(Problem::Invalid("This folder cannot be renamed".into()))
        );
    }

    #[test]
    fn equal_results_in_one_folder_are_duplicates() {
        let same = replace("[ab]", "x", true, true);
        let result = previews(&["a.txt", "b.txt", "c.txt"], &[same], Part::Name);
        assert_eq!(result[0].problem, Some(Problem::Duplicate));
        assert_eq!(result[1].problem, Some(Problem::Duplicate));
        assert_eq!(result[2].problem, None);
        let onto = replace("a", "b", false, true);
        let result = previews(&["a", "b"], &[onto], Part::Name);
        assert!(
            result
                .iter()
                .all(|preview| preview.problem == Some(Problem::Duplicate))
        );
        let repeated = previews(&["a", "a"], &[number(1, 1, 0, Place::End, "")], Part::Name);
        assert!(
            repeated
                .iter()
                .all(|preview| preview.problem == Some(Problem::Duplicate))
        );
        let unchanged = previews(&["a", "a"], &[], Part::Name);
        assert!(unchanged.iter().all(|preview| preview.problem.is_none()));
    }

    #[test]
    fn equal_results_in_different_folders_are_fine() {
        let mut entries = [sample("a", Kind::File), sample("b", Kind::File)];
        entries[1].path = "/nonexistent-folder/other/b".into();
        let result = preview(&entries, &[replace(".", "x", true, true)], Part::Name).unwrap();
        assert!(result.iter().all(|preview| preview.problem.is_none()));
    }

    fn folder(names: &[&str]) -> TempDir {
        let root = tempfile::tempdir().unwrap();
        for name in names {
            fs::write(root.path().join(name), name).unwrap();
        }
        root
    }

    fn entries(root: &TempDir, names: &[&str]) -> Vec<Entry> {
        names
            .iter()
            .map(|name| entry::read(root.path().join(name)).unwrap())
            .collect()
    }

    fn contents(root: &TempDir) -> Vec<(String, String)> {
        let mut found: Vec<_> = fs::read_dir(root.path())
            .unwrap()
            .map(|item| {
                let item = item.unwrap();
                (
                    item.file_name().to_string_lossy().into_owned(),
                    fs::read_to_string(item.path()).unwrap_or_default(),
                )
            })
            .collect();
        found.sort();
        found
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(name, text)| (name.to_string(), text.to_string()))
            .collect()
    }

    fn manual(root: &TempDir, list: &[(&str, &str)]) -> Vec<Preview> {
        list.iter()
            .map(|(old, new)| Preview {
                path: root.path().join(old),
                old: old.to_string(),
                new: new.to_string(),
                problem: None,
                note: None,
            })
            .collect()
    }

    fn undo(changes: &[Change]) {
        for change in changes.iter().rev() {
            match change {
                Change::Moved { from, to } => rename_new(to, from).unwrap(),
                other => panic!("{other:?}"),
            }
        }
    }

    fn redo(changes: &[Change]) {
        for change in changes {
            match change {
                Change::Moved { from, to } => rename_new(from, to).unwrap(),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn collisions_with_files_on_disk_are_reported() {
        let root = folder(&["a", "b", "c"]);
        symlink("missing", root.path().join("d")).unwrap();
        for taken in ["b", "d"] {
            let result = preview(
                &entries(&root, &["a"]),
                &[replace("a", taken, false, true)],
                Part::Name,
            )
            .unwrap();
            assert_eq!(result[0].problem, Some(Problem::Exists), "{taken}");
            assert!(matches!(
                apply(&result),
                Err(Error::Exists(path)) if path == root.path().join(taken)
            ));
        }
        let shifted = preview(
            &entries(&root, &["a", "b"]),
            &[
                replace("b", "x", false, true),
                replace("a", "b", false, true),
            ],
            Part::Name,
        )
        .unwrap();
        assert_eq!(shifted[0].new, "b");
        assert!(shifted.iter().all(|preview| preview.problem.is_none()));
        apply(&shifted).unwrap();
        assert_eq!(contents(&root)[0], ("b".into(), "a".into()));
        assert_eq!(contents(&root)[3], ("x".into(), "b".into()));
    }

    #[test]
    fn hard_links_to_the_same_file_still_collide() {
        let root = folder(&["a"]);
        fs::hard_link(root.path().join("a"), root.path().join("A")).unwrap();
        let result = preview(
            &entries(&root, &["a"]),
            &[Rule::Case(Case::Upper)],
            Part::Name,
        )
        .unwrap();
        assert_eq!(result[0].problem, Some(Problem::Exists));
        assert!(!is_other_spelling(
            &root.path().join("a"),
            &root.path().join("A")
        ));
    }

    #[test]
    fn apply_renames_and_undoes() {
        let root = folder(&["a.txt", "b.txt", "same.txt"]);
        let result = preview(
            &entries(&root, &["a.txt", "b.txt", "same.txt"]),
            &[replace("^([ab])$", "new $1", true, true)],
            Part::Name,
        )
        .unwrap();
        let changes = apply(&result).unwrap();
        assert_eq!(
            changes,
            [
                Change::Moved {
                    from: root.path().join("a.txt"),
                    to: root.path().join("new a.txt")
                },
                Change::Moved {
                    from: root.path().join("b.txt"),
                    to: root.path().join("new b.txt")
                },
            ]
        );
        assert_eq!(
            contents(&root),
            pairs(&[
                ("new a.txt", "a.txt"),
                ("new b.txt", "b.txt"),
                ("same.txt", "same.txt")
            ])
        );
        undo(&changes);
        assert_eq!(contents(&root).len(), 3);
        assert_eq!(contents(&root)[0], ("a.txt".into(), "a.txt".into()));
    }

    #[test]
    fn nothing_to_rename_is_fine() {
        let root = folder(&["a"]);
        assert_eq!(apply(&[]).unwrap(), []);
        assert_eq!(apply(&manual(&root, &[("a", "a")])).unwrap(), []);
        assert_eq!(contents(&root), pairs(&[("a", "a")]));
    }

    #[test]
    fn swaps_cycles_and_chains_can_be_undone_and_redone() {
        for list in [
            &[("a", "b"), ("b", "a")][..],
            &[("a", "b"), ("b", "c"), ("c", "d"), ("d", "a")],
            &[("a", "b"), ("b", "c"), ("c", "d"), ("d", "e")],
            &[("d", "e"), ("c", "d"), ("b", "c"), ("a", "b")],
            &[("b", "c"), ("d", "e"), ("a", "b"), ("c", "d")],
            &[("a", "b"), ("b", "a"), ("c", "d"), ("d", "x")],
        ] {
            let root = folder(&["a", "b", "c", "d"]);
            let before = contents(&root);
            let changes = apply(&manual(&root, list)).unwrap();
            let after = contents(&root);
            for (old, new) in list {
                assert!(
                    after.contains(&(new.to_string(), old.to_string())),
                    "{list:?}"
                );
            }
            assert_eq!(after.len(), 4, "{list:?}");
            undo(&changes);
            assert_eq!(contents(&root), before, "{list:?}");
            redo(&changes);
            assert_eq!(contents(&root), after, "{list:?}");
        }
    }

    #[test]
    fn long_chains_are_renamed_in_one_pass() {
        let names: Vec<String> = (0..500).map(|number| number.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let root = folder(&names);
        let list: Vec<(String, String)> = (0..500)
            .map(|number: i32| (number.to_string(), (number + 1).to_string()))
            .collect();
        let list: Vec<(&str, &str)> = list
            .iter()
            .map(|(old, new)| (old.as_str(), new.as_str()))
            .collect();
        assert_eq!(apply(&manual(&root, &list)).unwrap().len(), 500);
        for (old, new) in list {
            assert_eq!(fs::read_to_string(root.path().join(new)).unwrap(), old);
        }
    }

    #[test]
    fn items_inside_a_renamed_folder_are_renamed_first() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("a/b")).unwrap();
        fs::write(root.path().join("a/b/f"), "text").unwrap();
        let list: Vec<Preview> = [("a", "a", "x"), ("a/b", "b", "y"), ("a/b/f", "f", "z")]
            .map(|(path, old, new)| Preview {
                path: root.path().join(path),
                old: old.into(),
                new: new.into(),
                problem: None,
                note: None,
            })
            .into();
        let changes = apply(&list).unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("x/y/z")).unwrap(),
            "text"
        );
        undo(&changes);
        assert_eq!(
            fs::read_to_string(root.path().join("a/b/f")).unwrap(),
            "text"
        );
    }

    #[test]
    fn any_problem_stops_the_whole_rename() {
        let root = folder(&["a", "b"]);
        let mut list = manual(&root, &[("a", "x"), ("b", "y")]);
        list[1].problem = Some(Problem::Invalid("The name is empty".into()));
        assert_eq!(
            apply(&list).unwrap_err().to_string(),
            "b: The name is empty"
        );
        assert_eq!(
            apply(&manual(&root, &[("a", "x"), ("b", "x")]))
                .unwrap_err()
                .to_string(),
            "More than one item would be called x"
        );
        for new in ["", "..", "x/y", "../x"] {
            assert!(apply(&manual(&root, &[("a", new)])).is_err(), "{new}");
        }
        assert_eq!(contents(&root), pairs(&[("a", "a"), ("b", "b")]));
    }

    #[test]
    fn files_that_appeared_after_the_preview_are_kept() {
        let root = folder(&["a"]);
        let list = manual(&root, &[("a", "b")]);
        fs::write(root.path().join("b"), "other").unwrap();
        assert!(matches!(apply(&list), Err(Error::Exists(_))));
        assert!(matches!(
            rename_new(&root.path().join("a"), &root.path().join("b")),
            Err(Error::Exists(_))
        ));
        assert!(matches!(
            rename_checked(&root.path().join("a"), &root.path().join("b")),
            Err(Error::Exists(_))
        ));
        assert_eq!(contents(&root), pairs(&[("a", "a"), ("b", "other")]));
        rename_checked(&root.path().join("a"), &root.path().join("c")).unwrap();
        assert_eq!(contents(&root), pairs(&[("b", "other"), ("c", "a")]));
    }

    #[test]
    fn a_failure_part_way_restores_every_name() {
        let root = folder(&["a", "b", "c"]);
        let before = contents(&root);
        for list in [
            &[("a", "x"), ("b", "y"), ("gone", "z")][..],
            &[("a", "b"), ("b", "a"), ("gone", "z")],
            &[("a", "b"), ("b", "c"), ("c", "gone"), ("gone", "a")],
        ] {
            let error = apply(&manual(&root, list)).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "{}: no such file or folder",
                    root.path().join("gone").display()
                )
            );
            assert_eq!(contents(&root), before, "{list:?}");
        }
    }

    #[test]
    fn names_that_cannot_be_put_back_are_listed() {
        let root = folder(&["a", "x"]);
        let moves = Moves(vec![(root.path().join("a"), root.path().join("x"))]);
        let error = moves.roll_back(Error::Cancelled).to_string();
        assert_eq!(
            error,
            format!(
                "Cancelled. Some names could not be put back: {} is now {}",
                root.path().join("a").display(),
                root.path().join("x").display()
            )
        );
        assert_eq!(contents(&root), pairs(&[("a", "a"), ("x", "x")]));
    }

    #[test]
    fn temporary_names_stay_in_the_same_folder_and_are_unique() {
        let root = folder(&["a", "b"]);
        let mut moves = Moves::default();
        let first = moves.aside(&root.path().join("a")).unwrap();
        let second = moves.aside(&root.path().join("b")).unwrap();
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(root.path()));
        assert_eq!(moves.0.len(), 2);
        assert_eq!(fs::read_to_string(first).unwrap(), "a");
    }

    #[test]
    fn an_item_of_a_stopped_renaming_is_brought_back_and_never_removed() {
        use crate::ops::{leftover, put_back};
        let root = folder(&["a", "b"]);
        let mut moves = Moves::default();
        let aside = moves.aside(&root.path().join("a")).unwrap();
        moves
            .direct(&root.path().join("b"), &root.path().join("a"))
            .unwrap();
        assert!(leftover(&aside).unwrap().must_return);
        assert_eq!(put_back(&aside).unwrap(), root.path().join("a (2)"));
        assert_eq!(contents(&root), pairs(&[("a", "b"), ("a (2)", "a")]));
    }

    #[test]
    fn unreadable_bytes_are_never_replaced() {
        let root = tempfile::tempdir().unwrap();
        let broken = OsString::from_vec(b"a\xff.txt".to_vec());
        fs::write(root.path().join(&broken), "text").unwrap();
        let entries = [entry::read(root.path().join(&broken)).unwrap()];
        let unchanged = preview(&entries, &[], Part::Name).unwrap();
        assert_eq!(unchanged[0].problem, None);
        assert_eq!(apply(&unchanged).unwrap(), []);
        let kept = preview(&entries, &[insert("b", Place::End)], Part::Name).unwrap();
        assert_eq!(
            kept[0].problem,
            Some(Problem::Invalid(
                "The name contains unreadable characters that would be lost".into()
            ))
        );
        assert!(apply(&kept).is_err());
        let cleaned = preview(
            &entries,
            &[replace("\u{fffd}", "b", false, true)],
            Part::Name,
        )
        .unwrap();
        apply(&cleaned).unwrap();
        assert_eq!(contents(&root), pairs(&[("ab.txt", "text")]));
    }

    #[test]
    fn unusual_names_are_renamed() {
        let names = ["-rf", "new\nline", "quote'\" $x"];
        let root = folder(&names);
        let list = preview(
            &entries(&root, &names),
            &[insert("é ", Place::Start)],
            Part::Name,
        )
        .unwrap();
        apply(&list).unwrap();
        for name in names {
            let text = fs::read_to_string(root.path().join(format!("é {name}"))).unwrap();
            assert_eq!(text, name);
        }
    }

    #[test]
    fn symlinks_are_renamed_themselves() {
        let root = folder(&["target"]);
        symlink("target", root.path().join("link")).unwrap();
        symlink("missing", root.path().join("broken")).unwrap();
        apply(&manual(&root, &[("link", "x"), ("broken", "y")])).unwrap();
        assert_eq!(
            fs::read_link(root.path().join("x")).unwrap(),
            OsStr::new("target")
        );
        assert_eq!(
            fs::read_link(root.path().join("y")).unwrap(),
            OsStr::new("missing")
        );
        assert!(root.path().join("target").exists());
    }
}
