use crate::{Error, Result};

pub(crate) type Values<'a> = dyn Fn(char) -> Option<Vec<Vec<u8>>> + 'a;

const SHELLS: &[&str] = &[
    "sh", "bash", "dash", "ash", "zsh", "ksh", "mksh", "su", "runuser", "fish", "$SHELL",
    "${SHELL}",
];

const EVALUATORS: &[&str] = &["eval", "watch"];

const PREFIXES: &[&str] = &[
    "if", "then", "elif", "else", "while", "until", "do", "{", "!", "time", "exec", "command",
    "builtin", "sudo", "doas", "pkexec", "env", "nohup", "setsid", "nice",
];

pub(crate) fn split(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match letter {
            ' ' | '\t' | '\n' | '\r' => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match letters.next()? {
                        '\'' => break,
                        other => word.push(other),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match letters.next()? {
                        '"' => break,
                        '\\' => match letters.next()? {
                            '\n' => {}
                            next @ ('"' | '\\' | '$' | '`') => word.push(next),
                            next => word.extend(['\\', next]),
                        },
                        other => word.push(other),
                    }
                }
            }
            '\\' => word
                .get_or_insert_default()
                .push(letters.next().unwrap_or('\\')),
            other => word.get_or_insert_default().push(other),
        }
    }
    words.extend(word);
    Some(words)
}

pub(crate) fn takes_script(words: &[String]) -> bool {
    let is_flag = |word: &&String| word.starts_with(['-', '+']);
    let options = words.iter().rev().take_while(is_flag).count();
    let start = words.len() - options;
    words[start..]
        .iter()
        .position(|word| is_command_flag(word))
        .is_some_and(|at| words[..start + at].iter().any(|word| shell(word).is_some()))
}

fn is_command_flag(word: &str) -> bool {
    word == "--command"
        || word
            .strip_prefix('-')
            .is_some_and(|flags| !flags.starts_with('-') && flags.contains('c'))
}

fn shell(word: &str) -> Option<&str> {
    let name = base(word.strip_prefix("--command=").unwrap_or(word));
    SHELLS.contains(&name).then_some(name)
}

fn is_fish(words: &[String]) -> bool {
    words.iter().rev().find_map(|word| shell(word)) == Some("fish")
}

fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

