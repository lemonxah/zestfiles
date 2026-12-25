use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use zestfiles::app::Start;
use zestfiles::cli::{HELP, Run, parse};
use zestfiles::service;
use zestfiles_core::nav::{Input, Location, parse_input};
use zestfiles_core::process::find_program;
use zestfiles_core::theme::{Rgba, Theme};

const ENTRY: &str = include_str!("../data/zestfiles.desktop");
const SERVICE: &str = include_str!("../data/org.freedesktop.FileManager1.service");
const FISH: &str = include_str!("../data/completions/zestfiles.fish");
const PLACES: [&str; 3] = ["trash:", "recent:", "network:"];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Choice {
    long: String,
    short: Option<char>,
    path: bool,
}

fn choices() -> Vec<Choice> {
    let mut found: Vec<Choice> = HELP
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('-'))
        .map(|line| {
            let (names, _) = line.split_once("  ").expect("a description");
            let mut choice = Choice {
                long: String::new(),
                short: None,
                path: false,
            };
            for word in names.split([',', ' ']).filter(|word| !word.is_empty()) {
                if let Some(long) = word.strip_prefix("--") {
                    choice.long = long.into();
                } else if let Some(short) = word.strip_prefix('-') {
                    choice.short = short.chars().next();
                } else {
                    assert_eq!(word, "PATH", "{line}");
                    choice.path = true;
                }
            }
            choice
        })
        .collect();
    found.sort();
    assert!(found.len() >= 6, "{found:?}");
    found
}

fn spellings() -> Vec<String> {
    let mut found: Vec<String> = choices()
        .iter()
        .flat_map(|choice| {
            let short = choice.short.map(|short| format!("-{short}"));
            short.into_iter().chain([format!("--{}", choice.long)])
        })
        .collect();
    found.sort();
    found
}

fn run(arguments: &[&str]) -> Run {
    parse(arguments.iter().map(ToString::to_string), Path::new("/"))
}

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data")
        .join(name)
}

fn output(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn installed(program: &str) -> bool {
    let found = find_program(program).is_some();
    if !found {
        eprintln!("skipped, {program} is not installed");
    }
    found
}

fn groups(text: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current = String::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            current = name.into();
            continue;
        }
        let (key, value) = line.split_once('=').expect("a key and a value");
        let old = groups
            .entry(current.clone())
            .or_default()
            .insert(key.into(), value.into());
        assert_eq!(old, None, "{key} is there twice");
    }
    groups
}

fn list(value: &str) -> Vec<&str> {
    value.split_terminator(';').collect()
}

fn started(exec: &str) -> Run {
    let mut words = exec.split_whitespace();
    assert_eq!(words.next(), Some("zestfiles"));
    let words: Vec<&str> = words.filter(|word| *word != "%U").collect();
    run(&words)
}

#[test]
fn the_help_text_lists_what_the_command_line_accepts() {
    for choice in choices() {
        let spellings = choice
            .short
            .map(|short| format!("-{short}"))
            .into_iter()
            .chain([format!("--{}", choice.long)]);
        for spelling in spellings {
            let alone = run(&[&spelling]);
            let with_path = run(&[&spelling, "/tmp"]);
            assert_eq!(
                matches!(alone, Run::Fail(_)),
                choice.path,
                "{spelling}: {alone:?}"
            );
            assert!(!matches!(with_path, Run::Fail(_)), "{spelling}");
        }
    }
    for letter in ('a'..='z').chain('A'..='Z') {
        let known = choices().iter().any(|choice| choice.short == Some(letter));
        let accepted = !matches!(run(&[&format!("-{letter}"), "/tmp"]), Run::Fail(_));
        assert_eq!(accepted, known, "-{letter}");
    }
}

#[test]
fn the_desktop_entry_is_valid() {
    if installed("desktop-file-validate") {
        let text = output(Command::new("desktop-file-validate").arg(data("zestfiles.desktop")));
        assert_eq!(text, "");
    }
}

#[test]
fn the_desktop_entry_starts_the_browser() {
    let groups = groups(ENTRY);
    let entry = &groups["Desktop Entry"];
    assert_eq!(entry["Type"], "Application");
    assert_eq!(entry["TryExec"], "zestfiles");
    assert_eq!(entry["Icon"], "zestfiles");
    assert_eq!(entry["Terminal"], "false");
    assert!(entry["Exec"].ends_with(" %U"));
    assert_eq!(started(&entry["Exec"]), Run::Window(Start::default()));

    let actions = list(&entry["Actions"]);
    assert_eq!(actions, ["new-window", "trash"]);
    assert_eq!(groups.len(), 1 + actions.len());
    let action = |name: &str| started(&groups[&format!("Desktop Action {name}")]["Exec"]);
    assert_eq!(
        action("new-window"),
        Run::Window(Start {
            fresh: true,
            ..Start::default()
        })
    );
    let Run::Window(start) = action("trash") else {
        panic!("the trash opens no window");
    };
    let home = Path::new("/");
    assert_eq!(
        parse_input(&start.locations[0], home, home),
        Input::Location(Location::Trash)
    );
}

