use super::{Choice, Filter, Mode, Request, Rule};
use crate::nav::normalise;
use crate::places::{path_to_uri, uri_to_path};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

pub const HELP: &str = "\
Usage: zestfiles --choose [OPTIONS] [FOLDER]

Opens a window to choose a file, starts in FOLDER, and prints the result as one
line of JSON. The exit code is 0 for a result, 1 when nothing was chosen and 2
when an option is wrong or the window cannot be opened.

What to choose, one existing file when none of these is given:
      --multiple        Any number of files, or of folders with --folders
      --folders         A folder
      --save            A name to save a file
      --save-file NAME  A folder to save a file called NAME, once for each file

The window:
      --title TEXT      Title
      --accept TEXT     Text of the button that accepts
      --name NAME       Suggested name for --save
      --file PATH       Suggested folder and name for --save
      --attached        Close without a result when the standard input ends

Filters, which can be given more than once:
      --filter NAME     Add a filter. The next --glob and --mime belong to it
      --glob PATTERN    Show files with such a name, as in '*.txt'
      --mime TYPE       Show files of such a type, as in 'image/*'
      --current NUMBER  Start with this filter, counted from 1

Additional choices, which can be given more than once:
      --choice ID       Add a check box
      --option ID       Make the last choice a list and add an entry to it
      --label TEXT      Text of the last --choice or --option
      --value ID        Start of the last choice: an entry, or true or false
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
    Help,
    Request(Box<Request>),
}

fn path(text: &str, current: &Path) -> PathBuf {
    normalise(&uri_to_path(text).unwrap_or_else(|| current.join(text)))
}

fn name(text: String) -> Option<OsString> {
    let name = match uri_to_path(&text) {
        Some(path) => path.file_name()?.to_os_string(),
        None => text.into(),
    };
    (!name.is_empty()).then_some(name)
}

fn whole(name: OsString) -> Option<OsString> {
    let path = Path::new(&name);
    (path.file_name() == Some(&name)).then_some(name)
}

fn plain(name: OsString) -> OsString {
    match name.into_string() {
        Ok(text) => text.replace('/', "_").into(),
        Err(name) => name,
    }
}

pub fn parse(
    arguments: impl IntoIterator<Item = String>,
    current: &Path,
) -> Result<Parsed, String> {
    let mut request = Request::default();
    let (mut folders, mut save) = (false, false);
    let mut labels_option = false;
    let mut literal = false;
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        if literal || !argument.starts_with('-') || argument == "-" {
            if request.folder.is_some() {
                return Err("only one folder can be given".into());
            }
            request.folder = Some(path(&argument, current));
            continue;
        }
        let (option, attached) = match argument.split_once('=') {
            Some((option, value)) => (option, Some(value.to_string())),
            None => (argument.as_str(), None),
        };
        match option {
            "--" => literal = true,
            "-h" | "--help" => return Ok(Parsed::Help),
            "--multiple" => request.multiple = true,
            "--folders" => folders = true,
            "--save" => save = true,
            "--attached" => request.attached = true,
            "--save-file" | "--title" | "--accept" | "--name" | "--file" | "--filter"
            | "--glob" | "--mime" | "--current" | "--choice" | "--option" | "--label"
            | "--value" => {
                let Some(value) = attached.or_else(|| arguments.next()) else {
                    return Err(format!("{option} needs a value"));
                };
                let needs = |other: &str| format!("{option} needs {other} before it");
                match option {
                    "--save-file" => request.files.push(
                        name(value)
                            .and_then(whole)
                            .ok_or("--save-file needs the name of a file")?,
                    ),
                    "--title" => request.title = value,
                    "--accept" => request.accept = value,
                    "--name" => request.name = name(value).map(plain),
                    "--file" => request.file = Some(path(&value, current)),
                    "--filter" => request.filters.push(Filter {
                        name: value,
                        rules: Vec::new(),
                    }),
                    "--glob" | "--mime" => {
                        let filter = request
                            .filters
                            .last_mut()
                            .ok_or_else(|| needs("--filter"))?;
                        filter.rules.push(if option == "--glob" {
                            Rule::Glob(value)
                        } else {
                            Rule::Mime(value)
                        });
                    }
                    "--current" => {
                        request.current = value
                            .parse::<usize>()
                            .ok()
                            .and_then(|number| number.checked_sub(1))
                            .ok_or("--current needs a number from 1")?;
                    }
                    "--choice" => {
                        labels_option = false;
                        request.choices.push(Choice {
                            label: value.clone(),
                            id: value,
                            ..Choice::default()
                        });
                    }
                    _ => {
                        let choice = request
                            .choices
                            .last_mut()
                            .ok_or_else(|| needs("--choice"))?;
                        match (option, choice.options.last_mut()) {
                            ("--option", _) => {
                                labels_option = true;
                                choice.options.push((value.clone(), value));
                            }
                            ("--label", Some((_, label))) if labels_option => *label = value,
                            ("--label", _) => choice.label = value,
                            _ => choice.value = value,
                        }
                    }
                }
            }
            _ => return Err(format!("unknown option {option}")),
        }
    }
    request.mode = match (folders, save, !request.files.is_empty()) {
        (false, false, false) => Mode::Open,
        (true, false, false) => Mode::Folder,
        (false, true, false) => Mode::Save,
        (false, false, true) => Mode::SaveFiles,
        _ => return Err("--folders, --save and --save-file cannot be combined".into()),
    };
    if request.multiple && matches!(request.mode, Mode::Save | Mode::SaveFiles) {
        return Err("--multiple is for opening files and folders".into());
    }
    if request.current > 0 && request.current >= request.filters.len() {
        return Err("--current needs the number of a filter".into());
    }
    Ok(Parsed::Request(Box::new(request)))
}

