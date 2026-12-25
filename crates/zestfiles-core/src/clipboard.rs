use crate::{Error, Result};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode, percent_encode};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{self, Path, PathBuf};
use std::time::{Duration, Instant};
use wl_clipboard_rs::{copy, paste};

const GNOME_FILES: &str = "x-special/gnome-copied-files";
const NAUTILUS_TEXT: &[u8] = b"x-special/nautilus-clipboard";
const URI_LIST: &str = "text/uri-list";
const KDE_CUT: &str = "application/x-kde-cutselection";
const PLAIN_TEXT: &str = "text/plain;charset=utf-8";
const PLAIN_TEXT_ALIASES: [&str; 4] = ["text/plain", "UTF8_STRING", "STRING", "TEXT"];

const IMAGES: [(&str, &str); 21] = [
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/jpg", "jpg"),
    ("image/pjpeg", "jpg"),
    ("image/webp", "webp"),
    ("image/avif", "avif"),
    ("image/jxl", "jxl"),
    ("image/heic", "heic"),
    ("image/heif", "heif"),
    ("image/gif", "gif"),
    ("image/svg+xml", "svg"),
    ("image/tiff", "tiff"),
    ("image/qoi", "qoi"),
    ("image/bmp", "bmp"),
    ("image/x-bmp", "bmp"),
    ("image/x-ms-bmp", "bmp"),
    ("image/x-win-bitmap", "bmp"),
    ("image/vnd.microsoft.icon", "ico"),
    ("image/x-icon", "ico"),
    ("image/x-tga", "tga"),
    ("image/x-portable-pixmap", "ppm"),
];

const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

const MAX_BYTES: usize = 100 * 1024 * 1024;
const IDLE_LIMIT: Duration = Duration::from_secs(3);
const TOTAL_LIMIT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Contents {
    Files(Files),
    Image {
        extension: &'static str,
        bytes: Vec<u8>,
    },
    Text(String),
}

pub fn to_uri(path: &Path) -> String {
    format!(
        "file://{}",
        percent_encode(path.as_os_str().as_bytes(), UNRESERVED)
    )
}

pub fn from_uri(uri: &[u8]) -> Option<PathBuf> {
    let (scheme, rest) = uri.split_at_checked(5)?;
    if !scheme.eq_ignore_ascii_case(b"file:") {
        return None;
    }
    let encoded = match rest.strip_prefix(b"//") {
        Some(rest) => {
            let (host, path) = rest.split_at(rest.iter().position(|byte| *byte == b'/')?);
            if !host.is_empty() && !host.eq_ignore_ascii_case(b"localhost") {
                return None;
            }
            path
        }
        None => rest,
    };
    let mut path: Vec<u8> = percent_decode(encoded).collect();
    if path.first() != Some(&b'/') || path.contains(&0) {
        return None;
    }
    while path.len() > 1 && path.ends_with(b"/") {
        path.pop();
    }
    Some(OsString::from_vec(path).into())
}

pub fn encode(files: &Files) -> Vec<(String, Vec<u8>)> {
    let paths: Vec<PathBuf> = files
        .paths
        .iter()
        .filter_map(|path| path::absolute(path).ok())
        .collect();
    if paths.is_empty() {
        return Vec::new();
    }
    let uris: Vec<String> = paths.iter().map(|path| to_uri(path)).collect();
    let verb = if files.cut { "cut" } else { "copy" };
    let names: Vec<_> = paths.iter().map(|path| path.to_string_lossy()).collect();
    let mut offers = vec![
        (
            GNOME_FILES.to_string(),
            format!("{verb}\n{}", uris.join("\n")).into_bytes(),
        ),
        (
            URI_LIST.to_string(),
            uris.iter()
                .flat_map(|uri| [uri.as_str(), "\r\n"])
                .collect::<String>()
                .into_bytes(),
        ),
        (PLAIN_TEXT.to_string(), names.join("\n").into_bytes()),
    ];
    if files.cut {
        offers.push((KDE_CUT.to_string(), b"1".to_vec()));
    }
    offers
}

fn essence(mime: &str) -> &str {
    mime.split(';').next().unwrap_or(mime).trim()
}

fn is_type(offered: &str, wanted: &str) -> bool {
    essence(offered).eq_ignore_ascii_case(wanted)
}