pub(crate) fn quote(value: &[u8]) -> String {
    format!("'{}'", inside(value, Quoting::Single))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quoting {
    None,
    Single,
    Double,
}

fn inside(value: &[u8], quoting: Quoting) -> String {
    let mut text = String::with_capacity(value.len());
    for chunk in value.utf8_chunks() {
        for letter in chunk.valid().chars() {
            match (quoting, letter) {
                (Quoting::Double, '"' | '\\' | '$' | '`') => text.extend(['\\', letter]),
                (Quoting::Double, _) => text.push(letter),
                (_, '\'') => text.push_str("'\\''"),
                (_, _) => text.push(letter),
            }
        }
        if chunk.invalid().is_empty() {
            continue;
        }
        let octal: String = chunk
            .invalid()
            .iter()
            .map(|byte| format!("\\{byte:03o}"))
            .collect();
        match quoting {
            Quoting::Double => text.push_str(&format!("$(printf '{octal}')")),
            _ => text.push_str(&format!("'\"$(printf '{octal}')\"'")),
        }
    }
    text
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Frame {
    Paren,
    Tick,
    Brace,
    Double,
    Single,
    Arithmetic(usize),
}

#[derive(Default)]
struct Command {
    words: Vec<String>,
    word: Option<String>,
    guarded: bool,
}

impl Command {
    fn end_word(&mut self) {
        self.guarded = false;
        let Some(word) = self.word.take() else {
            return;
        };
        let prefix = PREFIXES.contains(&word.as_str()) || word.contains('=');
        if !self.words.is_empty() || !prefix {
            self.words.push(word);
        }
    }

    fn end(&mut self) {
        self.end_word();
        self.words.clear();
    }

    fn evaluates(&self) -> bool {
        self.words
            .first()
            .is_some_and(|word| EVALUATORS.contains(&base(word)))
            || takes_script(&self.words)
    }
}

struct Expansion<'a> {
    template: Vec<char>,
    at: usize,
    out: String,
    values: &'a Values<'a>,
    stack: Vec<Frame>,
    commands: Vec<Command>,
    fresh: bool,
    after_dollar: bool,
    uncertain: bool,
    document: bool,
    has_case: bool,
}

pub(crate) fn expand(template: &str, values: &Values<'_>) -> Result<String> {
    let mut expansion = Expansion {
        template: template.chars().collect(),
        at: 0,
        out: String::with_capacity(template.len()),
        values,
        stack: Vec::new(),
        commands: vec![Command::default()],
        fresh: true,
        after_dollar: false,
        uncertain: false,
        document: false,
        has_case: template.contains("esac"),
    };
    expansion.run()?;
    Ok(expansion.out)
}

impl Expansion<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.template.get(self.at + ahead).copied()
    }

    fn copy(&mut self, count: usize) {
        for _ in 0..count {
            if let Some(letter) = self.peek(0) {
                self.out.push(letter);
                self.at += 1;
            }
        }
        self.fresh = false;
    }

    fn command(&mut self) -> &mut Command {
        if self.commands.is_empty() {
            self.commands.push(Command::default());
        }
        let last = self.commands.len() - 1;
        &mut self.commands[last]
    }

    fn note(&mut self, letter: char) {
        self.command().word.get_or_insert_default().push(letter);
    }

    fn open(&mut self, frame: Frame) {
        self.stack.push(frame);
        if matches!(frame, Frame::Paren | Frame::Tick) {
            self.commands.push(Command::default());
            self.fresh = true;
        }
    }

    fn close(&mut self) {
        let frame = self.stack.pop();
        if matches!(frame, Some(Frame::Paren | Frame::Tick)) {
            self.commands.pop();
            let within = !matches!(self.stack.last(), None | Some(Frame::Paren));
            if self.has_case && frame == Some(Frame::Paren) && within {
                self.uncertain = true;
            }
        }
        self.fresh = false;
    }

    fn run(&mut self) -> Result<()> {
        while let Some(letter) = self.peek(0) {
            let after_dollar = std::mem::take(&mut self.after_dollar);
            let evaluated = matches!(self.stack.last(), None | Some(Frame::Paren | Frame::Tick));
            let starts = evaluated
                && self.fresh
                && self.command().word.is_none()
                && !letter.is_whitespace()
                && !matches!(letter, ';' | '&' | '|' | '<' | '>' | '(' | ')' | '#');
            if starts && self.script()? {
                continue;
            }
            if letter == '%' && self.placeholder(after_dollar)? {
                continue;
            }
            match self.stack.last().copied() {
                None | Some(Frame::Paren | Frame::Tick) => self.plain(letter),
                Some(Frame::Single) => {
                    self.note(letter);
                    self.copy(1);
                    if letter == '\'' {
                        self.close();
                    }
                }
                Some(Frame::Double) => self.double(letter),
                Some(Frame::Brace) => self.brace(letter),
                Some(Frame::Arithmetic(depth)) => self.arithmetic(letter, depth),
            }
        }
        Ok(())
    }

    fn plain(&mut self, letter: char) {
        if letter.is_whitespace() || matches!(letter, ';' | '&' | '|' | '<' | '>') {
            return self.separator(letter);
        }
        if self.fresh && letter == '#' {
            let ticked = self.stack.contains(&Frame::Tick);
            while let Some(next) = self.peek(0) {
                if next == '\n' || (ticked && next == '`') {
                    break;
                }
                self.copy(1);
            }
            self.fresh = true;
            return;
        }
        match letter {
            '\'' | '"' => {
                let fresh = self.fresh;
                self.copy(1);
                self.fresh = fresh;
                self.command().word.get_or_insert_default();
                self.open(if letter == '"' {
                    Frame::Double
                } else {
                    Frame::Single
                });
            }
            '(' if self.peek(1) == Some('(') => {
                self.copy(2);
                self.open(Frame::Arithmetic(0));
            }
            '(' => {
                self.copy(1);
                self.command().end();
                self.open(Frame::Paren);
            }
            ')' => {
                self.copy(1);
                self.command().end();
                self.fresh = true;
                if self.stack.last() == Some(&Frame::Paren) {
                    self.close();
                }
            }
            '`' if self.stack.last() == Some(&Frame::Tick) => {
                self.copy(1);
                self.close();
            }
            _ => self.shared(letter),
        }
    }

    fn separator(&mut self, letter: char) {
        if letter == '<' && self.peek(1) == Some('<') {
            let string = self.peek(2) == Some('<');
            self.document |= !string;
            self.command().end_word();
            self.copy(if string { 3 } else { 2 });
        } else {
            self.copy(1);
            let redirects = letter == '&'
                && (self.out.ends_with(">&")
                    || self.out.ends_with("<&")
                    || self.peek(0) == Some('>'));
            match letter {
                '\n' | ';' | '&' | '|' if !redirects => self.command().end(),
                _ => self.command().end_word(),
            }
            if letter == '\n' && self.document {
                self.uncertain = true;
            }
        }
        self.fresh = true;
    }

    fn shared(&mut self, letter: char) {
        match (letter, self.peek(1)) {
            ('\\', Some('\n')) => {
                let fresh = self.fresh;
                self.copy(2);
                self.fresh = fresh;
            }
            ('\\', next) => {
                if self.stack.contains(&Frame::Tick) && matches!(next, Some('\\' | '`' | '$')) {
                    self.uncertain = true;
                }
                if let Some(next) = next {
                    self.note(next);
                }
                self.copy(2);
            }
            ('`', _) => {
                self.uncertain |= self.stack.contains(&Frame::Tick);
                self.copy(1);
                self.open(Frame::Tick);
            }
            ('$', Some('(')) if self.peek(2) == Some('(') => {
                self.copy(3);
                self.open(Frame::Arithmetic(0));
            }
            ('$', Some('(')) => {
                self.copy(2);
                self.open(Frame::Paren);
            }
            ('$', Some('{')) => {
                self.note('$');
                self.copy(2);
                self.open(Frame::Brace);
            }
            ('$', next) => {
                let quoted = self.stack.last() == Some(&Frame::Double);
                self.uncertain |= next == Some('[') || (next == Some('\'') && !quoted);
                self.note('$');
                self.copy(1);
                self.after_dollar = true;
            }
            _ => {
                self.note(letter);
                self.copy(1);
            }
        }
    }

    fn double(&mut self, letter: char) {
        if letter == '"' {
            self.copy(1);
            self.close();
        } else {
            self.shared(letter);
        }
    }

    fn brace(&mut self, letter: char) {
        match letter {
            '}' => {
                self.copy(1);
                self.close();
            }
            '"' => {
                self.copy(1);
                self.open(Frame::Double);
            }
            '\'' => {
                self.uncertain |= self.stack.contains(&Frame::Double);
                self.copy(1);
                self.open(Frame::Single);
            }
            _ => self.shared(letter),
        }
    }

    fn arithmetic(&mut self, letter: char, depth: usize) {
        let next = match letter {
            '(' => Some(depth + 1),
            ')' => depth.checked_sub(1),
            '\'' | '"' => {
                self.uncertain = true;
                return self.copy(1);
            }
            _ => return self.shared(letter),
        };
        self.copy(1);
        match next {
            Some(depth) => {
                self.stack.pop();
                self.stack.push(Frame::Arithmetic(depth));
            }
            None => {
                if self.peek(0) == Some(')') {
                    self.copy(1);
                } else {
                    self.uncertain = true;
                }
                self.close();
            }
        }
    }

    fn script(&mut self) -> Result<bool> {
        if !self.command().evaluates() {
            return Ok(false);
        }
        let static_word = (!self.stack.contains(&Frame::Tick))
            .then(|| static_word(&self.template[self.at..]))
            .flatten();
        let Some((script, length)) = static_word else {
            self.command().guarded = true;
            return Ok(false);
        };
        if !self.has_placeholder(&script) {
            return Ok(false);
        }
        if is_fish(&self.command().words) {
            self.command().guarded = true;
            return Ok(false);
        }
        let expanded = expand(&script, self.values)?;
        self.out.push_str(&quote(expanded.as_bytes()));
        self.at += length;
        self.fresh = false;
        self.command().word = Some(script);
        Ok(true)
    }

    fn has_placeholder(&self, text: &str) -> bool {
        let mut letters = text.chars();
        while let Some(letter) = letters.next() {
            if letter == '%'
                && let Some(code) = letters.next()
                && (code == '%' || (self.values)(code).is_some())
            {
                return true;
            }
        }
        false
    }

    fn placeholder(&mut self, after_dollar: bool) -> Result<bool> {
        let own = self
            .stack
            .iter()
            .rposition(|frame| matches!(frame, Frame::Paren | Frame::Tick))
            .map_or(0, |at| at + 1);
        let own = &self.stack[own..];
        if own.contains(&Frame::Brace) && !self.uncertain {
            return Ok(false);
        }
        let Some(code) = self.peek(1) else {
            return Ok(false);
        };
        if code == '%' {
            self.note('%');
            self.out.push('%');
            self.at += 2;
            self.fresh = false;
            return Ok(true);
        }
        let Some(list) = (self.values)(code) else {
            return Ok(false);
        };
        let guarded = self.commands.iter().any(|command| command.guarded);
        let fresh = self.fresh;
        let sums = self
            .stack
            .iter()
            .rev()
            .take_while(|frame| !matches!(frame, Frame::Paren | Frame::Tick))
            .any(|frame| matches!(frame, Frame::Arithmetic(_)));
        if after_dollar || self.uncertain || guarded || sums {
            return Err(Error::Invalid(format!(
                "The command uses %{code} in a place where file names are not safe"
            )));
        }
        let quoting = match self.stack.last() {
            Some(Frame::Double) => Quoting::Double,
            Some(Frame::Single) => Quoting::Single,
            _ => Quoting::None,
        };
        let mark = match quoting {
            Quoting::Double => Some('"'),
            Quoting::Single => Some('\''),
            Quoting::None => None,
        };
        let alone = mark.is_some()
            && self.at.checked_sub(1).and_then(|at| self.template.get(at)) == mark.as_ref()
            && self.peek(2) == mark;
        let parts: Vec<String> = list
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let starts = if index == 0 {
                    fresh
                } else {
                    alone || quoting == Quoting::None
                };
                let mut value = value.clone();
                if starts && value.starts_with(b"-") && !matches!(code, 'c' | 'i') {
                    value.splice(..0, *b"./");
                }
                match quoting {
                    Quoting::None => quote(&value),
                    _ => inside(&value, quoting),
                }
            })
            .collect();
        let gap = match mark.filter(|_| alone) {
            Some(mark) => format!("{mark} {mark}"),
            None => " ".to_string(),
        };
        let mut text = parts.join(&gap);
        if quoting == Quoting::Double && ends_with_variable(&self.out) {
            text.insert_str(0, "\"\"");
        }
        if self.stack.contains(&Frame::Tick) {
            text = text.replace('\\', "\\\\").replace('`', "\\`");
        }
        self.out.push_str(&text);
        self.note('_');
        self.at += 2;
        self.fresh = false;
        Ok(true)
    }
}

