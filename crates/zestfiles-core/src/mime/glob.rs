#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Any,
    One,
    Char(char),
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pattern(Vec<Token>);

impl Pattern {
    pub(crate) fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let mut tokens = Vec::with_capacity(chars.len());
        let mut at = 0;
        while let Some(&current) = chars.get(at) {
            at += 1;
            match current {
                '*' => {
                    if tokens.last() != Some(&Token::Any) {
                        tokens.push(Token::Any);
                    }
                }
                '?' => tokens.push(Token::One),
                '[' => match class(&chars, at) {
                    Some((token, next)) => {
                        tokens.push(token);
                        at = next;
                    }
                    None => tokens.push(Token::Char('[')),
                },
                '\\' => match chars.get(at) {
                    Some(&next) => {
                        tokens.push(Token::Char(next));
                        at += 1;
                    }
                    None => tokens.push(Token::Char('\\')),
                },
                other => tokens.push(Token::Char(other)),
            }
        }
        Self(tokens)
    }

    pub(crate) fn matches(&self, text: &str) -> bool {
        if let Some(Token::Char(first)) = self.0.first()
            && !text.starts_with(*first)
        {
            return false;
        }
        if let Some(Token::Char(last)) = self.0.last()
            && !text.ends_with(*last)
        {
            return false;
        }
        let mut token = 0;
        let mut rest = text.chars();
        let mut retry: Option<(usize, std::str::Chars<'_>)> = None;
        loop {
            if self.0.get(token) == Some(&Token::Any) {
                token += 1;
                retry = Some((token, rest.clone()));
                continue;
            }
            let mut ahead = rest.clone();
            match (self.0.get(token), ahead.next()) {
                (None, None) => return true,
                (Some(expected), Some(found)) if expected.accepts(found) => {
                    token += 1;
                    rest = ahead;
                    continue;
                }
                _ => {}
            }
            let Some((resume, from)) = retry.as_mut() else {
                return false;
            };
            if from.next().is_none() {
                return false;
            }
            token = *resume;
            rest = from.clone();
        }
    }
}

impl Token {
    fn accepts(&self, found: char) -> bool {
        match self {
            Token::Any => false,
            Token::One => true,
            Token::Char(expected) => *expected == found,
            Token::Class { negated, ranges } => {
                ranges
                    .iter()
                    .any(|(low, high)| (*low..=*high).contains(&found))
                    != *negated
            }
        }
    }
}

fn class(chars: &[char], start: usize) -> Option<(Token, usize)> {
    let mut at = start;
    let negated = matches!(chars.get(at), Some('!' | '^'));
    if negated {
        at += 1;
    }
    let mut ranges = Vec::new();
    loop {
        let low = *chars.get(at)?;
        at += 1;
        if low == ']' && !ranges.is_empty() {
            return Some((Token::Class { negated, ranges }, at));
        }
        match (chars.get(at), chars.get(at + 1)) {
            (Some('-'), Some(&high)) if high != ']' => {
                ranges.push((low, high));
                at += 2;
            }
            _ => ranges.push((low, low)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, text: &str) -> bool {
        Pattern::new(pattern).matches(text)
    }

    #[test]
    fn literals_and_wildcards() {
        assert!(matches("readme", "readme"));
        assert!(!matches("readme", "readme2"));
        assert!(!matches("readme", "read"));
        assert!(matches("*", ""));
        assert!(matches("*", "anything\nat all"));
        assert!(matches("*.txt", ".txt"));
        assert!(matches("a*b*c", "aXXbYYbZZc"));
        assert!(!matches("a*b*c", "aXXbYYbZZ"));
        assert!(matches("a**c", "abc"));
        assert!(matches("", ""));
        assert!(!matches("", "a"));
    }

    #[test]
    fn question_mark_takes_one_character() {
        assert!(matches("?.c", "\u{e9}.c"));
        assert!(!matches("?.c", "ab.c"));
        assert!(!matches("a?", "a"));
    }

    #[test]
    fn classes() {
        assert!(matches("*.[1-9]", "ls.1"));
        assert!(!matches("*.[1-9]", "ls.0"));
        assert!(matches("*.anim[1-9j]", "a.animj"));
        assert!(matches("[!a]", "b"));
        assert!(!matches("[!a]", "a"));
        assert!(matches("[]]", "]"));
        assert!(matches("[a-]", "-"));
        assert!(matches("a[", "a["));
        assert!(matches("a[b", "a[b"));
    }

    #[test]
    fn backslash_makes_a_character_plain() {
        assert!(matches("\\*", "*"));
        assert!(!matches("\\*", "a"));
        assert!(matches("a\\", "a\\"));
    }
}
