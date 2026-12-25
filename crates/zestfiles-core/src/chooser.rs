mod arguments;
mod check;

pub use arguments::{HELP, Parsed, parse};
pub use check::{Ask, Reply, check};

use crate::entry::Entry;
use crate::mime;
use crate::session::{self, Session};
use crate::view::Arrangement;
use globset::{GlobBuilder, GlobMatcher};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const WIDTH: f32 = 960.0;
pub const HEIGHT: f32 = 640.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Open,
    Folder,
    Save,
    SaveFiles,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    Glob(String),
    Mime(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub name: String,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub options: Vec<(String, String)>,
    pub value: String,
}

impl Choice {
    pub fn start(&self) -> String {
        if self.options.is_empty() {
            return if self.value == "true" {
                "true"
            } else {
                "false"
            }
            .into();
        }
        self.options
            .iter()
            .find(|(id, _)| *id == self.value)
            .or_else(|| self.options.first())
            .map(|(id, _)| id.clone())
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub mode: Mode,
    pub multiple: bool,
    pub title: String,
    pub accept: String,
    pub folder: Option<PathBuf>,
    pub file: Option<PathBuf>,
    pub name: Option<OsString>,
    pub files: Vec<OsString>,
    pub filters: Vec<Filter>,
    pub current: usize,
    pub choices: Vec<Choice>,
    pub attached: bool,
}

impl Request {
    pub fn title(&self) -> &str {
        if !self.title.trim().is_empty() {
            return &self.title;
        }
        match (self.mode, self.multiple) {
            (Mode::Open, false) => "Open a file",
            (Mode::Open, true) => "Open files",
            (Mode::Folder, false) => "Choose a folder",
            (Mode::Folder, true) => "Choose folders",
            (Mode::Save, _) => "Save a file",
            (Mode::SaveFiles, _) => "Save files",
        }
    }

    pub fn accept(&self) -> &str {
        if !self.accept.trim().is_empty() {
            return &self.accept;
        }
        match self.mode {
            Mode::Open => "Open",
            Mode::Folder => "Choose",
            Mode::Save | Mode::SaveFiles => "Save",
        }
    }

    pub fn suggested(&self) -> OsString {
        self.name
            .clone()
            .or_else(|| self.file.as_deref()?.file_name().map(Into::into))
            .unwrap_or_default()
    }

    pub fn start(&self) -> usize {
        self.current.min(self.filters.len().saturating_sub(1))
    }

