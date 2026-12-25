use crate::state::{Offer, URI_LIST};

const MOZ_URL: &str = "text/x-moz-url";
const NETSCAPE_URL: &str = "_NETSCAPE_URL";
const NAMED_FILE: &str = "application/octet-stream";
const PROMISED_ADDRESS: &str = "application/x-moz-file-promise-url";
const PROMISED_NAME: &str = "application/x-moz-file-promise-dest-filename";
const PICTURES: [&str; 8] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/avif",
    "image/svg+xml",
    "image/tiff",
    "image/bmp",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkFormat {
    Wide,
    Lines,
    List,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Files,
    Address,
    Name,
    Picture { mime: String, name: Option<String> },
    Link(LinkFormat),
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub mime: String,
    pub content: Content,
}

impl Choice {
    pub fn is_detail(&self) -> bool {
        matches!(self.content, Content::Address | Content::Name)
    }
}

pub fn choices(offer: &Offer) -> Vec<Choice> {
    let choice = |mime: String, content| Choice { mime, content };
    let mut found = Vec::new();
    let list = offer.find(URI_LIST);
    if let Some(mime) = &list {
        found.push(choice(mime.clone(), Content::Files));
    }
    if let Some((mime, name)) = offer
        .mimes
        .iter()
        .find_map(|mime| Some((mime.clone(), file_name(mime)?)))
    {
        let content = Content::Picture {
            mime: NAMED_FILE.into(),
            name: Some(name),
        };
        found.push(choice(mime, content));
    }
    if let Some((mime, known)) = PICTURES
        .iter()
        .find_map(|known| Some((offer.find(known)?, *known)))
    {
        for (name, detail) in [
            (PROMISED_ADDRESS, Content::Address),
            (PROMISED_NAME, Content::Name),
        ] {
            if let Some(mime) = offer.find(name) {
                found.push(choice(mime, detail));
            }
        }
        let content = Content::Picture {
            mime: known.into(),
            name: None,
        };
        found.push(choice(mime, content));
    }
    for (name, format) in [
        (MOZ_URL, LinkFormat::Wide),
        (NETSCAPE_URL, LinkFormat::Lines),
        (URI_LIST, LinkFormat::List),
    ] {
        if let Some(mime) = offer.find(name) {
            found.push(choice(mime, Content::Link(format)));
        }
    }
    if let Some(mime) = offer.find_text() {
        found.push(choice(mime, Content::Text));
    }
    found
}

fn file_name(mime: &str) -> Option<String> {
    let (kind, rest) = mime.split_once(';')?;
    if !kind.trim().eq_ignore_ascii_case(NAMED_FILE) {
        return None;
    }
    let (key, value) = rest.trim().split_once('=')?;
    if !key.trim().eq_ignore_ascii_case("name") {
        return None;
    }
    let value = value.trim();
    let name = match value.strip_prefix('"') {
        Some(rest) => {
            let mut name = String::new();
            let mut letters = rest.chars();
            while let Some(letter) = letters.next() {
                match letter {
                    '"' => break,
                    '\\' => name.extend(letters.next()),
                    other => name.push(other),
                }
            }
            name
        }
        None => value.to_string(),
    };
    (!name.is_empty()).then_some(name)
}

pub fn link(format: LinkFormat, data: &[u8]) -> Option<(String, Option<String>)> {
    let text = match format {
        LinkFormat::Wide => wide(data),
        LinkFormat::Lines | LinkFormat::List => String::from_utf8_lossy(data).into_owned(),
    };
    let mut lines = text
        .trim_end_matches('\0')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    if format == LinkFormat::List {
        let url = lines.find(|line| is_web(line))?;
        return Some((url.to_string(), None));
    }
    let url = lines.next().filter(|line| is_web(line))?.to_string();
    let title = lines
        .next()
        .map(str::to_string)
        .filter(|title| *title != url);
    Some((url, title))
}