fn trimmed(bytes: &[u8]) -> &[u8] {
    let padding = |byte: &u8| byte.is_ascii_whitespace() || *byte == 0;
    let start = bytes
        .iter()
        .position(|byte| !padding(byte))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| !padding(byte))
        .map_or(start, |last| last + 1);
    &bytes[start..end]
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| matches!(byte, b'\n' | b'\r'))
        .map(trimmed)
        .filter(|line| !line.is_empty() && !line.starts_with(b"#"))
}

fn files_from<'a>(uris: impl Iterator<Item = &'a [u8]>, cut: bool) -> Option<Files> {
    let mut seen = HashSet::new();
    let paths: Vec<PathBuf> = uris
        .filter_map(from_uri)
        .filter(|path| seen.insert(path.clone()))
        .collect();
    (!paths.is_empty()).then_some(Files { paths, cut })
}

fn decode_gnome(bytes: &[u8]) -> Option<Files> {
    let mut lines = lines(bytes).peekable();
    lines.next_if(|line| *line == NAUTILUS_TEXT);
    let cut = match lines.next()? {
        b"cut" => true,
        b"copy" => false,
        _ => return None,
    };
    files_from(lines, cut)
}

fn decode_nautilus_text(bytes: &[u8]) -> Option<Files> {
    trimmed(bytes)
        .starts_with(NAUTILUS_TEXT)
        .then(|| decode_gnome(bytes))
        .flatten()
}

pub fn decode_files(offers: &[(String, Vec<u8>)]) -> Option<Files> {
    let find = |wanted: &str| {
        offers
            .iter()
            .find(|(offered, _)| is_type(offered, wanted))
            .map(|(_, bytes)| bytes.as_slice())
    };
    find(GNOME_FILES)
        .and_then(decode_gnome)
        .or_else(|| {
            let cut = find(KDE_CUT).is_some_and(|flag| trimmed(flag).starts_with(b"1"));
            files_from(lines(find(URI_LIST)?), cut)
        })
        .or_else(|| find("text/plain").and_then(decode_nautilus_text))
}

fn text_type(offered: &[String]) -> Option<&String> {
    let find = |wanted: &str| {
        offered
            .iter()
            .find(|mime| mime.replace([' ', '"'], "").eq_ignore_ascii_case(wanted))
    };
    [PLAIN_TEXT, "UTF8_STRING", "text/plain", "STRING", "TEXT"]
        .into_iter()
        .find_map(find)
}

fn select(
    offered: &[String],
    mut fetch: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Option<Contents>> {
    let find = |wanted: &str| offered.iter().find(|mime| is_type(mime, wanted));
    if let Some(mime) = find(GNOME_FILES)
        && let Some(files) = decode_gnome(&fetch(mime)?)
    {
        return Ok(Some(Contents::Files(files)));
    }
    if let Some(mime) = find(URI_LIST) {
        let mut offers = vec![(mime.clone(), fetch(mime)?)];
        if let Some(flag) = find(KDE_CUT) {
            offers.push((flag.clone(), fetch(flag)?));
        }
        if let Some(files) = decode_files(&offers) {
            return Ok(Some(Contents::Files(files)));
        }
    }
    for (wanted, extension) in IMAGES {
        if let Some(mime) = find(wanted) {
            let bytes = fetch(mime)?;
            if !bytes.is_empty() {
                return Ok(Some(Contents::Image { extension, bytes }));
            }
        }
    }
    if let Some(mime) = text_type(offered) {
        let bytes = fetch(mime)?;
        if let Some(files) = decode_nautilus_text(&bytes) {
            return Ok(Some(Contents::Files(files)));
        }
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_end_matches('\0');
        if !text.is_empty() {
            return Ok(Some(Contents::Text(text.to_string())));
        }
    }
    Ok(None)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    pub anything: bool,
    pub files: bool,
}

impl Offer {
    fn of(offered: &[String]) -> Self {
        let has = |wanted: &str| offered.iter().any(|mime| is_type(mime, wanted));
        let files = has(GNOME_FILES) || has(URI_LIST) || text_type(offered).is_some();
        Self {
            anything: files || IMAGES.iter().any(|(mime, _)| has(mime)),
            files,
        }
    }

    pub fn from_contents(contents: Option<&Contents>) -> Self {
        Self {
            anything: contents.is_some(),
            files: matches!(contents, Some(Contents::Files(_) | Contents::Text(_))),
        }
    }
}

pub fn offer_now() -> Result<Offer> {
    match paste::get_mime_types_ordered(paste::ClipboardType::Regular, paste::Seat::Unspecified) {
        Ok(offered) => Ok(Offer::of(&offered)),
        Err(source) => empty_or_error(source).map(|()| Offer::default()),
    }
}

fn unavailable(source: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("The clipboard is not available: {source}"))
}