    pub fn wanted(&self, filter: usize) -> Wanted {
        Wanted {
            folders_only: matches!(self.mode, Mode::Folder | Mode::SaveFiles),
            rules: self
                .filters
                .get(filter)
                .filter(|filter| !filter.rules.is_empty())
                .map(|filter| filter.rules.iter().map(Test::new).collect()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub uris: Vec<String>,
    pub choices: Vec<(String, String)>,
    pub filter: Option<usize>,
}

impl Answer {
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn from_line(line: &str) -> Result<Self, String> {
        serde_json::from_str(line).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Debug)]
enum Test {
    Glob(GlobMatcher),
    Name(String),
    Mime(String),
}

impl Test {
    fn new(rule: &Rule) -> Self {
        match rule {
            Rule::Glob(pattern) => {
                glob(pattern).map_or_else(|| Self::Name(pattern.clone()), Self::Glob)
            }
            Rule::Mime(mime) => Self::Mime(mime.clone()),
        }
    }

    fn passes(&self, entry: &Entry) -> bool {
        match self {
            Self::Glob(glob) => {
                entry
                    .path
                    .file_name()
                    .is_some_and(|name| glob.is_match(Path::new(name)))
                    || glob.is_match(&entry.name)
            }
            Self::Name(name) => entry.name == *name,
            Self::Mime(pattern) => mime::matches(&entry.mime, pattern),
        }
    }
}

fn glob(pattern: &str) -> Option<GlobMatcher> {
    let mut text = String::with_capacity(pattern.len());
    let mut class: Option<usize> = None;
    let mut escaped = false;
    let mut starred = false;
    for letter in pattern.chars() {
        let plain = std::mem::take(&mut escaped);
        let repeated = std::mem::replace(&mut starred, letter == '*' && !plain && class.is_none());
        match (letter, class) {
            (_, None) if plain => {}
            ('\\', None) => escaped = true,
            ('*', None) if repeated => continue,
            ('{' | '}', None) => {
                text.push('[');
                text.push(letter);
                text.push(']');
                continue;
            }
            ('[', None) => class = Some(text.len() + 1),
            (']', Some(start)) if !matches!(&text[start..], "" | "!" | "^") => class = None,
            _ => {}
        }
        text.push(letter);
    }
    GlobBuilder::new(&text)
        .literal_separator(false)
        .backslash_escape(true)
        .build()
        .ok()
        .map(|glob| glob.compile_matcher())
}

#[derive(Clone, Debug, Default)]
pub struct Wanted {
    folders_only: bool,
    rules: Option<Vec<Test>>,
}

impl Wanted {
    pub fn accepts(&self, entry: &Entry) -> bool {
        entry.is_dir()
            || (!self.folders_only
                && self
                    .rules
                    .as_ref()
                    .is_none_or(|rules| rules.iter().any(|rule| rule.passes(entry))))
    }

    pub fn keep(&self, entries: &[Entry], arrangement: &mut Arrangement) {
        let wanted: Vec<bool> = arrangement
            .order
            .iter()
            .map(|index| entries.get(*index).is_some_and(|entry| self.accepts(entry)))
            .collect();
        if wanted.iter().all(|wanted| *wanted) {
            return;
        }
        let before = |end: usize| wanted[..end].iter().filter(|wanted| **wanted).count();
        for group in &mut arrangement.groups {
            group.range = before(group.range.start)..before(group.range.end);
        }
        arrangement.groups.retain(|group| !group.range.is_empty());
        let mut place = wanted.iter();
        arrangement
            .order
            .retain(|_| place.next().copied().unwrap_or_default());
    }
}

pub fn load_session(file: &Path) -> Session {
    if file.exists() {
        return session::load(file);
    }
    Session {
        width: WIDTH,
        height: HEIGHT,
        ..Session::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{GroupKey, Sort, arrange};
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::time::SystemTime;
    use tempfile::tempdir;

    fn filter(rules: &[Rule]) -> Request {
        Request {
            filters: vec![Filter {
                name: "Some".into(),
                rules: rules.to_vec(),
            }],
            ..Request::default()
        }
    }

    fn entries(names: &[&str]) -> Vec<Entry> {
        let folder = tempdir().unwrap();
        names
            .iter()
            .map(|name| {
                let path = folder.path().join(OsStr::from_bytes(name.as_bytes()));
                match name.strip_suffix('/') {
                    Some(_) => std::fs::create_dir(&path).unwrap(),
                    None => std::fs::write(&path, "").unwrap(),
                }
                crate::entry::read(&path).unwrap()
            })
            .collect()
    }

    fn passing(rules: &[Rule], names: &[&str]) -> Vec<String> {
        let wanted = filter(rules).wanted(0);
        entries(names)
            .into_iter()
            .filter(|entry| wanted.accepts(entry))
            .map(|entry| entry.name)
            .collect()
    }

    fn globs(patterns: &[&str]) -> Vec<Rule> {
        patterns
            .iter()
            .map(|pattern| Rule::Glob((*pattern).into()))
            .collect()
    }

    #[test]
    fn globs_compare_whole_names_and_capital_letters() {
        let names = ["a.png", "b.PNG", "png", "c.png.txt", ".png"];
        assert_eq!(passing(&globs(&["*.png"]), &names), ["a.png", ".png"]);
        assert_eq!(
            passing(&globs(&["*.[pP][nN][gG]"]), &names),
            ["a.png", "b.PNG", ".png"]
        );
        assert_eq!(
            passing(&globs(&["png", "*.txt"]), &names),
            ["png", "c.png.txt"]
        );
        assert_eq!(passing(&globs(&["?.png"]), &names), ["a.png"]);
        assert_eq!(passing(&globs(&["**.txt"]), &names), ["c.png.txt"]);
        assert_eq!(passing(&globs(&["[!a].*"]), &names), ["b.PNG", "c.png.txt"]);
        assert_eq!(passing(&globs(&["*"]), &names).len(), names.len());
    }

    #[test]
    fn braces_and_broken_globs_are_plain_text() {
        let names = ["{a,b}", "a", "[x", "a,b"];
        assert_eq!(passing(&globs(&["{a,b}"]), &names), ["{a,b}"]);
        assert_eq!(passing(&globs(&["[x"]), &names), ["[x"]);
        assert_eq!(passing(&globs(&["*,*"]), &names), ["{a,b}", "a,b"]);
    }

    #[test]
    fn types_match_their_kin() {
        let names = ["a.png", "b.jpg", "c.txt", "d.py", "e.zip"];
        let mime = |mime: &str| [Rule::Mime(mime.into())];
        assert_eq!(passing(&mime("image/png"), &names), ["a.png"]);
        assert_eq!(passing(&mime("image/*"), &names), ["a.png", "b.jpg"]);
        assert_eq!(passing(&mime("text/plain"), &names), ["c.txt", "d.py"]);
        assert_eq!(passing(&mime("*/*"), &names).len(), names.len());
        assert_eq!(
            passing(&mime("application/octet-stream"), &names).len(),
            names.len()
        );
    }

    #[test]
    fn one_rule_is_enough_and_folders_always_pass() {
        let rules = [Rule::Glob("*.zip".into()), Rule::Mime("image/*".into())];
        assert_eq!(
            passing(&rules, &["a.png", "b.zip", "c.txt", "d.zip/", "e/"]),
            ["a.png", "b.zip", "d.zip", "e"]
        );
        assert_eq!(passing(&[], &["a.png", "b"]).len(), 2);
    }

    #[test]
    fn names_that_are_not_text_can_match() {
        let folder = tempdir().unwrap();
        let path = folder.path().join(OsStr::from_bytes(b"\xff.png"));
        std::fs::write(&path, "").unwrap();
        let entry = crate::entry::read(&path).unwrap();
        let wanted = |pattern: &str| filter(&globs(&[pattern])).wanted(0);
        assert!(wanted("*.png").accepts(&entry));
        assert!(!wanted("*.jpg").accepts(&entry));
    }

    #[test]
    fn choosing_a_folder_leaves_the_files_out() {
        let entries = entries(&["a", "b/"]);
        for (mode, files) in [
            (Mode::Open, true),
            (Mode::Save, true),
            (Mode::Folder, false),
            (Mode::SaveFiles, false),
        ] {
            let wanted = Request {
                mode,
                ..Request::default()
            }
            .wanted(0);
            assert_eq!(wanted.accepts(&entries[0]), files, "{mode:?}");
            assert!(wanted.accepts(&entries[1]), "{mode:?}");
        }
    }

    #[test]
    fn groups_shrink_with_their_items() {
        let entries = entries(&["alpha.txt", "apple.png", "beta.png", "cherry.txt", "d.png"]);
        let mut arrangement = arrange(
            &entries,
            &crate::view::Filter {
                show_hidden: true,
                ..Default::default()
            },
            &Sort::default(),
            GroupKey::Name,
            SystemTime::now(),
            &|_| None,
        );
        filter(&globs(&["*.png"]))
            .wanted(0)
            .keep(&entries, &mut arrangement);
        let names: Vec<&str> = arrangement
            .order
            .iter()
            .map(|index| entries[*index].name.as_str())
            .collect();
        assert_eq!(names, ["apple.png", "beta.png", "d.png"]);
        let groups: Vec<_> = arrangement
            .groups
            .iter()
            .map(|group| (group.label.as_str(), group.range.clone()))
            .collect();
        assert_eq!(groups, [("A", 0..1), ("B", 1..2), ("D", 2..3)]);
    }

    #[test]
    fn choices_start_with_their_value_or_the_first() {
        let list = |value: &str| Choice {
            options: vec![("a".into(), "A".into()), ("b".into(), "B".into())],
            value: value.into(),
            ..Choice::default()
        };
        assert_eq!(list("b").start(), "b");
        assert_eq!(list("").start(), "a");
        assert_eq!(list("else").start(), "a");
        let tick = |value: &str| Choice {
            value: value.into(),
            ..Choice::default()
        };
        assert_eq!(tick("true").start(), "true");
        assert_eq!(tick("").start(), "false");
        assert_eq!(tick("yes").start(), "false");
    }

    #[test]
    fn an_answer_is_one_line_and_survives_it() {
        let answer = Answer {
            uris: vec![crate::places::path_to_uri(Path::new(OsStr::from_bytes(
                b"/a \n\"\xff%",
            )))],
            choices: vec![("a \"b\"\n".into(), "true".into())],
            filter: Some(2),
        };
        let line = answer.to_line();
        assert_eq!(
            line,
            r#"{"uris":["file:///a%20%0A%22%FF%25"],"choices":[["a \"b\"\n","true"]],"filter":2}"#
        );
        assert_eq!(Answer::from_line(&line), Ok(answer));
        assert!(Answer::from_line("nonsense").is_err());
        assert_eq!(
            Answer::default().to_line(),
            r#"{"uris":[],"choices":[],"filter":null}"#
        );
    }

    #[test]
    fn the_first_window_has_its_own_size_and_later_ones_the_last() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("chooser.toml");
        let session = load_session(&file);
        assert_eq!((session.width, session.height), (WIDTH, HEIGHT));
        let stored = Session {
            width: 700.0,
            ..session
        };
        session::save(&file, &stored).unwrap();
        assert_eq!(load_session(&file), stored);
    }

    #[test]
    fn escaped_letters_of_a_pattern_are_plain() {
        for (pattern, name) in [
            ("\\{a\\}", "{a}"),
            ("\\[x\\]", "[x]"),
            ("a\\*b", "a*b"),
            ("{a}[[]", "{a}["),
            ("\\\\*", "\\x"),
        ] {
            let glob = glob(pattern).unwrap();
            assert!(glob.is_match(name), "{pattern}");
            assert!(!glob.is_match("axb"), "{pattern}");
        }
    }

    #[test]
    fn odd_patterns_and_answers_do_not_crash() {
        crate::damage::damaged_text(
            &["*.[jJ][pP][gG]", "*.{a,b}", "\\[x\\]*", "**/?", "[!a-z]"],
            4000,
            |text| {
                if let Some(glob) = glob(text) {
                    glob.is_match("a.jpg");
                }
            },
        );
        crate::damage::damaged_text(
            &["{\"uris\":[\"file:///a\"],\"choices\":[[\"a\",\"b\"]],\"filter\":1}"],
            2000,
            |text| {
                let _ = Answer::from_line(text);
            },
        );
    }
}
