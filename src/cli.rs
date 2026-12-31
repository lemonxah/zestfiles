use crate::app::Start;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use zestfiles_core::administrator;
use zestfiles_core::chooser::{self, Parsed, Request};
use zestfiles_core::moved::OPTION;
use zestfiles_core::nav::normalise;
use zestfiles_core::places::{path_to_uri, uri_to_path};

#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Window(Start),
    Choose(Box<Request>),
    Service,
    Portal,
    TakeTab,
    Administrator,
    Print(String),
    Fail(String),
}

pub const HELP: &str = "\
Usage: zestfiles [OPTIONS] [LOCATION]...

Opens a window with one tab for each location. A location is a folder, a file
to show in its folder, a file:// address, a network address such as
smb://server/share, or one of trash:, recent:, network:, tag:NAME,
largest:/FOLDER and duplicates:/FOLDER.

Options:
  -n, --new-window       Always open a window, without the last tabs
  -s, --select PATH      Open the folder of PATH and select it
  -p, --properties PATH  Show the properties of PATH
      --choose           Choose a file, see zestfiles --choose --help
      --service          Answer org.freedesktop.FileManager1 on the session bus
      --portal           Show the file dialogs of other programs, for the portal
  -h, --help             Print this text
  -V, --version          Print the version
";

fn absolute(text: &str, current: &Path) -> PathBuf {
    normalise(&uri_to_path(text).unwrap_or_else(|| current.join(text)))
}

pub fn text(argument: OsString, current: &Path) -> String {
    argument.into_string().unwrap_or_else(|argument| {
        let bytes = argument.as_bytes();
        let start = match bytes.iter().position(|byte| *byte == b'=') {
            Some(at) if bytes.starts_with(b"--") => at + 1,
            _ => 0,
        };
        let (option, path) = bytes.split_at(start);
        format!(
            "{}{}",
            String::from_utf8_lossy(option),
            path_to_uri(&current.join(OsStr::from_bytes(path)))
        )
    })
}

