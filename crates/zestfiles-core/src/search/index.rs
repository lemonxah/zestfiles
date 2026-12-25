use super::disks::Disks;
use super::stream::{End, is_missing, stream};
use super::{Query, Tools};
use crate::{Control, Error, Result};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

const PROBE: Duration = Duration::from_secs(10);
const SEARCH: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoIndex {
    Declined,
    NotInstalled,
    NoPlainText,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Index(Option<SystemTime>),
    Disks(NoIndex),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Index {
    program: PathBuf,
    words: Vec<String>,
    case_sensitive: bool,
}

#[derive(Debug)]
pub(super) struct Indexed {
    pub(super) index: Index,
    pub(super) written: Option<SystemTime>,
    pub(super) missing: Vec<PathBuf>,
}

fn words(text: &str) -> Vec<String> {
    let text = super::normalized(text);
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut letters = text.chars();
    let mut end = |word: &mut String| {
        if !word.is_empty() && !words.contains(word) {
            words.push(word.clone());
        }
        word.clear();
    };
    while let Some(letter) = letters.next() {
        let close = match letter {
            '\\' => {
                letters.next();
                end(&mut word);
                continue;
            }
            '[' => ']',
            '{' => '}',
            '*' | '?' | ']' | '}' => {
                end(&mut word);
                continue;
            }
            letter if letter.is_ascii_graphic() => {
                word.push(letter);
                continue;
            }
            _ => {
                end(&mut word);
                continue;
            }
        };
        end(&mut word);
        let inside = letters.as_str();
        letters = match inside.rfind(close) {
            Some(at) => inside[at + 1..].chars(),
            None => "".chars(),
        };
    }
    end(&mut word);
    words
}

fn is_plain(path: &Path) -> bool {
    !path
        .as_os_str()
        .as_bytes()
        .iter()
        .any(|byte| b"*?[]\\".contains(byte))
}

#[derive(Default)]
struct Names {
    rest: Vec<u8>,
}

impl Names {
    fn split(
        &mut self,
        piece: &[u8],
        take: &mut dyn FnMut(PathBuf) -> Result<bool>,
    ) -> Result<bool> {
        self.rest.extend_from_slice(piece);
        let mut start = 0;
        while let Some(end) = self.rest[start..].iter().position(|byte| *byte == 0) {
            let path = OsString::from_vec(self.rest[start..start + end].to_vec());
            start += end + 1;
            if !take(PathBuf::from(path))? {
                return Ok(false);
            }
        }
        self.rest.drain(..start);
        Ok(true)
    }
}

fn ask(
    program: &Path,
    arguments: &[&OsStr],
    limit: Duration,
    control: &Control,
    take: &mut dyn FnMut(PathBuf) -> Result<bool>,
) -> Result<()> {
    let mut names = Names::default();
    let end = stream(
        Command::new(program)
            .env("LC_ALL", "C")
            .arg("-0")
            .args(arguments),
        limit,
        control,
        &mut |piece| names.split(piece, take),
    )?;
    match end {
        End::Finished { success, message } if !success && !message.is_empty() => {
            Err(Error::Command {
                program: "plocate".into(),
                message: message
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim_start_matches("plocate: ")
                    .to_string(),
            })
        }
        End::Late => Err(Error::Command {
            program: "plocate".into(),
            message: "it took too long".into(),
        }),
        End::Finished { .. } | End::Stopped => Ok(()),
    }
}

impl Index {
    pub(super) fn prepare(
        query: &Query,
        wanted: bool,
        disks: &Disks,
        tools: &Tools,
        control: &Control,
    ) -> Result<std::result::Result<Indexed, NoIndex>> {
        let words = if query.contents || query.regex {
            Vec::new()
        } else {
            words(&query.text)
        };
        if words.is_empty() {
            return Ok(Err(NoIndex::NoPlainText));
        }
        if !wanted {
            return Ok(Err(NoIndex::Declined));
        }
        let Some(program) = tools.plocate.clone() else {
            return Ok(Err(NoIndex::NotInstalled));
        };
        let mut missing = Vec::new();
        for disk in &disks.local {
            let mut start = disk.clone().into_os_string();
            if disk != Path::new("/") {
                start.push("/");
            }
            let mut covered = false;
            if is_plain(disk) {
                let found = ask(
                    &program,
                    &[OsStr::new("--"), &start],
                    PROBE,
                    control,
                    &mut |path| {
                        covered = path.as_os_str().as_bytes().starts_with(start.as_bytes());
                        Ok(!covered)
                    },
                );
                match found {
                    Ok(()) => {}
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(Error::Command { message, .. }) => {
                        return Ok(Err(NoIndex::Failed(message)));
                    }
                    Err(error) if is_missing(&error) => return Ok(Err(NoIndex::NotInstalled)),
                    Err(error) => return Ok(Err(NoIndex::Failed(error.to_string()))),
                }
            }
            if !covered {
                missing.push(disk.clone());
            }
        }
        if missing.len() == disks.local.len() {
            return Ok(Err(NoIndex::Failed("the index is empty".into())));
        }
        Ok(Ok(Indexed {
            index: Self {
                program,
                words,
                case_sensitive: query.case_sensitive,
            },
            written: fs::metadata(&tools.database)
                .and_then(|metadata| metadata.modified())
                .ok(),
            missing,
        }))
    }

    pub(super) fn names(
        &self,
        control: &Control,
        take: &mut dyn FnMut(PathBuf) -> Result<bool>,
    ) -> Result<()> {
        let mut arguments = vec![OsStr::new("-b")];
        if !self.case_sensitive {
            arguments.push(OsStr::new("-i"));
        }
        arguments.push(OsStr::new("--"));
        arguments.extend(self.words.iter().map(OsStr::new));
        ask(&self.program, &arguments, SEARCH, control, take)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_text_that_every_match_contains_is_asked_for() {
        for (text, expected) in [
            ("report", vec!["report"]),
            ("annual report annual", vec!["annual", "report"]),
            ("*.rs", vec![".rs"]),
            ("a*b?c", vec!["a", "b", "c"]),
            ("photo[0-9][a]x", vec!["photo", "x"]),
            ("x.{jpg,png}", vec!["x."]),
            ("a[bc", vec!["a"]),
            (r"a\*b\[c", vec!["a", "b", "c"]),
            ("café au", vec!["caf", "au"]),
            ("-rf --help", vec!["-rf", "--help"]),
            ("日本 *", vec![]),
            ("", vec![]),
        ] {
            assert_eq!(words(text), expected, "{text}");
        }
    }

    #[test]
    fn names_are_put_together_over_the_edges_of_the_pieces() {
        let mut names = Names::default();
        let mut found = Vec::new();
        for piece in [&b"/a\n"[..], b"b\0/c\xff", b"\0", b"/d\0/e"] {
            let go_on = names
                .split(piece, &mut |path| {
                    found.push(path);
                    Ok(true)
                })
                .unwrap();
            assert!(go_on);
        }
        assert_eq!(
            found,
            [
                PathBuf::from("/a\nb"),
                PathBuf::from(OsString::from_vec(b"/c\xff".to_vec())),
                PathBuf::from("/d"),
            ]
        );
    }
}
