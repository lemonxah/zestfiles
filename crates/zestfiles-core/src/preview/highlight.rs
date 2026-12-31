use crate::Control;
use crate::thumbs::quietly;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

const TIME: Duration = Duration::from_millis(700);
const LONGEST_LINE: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
    Plain,
    Comment,
    Keyword,
    Text,
    Constant,
    Name,
    Type,
    Added,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Piece {
    pub token: Token,
    pub length: usize,
}

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

static KEY: LazyLock<Scope> = LazyLock::new(|| Scope::new("meta.mapping.key").unwrap_or_default());

static TOKENS: LazyLock<Vec<(Scope, Token)>> = LazyLock::new(|| {
    [
        ("comment", Token::Comment),
        ("string", Token::Text),
        ("constant", Token::Constant),
        ("keyword.operator", Token::Plain),
        ("keyword.name", Token::Name),
        ("keyword.other.unit", Token::Constant),
        ("keyword", Token::Keyword),
        ("storage.modifier.lifetime", Token::Type),
        ("storage", Token::Keyword),
        ("entity.name.function", Token::Name),
        ("entity.name.tag", Token::Name),
        ("entity.name.section", Token::Name),
        ("entity.name.table", Token::Name),
        ("entity.section", Token::Name),
        ("entity", Token::Type),
        ("support.function", Token::Name),
        ("support.type.property-name", Token::Name),
        ("support.constant", Token::Constant),
        ("support", Token::Type),
        ("variable.function", Token::Name),
        ("variable.annotation", Token::Constant),
        ("variable.language", Token::Constant),
        ("markup.inserted", Token::Added),
        ("markup.deleted", Token::Removed),
        ("markup.heading", Token::Name),
        ("markup.raw", Token::Text),
        ("markup.quote", Token::Comment),
        ("markup.underline.link", Token::Constant),
        ("meta.diff.header", Token::Keyword),
        ("meta.diff.range", Token::Comment),
    ]
    .into_iter()
    .filter_map(|(scope, token)| Some((Scope::new(scope).ok()?, token)))
    .collect()
});

fn token(stack: &ScopeStack) -> Token {
    let found = stack.as_slice().iter().rev().find_map(|scope| {
        TOKENS
            .iter()
            .find(|(prefix, _)| prefix.is_prefix_of(*scope))
            .map(|(_, token)| *token)
    });
    match found {
        Some(Token::Text)
            if stack
                .as_slice()
                .iter()
                .any(|scope| KEY.is_prefix_of(*scope)) =>
        {
            Token::Name
        }
        Some(token) => token,
        None => Token::Plain,
    }
}

#[derive(Default)]
struct Pieces(Vec<Piece>);

impl Pieces {
    fn push(&mut self, token: Token, length: usize) {
        match self.0.last_mut() {
            _ if length == 0 => {}
            Some(last) if last.token == token => last.length += length,
            _ => self.0.push(Piece { token, length }),
        }
    }
}

pub(super) struct Highlighter<'a> {
    control: &'a Control,
    until: Instant,
}

impl<'a> Highlighter<'a> {
    pub(super) fn new(control: &'a Control) -> Self {
        Self {
            control,
            until: Instant::now() + TIME,
        }
    }

    pub(super) fn file(&self, name: &str, text: &str) -> Vec<Piece> {
        let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
        let first = text.lines().next().unwrap_or_default();
        let syntax = quietly(|| {
            SYNTAXES
                .find_syntax_by_extension(name)
                .or_else(|| SYNTAXES.find_syntax_by_extension(ending))
                .or_else(|| SYNTAXES.find_syntax_by_extension(&ending.to_lowercase()))
                .or_else(|| {
                    (first.len() <= LONGEST_LINE)
                        .then(|| SYNTAXES.find_syntax_by_first_line(first))
                        .flatten()
                })
        });
        self.pieces(syntax, text)
    }

    pub(super) fn code(&self, language: &str, text: &str) -> Vec<Piece> {
        let name = language
            .split(|letter: char| letter.is_whitespace() || matches!(letter, ',' | '{' | ':'))
            .next()
            .unwrap_or_default();
        self.pieces(SYNTAXES.find_syntax_by_token(name), text)
    }

