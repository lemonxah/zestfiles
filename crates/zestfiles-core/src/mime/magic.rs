#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    offset: usize,
    range: usize,
    value: Vec<u8>,
    mask: Option<Vec<u8>>,
    children: Vec<Rule>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Section {
    pub(crate) priority: u32,
    pub(crate) mime: String,
    pub(crate) replaces: bool,
    rules: Vec<Rule>,
}

const HEADER: &[u8] = b"MIME-Magic\0\n";
const REPLACE: &[u8] = b"__NOMAGIC__";

impl Section {
    pub(crate) fn matches(&self, data: &[u8]) -> bool {
        self.rules.iter().any(|rule| rule.matches(data))
    }

    pub(crate) fn has_rules(&self) -> bool {
        !self.rules.is_empty()
    }

    pub(crate) fn extent(&self) -> usize {
        self.rules.iter().map(Rule::extent).max().unwrap_or(0)
    }
}

impl Rule {
    fn matches(&self, data: &[u8]) -> bool {
        self.found(data)
            && (self.children.is_empty() || self.children.iter().any(|rule| rule.matches(data)))
    }

    fn found(&self, data: &[u8]) -> bool {
        let end = self.offset.saturating_add(self.range);
        (self.offset..end)
            .map_while(|start| data.get(start..start.checked_add(self.value.len())?))
            .any(|window| match &self.mask {
                None => window == self.value,
                Some(mask) => window
                    .iter()
                    .zip(&self.value)
                    .zip(mask)
                    .all(|((found, value), mask)| found & mask == value & mask),
            })
    }

    fn extent(&self) -> usize {
        let own = self
            .offset
            .saturating_add(self.range)
            .saturating_add(self.value.len());
        self.children.iter().map(Rule::extent).fold(own, usize::max)
    }
}

pub(crate) fn parse(data: &[u8]) -> Vec<Section> {
    let mut sections = Vec::new();
    let Some(mut rest) = data.strip_prefix(HEADER) else {
        return sections;
    };
    let mut flat: Vec<(usize, Rule)> = Vec::new();
    let mut open = false;
    while !rest.is_empty() {
        if rest[0] == b'[' {
            finish(sections.last_mut().filter(|_| open), &mut flat);
            let (line, next) = split_line(rest);
            let section = header(line);
            open = section.is_some();
            sections.extend(section);
            rest = next;
            continue;
        }
        match rule(rest) {
            Some(Line::Rule(indent, rule, next)) => {
                flat.push((indent, rule));
                rest = next;
            }
            Some(Line::Replace(next)) => {
                if let Some(section) = sections.last_mut().filter(|_| open) {
                    section.replaces = true;
                }
                rest = next;
            }
            None => rest = split_line(rest).1,
        }
    }
    finish(sections.last_mut().filter(|_| open), &mut flat);
    sections
}

