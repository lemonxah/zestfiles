use std::collections::BTreeMap;
use std::path::Path;
use zestfiles::cli;
use zestfiles_core::Entry;
use zestfiles_core::actions::Action;
use zestfiles_core::config::{self, Config};
use zestfiles_core::keymap::{Command, Keymap};
use zestfiles_core::tags::{Tag, Tags};
use zestfiles_core::theme::{self, Theme};
use zestfiles_core::{chooser, network, places};

const README: &str = include_str!("../README.md");

fn section(title: &str) -> &'static str {
    let level = title.split(' ').next().unwrap();
    let (_, rest) = README
        .split_once(&format!("\n{title}\n"))
        .unwrap_or_else(|| panic!("there is no section {title}"));
    let mut code = false;
    let mut end = 0;
    for line in rest.split_inclusive('\n') {
        code ^= line.starts_with("```");
        let heading = line.split(' ').next().unwrap();
        let higher = heading.starts_with('#') && heading.len() <= level.len();
        if !code && higher && heading.chars().all(|letter| letter == '#') {
            break;
        }
        end += line.len();
    }
    &rest[..end]
}

fn table(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .skip_while(|line| !line.starts_with("| --- "))
        .skip(1)
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            let line = line.trim_matches('|');
            line.split(" |")
                .map(|cell| cell.trim_start_matches('|').trim().to_string())
                .collect()
        })
        .collect()
}

fn code(cell: &str) -> String {
    cell.trim_matches('`').to_string()
}

fn blocks(text: &str, language: &str) -> Vec<String> {
    text.split(&format!("```{language}\n"))
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap().to_string())
        .collect()
}

fn complete() -> Config {
    Config {
        servers: vec![network::Server::default()],
        actions: vec![Action::default()],
        tags: Tags(vec![Tag::default()]),
        ..Config::default()
    }
}

fn groups() -> BTreeMap<String, Vec<String>> {
    let text = format!("{:#?}", complete());
    let mut path: Vec<String> = Vec::new();
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in text.lines() {
        let depth = (line.len() - line.trim_start().len()) / 4;
        path.truncate(depth);
        let line = line.trim_start();
        let name = line
            .split_once(": ")
            .filter(|(name, _)| {
                name.chars()
                    .all(|letter| letter.is_ascii_lowercase() || letter == '_')
            })
            .map(|(name, _)| name.replace('_', "-"))
            .unwrap_or_default();
        path.push(name.clone());
        if name.is_empty() {
            continue;
        }
        let parents: Vec<&str> = path[..depth]
            .iter()
            .map(String::as_str)
            .filter(|name| !name.is_empty())
            .collect();
        groups.entry(parents.join(".")).or_default().push(name);
    }
    groups
}

fn sections() -> Vec<(&'static str, &'static str)> {
    vec![
        ("appearance", "### `[appearance]`"),
        ("behaviour", "### `[behaviour]`"),
        ("view", "### `[view]`"),
        ("view.sort", "### `[view.sort]`"),
        ("interface", "### `[interface]`"),
        ("servers", "### `[[servers]]`"),
        ("actions", "### `[[actions]]`"),
        ("tags", "### `[[tags]]`"),
    ]
}

fn defaults() -> BTreeMap<String, String> {
    let text = config::example()
        + "\n[[servers]]\nname = \"\"\nuri = \"\"\n"
        + "\n[[actions]]\nname = \"\"\ncommand = \"\"\nicon = \"\"\npatterns = []\nmimes = []\n"
        + "files = true\nfolders = true\nbackground = false\nmin = 1\nsubmenu = \"\"\n"
        + "shortcut = \"\"\nterminal = false\n"
        + "\n[[tags]]\nname = \"\"\ncolour = \"grey\"\n";
    let mut found = BTreeMap::new();
    let mut group = String::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.starts_with('[') && !line.contains(" = ") {
            group = line.trim_matches(['[', ']']).into();
            continue;
        }
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let mut value = value.to_string();
        if value == "[" {
            let items: Vec<&str> = lines
                .by_ref()
                .take_while(|line| *line != "]")
                .map(|line| line.split('"').nth(1).unwrap())
                .collect();
            value = format!("[\"{}\"]", items.join("\", \""));
        }
        if key == "sort" {
            for part in value.trim_matches(['{', '}', ' ']).split(", ") {
                let (key, value) = part.split_once(" = ").unwrap();
                found.insert(format!("view.sort.{key}"), value.to_string());
            }
        }
        found.insert(format!("{group}.{key}"), value);
    }
    found
}