    fn pieces(&self, syntax: Option<&SyntaxReference>, text: &str) -> Vec<Piece> {
        let plain = SYNTAXES.find_syntax_plain_text();
        let Some(syntax) = syntax.filter(|syntax| syntax.name != plain.name) else {
            return Vec::new();
        };
        let mut pieces = Pieces::default();
        let mut done = 0;
        let _ = quietly(|| {
            let mut state = ParseState::new(syntax);
            let mut stack = ScopeStack::new();
            for line in text.split_inclusive('\n') {
                let late = Instant::now() >= self.until || self.control.is_cancelled();
                if late || line.len() > LONGEST_LINE {
                    return None;
                }
                let mut parts = Vec::new();
                let mut at = 0;
                for (offset, change) in state.parse_line(line, &SYNTAXES).ok()? {
                    if offset > at {
                        parts.push((token(&stack), offset - at));
                        at = offset;
                    }
                    stack.apply(&change).ok()?;
                }
                parts.push((token(&stack), line.len() - at));
                for (token, length) in parts {
                    pieces.push(token, length);
                }
                done += line.len();
            }
            Some(())
        });
        pieces.push(Token::Plain, text.len() - done);
        if pieces.0.iter().all(|piece| piece.token == Token::Plain) {
            return Vec::new();
        }
        pieces.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked<'a>(name: &str, text: &'a str) -> Vec<(Token, &'a str)> {
        let control = Control::new();
        let mut rest = text;
        let pieces = Highlighter::new(&control).file(name, text);
        let marked = pieces
            .iter()
            .map(|piece| {
                let (part, after) = rest.split_at(piece.length);
                rest = after;
                (piece.token, part.trim())
            })
            .filter(|(token, _)| *token != Token::Plain)
            .collect();
        assert!(rest.is_empty() || pieces.is_empty());
        marked
    }

    #[test]
    fn code_is_split_into_tokens() {
        assert_eq!(
            marked("main.rs", "// größe\npub fn run() -> u8 { \"a\"; 1 }\n"),
            [
                (Token::Comment, "// größe"),
                (Token::Keyword, "pub"),
                (Token::Keyword, "fn"),
                (Token::Name, "run"),
                (Token::Keyword, "u8"),
                (Token::Text, "\"a\""),
                (Token::Constant, "1"),
            ]
        );
        assert_eq!(
            marked("a.json", r#"{"key": "value", "n": [true]}"#),
            [
                (Token::Name, "\"key\""),
                (Token::Text, "\"value\""),
                (Token::Name, "\"n\""),
                (Token::Constant, "true"),
            ]
        );
        assert_eq!(
            marked("Cargo.toml", "[a]\nkey = 1\n"),
            [
                (Token::Name, "a"),
                (Token::Name, "key"),
                (Token::Constant, "1"),
            ]
        );
        assert_eq!(
            marked("a.diff", "-old\n+new\n"),
            [(Token::Removed, "-old"), (Token::Added, "+new")]
        );
    }

    #[test]
    fn the_type_comes_from_the_name_or_the_first_line() {
        for name in ["script", "x.unknown"] {
            assert_eq!(
                marked(name, "#!/bin/sh\nexit\n")[0],
                (Token::Comment, "#!/bin/sh")
            );
        }
        assert!(!marked("Dockerfile", "FROM scratch\n").is_empty());
        assert!(!marked("A.PY", "import os\n").is_empty());
        for (name, text) in [("a.txt", "if x"), ("none", "if x"), ("a.rs", ""), ("", "a")] {
            assert!(marked(name, text).is_empty());
        }
    }

    #[test]
    fn the_rest_stays_plain_when_it_takes_too_long() {
        let control = Control::new();
        let text = format!("let a;\n{}\nlet b;\n", "x".repeat(LONGEST_LINE));
        let pieces = Highlighter::new(&control).file("a.rs", &text);
        assert_eq!(pieces[0].token, Token::Keyword);
        assert_eq!(pieces.last().unwrap().token, Token::Plain);
        let length: usize = pieces.iter().map(|piece| piece.length).sum();
        assert_eq!(length, text.len());
        let late = Highlighter {
            control: &control,
            until: Instant::now(),
        };
        assert!(late.file("a.rs", &text).is_empty());
        control.cancel();
        let stopped = Highlighter::new(&control);
        assert!(stopped.code("rust", "let a;").is_empty());
    }
}