fn ends_with_variable(text: &str) -> bool {
    let name = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    let start = text.trim_end_matches(name);
    start.ends_with('$') && start.len() < text.len()
}

fn static_word(template: &[char]) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut at = 0;
    let mut quote = None;
    while let Some(&letter) = template.get(at) {
        match (quote, letter) {
            (Some(open), _) if open == letter => quote = None,
            (Some('\''), _) => text.push(letter),
            (_, '$' | '`') => return None,
            (_, '\\') => {
                at += 1;
                let next = *template.get(at)?;
                match (quote, next) {
                    (_, '\n') => {}
                    (None, _) | (_, '"' | '\\' | '$' | '`') => text.push(next),
                    _ => text.extend(['\\', next]),
                }
            }
            (None, '\'' | '"') => quote = Some(letter),
            (None, _)
                if letter.is_whitespace()
                    || matches!(letter, ';' | '&' | '|' | '<' | '>' | '(' | ')') =>
            {
                break;
            }
            _ => text.push(letter),
        }
        at += 1;
    }
    quote.is_none().then_some((text, at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::process::Command;
    use tempfile::tempdir;

    const NASTY: &[&[u8]] = &[
        b"plain",
        b"a b  c",
        b"it's",
        b"'",
        b"''",
        b"\"quoted\"",
        b"\"",
        b"$(touch pwned)",
        b"`touch pwned`",
        b"'$(touch pwned)'",
        b"\"$(touch pwned)\"",
        b"'; touch pwned; '",
        b"\"; touch pwned; \"",
        b"; touch pwned",
        b"& touch pwned &",
        b"| touch pwned",
        b"\ntouch pwned\n#",
        b") touch pwned (",
        b"}; touch pwned; {",
        b"new\nline",
        b"tab\there",
        b"back\\slash",
        b"end\\",
        b"end\\\\",
        b"\\'",
        b"\\\"",
        b"\\$(touch pwned)",
        b"\\`touch pwned\\`",
        b"$HOME ${HOME} $$",
        b"* ? [a]",
        b"~",
        b"# note",
        b"!x",
        b"%f %F %n %%",
        b"\xc3\xa9\xe2\x82\xac",
        b"bad\xff\xfebytes",
        b"\xff",
        b"\xff'$(touch pwned)\"\xfe",
        b"end$",
        b"a=b",
        b" lead and trail ",
    ];

    fn one(value: &[u8]) -> impl Fn(char) -> Option<Vec<Vec<u8>>> + '_ {
        move |code| match code {
            'f' => Some(vec![value.to_vec()]),
            'F' => Some(vec![value.to_vec(), b"second file".to_vec()]),
            _ => None,
        }
    }

    fn shell_words(line: &str, folder: &Path) -> Vec<Vec<u8>> {
        let output = Command::new("sh")
            .args(["-c", line])
            .current_dir(folder)
            .output()
            .unwrap();
        assert!(
            output.stderr.is_empty(),
            "{line}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut words: Vec<Vec<u8>> = output
            .stdout
            .split(|byte| *byte == 0)
            .map(<[u8]>::to_vec)
            .collect();
        words.pop();
        words
    }

    #[test]
    fn every_name_reaches_the_program_unchanged() {
        let folder = tempdir().unwrap();
        for template in [
            r"printf '%s\0' %f",
            r#"printf '%s\0' "%f""#,
            r"printf '%s\0' '%f'",
            r#"x=%f; printf '%s\0' "$x""#,
            r#"x="%f"; printf '%s\0' "$x""#,
            r#"printf '%s\0' "$(printf %s %f)""#,
            r#"printf '%s\0' "$(printf %s "%f")""#,
            r#"printf '%s\0' "$(printf %s '%f')""#,
            r"(cd . && printf '%s\0' %f)",
            r#"sh -c 'printf "%s\0" %f'"#,
            r#"sh -c "printf '%s\0' %f""#,
            r#"sh -c "printf '%s\0' \"%f\"""#,
            r#"sh -c 'printf "%s\0" "$1"' name %f"#,
            r"/bin/sh -ec 'sh -c '\''printf %s\\0 %f'\'",
            r#"env A=1 sh -c 'printf "%s\0" "%f"'"#,
            r"eval printf '%s\\0' %f",
            r#"eval "printf '%s\0' '%f'""#,
            r#"test -n "${x%f}"; printf '%s\0' %f"#,
            "sh -c \\\n 'printf %s\\\\0 %f'",
            r#"printf '%s\0' "`printf %s %f`""#,
            r#"x=`printf %s "%f"`; printf '%s\0' "$x""#,
        ] {
            for value in NASTY {
                let ticked = template.contains('`');
                if ticked && value.contains(&b'"') {
                    continue;
                }
                let line = expand(template, &one(value)).unwrap();
                assert_eq!(
                    shell_words(&line, folder.path()),
                    [value.to_vec()],
                    "{template} -> {line}"
                );
                assert!(!folder.path().join("pwned").exists(), "{line}");
            }
        }
    }

    #[test]
    fn lists_become_separate_words() {
        let folder = tempdir().unwrap();
        for template in [
            r"printf '%s\0' %F",
            r#"printf '%s\0' "%F""#,
            r"printf '%s\0' '%F'",
            r#"for f in %F; do printf '%s\0' "$f"; done"#,
            r#"sh -c 'for f in %F; do printf "%s\0" "$f"; done'"#,
            r#"sh -c 'printf "%s\0" "$@"' name %F"#,
        ] {
            for value in NASTY {
                let line = expand(template, &one(value)).unwrap();
                assert_eq!(
                    shell_words(&line, folder.path()),
                    [value.to_vec(), b"second file".to_vec()],
                    "{template} -> {line}"
                );
            }
        }
        let line = expand(r#"printf '%s\0' "all: %F.""#, &one(b"it's")).unwrap();
        assert_eq!(
            shell_words(&line, folder.path()),
            [b"all: it's second file.".to_vec()]
        );
        assert!(!folder.path().join("pwned").exists());
    }

    #[test]
    fn readable_output_for_simple_values() {
        let expanded = |template: &str| expand(template, &one(b"/a b")).unwrap();
        assert_eq!(expanded("ls %f"), "ls '/a b'");
        assert_eq!(expanded("ls \"%f\""), "ls \"/a b\"");
        assert_eq!(expanded("ls '%f'"), "ls '/a b'");
        assert_eq!(expanded("ls %F"), "ls '/a b' 'second file'");
        assert_eq!(expanded("cp %f %f.bak"), "cp '/a b' '/a b'.bak");
        assert_eq!(expand("ls %f", &one(b"it's")).unwrap(), r"ls 'it'\''s'");
    }

    #[test]
    fn leading_dashes_never_look_like_options() {
        let expanded = |template: &str, value: &[u8]| expand(template, &one(value)).unwrap();
        assert_eq!(expanded("rm %f", b"-rf"), "rm './-rf'");
        assert_eq!(expanded("rm \"%f\"", b"-rf"), "rm \"./-rf\"");
        assert_eq!(expanded("rm '%f'", b"-rf"), "rm './-rf'");
        assert_eq!(expanded("rm x/%f", b"-rf"), "rm x/'-rf'");
        assert_eq!(expanded("rm \"x/%f\"", b"-rf"), "rm \"x/-rf\"");
        assert_eq!(expanded("echo $(x)%f", b"-rf"), "echo $(x)'-rf'");
        assert_eq!(expanded("rm \\\n%f", b"-rf"), "rm \\\n'./-rf'");
        let list = |code| (code == 'F').then(|| vec![b"a".to_vec(), b"-b".to_vec()]);
        assert_eq!(expand("rm %F", &list).unwrap(), "rm 'a' './-b'");
        assert_eq!(expand("rm \"%F\"", &list).unwrap(), "rm \"a\" \"./-b\"");
        assert_eq!(expand("echo \"x %F\"", &list).unwrap(), "echo \"x a -b\"");
    }

    #[test]
    fn a_variable_before_a_placeholder_keeps_its_name() {
        let folder = tempdir().unwrap();
        let line = expand(r#"v=1; printf '%s\0' "$v%f" $v%f"#, &one(b"name")).unwrap();
        assert_eq!(
            shell_words(&line, folder.path()),
            [b"1name".to_vec(), b"1name".to_vec()]
        );
    }

    #[test]
    fn percent_signs_that_are_not_placeholders_stay() {
        for text in [
            "date +%Y-%s",
            "echo 100%",
            "mv x \"${f%.png}.jpg\"",
            "echo ${f%f} ${f%%f}",
            "echo \"${f%f}\"",
            "true # it's %f",
            "",
        ] {
            assert_eq!(expand(text, &one(b"value")).unwrap(), text);
        }
        assert_eq!(expand("echo %%f 5%%", &one(b"v")).unwrap(), "echo %f 5%");
        assert_eq!(
            expand("sh -c 'echo %%f 5%%'", &one(b"v")).unwrap(),
            "sh -c 'echo %f 5%'"
        );
        assert_eq!(
            expand("echo ${f%$(basename %f)}", &one(b"v")).unwrap(),
            "echo ${f%$(basename 'v')}"
        );
    }

    #[test]
    fn places_that_cannot_be_made_safe_are_refused() {
        for template in [
            "echo $%f",
            "echo \"$%f\"",
            "cat <<END\n%f\nEND",
            "echo $((%f + 1))",
            "echo $(( '%f' ))",
            "((x=%f))",
            "echo $[%f]",
            "echo $'it\\'s' %f",
            "eval \"$x %f\"",
            "eval $x%f",
            "sh -c \"echo $HOME; ls %f\"",
            "bash -lc \"ls `pwd` %f\"",
            "fish -c 'ls %f'",
            "echo \"$(case a in a) echo %f;; esac)%f\"",
            "echo \"${x:-'}\" %f",
            "echo `echo \\\\%f`",
            "echo `sh -c 'ls %f'`",
        ] {
            let error = expand(template, &one(b"$(touch pwned)")).unwrap_err();
            assert_eq!(
                error.to_string(),
                "The command uses %f in a place where file names are not safe",
                "{template}"
            );
        }
    }

    #[test]
    fn ordinary_shell_features_are_not_refused() {
        for template in [
            "cat <<< %f",
            "x=$((1 + 2)); echo %f",
            "x=$((1 + (2 * 3))); echo %f",
            "echo \"$x\" %f 2>&1 | tee -a log &",
            "a && b || { c %f; }",
            "echo $? $$ \"$HOME\" %f",
            "case %f in *.png) echo png;; esac",
            "echo \"$HOME/$(basename %f)\"",
            "sh -c \"echo $HOME\"; ls %f",
        ] {
            expand(template, &one(b"v")).unwrap();
        }
    }

    #[test]
    fn nested_shells_are_recognised() {
        let script = |line: &str| takes_script(&split(line).unwrap());
        for line in [
            "sh -c",
            "/usr/bin/bash -lc",
            "env A=1 zsh -i -c",
            "sudo -u me sh -c --",
            "su - me -c",
            "flatpak run --command=sh org.x -c",
            "$SHELL -c",
        ] {
            assert!(script(line), "{line}");
        }
        for line in ["", "sh", "sh -x", "tar -c", "sh -c script", "wc -c"] {
            assert!(!script(line), "{line}");
        }
    }

    #[test]
    fn splitting_follows_the_shell() {
        let words = |text: &str| split(text).unwrap();
        assert_eq!(words("a  b\tc\n"), ["a", "b", "c"]);
        assert_eq!(words(r#"a"b c"'d e'\ f"#), ["ab cd e f"]);
        assert_eq!(words(r#""\"\\\$\`\n""#), [r#""\$`\n"#]);
        assert_eq!(words(r"'\n'"), [r"\n"]);
        assert_eq!(words("'' \"\""), ["", ""]);
        assert_eq!(words(r"C:\\dir\\x.exe"), [r"C:\dir\x.exe"]);
        assert!(words("  ").is_empty());
        assert!(split("'open").is_none());
        assert!(split("\"open").is_none());
        assert!(split("\"open\\").is_none());
    }

    #[test]
    fn quoted_values_survive_a_round_trip() {
        let folder = tempdir().unwrap();
        for value in NASTY {
            let line = format!("printf '%s\\0' {}", quote(value));
            assert_eq!(shell_words(&line, folder.path()), [value.to_vec()]);
        }
        assert_eq!(quote(b""), "''");
        assert!(OsStr::from_bytes(b"\xff").to_str().is_none());
    }
}