fn receive(
    mut source: impl Read + AsFd,
    limit: usize,
    idle: Duration,
    total: Duration,
) -> Result<Vec<u8>> {
    let deadline = Instant::now() + total;
    let mut bytes = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let wait = idle.min(deadline.saturating_duration_since(Instant::now()));
        let timeout = Timespec::try_from(wait).map_err(unavailable)?;
        match poll(&mut [PollFd::new(&source, PollFlags::IN)], Some(&timeout)) {
            Ok(0) => {
                return Err(Error::Invalid(
                    "The program that owns the clipboard does not answer".into(),
                ));
            }
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(source) => return Err(unavailable(source)),
        }
        match source.read(&mut chunk) {
            Ok(0) => return Ok(bytes),
            Ok(count) if bytes.len() + count > limit => {
                return Err(Error::Invalid(format!(
                    "The clipboard holds more than {} MB",
                    limit / (1024 * 1024)
                )));
            }
            Ok(count) => bytes.extend_from_slice(&chunk[..count]),
            Err(source) if source.kind() == io::ErrorKind::Interrupted => {}
            Err(source) => return Err(unavailable(source)),
        }
    }
}

fn empty_or_error(source: paste::Error) -> Result<()> {
    match source {
        paste::Error::NoSeats | paste::Error::ClipboardEmpty | paste::Error::NoMimeType => Ok(()),
        source => Err(unavailable(source)),
    }
}

fn fetch(mime: &str) -> Result<Vec<u8>> {
    match paste::get_contents(
        paste::ClipboardType::Regular,
        paste::Seat::Unspecified,
        paste::MimeType::Specific(mime),
    ) {
        Ok((pipe, _)) => receive(pipe, MAX_BYTES, IDLE_LIMIT, TOTAL_LIMIT),
        Err(source) => empty_or_error(source).map(|()| Vec::new()),
    }
}

fn with_text_aliases(mut offers: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
    if let Some((_, text)) = offers.iter().find(|(mime, _)| mime == PLAIN_TEXT) {
        let text = text.clone();
        offers.extend(PLAIN_TEXT_ALIASES.map(|alias| (alias.to_string(), text.clone())));
    }
    offers
}

fn offer(offers: Vec<(String, Vec<u8>)>) -> Result<()> {
    let sources = with_text_aliases(offers)
        .into_iter()
        .map(|(mime, bytes)| copy::MimeSource {
            source: copy::Source::Bytes(bytes.into()),
            mime_type: copy::MimeType::Specific(mime),
        })
        .collect();
    let mut options = copy::Options::new();
    options.omit_additional_text_mime_types(true);
    options.copy_multi(sources).map_err(unavailable)
}

pub fn write(files: &Files) -> Result<()> {
    let offers = encode(files);
    if offers.is_empty() {
        return Err(Error::Invalid("There are no files to copy".into()));
    }
    offer(offers)
}

pub fn write_text(text: &str) -> Result<()> {
    offer(vec![(PLAIN_TEXT.to_string(), text.as_bytes().to_vec())])
}

pub fn clear() -> Result<()> {
    copy::clear(copy::ClipboardType::Regular, copy::Seat::All).map_err(unavailable)
}

