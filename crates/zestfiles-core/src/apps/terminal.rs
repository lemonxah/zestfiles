use crate::Error;
use crate::actions::shell;
use std::ffi::OsString;
use std::path::Path;

struct Terminal {
    name: &'static str,
    start: &'static [&'static str],
    run: &'static [&'static str],
    folder: Folder,
}

enum Folder {
    Inherited,
    Next(&'static str),
    Joined(&'static str),
}

const TERMINALS: &[Terminal] = &[
    Terminal {
        name: "zestterm",
        start: &[],
        run: &["-e"],
        folder: Folder::Inherited,
    },
    Terminal {
        name: "kitty",
        start: &[],
        run: &[],
        folder: Folder::Inherited,
    },
    Terminal {
        name: "ghostty",
        start: &[],
        run: &["-e"],
        folder: Folder::Joined("--working-directory="),
    },
    Terminal {
        name: "foot",
        start: &[],
        run: &[],
        folder: Folder::Inherited,
    },
    Terminal {
        name: "alacritty",
        start: &[],
        run: &["-e"],
        folder: Folder::Inherited,
    },
    Terminal {
        name: "wezterm",
        start: &["start"],
        run: &["--"],
        folder: Folder::Next("--cwd"),
    },
    Terminal {
        name: "konsole",
        start: &[],
        run: &["-e"],
        folder: Folder::Next("--workdir"),
    },
    Terminal {
        name: "gnome-terminal",
        start: &[],
        run: &["--"],
        folder: Folder::Joined("--working-directory="),
    },
    Terminal {
        name: "xfce4-terminal",
        start: &[],
        run: &["-x"],
        folder: Folder::Joined("--working-directory="),
    },
    Terminal {
        name: "xterm",
        start: &[],
        run: &["-e"],
        folder: Folder::Inherited,
    },
];

const RUN_FLAGS: &[&str] = &["-e", "-x", "--", "--execute", "--command"];

pub(crate) fn no_terminal() -> Error {
    Error::Invalid("No terminal was found".into())
}

fn known(program: &str) -> Option<&'static Terminal> {
    let name = Path::new(program).file_name()?.to_str()?;
    TERMINALS.iter().find(|terminal| terminal.name == name)
}

fn words(configured: &str) -> Vec<String> {
    shell::split(configured)
        .unwrap_or_else(|| configured.split_whitespace().map(str::to_string).collect())
}

fn complete(mut argv: Vec<String>) -> Vec<String> {
    let ready = argv
        .last()
        .is_some_and(|last| argv.len() > 1 && RUN_FLAGS.contains(&last.as_str()));
    if ready {
        return argv;
    }
    let Some(program) = argv.first() else {
        return argv;
    };
    match known(program) {
        Some(terminal) => {
            let started = terminal
                .start
                .iter()
                .all(|word| argv.iter().any(|own| own == word));
            if !started {
                argv.splice(1..1, terminal.start.iter().map(|word| word.to_string()));
            }
            argv.extend(terminal.run.iter().map(|word| word.to_string()));
        }
        None if argv.len() == 1 => argv.push("-e".into()),
        None => {}
    }
    argv
}

pub(super) fn detect(
    configured: &str,
    variable: Option<&str>,
    installed: impl Fn(&str) -> bool,
) -> Vec<String> {
    let configured = configured.trim();
    if !configured.is_empty() && !configured.eq_ignore_ascii_case("auto") {
        return complete(words(configured));
    }
    let variable = words(variable.unwrap_or_default());
    if variable.first().is_some_and(|program| installed(program)) {
        return complete(variable);
    }
    TERMINALS
        .iter()
        .find(|terminal| installed(terminal.name))
        .map(|terminal| complete(vec![terminal.name.to_string()]))
        .unwrap_or_default()
}

pub(super) fn window(prefix: &[String], folder: &Path) -> Vec<OsString> {
    let end = match prefix.last() {
        Some(last) if prefix.len() > 1 && RUN_FLAGS.contains(&last.as_str()) => prefix.len() - 1,
        _ => prefix.len(),
    };
    let mut argv: Vec<OsString> = prefix[..end].iter().map(OsString::from).collect();
    match prefix
        .first()
        .and_then(|program| known(program))
        .map(|terminal| &terminal.folder)
    {
        Some(Folder::Next(flag)) => argv.extend([OsString::from(flag), folder.into()]),
        Some(Folder::Joined(flag)) => {
            let mut word = OsString::from(flag);
            word.push(folder);
            argv.push(word);
        }
        Some(Folder::Inherited) | None => {}
    }
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(configured: &str, variable: Option<&str>, installed: &[&str]) -> Vec<String> {
        detect(configured, variable, |name| installed.contains(&name))
    }

    #[test]
    fn auto_prefers_the_variable_and_then_the_list() {
        let all = ["zestterm", "kitty", "xterm", "wezterm"];
        assert_eq!(pick("auto", None, &all), ["zestterm", "-e"]);
        assert_eq!(pick("", None, &["xterm", "kitty"]), ["kitty"]);
        assert_eq!(pick("auto", Some("xterm"), &all), ["xterm", "-e"]);
        assert_eq!(pick("AUTO", Some("missing"), &all), ["zestterm", "-e"]);
        assert_eq!(pick("auto", Some(""), &["foot"]), ["foot"]);
        assert!(pick("auto", None, &[]).is_empty());
    }

    #[test]
    fn every_known_terminal_gets_its_own_flag() {
        for (name, expected) in [
            ("zestterm", &["zestterm", "-e"][..]),
            ("kitty", &["kitty"]),
            ("ghostty", &["ghostty", "-e"]),
            ("foot", &["foot"]),
            ("alacritty", &["alacritty", "-e"]),
            ("wezterm", &["wezterm", "start", "--"]),
            ("konsole", &["konsole", "-e"]),
            ("gnome-terminal", &["gnome-terminal", "--"]),
            ("xfce4-terminal", &["xfce4-terminal", "-x"]),
            ("xterm", &["xterm", "-e"]),
        ] {
            assert_eq!(pick("auto", None, &[name]), expected);
            assert_eq!(pick(name, None, &[]), expected);
        }
        assert_eq!(TERMINALS.len(), 10);
    }

    #[test]
    fn configured_commands_are_split_like_a_shell() {
        assert_eq!(pick("kitty -1", None, &[]), ["kitty", "-1"]);
        assert_eq!(
            pick("'/opt/my term/run' --title 'a b'", None, &[]),
            ["/opt/my term/run", "--title", "a b"]
        );
        assert_eq!(
            pick("alacritty --class files", None, &[]),
            ["alacritty", "--class", "files", "-e"]
        );
        assert_eq!(pick("alacritty -e", None, &[]), ["alacritty", "-e"]);
        assert_eq!(pick("wezterm start", None, &[]), ["wezterm", "start", "--"]);
        assert_eq!(pick("/usr/bin/st", None, &[]), ["/usr/bin/st", "-e"]);
        assert_eq!(pick("st run", None, &[]), ["st", "run"]);
        assert_eq!(pick("it's broken", None, &[]), ["it's", "broken"]);
    }

    #[test]
    fn windows_open_in_the_folder_without_a_command() {
        let folder = Path::new("/a b");
        let open = |configured: &str| {
            window(&pick(configured, None, &[]), folder)
                .into_iter()
                .map(|word| word.into_string().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(open("zestterm"), ["zestterm"]);
        assert_eq!(open("kitty -1"), ["kitty", "-1"]);
        assert_eq!(open("wezterm"), ["wezterm", "start", "--cwd", "/a b"]);
        assert_eq!(open("konsole"), ["konsole", "--workdir", "/a b"]);
        assert_eq!(
            open("gnome-terminal"),
            ["gnome-terminal", "--working-directory=/a b"]
        );
        assert_eq!(open("ghostty"), ["ghostty", "--working-directory=/a b"]);
        assert_eq!(open("st"), ["st"]);
    }
}
