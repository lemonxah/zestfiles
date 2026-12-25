use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{Key, Modifiers};
use zestfiles_core::keymap::{Command, Shortcut};
use zestfiles_core::selection::Motion;

fn named(key: Named) -> Option<String> {
    Some(
        match key {
            Named::Enter => "Enter",
            Named::Escape => "Escape",
            Named::Delete => "Delete",
            Named::Backspace => "Backspace",
            Named::Tab => "Tab",
            Named::Space => "Space",
            Named::Insert => "Insert",
            Named::Home => "Home",
            Named::End => "End",
            Named::PageUp => "PageUp",
            Named::PageDown => "PageDown",
            Named::ArrowLeft => "Left",
            Named::ArrowRight => "Right",
            Named::ArrowUp => "Up",
            Named::ArrowDown => "Down",
            Named::ContextMenu => "Menu",
            Named::F1 => "F1",
            Named::F2 => "F2",
            Named::F3 => "F3",
            Named::F4 => "F4",
            Named::F5 => "F5",
            Named::F6 => "F6",
            Named::F7 => "F7",
            Named::F8 => "F8",
            Named::F9 => "F9",
            Named::F10 => "F10",
            Named::F11 => "F11",
            Named::F12 => "F12",
            Named::F13 => "F13",
            Named::F14 => "F14",
            Named::F15 => "F15",
            Named::F16 => "F16",
            Named::F17 => "F17",
            Named::F18 => "F18",
            Named::F19 => "F19",
            Named::F20 => "F20",
            Named::F21 => "F21",
            Named::F22 => "F22",
            Named::F23 => "F23",
            Named::F24 => "F24",
            _ => return None,
        }
        .into(),
    )
}

fn text(key: &Key) -> Option<String> {
    match key {
        Key::Named(key) => named(*key),
        Key::Character(text) if text.as_str() == " " => Some("Space".into()),
        Key::Character(text) => Some(text.to_uppercase()),
        Key::Unidentified => None,
    }
}

pub fn on_layout(key: &Key, physical: Physical, modifiers: Modifiers) -> Key {
    let held = modifiers.control() || modifiers.alt() || modifiers.logo();
    match key.to_latin(physical) {
        Some(letter) if held => Key::Character(letter.to_string().into()),
        _ => key.clone(),
    }
}

pub fn shortcuts(key: &Key, modified: &Key, modifiers: Modifiers) -> Vec<Shortcut> {
    let make = |key: String, shift: bool| Shortcut {
        ctrl: modifiers.control(),
        alt: modifiers.alt(),
        shift,
        logo: modifiers.logo(),
        key,
    };
    let mut found = Vec::new();
    let same = key == modified;
    if let Some(key) = text(key) {
        found.push(make(key, modifiers.shift()));
    }
    if modifiers.shift()
        && let Key::Character(symbol) = modified
        && !symbol.chars().any(char::is_alphabetic)
        && !(same && symbol.chars().any(char::is_numeric))
    {
        found.push(make(symbol.to_string(), false));
    }
    found
}

pub fn repeats(command: Command) -> bool {
    matches!(
        command,
        Command::Back
            | Command::Forward
            | Command::Up
            | Command::NextTab
            | Command::PreviousTab
            | Command::MoveTabLeft
            | Command::MoveTabRight
            | Command::MoveSplitLeft
            | Command::MoveSplitRight
            | Command::NarrowSidebar
            | Command::WidenSidebar
            | Command::WidenPreview
            | Command::NarrowPreview
            | Command::NextArea
            | Command::PreviousArea
            | Command::ZoomIn
            | Command::ZoomOut
    )
}

pub fn motion(key: &Key) -> Option<Motion> {
    Some(match key {
        Key::Named(Named::ArrowUp) => Motion::Up,
        Key::Named(Named::ArrowDown) => Motion::Down,
        Key::Named(Named::ArrowLeft) => Motion::Left,
        Key::Named(Named::ArrowRight) => Motion::Right,
        Key::Named(Named::PageUp) => Motion::PageUp,
        Key::Named(Named::PageDown) => Motion::PageDown,
        Key::Named(Named::Home) => Motion::First,
        Key::Named(Named::End) => Motion::Last,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(text: &str) -> Key {
        Key::Character(text.into())
    }

    #[test]
    fn letters_are_upper_case_and_keep_shift() {
        let found = shortcuts(
            &character("n"),
            &character("N"),
            Modifiers::CTRL | Modifiers::SHIFT,
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "N");
        assert!(found[0].ctrl && found[0].shift);
    }

    #[test]
    fn shifted_symbols_match_both_ways_of_writing_them() {
        let found = shortcuts(
            &character("="),
            &character("+"),
            Modifiers::CTRL | Modifiers::SHIFT,
        );
        assert_eq!(found[0].key, "=");
        assert!(found[0].shift);
        assert_eq!(found[1].key, "+");
        assert!(!found[1].shift);
    }

    #[test]
    fn every_function_key_that_a_setting_can_name_is_read() {
        let keys = [
            (Named::F1, "F1"),
            (Named::F12, "F12"),
            (Named::F13, "F13"),
            (Named::F24, "F24"),
        ];
        for (key, name) in keys {
            let key = Key::Named(key);
            let wanted = Shortcut::parse(name).unwrap();
            assert_eq!(shortcuts(&key, &key, Modifiers::empty()), [wanted]);
        }
    }

    #[test]
    fn named_keys_and_unknown_keys() {
        let delete = Key::Named(Named::Delete);
        assert_eq!(
            shortcuts(&delete, &delete, Modifiers::empty())[0].key,
            "Delete"
        );
        assert!(shortcuts(&Key::Unidentified, &Key::Unidentified, Modifiers::empty()).is_empty());
        assert_eq!(motion(&Key::Named(Named::End)), Some(Motion::Last));
        assert_eq!(motion(&delete), None);
    }
}