pub fn read() -> Result<Option<Contents>> {
    match paste::get_mime_types_ordered(paste::ClipboardType::Regular, paste::Seat::Unspecified) {
        Ok(offered) => select(&offered, fetch),
        Err(source) => empty_or_error(source).map(|()| None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::thread;

    fn offers(list: &[(&str, &[u8])]) -> Vec<(String, Vec<u8>)> {
        list.iter()
            .map(|(mime, bytes)| (mime.to_string(), bytes.to_vec()))
            .collect()
    }

    fn files(paths: &[&str], cut: bool) -> Files {
        Files {
            paths: paths.iter().map(PathBuf::from).collect(),
            cut,
        }
    }

    fn bytes_of<'a>(offers: &'a [(String, Vec<u8>)], mime: &str) -> Option<&'a [u8]> {
        offers
            .iter()
            .find(|(offered, _)| offered == mime)
            .map(|(_, bytes)| bytes.as_slice())
    }

    fn choose(list: &[(&str, &[u8])]) -> Result<Option<Contents>> {
        let offers = offers(list);
        let offered: Vec<String> = offers.iter().map(|(mime, _)| mime.clone()).collect();
        select(&offered, |mime| {
            Ok(bytes_of(&offers, mime).unwrap().to_vec())
        })
    }

    #[test]
    fn an_offer_tells_what_can_be_pasted() {
        let offer = |list: &[&str]| {
            let list: Vec<String> = list.iter().map(ToString::to_string).collect();
            let offer = Offer::of(&list);
            (offer.anything, offer.files)
        };
        assert_eq!(offer(&[]), (false, false));
        assert_eq!(offer(&["application/x-own"]), (false, false));
        assert_eq!(offer(&["image/png"]), (true, false));
        assert_eq!(offer(&["text/uri-list"]), (true, true));
        assert_eq!(offer(&["x-special/gnome-copied-files"]), (true, true));
        assert_eq!(offer(&["text/plain;charset=utf-8"]), (true, true));
    }

    #[test]
    fn copying_offers_every_format() {
        let offers = encode(&files(&["/tmp/a b.txt", "/tmp/c"], false));
        assert_eq!(
            bytes_of(&offers, "x-special/gnome-copied-files").unwrap(),
            b"copy\nfile:///tmp/a%20b.txt\nfile:///tmp/c"
        );
        assert_eq!(
            bytes_of(&offers, "text/uri-list").unwrap(),
            b"file:///tmp/a%20b.txt\r\nfile:///tmp/c\r\n"
        );
        assert_eq!(
            bytes_of(&offers, "text/plain;charset=utf-8").unwrap(),
            b"/tmp/a b.txt\n/tmp/c"
        );
        assert_eq!(bytes_of(&offers, "application/x-kde-cutselection"), None);
        assert_eq!(offers.len(), 3);
    }

    #[test]
    fn cutting_marks_the_gnome_and_kde_formats() {
        let offers = encode(&files(&["/tmp/c"], true));
        assert_eq!(
            bytes_of(&offers, "x-special/gnome-copied-files").unwrap(),
            b"cut\nfile:///tmp/c"
        );
        assert_eq!(
            bytes_of(&offers, "application/x-kde-cutselection").unwrap(),
            b"1"
        );
    }

    #[test]
    fn no_paths_encode_to_nothing_and_cannot_be_written() {
        assert!(encode(&Files::default()).is_empty());
        assert!(encode(&files(&[""], true)).is_empty());
        assert_eq!(
            write(&Files::default()).unwrap_err().to_string(),
            "There are no files to copy"
        );
    }

    #[test]
    fn relative_paths_are_made_absolute() {
        let offers = encode(&files(&["some file"], false));
        let decoded = decode_files(&offers).unwrap();
        assert_eq!(decoded.paths, [path::absolute("some file").unwrap()]);
    }

    #[test]
    fn unusual_names_survive_a_round_trip() {
        let names: [&[u8]; 12] = [
            b"/a/with space",
            b"/a/new\nline",
            b"/a/carriage\rreturn",
            b"/a/-dash",
            b"/a/quote'\"`$",
            b"/a/percent%20 100%",
            b"/a/hash#question?&=+;,",
            b"/a/\xff\xfe\x80broken",
            "/a/ünïcödé 日本語 🎉".as_bytes(),
            b"/a/back\\slash",
            b"/a/tab\there",
            b"/",
        ];
        let paths: Vec<PathBuf> = names
            .iter()
            .map(|name| OsString::from_vec(name.to_vec()).into())
            .collect();
        for cut in [false, true] {
            let original = Files {
                paths: paths.clone(),
                cut,
            };
            let offers = encode(&original);
            assert_eq!(decode_files(&offers).unwrap(), original);
            let without_gnome: Vec<_> = offers
                .into_iter()
                .filter(|(mime, _)| mime != GNOME_FILES)
                .collect();
            assert_eq!(decode_files(&without_gnome).unwrap(), original);
        }
    }

    #[test]
    fn encoded_lists_are_plain_ascii() {
        let path = PathBuf::from(OsString::from_vec(b"/a/\xff\n\r %".to_vec()));
        assert_eq!(to_uri(&path), "file:///a/%FF%0A%0D%20%25");
        assert_eq!(to_uri(Path::new("/a-b_c.d~e")), "file:///a-b_c.d~e");
    }

    #[test]
    fn uris_are_decoded_byte_exact() {
        let path = |uri: &str| from_uri(uri.as_bytes());
        assert_eq!(
            path("file:///a/%FF%fe").unwrap().as_os_str().as_bytes(),
            b"/a/\xff\xfe"
        );
        assert_eq!(path("file:///a%2Fb").unwrap(), Path::new("/a/b"));
        assert_eq!(path("FILE:///a").unwrap(), Path::new("/a"));
        assert_eq!(path("file:/a/b").unwrap(), Path::new("/a/b"));
        assert_eq!(path("file:///100%").unwrap(), Path::new("/100%"));
        assert_eq!(path("file:///a+b").unwrap(), Path::new("/a+b"));
        assert_eq!(
            path("file:///folder/").unwrap().as_os_str().as_bytes(),
            b"/folder"
        );
        assert_eq!(path("file:///").unwrap(), Path::new("/"));
    }

    #[test]
    fn only_local_file_uris_are_accepted() {
        let path = |uri: &str| from_uri(uri.as_bytes());
        assert_eq!(path("file://localhost/a").unwrap(), Path::new("/a"));
        assert_eq!(path("file://LocalHost/a").unwrap(), Path::new("/a"));
        for uri in [
            "file://server/share/a",
            "file://server",
            "file://",
            "file:",
            "file:relative",
            "file:///a%00b",
            "https://example.com/a",
            "sftp://host/a",
            "/plain/path",
            "",
            "f",
        ] {
            assert_eq!(path(uri), None, "{uri}");
        }
    }

    #[test]
    fn gnome_format_is_preferred() {
        let decoded = decode_files(&offers(&[
            ("text/uri-list", b"file:///from-list\r\n"),
            ("application/x-kde-cutselection", b"1"),
            (GNOME_FILES, b"copy\nfile:///from-gnome"),
        ]));
        assert_eq!(decoded, Some(files(&["/from-gnome"], false)));
    }

    #[test]
    fn gnome_format_accepts_every_line_ending() {
        for text in [
            "cut\nfile:///a\nfile:///b",
            "cut\nfile:///a\nfile:///b\n",
            "cut\r\nfile:///a\r\nfile:///b\r\n",
            "cut\nfile:///a\r\nfile:///b\r\n\0",
            "x-special/nautilus-clipboard\ncut\nfile:///a\nfile:///b\n",
        ] {
            assert_eq!(
                decode_files(&offers(&[(GNOME_FILES, text.as_bytes())])),
                Some(files(&["/a", "/b"], true)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn unusable_gnome_data_falls_back_to_the_uri_list() {
        for gnome in ["", "copy", "copy\n", "move\nfile:///x", "copy\nsftp://h/x"] {
            assert_eq!(
                decode_files(&offers(&[
                    (GNOME_FILES, gnome.as_bytes()),
                    (URI_LIST, b"file:///a"),
                ])),
                Some(files(&["/a"], false)),
                "{gnome:?}"
            );
        }
    }

    #[test]
    fn kde_flag_decides_between_cut_and_copy() {
        for (flag, cut) in [
            (&b"1"[..], true),
            (b"1\0", true),
            (b"0", false),
            (b"", false),
            (b"01", false),
        ] {
            let decoded = decode_files(&offers(&[(URI_LIST, b"file:///a\r\n"), (KDE_CUT, flag)]));
            assert_eq!(decoded, Some(files(&["/a"], cut)), "{flag:?}");
        }
    }

    #[test]
    fn uri_lists_skip_comments_blank_lines_and_foreign_uris() {
        let list = b"# comment\r\n\r\nfile:///a\r\n#file:///no\r\nhttps://example.com/x\r\nfile://other/y\r\nfile:///b\nfile:///a\r\n";
        assert_eq!(
            decode_files(&offers(&[(URI_LIST, list)])),
            Some(files(&["/a", "/b"], false))
        );
    }

    #[test]
    fn mime_types_match_without_regard_to_case_or_parameters() {
        assert_eq!(
            decode_files(&offers(&[("Text/URI-List;charset=utf-8", b"file:///a")])),
            Some(files(&["/a"], false))
        );
    }

    #[test]
    fn offers_without_files_decode_to_nothing() {
        assert_eq!(decode_files(&[]), None);
        for list in [
            (URI_LIST, &b""[..]),
            (URI_LIST, b"https://example.com/\r\n"),
            (KDE_CUT, b"1"),
            (PLAIN_TEXT, b"/home/user/file"),
            (PLAIN_TEXT, b"file:///home/user/file"),
        ] {
            assert_eq!(decode_files(&offers(&[list])), None, "{list:?}");
        }
    }

    #[test]
    fn nautilus_text_is_read_as_files() {
        let text = b"x-special/nautilus-clipboard\ncut\nfile:///a%20b\n";
        assert_eq!(
            decode_files(&offers(&[(PLAIN_TEXT, text)])),
            Some(files(&["/a b"], true))
        );
        assert_eq!(
            choose(&[(PLAIN_TEXT, text)]).unwrap(),
            Some(Contents::Files(files(&["/a b"], true)))
        );
    }

    #[test]
    fn files_win_over_images_and_text() {
        assert_eq!(
            choose(&[
                (PLAIN_TEXT, b"/a"),
                ("image/png", b"png"),
                (KDE_CUT, b"1"),
                (URI_LIST, b"file:///a\r\n"),
            ])
            .unwrap(),
            Some(Contents::Files(files(&["/a"], true)))
        );
        assert_eq!(
            choose(&[(URI_LIST, b"file:///a"), (GNOME_FILES, b"cut\nfile:///b")]).unwrap(),
            Some(Contents::Files(files(&["/b"], true)))
        );
    }

    #[test]
    fn web_links_fall_through_to_the_image_and_then_the_text() {
        let link = b"https://example.com/cat.png\r\n";
        assert_eq!(
            choose(&[
                (URI_LIST, link),
                (PLAIN_TEXT, b"link"),
                ("image/png", b"data")
            ])
            .unwrap(),
            Some(Contents::Image {
                extension: "png",
                bytes: b"data".to_vec()
            })
        );
        assert_eq!(
            choose(&[(URI_LIST, link), (PLAIN_TEXT, b"link")]).unwrap(),
            Some(Contents::Text("link".into()))
        );
    }

    #[test]
    fn every_image_type_has_an_extension() {
        for (mime, extension) in IMAGES {
            assert_eq!(
                choose(&[("text/html", b"<img>"), (mime, b"data")]).unwrap(),
                Some(Contents::Image {
                    extension,
                    bytes: b"data".to_vec()
                }),
                "{mime}"
            );
        }
        assert_eq!(
            choose(&[("image/x-MS-bmp", b"data")]).unwrap(),
            Some(Contents::Image {
                extension: "bmp",
                bytes: b"data".to_vec()
            })
        );
    }

    #[test]
    fn png_is_the_preferred_image_and_empty_images_are_skipped() {
        let image = |list: &[(&str, &[u8])]| match choose(list).unwrap() {
            Some(Contents::Image { extension, .. }) => extension,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            image(&[
                ("image/bmp", b"b"),
                ("image/jpeg", b"j"),
                ("image/png", b"p")
            ]),
            "png"
        );
        assert_eq!(image(&[("image/png", b""), ("image/jpeg", b"j")]), "jpg");
    }

    #[test]
    fn text_types_are_tried_in_order() {
        let text = |list: &[(&str, &[u8])]| choose(list).unwrap();
        assert_eq!(
            text(&[
                ("STRING", b"latin"),
                ("text/plain", b"plain"),
                ("text/plain; charset=UTF-8", b"utf-8"),
            ]),
            Some(Contents::Text("utf-8".into()))
        );
        for mime in PLAIN_TEXT_ALIASES {
            assert_eq!(
                text(&[(mime, b"word\n")]),
                Some(Contents::Text("word\n".into()))
            );
        }
        assert_eq!(
            text(&[("UTF8_STRING", b"a\xffb\0")]),
            Some(Contents::Text("a\u{fffd}b".into()))
        );
    }

    #[test]
    fn empty_and_unknown_offers_are_an_empty_clipboard() {
        assert_eq!(choose(&[]).unwrap(), None);
        assert_eq!(choose(&[(PLAIN_TEXT, b"")]).unwrap(), None);
        assert_eq!(choose(&[("image/png", b"")]).unwrap(), None);
        assert_eq!(choose(&[("application/x-thing", b"data")]).unwrap(), None);
        assert_eq!(choose(&[("text/html", b"<b>")]).unwrap(), None);
    }

    #[test]
    fn failed_transfers_are_reported() {
        let result = select(&[URI_LIST.to_string()], |_| {
            Err(Error::Invalid("no answer".into()))
        });
        assert_eq!(result.unwrap_err().to_string(), "no answer");
    }

    #[test]
    fn missing_seats_and_offers_count_as_empty() {
        assert!(empty_or_error(paste::Error::NoSeats).is_ok());
        assert!(empty_or_error(paste::Error::ClipboardEmpty).is_ok());
        assert!(empty_or_error(paste::Error::NoMimeType).is_ok());
        let error = empty_or_error(paste::Error::MissingProtocol {
            name: "data-control",
            version: 1,
        })
        .unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("The clipboard is not available: ")
        );
    }

    #[test]
    fn plain_text_is_offered_under_its_common_names() {
        let offers = with_text_aliases(encode(&files(&["/a"], false)));
        for mime in PLAIN_TEXT_ALIASES {
            assert_eq!(bytes_of(&offers, mime).unwrap(), b"/a");
        }
        assert_eq!(bytes_of(&offers, URI_LIST).unwrap(), b"file:///a\r\n");
        let mut types: Vec<_> = offers.iter().map(|(mime, _)| mime).collect();
        types.sort();
        types.dedup();
        assert_eq!(types.len(), offers.len());
        assert!(with_text_aliases(Vec::new()).is_empty());
    }

    const SHORT: Duration = Duration::from_millis(60);
    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn transfers_are_read_to_the_end() {
        let (reader, mut writer) = io::pipe().unwrap();
        let data: Vec<u8> = (0..300_000).map(|index| index as u8).collect();
        let sent = data.clone();
        let sender = thread::spawn(move || writer.write_all(&sent).unwrap());
        assert_eq!(receive(reader, 1024 * 1024, LONG, LONG).unwrap(), data);
        sender.join().unwrap();
    }

    #[test]
    fn transfers_accept_exactly_the_limit_and_nothing_more() {
        for (size, accepted) in [(1000, true), (1001, false)] {
            let (reader, mut writer) = io::pipe().unwrap();
            writer.write_all(&vec![7; size]).unwrap();
            drop(writer);
            assert_eq!(receive(reader, 1000, LONG, LONG).is_ok(), accepted);
        }
        let (reader, mut writer) = io::pipe().unwrap();
        writer.write_all(b"data").unwrap();
        assert_eq!(
            receive(reader, 0, LONG, LONG).unwrap_err().to_string(),
            "The clipboard holds more than 0 MB"
        );
    }

    #[test]
    fn silent_owners_time_out() {
        let (reader, mut writer) = io::pipe().unwrap();
        writer.write_all(b"partial").unwrap();
        let started = Instant::now();
        let error = receive(reader, 1000, SHORT, LONG).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The program that owns the clipboard does not answer"
        );
        assert!(started.elapsed() < LONG);
        drop(writer);
    }

    #[test]
    fn slow_owners_are_stopped_by_the_total_limit() {
        let (reader, mut writer) = io::pipe().unwrap();
        let sender = thread::spawn(move || {
            while writer.write_all(b"x").is_ok() {
                thread::sleep(Duration::from_millis(5));
            }
        });
        assert!(receive(reader, 1 << 20, LONG, SHORT).is_err());
        sender.join().unwrap();
    }

    #[test]
    fn damaged_offers_are_read_without_a_crash() {
        let samples: Vec<&[u8]> = vec![
            b"copy\nfile:///a%20b\nfile://host/c",
            b"cut\nfile:///a\nfile:///a\n",
            b"x-special/nautilus-clipboard\ncopy\nfile:///%ff%00%2f..\n",
            b"file:///a\r\n# note\r\nfile:/b\r\nhttps://c.example/\r\n",
        ];
        crate::damage::damaged(&samples, 5000, |bytes| {
            for mime in [GNOME_FILES, URI_LIST, "text/plain", KDE_CUT] {
                let offers = vec![
                    (mime.to_string(), bytes.to_vec()),
                    (URI_LIST.to_string(), bytes.to_vec()),
                ];
                if let Some(files) = decode_files(&offers) {
                    for path in files.paths {
                        assert!(path.is_absolute(), "{path:?}");
                        assert!(!path.as_os_str().as_bytes().contains(&0), "{path:?}");
                    }
                }
            }
        });
    }
}
