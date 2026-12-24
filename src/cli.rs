use crate::app::Start;
use std::path::{Path, PathBuf};
use zestfiles_core::places::uri_to_path;

#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Window(Start),
    Service,
    Print(String),
    Fail(String),
}

pub const HELP: &str = "\
Usage: zestfiles [OPTIONS] [LOCATION]...

Opens a window with one tab for each location. A location is a folder, a file
to show in its folder, a file:// address, a network address such as
smb://server/share, or one of trash:, recent:, network: and tag:NAME.

Options:
  -n, --new-window       Do not restore the last session
  -s, --select PATH      Open the folder of PATH and select it
  -p, --properties PATH  Show the properties of PATH
      --service          Answer org.freedesktop.FileManager1 on the session bus
  -h, --help             Print this text
  -V, --version          Print the version
";

fn absolute(text: &str, current: &Path) -> PathBuf {
    uri_to_path(text).unwrap_or_else(|| current.join(text))
}

pub fn parse(arguments: impl IntoIterator<Item = String>, current: &Path) -> Run {
    let mut start = Start::default();
    let mut service = false;
    let mut literal = false;
    let mut arguments = arguments.into_iter();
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
            "--service" => service = true,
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
    if service {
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
    }
}
