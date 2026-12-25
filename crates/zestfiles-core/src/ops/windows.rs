use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

fn is_refused(letter: char) -> bool {
    letter < ' ' || matches!(letter, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
}

fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let numbered = |start: &str| {
        stem.get(..3)
            .is_some_and(|text| text.eq_ignore_ascii_case(start))
            && matches!(stem.as_bytes(), [_, _, _, b'1'..=b'9'])
    };
    RESERVED.iter().any(|word| stem.eq_ignore_ascii_case(word))
        || numbered("COM")
        || numbered("LPT")
}

pub(crate) fn problem(name: &OsStr) -> Option<String> {
    let Some(name) = name.to_str() else {
        return Some("it has letters that are not valid UTF-8".into());
    };
    if let Some(letter) = name.chars().find(|letter| is_refused(*letter)) {
        return Some(if letter < ' ' {
            "it has a control character".into()
        } else {
            format!("it contains {letter}")
        });
    }
    if name.ends_with('.') {
        return Some("it ends with a dot".into());
    }
    if name.ends_with(' ') {
        return Some("it ends with a space".into());
    }
    is_reserved(name).then(|| "it is reserved for a device".into())
}

pub(crate) fn replacement(name: &OsStr) -> OsString {
    let text = String::from_utf8_lossy(name.as_bytes()).replace('\u{FFFD}', "_");
    let mut plain: String = text
        .chars()
        .map(|letter| match letter {
            '"' => '\'',
            letter if is_refused(letter) => '_',
            letter => letter,
        })
        .collect();
    plain.truncate(plain.trim_end_matches(['.', ' ']).len());
    if plain.is_empty() {
        plain.push('_');
    }
    if is_reserved(&plain) {
        let end = plain.find('.').unwrap_or(plain.len());
        plain.insert(end, '_');
    }
    plain.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_names_have_no_problem() {
        for name in [
            "a", ".hidden", "a b.txt", "CONSOLE", "COM10", "COM0", "nul-1", "a.con", "\u{e9}",
            "it's",
        ] {
            assert_eq!(problem(OsStr::new(name)), None, "{name}");
        }
    }

    #[test]
    fn every_problem_is_named_and_solved_by_the_replacement() {
        for (name, reason, wanted) in [
            ("12:30.txt", "it contains :", "12_30.txt"),
            ("what?", "it contains ?", "what_"),
            ("a*b|c<d>e\\f", "it contains *", "a_b_c_d_e_f"),
            ("the \"end\"", "it contains \"", "the 'end'"),
            ("two\nlines", "it has a control character", "two_lines"),
            ("ends.", "it ends with a dot", "ends"),
            ("ends. ", "it ends with a space", "ends"),
            ("...", "it ends with a dot", "_"),
            ("CON", "it is reserved for a device", "CON_"),
            ("aux.tar.gz", "it is reserved for a device", "aux_.tar.gz"),
            ("com1 .txt", "it is reserved for a device", "com1 _.txt"),
            ("Lpt9", "it is reserved for a device", "Lpt9_"),
            ("nul:", "it contains :", "nul_"),
        ] {
            let name = OsStr::new(name);
            assert_eq!(problem(name).as_deref(), Some(reason), "{name:?}");
            let new = replacement(name);
            assert_eq!(new, wanted);
            assert_eq!(problem(&new), None, "{new:?}");
        }
    }

    #[test]
    fn broken_letters_are_replaced() {
        let name = OsStr::from_bytes(b"bad \xff\xfe name.txt");
        assert!(problem(name).unwrap().contains("UTF-8"));
        assert_eq!(replacement(name), "bad __ name.txt");
    }
}
