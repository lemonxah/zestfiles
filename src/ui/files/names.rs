use crate::app::App;
use crate::app::pane::Pane;
use std::borrow::Cow;
use std::path::Path;
use zestfiles_core::Entry;
use zestfiles_core::nav::Location;
use zestfiles_core::search::Scope;

fn stand_in(letter: char) -> Option<char> {
    match letter {
        '\n' => Some('↵'),
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' => {
            Some(char::REPLACEMENT_CHARACTER)
        }
        letter if letter.is_control() => Some(char::REPLACEMENT_CHARACTER),
        _ => None,
    }
}

pub fn plain(text: &str) -> Cow<'_, str> {
    if text.chars().any(|letter| stand_in(letter).is_some()) {
        text.chars()
            .map(|letter| stand_in(letter).unwrap_or(letter))
            .collect::<String>()
            .into()
    } else {
        text.into()
    }
}

pub fn shown<'a>(app: &App, entry: &'a Entry) -> Cow<'a, str> {
    if let Some(name) = app.launcher_name(entry) {
        return name.to_string().into();
    }
    let name = match entry.extension() {
        Some(extension) if !app.config.view.show_extensions && !entry.is_dir() => {
            &entry.name[..entry.name.len() - extension.len() - 1]
        }
        _ => &entry.name,
    };
    plain(name)
}

pub fn short_path(path: &Path, home: &Path) -> String {
    let text = match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    };
    plain(&text).into_owned()
}

pub fn folder(app: &App, pane: &Pane, entry: &Entry) -> String {
    let Some(parent) = entry.path.parent() else {
        return String::new();
    };
    let root = match pane.search.as_ref().map(|search| search.scope) {
        Some(Scope::Home) => Some(app.env.home.as_path()),
        Some(Scope::Everywhere) => None,
        _ => pane.folder(),
    };
    match root.map(|root| parent.strip_prefix(root)) {
        Some(Ok(rest)) if rest.as_os_str().is_empty() => {
            plain(&Location::Path(parent.to_path_buf()).title(&app.env.home)).into_owned()
        }
        Some(Ok(rest)) => plain(&rest.to_string_lossy()).into_owned(),
        _ => short_path(parent, &app.env.home),
    }
}

pub fn matching_line(pane: &Pane, entry: &Entry) -> Option<String> {
    let (number, text) = pane.lines.get(&entry.path)?;
    if *number == 0 {
        return Some(plain(text.trim()).into_owned());
    }
    Some(format!("{number}: {}", plain(text.trim())))
}