fn named(name: &OsStr) -> String {
    path_to_uri(&Path::new("/").join(name))
}

impl Request {
    pub fn arguments(&self) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        let mut flag = |on: bool, option: &str| {
            if on {
                found.push(option.into());
            }
        };
        flag(self.mode == Mode::Folder, "--folders");
        flag(self.mode == Mode::Save, "--save");
        flag(self.multiple, "--multiple");
        flag(self.attached, "--attached");
        let mut add = |option: &str, value: &str| found.push(format!("{option}={value}"));
        for (option, text) in [("--title", &self.title), ("--accept", &self.accept)] {
            if !text.is_empty() {
                add(option, text);
            }
        }
        if let Some(name) = &self.name {
            add("--name", &named(name));
        }
        if let Some(file) = &self.file {
            add("--file", &path_to_uri(file));
        }
        for name in &self.files {
            add("--save-file", &named(name));
        }
        for filter in &self.filters {
            add("--filter", &filter.name);
            for rule in &filter.rules {
                match rule {
                    Rule::Glob(pattern) => add("--glob", pattern),
                    Rule::Mime(mime) => add("--mime", mime),
                }
            }
        }
        if self.current > 0 {
            add("--current", &(self.current + 1).to_string());
        }
        for choice in &self.choices {
            add("--choice", &choice.id);
            add("--label", &choice.label);
            for (id, label) in &choice.options {
                add("--option", id);
                add("--label", label);
            }
            add("--value", &choice.value);
        }
        if let Some(folder) = &self.folder {
            found.push(path_to_uri(folder));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    fn request(arguments: &[&str]) -> Request {
        match parse(
            arguments.iter().map(ToString::to_string),
            Path::new("/work"),
        ) {
            Ok(Parsed::Request(request)) => *request,
            other => panic!("{other:?}"),
        }
    }

    fn problem(arguments: &[&str]) -> String {
        parse(
            arguments.iter().map(ToString::to_string),
            Path::new("/work"),
        )
        .unwrap_err()
    }

    fn again(request: &Request) {
        match parse(request.arguments(), Path::new("/elsewhere")) {
            Ok(Parsed::Request(found)) => assert_eq!(*found, *request),
            other => panic!("{other:?}"),
        }
    }

    fn odd() -> OsString {
        OsStr::from_bytes(b"--a \n'\"\xff%41;$(x)=b").to_os_string()
    }

    #[test]
    fn nothing_opens_one_file() {
        assert_eq!(request(&[]), Request::default());
        assert_eq!(request(&["sub/../here"]).folder, Some("/work/here".into()));
        assert_eq!(request(&["--", "--x"]).folder, Some("/work/--x".into()));
        assert_eq!(
            request(&["file:///tmp/a%20b"]).folder,
            Some("/tmp/a b".into())
        );
    }

    #[test]
    fn the_modes() {
        assert_eq!(request(&["--folders"]).mode, Mode::Folder);
        assert!(request(&["--folders", "--multiple"]).multiple);
        assert_eq!(
            request(&["--save", "--name", "a.txt"]).name,
            Some("a.txt".into())
        );
        let saving = request(&["--save", "--file=../x/b.txt"]);
        assert_eq!(saving.mode, Mode::Save);
        assert_eq!(saving.file, Some("/x/b.txt".into()));
        assert_eq!(saving.suggested(), "b.txt");
        let several = request(&["--save-file", "a", "--save-file=-b c"]);
        assert_eq!(several.mode, Mode::SaveFiles);
        assert_eq!(several.files, ["a", "-b c"]);
    }

    #[test]
    fn filters_take_the_rules_after_them() {
        let found = request(&[
            "--filter=Pictures = all",
            "--glob",
            "*.ico",
            "--mime=image/*",
            "--filter",
            "Text",
            "--glob=a=b",
            "--current=2",
        ]);
        assert_eq!(
            found.filters,
            [
                Filter {
                    name: "Pictures = all".into(),
                    rules: vec![Rule::Glob("*.ico".into()), Rule::Mime("image/*".into())],
                },
                Filter {
                    name: "Text".into(),
                    rules: vec![Rule::Glob("a=b".into())],
                },
            ]
        );
        assert_eq!((found.current, found.start()), (1, 1));
    }

    #[test]
    fn choices_take_labels_entries_and_a_value() {
        let found = request(&[
            "--choice=encoding",
            "--label=Encoding",
            "--option=utf8",
            "--label=Unicode",
            "--option=latin",
            "--value=latin",
            "--choice=again",
            "--label=Again",
            "--value=true",
        ]);
        assert_eq!(
            found.choices,
            [
                Choice {
                    id: "encoding".into(),
                    label: "Encoding".into(),
                    options: vec![
                        ("utf8".into(), "Unicode".into()),
                        ("latin".into(), "latin".into())
                    ],
                    value: "latin".into(),
                },
                Choice {
                    id: "again".into(),
                    label: "Again".into(),
                    options: Vec::new(),
                    value: "true".into(),
                },
            ]
        );
    }

    #[test]
    fn mistakes_are_named() {
        for (arguments, expected) in [
            (&["--wat"][..], "unknown option --wat"),
            (&["--title"], "--title needs a value"),
            (&["a", "b"], "only one folder can be given"),
            (&["--glob=*"], "--glob needs --filter before it"),
            (&["--mime=*"], "--mime needs --filter before it"),
            (&["--option=a"], "--option needs --choice before it"),
            (&["--label=a"], "--label needs --choice before it"),
            (&["--current=0"], "--current needs a number from 1"),
            (&["--current=two"], "--current needs a number from 1"),
            (&["--current=2"], "--current needs the number of a filter"),
            (&["--save-file=a/b"], "--save-file needs the name of a file"),
            (&["--save-file="], "--save-file needs the name of a file"),
            (&["--save-file=.."], "--save-file needs the name of a file"),
            (
                &["--save", "--folders"],
                "--folders, --save and --save-file cannot be combined",
            ),
            (
                &["--save", "--multiple"],
                "--multiple is for opening files and folders",
            ),
        ] {
            assert_eq!(problem(arguments), expected);
        }
    }

    #[test]
    fn help_is_an_answer() {
        assert_eq!(
            parse(["--multiple".into(), "--help".into()], Path::new("/")),
            Ok(Parsed::Help)
        );
    }

    #[test]
    fn suggested_names_have_no_slash() {
        assert_eq!(request(&["--save", "--name=a/b"]).suggested(), "a_b");
        assert_eq!(request(&["--save", "--name="]).suggested(), "");
    }

    #[test]
    fn a_request_survives_its_own_arguments() {
        let nasty = "--x=\n'\"$(y) é";
        again(&Request::default());
        again(&Request {
            mode: Mode::Folder,
            multiple: true,
            attached: true,
            ..Request::default()
        });
        again(&Request {
            mode: Mode::Save,
            title: nasty.into(),
            accept: nasty.into(),
            folder: Some(Path::new("/a").join(odd())),
            file: Some(Path::new("/b").join(odd())),
            name: Some(odd()),
            filters: vec![
                Filter {
                    name: nasty.into(),
                    rules: vec![Rule::Glob(nasty.into()), Rule::Mime(nasty.into())],
                },
                Filter::default(),
            ],
            current: 1,
            choices: vec![
                Choice {
                    id: nasty.into(),
                    label: String::new(),
                    options: vec![(nasty.into(), nasty.into()), ("--b".into(), String::new())],
                    value: nasty.into(),
                },
                Choice::default(),
            ],
            ..Request::default()
        });
        again(&Request {
            mode: Mode::SaveFiles,
            files: vec![odd(), "file:x".into(), "-".into()],
            ..Request::default()
        });
    }

    #[test]
    fn the_help_text_lists_every_option() {
        let listed: Vec<(&str, bool)> = HELP
            .lines()
            .filter_map(|line| line.strip_prefix("      --"))
            .map(|line| {
                let (names, _) = line.split_once("  ").unwrap();
                match names.split_once(' ') {
                    Some((option, _)) => (option, true),
                    None => (names, false),
                }
            })
            .collect();
        assert_eq!(listed.len(), 17);
        for (option, value) in listed {
            let result = parse([format!("--{option}")], Path::new("/"));
            match result {
                Err(text) => {
                    assert!(value, "{option}");
                    assert_eq!(text, format!("--{option} needs a value"));
                }
                Ok(_) => assert!(!value, "{option}"),
            }
        }
    }
}
