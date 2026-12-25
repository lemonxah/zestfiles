use std::path::{Path, PathBuf};

pub(super) type Groups = Vec<(String, Vec<(String, String)>)>;

pub(super) fn parse(text: &str) -> Groups {
    let mut groups: Groups = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            groups.push((name.to_string(), Vec::new()));
        } else if let Some((key, value)) = line.split_once('=')
            && let Some((_, keys)) = groups.last_mut()
        {
            keys.push((key.trim_end().to_string(), value.trim_start().to_string()));
        }
    }
    groups
}

pub(super) fn unescape(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut letters = value.chars();
    while let Some(letter) = letters.next() {
        if letter != '\\' {
            text.push(letter);
            continue;
        }
        match letters.next() {
            Some('s') => text.push(' '),
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some('r') => text.push('\r'),
            Some('\\') | None => text.push('\\'),
            Some(other) => {
                text.push('\\');
                text.push(other);
            }
        }
    }
    text
}

pub(super) fn list(value: &str) -> Vec<String> {
    let mut items = vec![String::new()];
    let mut letters = value.chars().peekable();
    while let Some(letter) = letters.next() {
        let Some(item) = items.last_mut() else {
            break;
        };
        match letter {
            ';' => items.push(String::new()),
            '\\' if letters.peek() == Some(&';') => {
                letters.next();
                item.push(';');
            }
            '\\' => {
                item.push('\\');
                item.extend(letters.next());
            }
            other => item.push(other),
        }
    }
    items
        .iter()
        .map(|item| unescape(item).trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

#[derive(Clone, Debug, Default)]
pub(super) struct Desktop {
    pub(super) kind: String,
    pub(super) name: String,
    pub(super) comment: String,
    pub(super) exec: String,
    pub(super) try_exec: Option<String>,
    pub(super) icon: Option<String>,
    pub(super) folder: Option<PathBuf>,
    pub(super) terminal: bool,
    pub(super) hidden: bool,
    pub(super) no_display: bool,
    pub(super) only_show_in: Option<Vec<String>>,
    pub(super) not_show_in: Vec<String>,
    pub(super) mimes: Vec<String>,
    pub(super) categories: Vec<String>,
}

impl Desktop {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let keys = parse(text)
            .into_iter()
            .find(|(group, _)| group == "Desktop Entry")?
            .1;
        let mut desktop = Self::default();
        let filled = |value: String| (!value.trim().is_empty()).then_some(value);
        for (key, value) in keys {
            match key.as_str() {
                "Type" => desktop.kind = unescape(&value),
                "Name" => desktop.name = unescape(&value),
                "Comment" => desktop.comment = unescape(&value),
                "Exec" => desktop.exec = unescape(&value),
                "TryExec" => desktop.try_exec = filled(unescape(&value)),
                "Icon" => desktop.icon = filled(unescape(&value)),
                "Path" => desktop.folder = filled(unescape(&value)).map(PathBuf::from),
                "Terminal" => desktop.terminal = truth(&value),
                "Hidden" => desktop.hidden = truth(&value),
                "NoDisplay" => desktop.no_display = truth(&value),
                "OnlyShowIn" => desktop.only_show_in = Some(list(&value)),
                "NotShowIn" => desktop.not_show_in = list(&value),
                "MimeType" => desktop.mimes = list(&value),
                "Categories" => desktop.categories = list(&value),
                _ => {}
            }
        }
        Some(desktop)
    }

    pub(super) fn read(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    pub(super) fn shown_in(&self, desktops: &[String]) -> bool {
        let among = |list: &[String]| {
            desktops
                .iter()
                .any(|desktop| list.iter().any(|name| name.eq_ignore_ascii_case(desktop)))
        };
        self.only_show_in.as_deref().is_none_or(among) && !among(&self.not_show_in)
    }
}

fn truth(value: &str) -> bool {
    value.eq_ignore_ascii_case("true") || value == "1"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_and_keys_are_read_in_order() {
        let groups = parse(
            "ignored=1\n# comment\n[One]\n a = b = c \n\n[Two]\r\nx=\r\nnot a key\n[One]\nd=e",
        );
        assert_eq!(
            groups,
            vec![
                (
                    "One".to_string(),
                    vec![("a".to_string(), "b = c".to_string())]
                ),
                ("Two".to_string(), vec![("x".to_string(), String::new())]),
                ("One".to_string(), vec![("d".to_string(), "e".to_string())]),
            ]
        );
    }

    #[test]
    fn escapes_are_decoded() {
        assert_eq!(unescape(r"a\sb\nc\td\re\\f"), "a b\nc\td\re\\f");
        assert_eq!(unescape(r"\x"), r"\x");
        assert_eq!(unescape("end\\"), "end\\");
        assert_eq!(unescape(r"\\n"), r"\n");
    }

    #[test]
    fn lists_split_on_plain_semicolons() {
        assert_eq!(list("a;b; c ;;"), ["a", "b", "c"]);
        assert_eq!(list(r"a\;b;c\sd"), ["a;b", "c d"]);
        assert_eq!(list(r"a\\;b"), ["a\\", "b"]);
        assert!(list("").is_empty());
        assert!(list(";").is_empty());
    }

    #[test]
    fn only_the_main_group_and_plain_keys_count() {
        let desktop = Desktop::parse(
            "[Desktop Entry]\nType=Application\nName=Plain\nName[de]=Deutsch\nExec=run\n\
             Icon=\nTerminal=true\n[Desktop Action new]\nName=Other\nExec=other\n",
        )
        .unwrap();
        assert_eq!(desktop.name, "Plain");
        assert_eq!(desktop.exec, "run");
        assert_eq!(desktop.icon, None);
        assert!(desktop.terminal);
        assert!(Desktop::parse("[Other]\nName=x\n").is_none());
        assert!(Desktop::parse("").is_none());
    }

    #[test]
    fn show_lists_compare_with_the_running_desktop() {
        let desktops = ["Hyprland".to_string()];
        let shown = |keys: &str| {
            Desktop::parse(&format!("[Desktop Entry]\n{keys}\n"))
                .unwrap()
                .shown_in(&desktops)
        };
        assert!(shown(""));
        assert!(shown("OnlyShowIn=GNOME;Hyprland;"));
        assert!(!shown("OnlyShowIn=GNOME;"));
        assert!(!shown("NotShowIn=Hyprland;"));
        assert!(shown("NotShowIn=KDE;"));
        let none = Desktop::parse("[Desktop Entry]\nOnlyShowIn=KDE;\n").unwrap();
        assert!(!none.shown_in(&[]));
    }

    #[test]
    fn damaged_files_are_read_without_a_crash() {
        let samples = [
            "[Desktop Entry]\nType=Application\nName=A\nName[de_DE]=B\nExec=sh -c 'x %f' %U\n\
             Icon=/a.png\nMimeType=text/plain;image/*;\nCategories=A\\;B;\nPath=/tmp\n",
            "# x\n[InternetShortcut]\r\nURL=https://a.example/\r\n[",
            "Key=\\s\\n\\t\\\\\\;\\",
        ];
        crate::damage::damaged_text(&samples, 5000, |text| {
            for (_, values) in parse(text) {
                for (_, value) in values {
                    unescape(&value);
                    list(&value);
                }
            }
            if let Some(desktop) = Desktop::parse(text) {
                desktop.shown_in(&["a".into()]);
            }
        });
    }
}