enum Line<'a> {
    Rule(usize, Rule, &'a [u8]),
    Replace(&'a [u8]),
}

fn finish(section: Option<&mut Section>, flat: &mut Vec<(usize, Rule)>) {
    let mut rules = std::mem::take(flat).into_iter().peekable();
    if let Some(section) = section {
        section.rules = nest(&mut rules, 0);
    }
}

fn nest(
    rules: &mut std::iter::Peekable<std::vec::IntoIter<(usize, Rule)>>,
    level: usize,
) -> Vec<Rule> {
    let mut nested = Vec::new();
    while let Some((_, mut rule)) = rules.next_if(|(indent, _)| *indent >= level) {
        rule.children = nest(rules, level + 1);
        nested.push(rule);
    }
    nested
}

fn split_line(data: &[u8]) -> (&[u8], &[u8]) {
    match data.iter().position(|byte| *byte == b'\n') {
        Some(end) => (&data[..end], &data[end + 1..]),
        None => (data, &[]),
    }
}

fn header(line: &[u8]) -> Option<Section> {
    let text = std::str::from_utf8(line).ok()?;
    let (priority, mime) = text.strip_prefix('[')?.strip_suffix(']')?.split_once(':')?;
    Some(Section {
        priority: priority.parse().ok()?,
        mime: mime.to_string(),
        replaces: false,
        rules: Vec::new(),
    })
}

fn number(data: &[u8]) -> (Option<usize>, &[u8]) {
    let digits = data.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let (text, rest) = data.split_at(digits);
    let value = std::str::from_utf8(text)
        .ok()
        .and_then(|text| text.parse().ok());
    (value, rest)
}

fn rule(data: &[u8]) -> Option<Line<'_>> {
    let (indent, rest) = number(data);
    let (offset, rest) = number(rest.strip_prefix(b">")?);
    let rest = rest.strip_prefix(b"=")?;
    if let Some(after) = rest.strip_prefix(REPLACE) {
        return Some(Line::Replace(split_line(after).1));
    }
    let (length, rest) = rest.split_at_checked(2)?;
    let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
    let (value, mut rest) = rest.split_at_checked(length)?;
    let mut value = value.to_vec();
    let mut mask = None;
    let mut word = 1;
    let mut range = 1;
    if let Some(after) = rest.strip_prefix(b"&") {
        let (bytes, after) = after.split_at_checked(length)?;
        mask = Some(bytes.to_vec());
        rest = after;
    }
    if let Some(after) = rest.strip_prefix(b"~") {
        let (size, after) = number(after);
        word = size?;
        rest = after;
    }
    if let Some(after) = rest.strip_prefix(b"+") {
        let (size, after) = number(after);
        range = size?;
        rest = after;
    }
    let rest = rest.strip_prefix(b"\n")?;
    if value.is_empty() {
        return None;
    }
    if cfg!(target_endian = "little") && word > 1 {
        value.chunks_exact_mut(word).for_each(<[u8]>::reverse);
        if let Some(mask) = mask.as_mut() {
            mask.chunks_exact_mut(word).for_each(<[u8]>::reverse);
        }
    }
    Some(Line::Rule(
        indent.unwrap_or(0),
        Rule {
            offset: offset?,
            range: range.max(1),
            value,
            mask,
            children: Vec::new(),
        },
        rest,
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn line(indent: &str, offset: usize, value: &[u8], tail: &[u8]) -> Vec<u8> {
        let mut bytes = format!("{indent}>{offset}=").into_bytes();
        bytes.extend((value.len() as u16).to_be_bytes());
        bytes.extend(value);
        bytes.extend(tail);
        bytes.push(b'\n');
        bytes
    }

    pub(crate) fn file(sections: &[(&str, Vec<Vec<u8>>)]) -> Vec<u8> {
        let mut bytes = HEADER.to_vec();
        for (header, lines) in sections {
            bytes.extend(format!("[{header}]\n").bytes());
            bytes.extend(lines.concat());
        }
        bytes
    }

    #[test]
    fn plain_value_at_an_offset() {
        let sections = parse(&file(&[("50:a/b", vec![line("", 2, b"xy", b"")])]));
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].mime, "a/b");
        assert_eq!(sections[0].priority, 50);
        assert!(sections[0].matches(b"..xy"));
        assert!(!sections[0].matches(b"xy.."));
        assert!(!sections[0].matches(b"..x"));
        assert!(!sections[0].matches(b""));
    }

    #[test]
    fn range_searches_further_offsets() {
        let sections = parse(&file(&[("50:a/b", vec![line("", 0, b"xy", b"+3")])]));
        assert!(sections[0].matches(b"..xy"));
        assert!(!sections[0].matches(b"...xy"));
        assert_eq!(sections[0].extent(), 5);
    }

    #[test]
    fn mask_ignores_unset_bits() {
        let sections = parse(&file(&[(
            "50:a/b",
            vec![line("", 0, &[0xf0, 0x01], &[b'&', 0xf0, 0x0f])],
        )]));
        assert!(sections[0].matches(&[0xf7, 0xa1]));
        assert!(!sections[0].matches(&[0xe7, 0xa1]));
    }

    #[test]
    fn nested_rules_need_a_matching_child() {
        let sections = parse(&file(&[(
            "50:a/b",
            vec![
                line("", 0, b"AB", b""),
                line("1", 4, b"CD", b""),
                line("1", 4, b"EF", b""),
                line("2", 6, b"!", b""),
                line("", 0, b"ZZ", b""),
            ],
        )]));
        assert!(sections[0].matches(b"AB..CD"));
        assert!(!sections[0].matches(b"AB..EF"));
        assert!(sections[0].matches(b"AB..EF!"));
        assert!(!sections[0].matches(b"AB..XX"));
        assert!(sections[0].matches(b"ZZ"));
    }

    #[test]
    fn values_may_hold_newlines_and_brackets() {
        let sections = parse(&file(&[
            ("50:a/b", vec![line("", 0, b"x\n[y]\n", b"")]),
            ("40:c/d", vec![line("", 0, b"q", b"")]),
        ]));
        assert_eq!(sections.len(), 2);
        assert!(sections[0].matches(b"x\n[y]\n"));
        assert!(sections[1].matches(b"q"));
    }

    #[test]
    fn words_follow_the_byte_order_of_the_host() {
        let sections = parse(&file(&[(
            "50:a/b",
            vec![line("", 0, &0x1234u16.to_be_bytes(), b"~2")],
        )]));
        assert!(sections[0].matches(&0x1234u16.to_ne_bytes()));
    }

    #[test]
    fn replacing_sections_are_flagged() {
        let mut bytes = file(&[("0:a/b", vec![])]);
        bytes.extend(b">0=__NOMAGIC__\n");
        bytes.extend(line("", 0, b"new", b""));
        let sections = parse(&bytes);
        assert!(sections[0].replaces);
        assert!(sections[0].matches(b"new"));
    }

    #[test]
    fn broken_files_do_not_panic() {
        assert!(parse(b"").is_empty());
        assert!(parse(b"something else").is_empty());
        let good = file(&[
            ("50:a/b", vec![line("1", 2, b"xy", b"&zz~2+5")]),
            ("40:c/d", vec![line("", 0, b"q", b"")]),
        ]);
        for end in 0..good.len() {
            parse(&good[..end]);
        }
        let mut bytes = file(&[("50:a/b", vec![])]);
        bytes.extend(b"nonsense\n>x=\n");
        bytes.extend(line("", 0, b"ok", b""));
        bytes.extend(b"[bad header]\n");
        bytes.extend(line("", 0, b"lost", b""));
        let sections = parse(&bytes);
        assert_eq!(sections.len(), 1);
        assert!(sections[0].matches(b"ok"));
        assert!(!sections[0].matches(b"lost"));
    }

    #[test]
    fn sections_without_rules_never_match() {
        let sections = parse(&file(&[("50:text/plain", vec![])]));
        assert!(!sections[0].has_rules());
        assert!(!sections[0].matches(b"text"));
        assert_eq!(sections[0].extent(), 0);
    }
}