pub fn parse(arguments: impl IntoIterator<Item = String>, current: &Path) -> Run {
    let mut start = Start::default();
    let mut service = false;
    let mut portal = false;
    let mut literal = false;
    let mut arguments = arguments.into_iter().peekable();
    if arguments
        .next_if(|first| first == administrator::OPTION)
        .is_some()
    {
        return match arguments.next() {
            None => Run::Administrator,
            Some(_) => Run::Fail(format!("{} takes no arguments", administrator::OPTION)),
        };
    }
    if arguments.next_if(|first| first == "--choose").is_some() {
        return match chooser::parse(arguments, current) {
            Ok(Parsed::Help) => Run::Print(chooser::HELP.into()),
            Ok(Parsed::Request(request)) => Run::Choose(request),
            Err(text) => Run::Fail(text),
        };
    }
    while let Some(argument) = arguments.next() {
        if literal || !argument.starts_with('-') || argument == "-" {
            start.locations.push(argument);
            continue;
        }
        let (name, attached) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (argument.as_str(), None),
        };
        match name {
            "--" => literal = true,
            "-h" | "--help" => return Run::Print(HELP.into()),
            "-V" | "--version" => {
                return Run::Print(format!("zestfiles {}\n", env!("CARGO_PKG_VERSION")));
            }
            "-n" | "--new-window" => start.fresh = true,
            "--choose" => return Run::Fail("--choose must be the first option".into()),
            "--service" => service = true,
            "--portal" => portal = true,
            OPTION => return Run::TakeTab,
            "-s" | "--select" | "-p" | "--properties" => {
                let Some(path) = attached.or_else(|| arguments.next()) else {
                    return Run::Fail(format!("{name} needs a path"));
                };
                start.properties |= name.ends_with('p') || name.ends_with("properties");
                start.select.push(absolute(&path, current));
            }
            _ => return Run::Fail(format!("unknown option {name}")),
        }
    }
    if portal {
        Run::Portal
    } else if service {
        Run::Service
    } else {
        Run::Window(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(arguments: &[&str]) -> Run {
        parse(
            arguments.iter().map(ToString::to_string),
            Path::new("/work"),
        )
    }

    fn start(arguments: &[&str]) -> Start {
        match run(arguments) {
            Run::Window(start) => start,
            other => panic!("{other:?} is not a window"),
        }
    }

    #[test]
    fn the_helper_is_started_without_other_arguments() {
        assert_eq!(run(&["--as-administrator"]), Run::Administrator);
        for others in [
            &["--as-administrator", "/etc"][..],
            &["/etc", "--as-administrator"],
        ] {
            assert!(matches!(run(others), Run::Fail(_)), "{others:?}");
        }
        assert!(!HELP.contains("administrator"));
    }

    #[test]
    fn no_arguments_open_a_plain_window() {
        assert_eq!(start(&[]), Start::default());
    }

    #[test]
    fn locations_are_kept_in_order() {
        assert_eq!(
            start(&["/tmp", "smb://nas/share", "trash:"]).locations,
            ["/tmp", "smb://nas/share", "trash:"]
        );
    }

    #[test]
    fn a_new_window_does_not_restore() {
        assert!(start(&["--new-window"]).fresh);
        assert!(start(&["-n", "/tmp"]).fresh);
        assert!(!start(&["/tmp"]).fresh);
    }

    #[test]
    fn select_takes_paths_and_uris() {
        let start = start(&[
            "--select",
            "a b.txt",
            "-s",
            "file:///tmp/c%20d",
            "--select=/x",
        ]);
        assert_eq!(
            start.select,
            [
                PathBuf::from("/work/a b.txt"),
                PathBuf::from("/tmp/c d"),
                PathBuf::from("/x")
            ]
        );
        assert!(!start.properties);
    }

    #[test]
    fn properties_select_the_file_too() {
        for option in ["-p", "--properties"] {
            let start = start(&[option, "/x"]);
            assert!(start.properties);
            assert_eq!(start.select, [PathBuf::from("/x")]);
        }
    }

    #[test]
    fn selected_paths_have_no_dots() {
        let start = start(&["-s", "../a", "-s", "./b/../c", "-s", "file:///x/../y"]);
        assert_eq!(
            start.select,
            [
                PathBuf::from("/a"),
                PathBuf::from("/work/c"),
                PathBuf::from("/y")
            ]
        );
    }

    #[test]
    fn names_that_are_not_text_are_kept() {
        let argument = |bytes: &[u8]| {
            text(
                OsStr::from_bytes(bytes).to_os_string(),
                Path::new("/work a"),
            )
        };
        assert_eq!(argument(b"plain"), "plain");
        assert_eq!(argument(b"\xff=b"), "file:///work%20a/%FF=b");
        let option = argument(b"--select=\xff");
        assert_eq!(option, "--select=file:///work%20a/%FF");
        assert_eq!(
            start(&[&option]).select,
            [Path::new(OsStr::from_bytes(b"/work a/\xff"))]
        );
        assert_eq!(
            start(&["-s", &argument(b"/tmp/\xfe")]).select,
            [Path::new(OsStr::from_bytes(b"/tmp/\xfe"))]
        );
    }

    #[test]
    fn a_double_dash_ends_the_options() {
        assert_eq!(start(&["--", "--odd"]).locations, ["--odd"]);
    }

    #[test]
    fn mistakes_are_reported() {
        assert_eq!(
            run(&["--select"]),
            Run::Fail("--select needs a path".into())
        );
        assert_eq!(run(&["--wat"]), Run::Fail("unknown option --wat".into()));
    }

    #[test]
    fn help_and_version_print() {
        assert_eq!(run(&["--help"]), Run::Print(HELP.into()));
        assert!(matches!(run(&["-V"]), Run::Print(text) if text.starts_with("zestfiles ")));
    }

    #[test]
    fn the_service_is_its_own_mode() {
        assert_eq!(run(&["--service"]), Run::Service);
        assert_eq!(run(&["--portal"]), Run::Portal);
    }

    #[test]
    fn choosing_has_its_own_options() {
        let Run::Choose(request) = run(&["--choose", "--multiple", "sub"]) else {
            panic!("no chooser");
        };
        assert!(request.multiple);
        assert_eq!(request.folder, Some("/work/sub".into()));
        assert_eq!(
            run(&["--choose", "--help"]),
            Run::Print(chooser::HELP.into())
        );
        assert_eq!(
            run(&["--choose", "--select=x"]),
            Run::Fail("unknown option --select".into())
        );
        assert_eq!(
            run(&["/tmp", "--choose"]),
            Run::Fail("--choose must be the first option".into())
        );
    }
}
