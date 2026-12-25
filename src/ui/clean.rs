use std::borrow::Cow;

pub fn turns(letter: char) -> bool {
    matches!(letter, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub fn visible(letter: char) -> char {
    match letter {
        '\u{2028}' | '\u{2029}' => ' ',
        letter if letter.is_control() => ' ',
        letter if turns(letter) => char::REPLACEMENT_CHARACTER,
        letter => letter,
    }
}

pub fn clean(text: Cow<'_, str>) -> Cow<'_, str> {
    if text.chars().any(|letter| visible(letter) != letter) {
        text.chars().map(visible).collect::<String>().into()
    } else {
        text
    }
}