pub fn detail(data: &[u8]) -> Option<String> {
    let text = wide(data);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

pub fn promised_address(data: &[u8]) -> Option<String> {
    detail(data).filter(|address| is_web(address))
}

fn is_little(data: &[u8]) -> bool {
    let inner = data.split_last().map_or(data, |(_, inner)| inner);
    data.len().is_multiple_of(2) && inner.iter().skip(1).step_by(2).any(|byte| *byte == 0)
}

fn wide(data: &[u8]) -> String {
    let units = |read: fn([u8; 2]) -> u16, data: &[u8]| {
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| read(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match data {
        [0xff, 0xfe, rest @ ..] => units(u16::from_le_bytes, rest),
        [0xfe, 0xff, rest @ ..] => units(u16::from_be_bytes, rest),
        [_, 0, ..] => units(u16::from_le_bytes, data),
        [0, _, ..] => units(u16::from_be_bytes, data),
        _ if is_little(data) => units(u16::from_le_bytes, data),
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

fn is_web(address: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        address
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
            && address.len() > scheme.len()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(mimes: &[&str]) -> Offer {
        Offer {
            mimes: mimes.iter().map(ToString::to_string).collect(),
            ..Offer::default()
        }
    }

    fn order(mimes: &[&str]) -> Vec<Content> {
        choices(&offer(mimes))
            .into_iter()
            .map(|choice| choice.content)
            .collect()
    }

    fn picture(mime: &str, name: Option<&str>) -> Content {
        Content::Picture {
            mime: mime.into(),
            name: name.map(str::to_string),
        }
    }

    #[test]
    fn pictures_come_before_links_and_links_before_text() {
        assert_eq!(
            order(&[
                "text/plain;charset=utf-8",
                "text/html",
                "image/bmp",
                "image/png",
                "text/x-moz-url",
                "text/uri-list",
                "application/octet-stream;name=\"a \\\"b\\\".png\"",
            ]),
            [
                Content::Files,
                picture(NAMED_FILE, Some("a \"b\".png")),
                picture("image/png", None),
                Content::Link(LinkFormat::Wide),
                Content::Link(LinkFormat::List),
                Content::Text
            ]
        );
        assert_eq!(
            order(&[PROMISED_NAME, "image/jpeg", "image/png", PROMISED_ADDRESS]),
            [Content::Address, Content::Name, picture("image/png", None)]
        );
        assert_eq!(order(&[PROMISED_NAME, PROMISED_ADDRESS]), []);
        assert_eq!(order(&["text/plain"]), [Content::Text]);
        assert_eq!(order(&["text/html", "application/octet-stream"]), []);
    }

    #[test]
    fn the_formats_of_browsers_are_read() {
        let text = "https://a.example/b?c=d\nA title – é";
        let expected = (
            "https://a.example/b?c=d".to_string(),
            Some("A title – é".to_string()),
        );
        let little: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let big: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let marked = [&[0xff, 0xfe], little.as_slice()].concat();
        for data in [little.as_slice(), &big, &marked, text.as_bytes()] {
            assert_eq!(link(LinkFormat::Wide, data), Some(expected.clone()));
        }
        assert_eq!(link(LinkFormat::Lines, text.as_bytes()), Some(expected));
        let list = b"# comment\r\nfile:///tmp/a\r\nHTTPS://b.example/\r\nhttp://c.example/\r\n";
        assert_eq!(
            link(LinkFormat::List, list),
            Some(("HTTPS://b.example/".into(), None))
        );
    }

    #[test]
    fn names_and_addresses_of_promised_files_are_read() {
        let wide =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        for name in ["a b.jpg", "\u{5199}\u{771f}.jpg", "\u{e9}.png"] {
            assert_eq!(detail(&wide(name)).as_deref(), Some(name));
            assert_eq!(detail(&wide(&format!("{name}\0"))).as_deref(), Some(name));
            assert_eq!(detail(name.as_bytes()).as_deref(), Some(name));
            assert_eq!(
                detail(format!("{name}\0").as_bytes()).as_deref(),
                Some(name)
            );
        }
        assert_eq!(detail(b""), None);
        assert_eq!(detail(&wide(" ")), None);
        let address = "https://a.example/\u{5199}.jpg";
        assert_eq!(promised_address(&wide(address)).as_deref(), Some(address));
        for other in ["data:image/png;base64,AA", "file:///etc/passwd", "blob:x"] {
            assert_eq!(promised_address(&wide(other)), None);
        }
    }

    #[test]
    fn other_addresses_are_no_links() {
        for text in [
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://",
            "data:text/html,x",
            "é",
        ] {
            assert_eq!(link(LinkFormat::Lines, text.as_bytes()), None, "{text}");
            assert_eq!(link(LinkFormat::List, text.as_bytes()), None, "{text}");
        }
        assert_eq!(link(LinkFormat::Wide, &[0, 0, 1]), None);
        let same = b"https://a.example/\nhttps://a.example/";
        assert_eq!(
            link(LinkFormat::Lines, same),
            Some(("https://a.example/".into(), None))
        );
    }

    #[test]
    fn damaged_drops_are_read_without_a_crash() {
        let wide: Vec<u8> = "https://a.example/é\nA 🎉"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let samples: [&[u8]; 4] = [
            &wide,
            "https://a.example/é\nTitle\n".as_bytes(),
            b"# x\r\nfile:///a%20b\r\nHTTP://b.example/\r\n",
            b"application/octet-stream; name=\"a \\\"b\\\\.png\"",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = |count: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % count.max(1) as u64) as usize
        };
        for _ in 0..8000 {
            let mut bytes = samples[below(samples.len())].to_vec();
            for _ in 0..=below(3) {
                let at = below(bytes.len() + 1);
                match below(4) {
                    0 => bytes.truncate(at),
                    1 => bytes.insert(at, below(256) as u8),
                    2 => bytes.extend(samples[below(samples.len())]),
                    _ if at < bytes.len() => bytes[at] = below(256) as u8,
                    _ => {}
                }
            }
            for format in [LinkFormat::Wide, LinkFormat::Lines, LinkFormat::List] {
                if let Some((address, _)) = link(format, &bytes) {
                    assert!(
                        is_web(&address) && address.lines().count() == 1,
                        "{address:?}"
                    );
                }
            }
            for path in crate::uri::decode(&bytes, b"box") {
                assert!(path.is_absolute(), "{path:?}");
            }
            choices(&offer(&[&String::from_utf8_lossy(&bytes)]));
        }
    }
}