#[test]
fn every_setting_is_described_with_its_default() {
    let groups = groups();
    let defaults = defaults();
    let mut top = groups[""].clone();
    let mut described: Vec<String> = sections()
        .iter()
        .map(|(group, _)| group.split('.').next().unwrap().to_string())
        .collect();
    described.push("keys".into());
    top.sort();
    described.sort();
    described.dedup();
    assert_eq!(top, described);
    section("### `[keys]`");
    for (group, title) in sections() {
        let rows = table(section(title));
        let mut known: Vec<&str> = rows.iter().map(|row| row[0].trim_matches('`')).collect();
        let mut expected: Vec<&str> = groups[group]
            .iter()
            .map(String::as_str)
            .filter(|key| {
                !groups.contains_key(&format!("{group}.{key}")) || key.ends_with("columns")
            })
            .collect();
        known.sort();
        expected.sort();
        assert_eq!(known, expected, "{title}");
        for row in &rows {
            assert_eq!(row.len(), 3, "{row:?}");
            let key = format!("{group}.{}", code(&row[0]));
            match defaults.get(&key) {
                Some(value) => assert_eq!(code(&row[1]), *value, "{key}"),
                None => assert_eq!(row[1], "not set", "{key}"),
            }
        }
    }
}

#[test]
fn choices_and_limits_are_described() {
    let mut checked = 0;
    for (group, title) in sections() {
        if matches!(group, "servers" | "actions" | "tags") {
            continue;
        }
        for row in table(section(title)) {
            let key = code(&row[0]);
            let warnings = |value: &str| {
                config::parse(&format!("[{group}]\n{key} = {value}\n"))
                    .1
                    .join("\n")
            };
            for value in ["\"?\"", "[\"?\"]", "[{ column = \"name\", width = 1e9 }]"] {
                let text = warnings(value);
                let names = text.split_once("expected one of ").map(|(_, names)| names);
                for name in names.into_iter().flat_map(|names| names.split(", ")) {
                    assert!(row[2].contains(&format!("`{name}`")), "{key}: {name}");
                    checked += 1;
                }
            }
            for value in [
                "-1000000000",
                "1000000000",
                "[{ column = \"name\", width = 1e9 }]",
            ] {
                let text = warnings(value);
                let Some((_, range)) = text.split_once("must be between ") else {
                    continue;
                };
                let (range, _) = range.split_once(", ").unwrap();
                let (from, to) = range.split_once(" and ").unwrap();
                if to.len() < 10 {
                    assert!(
                        row[2].contains(&format!("from {from} to {to}")),
                        "{key}: {range}"
                    );
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 60, "{checked}");
}

#[test]
fn every_command_is_described_with_its_shortcuts() {
    let rows = table(section("### Shortcuts"));
    let expected: Vec<Vec<String>> = Command::ALL
        .iter()
        .map(|command| {
            let keys: Vec<String> = command
                .default_keys()
                .iter()
                .map(|keys| format!("`{keys}`"))
                .collect();
            vec![
                format!("`{}`", command.name()),
                command.title().to_string(),
                keys.join(", "),
            ]
        })
        .collect();
    for (row, expected) in rows.iter().zip(&expected) {
        assert_eq!(row, expected);
    }
    assert_eq!(rows.len(), expected.len());
}

#[test]
fn every_fixed_key_is_described() {
    let expected: Vec<Vec<String>> = zestfiles::ui::dialogs::preferences::fixed::KEYS
        .iter()
        .map(|(title, keys)| vec![title.to_string(), keys.to_string()])
        .collect();
    assert_eq!(table(section("### Fixed keys")), expected);
}

#[test]
fn the_examples_are_valid() {
    let mut found = 0;
    for example in blocks(section("## Settings"), "toml")
        .into_iter()
        .chain(blocks(section("## Own commands"), "toml"))
    {
        let (config, warnings) = config::parse(&example);
        assert_eq!(warnings, [""; 0], "{example}");
        assert_eq!(Keymap::with_overrides(&config.keys).1, [""; 0]);
        assert_ne!(config, Config::default());
        found += 1;
    }
    assert_eq!(found, 3);

    let example = &blocks(section("## Themes"), "toml")[0];
    let ocean = theme::parse("ocean", example).unwrap();
    assert_eq!(ocean.name, "Ocean");
    for (one, other) in [
        (ocean.text, ocean.background),
        (ocean.text, ocean.surface_raised),
        (ocean.accent_text, ocean.accent),
        (ocean.selection_text, ocean.selection),
    ] {
        assert!(one.contrast(other) > 4.5);
    }
}

#[test]
fn every_theme_key_is_described_and_in_the_example() {
    let text = Theme::dark().to_toml();
    let mut expected: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split_once(" = "))
        .map(|(key, _)| key)
        .chain(["base"])
        .collect();
    expected.sort();
    let rows = table(section("## Themes"));
    let mut described: Vec<String> = rows.iter().map(|row| code(&row[0])).collect();
    described.sort();
    assert_eq!(described, expected);
    let example = &blocks(section("## Themes"), "toml")[0];
    let mut used: Vec<&str> = example
        .lines()
        .filter_map(|line| line.split_once(" = "))
        .map(|(key, _)| key)
        .collect();
    used.sort();
    assert_eq!(used, expected);
}

#[test]
fn every_placeholder_is_described() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("name.txt");
    std::fs::write(&file, "").unwrap();
    let entry: Entry = zestfiles_core::entry::read(&file).unwrap();
    let mut expected: Vec<String> = ('!'..='~')
        .filter(|letter| {
            let command = format!("true %{letter}");
            let action = Action {
                command: command.clone(),
                ..Action::default()
            };
            action
                .command_line(Path::new("/"), &[&entry])
                .is_ok_and(|line| line != command)
        })
        .map(|letter| format!("%{letter}"))
        .collect();
    assert!(expected.len() > 5);
    let mut described: Vec<String> = table(section("## Own commands"))
        .iter()
        .map(|row| code(&row[0]))
        .collect();
    expected.sort();
    described.sort();
    assert_eq!(described, expected);
}

#[test]
fn the_command_line_is_the_help_text() {
    assert!(README.contains(&format!("```\n{}```\n", cli::HELP)));
    assert!(README.contains(&format!("```\n{}```\n", chooser::HELP)));
}

#[test]
fn every_network_package_is_listed() {
    let rows = table(section("## Network"));
    let packages: Vec<&str> = rows.iter().flat_map(|row| row[2].split(", ")).collect();
    for support in network::support() {
        let known = support.package.is_empty() || packages.contains(&support.package);
        assert!(known, "{support:?}");
    }
    for row in &rows {
        for address in row[1].split('`').filter(|text| text.contains("//server")) {
            network::normalise_uri(address).unwrap_or_else(|error| panic!("{address}: {error}"));
        }
    }
}

#[test]
fn the_paths_are_those_of_the_program() {
    let rows = table(section("## Files"));
    let home = places::home();
    let default = |variable: &str| std::env::var_os(variable).is_none();
    if default("XDG_CONFIG_HOME") && default("XDG_STATE_HOME") {
        for file in [
            config::file(),
            theme::folder(),
            zestfiles_core::session::file(),
        ] {
            let name = file.strip_prefix(&home).unwrap().display().to_string();
            assert!(
                rows.iter()
                    .any(|row| code(&row[0]).trim_end_matches('/') == format!("~/{name}")),
                "{name}"
            );
        }
    }
}

#[test]
fn links_lead_to_sections_and_recipes_exist() {
    let anchors: Vec<String> = README
        .lines()
        .filter(|line| line.starts_with('#'))
        .map(|line| {
            line.trim_start_matches('#')
                .trim()
                .to_lowercase()
                .replace(' ', "-")
                .replace(['`', '[', ']'], "")
        })
        .collect();
    let mut links = 0;
    for link in README.split("](#").skip(1) {
        let link = link.split(')').next().unwrap();
        assert!(anchors.iter().any(|anchor| anchor == link), "{link}");
        links += 1;
    }
    assert!(links > 4);
    let justfile = include_str!("../justfile");
    for recipe in [
        "install",
        "install-service",
        "install-portal",
        "uninstall",
        "uninstall-service",
        "uninstall-portal",
        "build",
        "check",
        "test",
    ] {
        assert!(README.contains(&format!("just {recipe}")), "{recipe}");
        assert!(
            justfile
                .lines()
                .any(|line| line.split(':').next() == Some(recipe)),
            "{recipe}"
        );
    }
}