#[test]
fn windows_belong_to_the_desktop_entry() {
    let class = groups(ENTRY)["Desktop Entry"]["StartupWMClass"].clone();
    let window = format!("application_id: \"{class}\".into()");
    assert!(include_str!("../src/shell.rs").contains(&window));
}

#[test]
fn the_desktop_entry_claims_only_what_can_be_opened() {
    let groups = groups(ENTRY);
    let home = Path::new("/");
    let mut folders = false;
    for mime in list(&groups["Desktop Entry"]["MimeType"]) {
        if mime == "inode/directory" {
            folders = true;
            continue;
        }
        let scheme = mime.strip_prefix("x-scheme-handler/").expect(mime);
        let host = if PLACES.contains(&format!("{scheme}:").as_str()) {
            ""
        } else {
            "server"
        };
        let uri = format!("{scheme}://{host}/");
        match parse_input(&uri, home, home) {
            Input::Remote(_) => {}
            Input::Location(location) if location.path().is_none() => {}
            other => panic!("{uri} is not opened: {other:?}"),
        }
    }
    assert!(folders);
}

#[test]
fn the_service_file_starts_the_service() {
    let groups = groups(SERVICE);
    let entry = &groups["D-BUS Service"];
    assert_eq!(entry["Name"], service::NAME);
    let mut words = entry["Exec"].split_whitespace();
    assert_eq!(words.next(), Some("@program@"));
    let words: Vec<&str> = words.collect();
    assert_eq!(run(&words), Run::Service);
}

#[test]
fn fish_completes_every_option() {
    let mut found = Vec::new();
    let mut places = false;
    for line in FISH.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(words[..3], ["complete", "-c", "zestfiles"]);
        let after = |flag: &str| {
            let at = words.iter().position(|word| *word == flag)?;
            words.get(at + 1).map(ToString::to_string)
        };
        assert!(after("-d").is_some(), "{line}");
        match after("-l") {
            Some(long) => found.push(Choice {
                long,
                short: after("-s").and_then(|short| short.chars().next()),
                path: words.contains(&"-r") && words.contains(&"-F"),
            }),
            None => {
                places = true;
                assert!(line.contains(&format!("-a '{}'", PLACES.join(" "))));
            }
        }
    }
    found.sort();
    assert_eq!(found, choices());
    assert!(places);
    if installed("fish") {
        output(
            Command::new("fish")
                .arg("--no-execute")
                .arg(data("completions/zestfiles.fish")),
        );
    }
}

