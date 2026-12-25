use super::shell::{base, is_command_flag, takes_script};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    Plain,
    Script,
    Phrase,
    Code,
}

struct Language {
    code: &'static str,
    values: &'static str,
    files: &'static str,
    long: &'static [&'static str],
    first: bool,
}

enum Flag {
    Operand,
    Code,
    Glued,
    Value(char),
    Other,
}

const WRAPPERS: &[&str] = &[
    "xargs",
    "timeout",
    "ionice",
    "stdbuf",
    "chrt",
    "systemd-run",
    "systemd-inhibit",
];

fn language(program: &str) -> Option<Language> {
    let plain = |code, values, long| Language {
        code,
        values,
        files: "",
        long,
        first: false,
    };
    let name = program.trim_end_matches(|letter: char| letter.is_ascii_digit() || letter == '.');
    Some(match name {
        "python" | "pypy" => Language {
            files: "m",
            ..plain("c", "mWX", &[])
        },
        "perl" => plain("eE", "ImMxFCD", &[]),
        "ruby" => plain("e", "ICErFTW", &[]),
        "lua" | "luajit" | "texlua" => plain("e", "l", &[]),
        "node" | "nodejs" | "bun" => plain("ep", "r", &["--eval", "--print"]),
        "php" => plain("rBRE", "cdfFtz", &["--run"]),
        "sed" | "gsed" => Language {
            files: "f",
            first: true,
            ..plain("e", "lf", &["--expression"])
        },
        "awk" | "gawk" | "mawk" | "nawk" => Language {
            files: "fE",
            first: true,
            ..plain("e", "FvfiolE", &["--source"])
        },
        _ => return None,
    })
}

impl Language {
    fn flag(&self, word: &str) -> Flag {
        let Some(letters) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
            return Flag::Operand;
        };
        if letters.starts_with('-') {
            return match self.long.iter().find_map(|flag| word.strip_prefix(flag)) {
                Some("") => Flag::Code,
                Some(rest) if rest.starts_with('=') => Flag::Glued,
                _ if word == "--file" => Flag::Value('f'),
                _ => Flag::Other,
            };
        }
        let special = |letter: char| self.code.contains(letter) || self.values.contains(letter);
        let rest = letters
            .trim_start_matches(|letter: char| letter.is_ascii_alphanumeric() && !special(letter));
        match rest.chars().next() {
            Some(first) if self.values.contains(first) && rest.len() == 1 => Flag::Value(first),
            Some(first) if !self.code.contains(first) => Flag::Other,
            Some(_) if rest.chars().all(|letter| self.code.contains(letter)) => Flag::Code,
            Some(_) => Flag::Glued,
            None => Flag::Other,
        }
    }

    fn reads(&self, before: &[String], word: &str) -> bool {
        let mut given = before.iter().any(|word| word.starts_with("--file="));
        let mut before = before.iter();
        while let Some(word) = before.next() {
            match self.flag(word) {
                Flag::Code if before.next().is_none() => return true,
                Flag::Value(letter) => {
                    if before.next().is_none() {
                        return false;
                    }
                    given |= self.files.contains(letter);
                }
                Flag::Code | Flag::Glued => given = true,
                Flag::Operand if self.first && !given => given = true,
                Flag::Operand => return false,
                Flag::Other => {}
            }
            if given && !self.first && !self.files.is_empty() {
                return false;
            }
        }
        match self.flag(word) {
            Flag::Glued => true,
            Flag::Operand => self.first && !given,
            _ => false,
        }
    }
}

fn after<'a>(words: &'a [String], values: &str, operands: &[&str]) -> Option<&'a [String]> {
    let mut wanted = operands.iter();
    let mut next = wanted.next()?;
    let mut index = 0;
    while let Some(word) = words.get(index) {
        index += 1;
        match word.strip_prefix('-') {
            Some(letter) if letter.len() == 1 && values.contains(letter) => index += 1,
            Some(_) => {}
            None if !next.is_empty() && word != next => return None,
            None => match wanted.next() {
                Some(other) => next = other,
                None => return Some(&words[index..]),
            },
        }
    }
    None
}

fn evaluated(rest: &[String], word: &str) -> Role {
    match role(rest, word) {
        Role::Plain => Role::Script,
        _ => Role::Code,
    }
}

fn known(words: &[String], word: &str) -> Option<Role> {
    let (program, before) = words.split_first()?;
    let program = base(program);
    let last = before.last().map_or("", String::as_str);
    if let Some(language) = language(program) {
        return Some(if language.reads(before, word) {
            Role::Code
        } else {
            Role::Plain
        });
    }
    let when = |wanted: bool, role| if wanted { role } else { Role::Plain };
    Some(match program {
        "let" => Role::Code,
        "trap" => when(before.iter().all(|word| word == "--"), Role::Script),
        "script" | "flock" => {
            let single = after(before, "", &["", ""]).is_none();
            when(single && is_command_flag(last), Role::Script)
        }
        "ssh" => after(before, "BbcDEeFIiJLlmOoPpQRSWw", &[""])
            .map_or(Role::Plain, |rest| evaluated(rest, word)),
        "hyprctl" => after(before, "i", &["dispatch", "exec"])
            .map_or(Role::Phrase, |rest| evaluated(rest, word)),
        "swaymsg" | "i3-msg" => {
            after(before, "st", &["exec"]).map_or(Role::Phrase, |rest| evaluated(rest, word))
        }
        "xterm" | "uxterm" | "urxvt" | "rxvt" | "gnome-terminal" | "xfce4-terminal"
        | "mate-terminal" | "lxterminal" | "terminator" => {
            when(matches!(last, "-e" | "-x" | "--command"), Role::Phrase)
        }
        "tmux" => when(!last.starts_with('-') || last == "--", Role::Phrase),
        _ => return None,
    })
}

pub(super) fn role(words: &[String], word: &str) -> Role {
    let first = words.first().map_or("", |word| base(word));
    let direct = words.iter().any(|word| word == "-x" || word == "--exec");
    if first == "eval" || (first == "watch" && !direct) {
        return evaluated(&words[1..], word);
    }
    let mut wrapped = false;
    for (index, program) in words.iter().enumerate() {
        if let Some(role) = known(&words[index..], word) {
            return role;
        }
        let option = program.starts_with('-');
        let number = program.starts_with(|letter: char| letter.is_ascii_digit());
        let value = index > 0 && words[index - 1].starts_with('-');
        wrapped |= WRAPPERS.contains(&base(program)) || (index == 0 && option);
        if !wrapped || !(option || number || value || WRAPPERS.contains(&base(program))) {
            break;
        }
    }
    if takes_script(words) {
        Role::Script
    } else {
        Role::Plain
    }
}