fn bash(words: &[&str], folder: &Path) -> Vec<String> {
    let script = r#"
        source "$1"
        shift
        COMP_WORDS=(zestfiles "$@")
        COMP_CWORD=$#
        _zestfiles
        ((${#COMPREPLY[@]})) && printf '%s\n' "${COMPREPLY[@]}"
        [[ $(complete -p zestfiles) == 'complete -o default -F _zestfiles zestfiles' ]]
    "#;
    let mut found: Vec<String> = output(
        Command::new("bash")
            .args(["--norc", "-c", script, "bash"])
            .arg(data("completions/zestfiles.bash"))
            .args(words)
            .current_dir(folder),
    )
    .lines()
    .map(str::to_string)
    .collect();
    found.sort();
    found
}

#[test]
fn bash_completes_options_and_places() {
    if !installed("bash") {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("recipes.txt"), "").unwrap();
    let bash = |words: &[&str]| bash(words, folder.path());
    assert_eq!(bash(&["-"]), spellings());
    assert_eq!(bash(&["--sel"]), ["--select"]);
    assert_eq!(bash(&["/tmp", "--s"]), ["--select", "--service"]);
    assert_eq!(bash(&["tra"]), ["trash:"]);
    assert_eq!(bash(&["n"]), ["network:"]);
    for choice in choices().iter().filter(|choice| choice.path) {
        assert_eq!(bash(&[&format!("--{}", choice.long), "tra"]), [""; 0]);
        assert_eq!(
            bash(&[&format!("-{}", choice.short.unwrap()), "-"]),
            [""; 0]
        );
    }
    assert_eq!(bash(&["--select", "=", "tra"]), [""; 0]);
    assert_eq!(bash(&["rec"]), [""; 0]);
    assert_eq!(bash(&[""]), [""; 0]);
    assert_eq!(bash(&["--", "-"]), [""; 0]);
}

#[test]
fn zsh_completes_options_and_places() {
    if !installed("zsh") {
        return;
    }
    let script = r#"
        compdef() { print -r -- "compdef $*" }
        _arguments() { print -rl -- "$@" }
        _alternative() { print -rl -- "$@" }
        source $1
        _zestfiles
        _zestfiles_locations
    "#;
    let text = output(
        Command::new("zsh")
            .args(["-f", "-c", script, "zsh"])
            .arg(data("completions/zestfiles.zsh")),
    );
    assert!(text.starts_with("compdef _zestfiles zestfiles\n"));
    assert!(text.contains(&format!("({})", PLACES.join(" "))));
    assert!(
        text.lines()
            .any(|line| line == "*:location:_zestfiles_locations")
    );
    let mut found: Vec<(String, bool)> = text
        .lines()
        .filter(|line| line.starts_with(['(', '*']) && line.contains('['))
        .map(|line| {
            let line = line.strip_prefix('*').unwrap_or(line);
            let line = match line.strip_prefix('(') {
                Some(line) => line.split_once(')').unwrap().1,
                None => line,
            };
            let (name, rest) = line.split_once('[').unwrap();
            (
                name.trim_end_matches('=').to_string(),
                rest.ends_with(":path:_files"),
            )
        })
        .collect();
    found.sort();
    let paths: Vec<bool> = spellings()
        .iter()
        .map(|spelling| matches!(run(&[spelling]), Run::Fail(_)))
        .collect();
    let expected: Vec<(String, bool)> = spellings().into_iter().zip(paths).collect();
    assert_eq!(found, expected);
}

fn just(prefix: &Path, words: &[&str]) -> String {
    output(
        Command::new("just")
            .arg("--no-deps")
            .arg(format!("prefix={}", prefix.display()))
            .arg(format!("binary={}", data("zestfiles.desktop").display()))
            .args(words)
            .env_remove("DESTDIR")
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere")
            .env("XDG_DATA_HOME", prefix.join("data"))
            .env("XDG_CONFIG_HOME", prefix.join("config"))
            .current_dir(env!("CARGO_MANIFEST_DIR")),
    )
}

fn files(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut waiting = vec![folder.to_path_buf()];
    while let Some(next) = waiting.pop() {
        for item in std::fs::read_dir(next).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                waiting.push(path);
            } else if path
                .extension()
                .is_none_or(|extension| extension != "cache")
            {
                let name = path.strip_prefix(folder).unwrap();
                found.push(name.to_string_lossy().into_owned());
            }
        }
    }
    found.sort();
    found
}

#[test]
fn installing_leaves_the_default_file_browser_alone() {
    if !installed("just") {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let prefix = folder.path();
    let text = just(prefix, &["install"]);
    assert!(text.contains("\n  xdg-mime default zestfiles.desktop inode/directory\n"));
    let expected = [
        "bin/zestfiles",
        "share/applications/zestfiles.desktop",
        "share/bash-completion/completions/zestfiles",
        "share/fish/vendor_completions.d/zestfiles.fish",
        "share/icons/hicolor/scalable/apps/zestfiles.svg",
        "share/zestfiles/zestfiles.zsh",
    ];
    assert_eq!(files(prefix), expected);

    let program = prefix.join("bin/zestfiles");
    let entry = prefix.join("share/applications/zestfiles.desktop");
    let entry = groups(&std::fs::read_to_string(entry).unwrap());
    assert_eq!(
        entry["Desktop Entry"]["Exec"],
        format!("{} %U", program.display())
    );
    assert_eq!(entry["Desktop Entry"]["TryExec"], program.to_str().unwrap());
    for (name, group) in &entry {
        assert!(
            group["Exec"].starts_with(program.to_str().unwrap()),
            "{name}"
        );
    }

    just(prefix, &["install-service"]);
    let service = "share/dbus-1/services/zestfiles.FileManager1.service";
    assert_eq!(files(prefix).len(), expected.len() + 1);
    let text = std::fs::read_to_string(prefix.join(service)).unwrap();
    assert_eq!(
        groups(&text)["D-BUS Service"]["Exec"],
        format!("{} --service", program.display())
    );
    just(prefix, &["uninstall-service"]);
    assert_eq!(files(prefix), expected);

    just(prefix, &["install-service"]);
    just(prefix, &["install-portal"]);
    let other = prefix.join("share/applications/other.desktop");
    std::fs::write(&other, "[Desktop Entry]\n").unwrap();
    let icons = "share/zestfiles/folder-icons.json";
    std::fs::write(prefix.join(icons), "{}").unwrap();
    output(
        Command::new("just")
            .arg(format!("prefix={}", prefix.display()))
            .arg("uninstall")
            .env_remove("DESTDIR")
            .current_dir(env!("CARGO_MANIFEST_DIR")),
    );
    assert_eq!(files(prefix), ["share/applications/other.desktop", icons]);
}

#[test]
fn packages_are_staged_without_changing_the_paths_inside() {
    if !installed("just") {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let stage = format!("destdir={}", folder.path().display());
    just(Path::new("/usr"), &[&stage, "install"]);
    just(Path::new("/usr"), &[&stage, "install-service"]);
    let read = |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap();
    let entry = groups(&read("usr/share/applications/zestfiles.desktop"));
    assert_eq!(entry["Desktop Entry"]["Exec"], "/usr/bin/zestfiles %U");
    let service = groups(&read(
        "usr/share/dbus-1/services/zestfiles.FileManager1.service",
    ));
    assert_eq!(
        service["D-BUS Service"]["Exec"],
        "/usr/bin/zestfiles --service"
    );
}

#[test]
fn the_icon_is_readable_at_every_size() {
    if !installed("rsvg-convert") {
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    for size in [16, 24, 32, 48, 64, 128, 256] {
        let file = folder.path().join(format!("{size}.png"));
        output(
            Command::new("rsvg-convert")
                .args(["-w", &size.to_string(), "-h", &size.to_string(), "-o"])
                .arg(&file)
                .arg(data("icons/zestfiles.svg")),
        );
        let picture = image::open(&file).unwrap().to_rgba8();
        assert_eq!(picture.dimensions(), (size, size));
        for (x, y) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
            assert_eq!(picture.get_pixel(x, y).0[3], 0, "{size}: {x} {y}");
        }
        let solid: Vec<Rgba> = picture
            .pixels()
            .filter(|pixel| pixel.0[3] == 255)
            .map(|pixel| Rgba(pixel.0))
            .collect();
        assert!(solid.len() * 2 > (size * size) as usize, "{size}");
        for theme in [Theme::dark(), Theme::light()] {
            let clear = solid
                .iter()
                .filter(|colour| colour.contrast(theme.background) > 1.4)
                .count();
            assert!(clear * 10 > solid.len() * 8, "{size} on {}", theme.name);
        }
    }
}

#[test]
fn packages_have_the_same_files_and_both_services() {
    let folder = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let build = Path::new(env!("CARGO_BIN_EXE_zestfiles")).parent().unwrap();
    output(
        Command::new(root.join("pkg/stage.sh"))
            .arg(folder.path())
            .arg(build)
            .arg("/opt/zest"),
    );
    assert_eq!(
        files(folder.path()),
        [
            "bin/zestfiles",
            "share/applications/zestfiles.desktop",
            "share/bash-completion/completions/zestfiles",
            "share/dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service",
            "share/dbus-1/services/zestfiles.FileManager1.service",
            "share/fish/vendor_completions.d/zestfiles.fish",
            "share/icons/hicolor/scalable/apps/zestfiles.svg",
            "share/xdg-desktop-portal/portals/zestfiles.portal",
            "share/zestfiles/zestfiles.zsh",
        ]
    );
    let read = |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap();
    let portal = groups(&read(
        "share/dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service",
    ));
    assert_eq!(
        portal["D-BUS Service"]["Exec"],
        "/opt/zest/bin/zestfiles --portal"
    );
    let service = groups(&read(
        "share/dbus-1/services/zestfiles.FileManager1.service",
    ));
    assert_eq!(
        service["D-BUS Service"]["Exec"],
        "/opt/zest/bin/zestfiles --service"
    );
    let entry = groups(&read("share/applications/zestfiles.desktop"));
    assert_eq!(entry["Desktop Entry"]["Exec"], "zestfiles %U");
}

#[test]
fn packages_have_the_version_of_the_program() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    let arch = read("pkg/arch/zestfiles/PKGBUILD");
    assert!(arch.contains(&format!("\npkgver={}\n", version.replace('-', ""))));
    assert!(arch.contains(&format!("\n_tag=v{version}\n")));
    let fedora = read("pkg/rpm/zestfiles.spec");
    let line = fedora
        .lines()
        .find_map(|line| line.strip_prefix("Version:"))
        .unwrap();
    assert_eq!(line.trim(), version.replace('-', "~"));
    let rust = env!("CARGO_PKG_RUST_VERSION");
    assert!(fedora.contains(&format!("BuildRequires:  rust >= {rust}\n")));
    let shared = |text: &str| -> Vec<String> {
        let start = text.find("depends=(").unwrap();
        let end = text.find("makedepends=(").unwrap();
        text[start..end].lines().map(str::to_string).collect()
    };
    assert_eq!(
        shared(&arch),
        shared(&read("pkg/arch/zestfiles-git/PKGBUILD"))
    );
}
