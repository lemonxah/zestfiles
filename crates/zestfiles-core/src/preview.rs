pub mod highlight;
pub mod markdown;
pub mod media;
mod office;

use self::highlight::{Highlighter, Piece};
use self::markdown::Document;
use crate::view::natural_key;
use crate::{Control, Entry, Error, IoContext, Kind, Result, archive, process, thumbs};
use chrono::{Datelike, NaiveDateTime};
use exif::{In, Tag, Value};
use flate2::read::GzDecoder;
use quick_xml::events::{BytesStart, Event};
use serde_json::Value as Json;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const TEXT_LIMIT: usize = 64 * 1024;
const NAME_LIMIT: usize = 100;
const ITEM_LIMIT: usize = 200;
const HEADER_LIMIT: u64 = 256 * 1024;
pub(crate) const EXIF_LIMIT: u64 = 64 * 1024 * 1024;
const TOOL_TIME: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub text: String,
    pub truncated: bool,
    pub pieces: Vec<Piece>,
    pub document: Option<Document>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(Text),
    Document(Document),
    Folder {
        names: Vec<String>,
        total: usize,
    },
    Archive {
        items: Vec<archive::Item>,
        total: usize,
    },
    Image {
        width: u32,
        height: u32,
    },
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub content: Content,
    pub details: Vec<(String, String)>,
}

impl From<Content> for Preview {
    fn from(content: Content) -> Self {
        Self {
            content,
            details: Vec::new(),
        }
    }
}

pub fn load(entry: &Entry, control: &Control) -> Result<Preview> {
    control.check()?;
    let preview = match entry.kind {
        Kind::Directory => read_folder(&entry.path, control)?.into(),
        Kind::File => read_file(entry, control)?,
        Kind::Fifo | Kind::Socket | Kind::CharDevice | Kind::BlockDevice | Kind::BrokenLink => {
            Content::None.into()
        }
    };
    control.check()?;
    Ok(preview)
}

fn read_file(entry: &Entry, control: &Control) -> Result<Preview> {
    let path = std::path::absolute(&entry.path).at(&entry.path)?;
    let mime = entry.mime.as_ref();
    let file = thumbs::open_regular(&path)?;
    if mime.starts_with("image/") {
        let preview = read_image(&path, mime, control);
        control.check()?;
        if let Some(preview) = preview {
            return Ok(preview);
        }
    } else if mime == "application/pdf" {
        return Ok(Preview {
            content: Content::None,
            details: pdf_details(
                &ask("pdfinfo", &["-enc", "UTF-8"], &path, control)?.unwrap_or_default(),
            ),
        });
    } else if thumbs::font::is_font(mime) {
        return Ok(Preview {
            content: Content::None,
            details: thumbs::font::details(file)
                .into_iter()
                .map(|(label, value)| detail(label, value))
                .collect(),
        });
    } else if let Some(format) = office::format(&entry.name) {
        let content = office::read(file, format, control).map_or(Content::None, Content::Document);
        control.check()?;
        return Ok(content.into());
    } else if is_archive(mime) {
        return archive_preview(archive::inspect(&path, None, control));
    }
    let mut head = Vec::new();
    file.take(TEXT_LIMIT as u64 + 1)
        .read_to_end(&mut head)
        .at(&path)?;
    if !(head.is_empty() && !is_text(mime))
        && let Some((text, truncated)) = read_text(&head, TEXT_LIMIT, is_text(mime))
    {
        let highlighter = Highlighter::new(control);
        return Ok(Content::Text(Text {
            pieces: highlighter.file(&entry.name, &text),
            document: is_markdown(mime).then(|| markdown::read(&text, &highlighter)),
            text,
            truncated,
        })
        .into());
    }
    let details = if is_media(mime) {
        probe(&path, control)?
            .map(|probe| media_details(&probe, mime.starts_with("audio/")))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(Preview {
        content: Content::None,
        details,
    })
}

fn is_markdown(mime: &str) -> bool {
    matches!(mime, "text/markdown" | "text/x-markdown")
}

fn is_text(mime: &str) -> bool {
    mime.starts_with("text/")
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
        || matches!(
            mime,
            "application/json"
                | "application/json5"
                | "application/jsonl"
                | "application/x-ndjson"
                | "application/xml"
                | "application/xml-dtd"
                | "application/toml"
                | "application/yaml"
                | "application/x-yaml"
                | "application/javascript"
                | "application/ecmascript"
                | "application/typescript"
                | "application/x-shellscript"
                | "application/x-perl"
                | "application/x-php"
                | "application/x-ruby"
                | "application/x-desktop"
                | "application/x-mswinurl"
                | "application/sql"
                | "application/x-sql"
                | "application/x-subrip"
        )
}

pub(crate) fn is_media(mime: &str) -> bool {
    mime.starts_with("audio/")
        || mime.starts_with("video/")
        || matches!(
            mime,
            "application/ogg"
                | "application/mxf"
                | "application/x-matroska"
                | "application/matroska"
                | "application/vnd.ms-asf"
                | "application/vnd.rn-realmedia"
                | "application/x-flac"
        )
}

fn is_archive(mime: &str) -> bool {
    matches!(
        mime.strip_prefix("application/").unwrap_or_default(),
        "zip"
            | "x-zip-compressed"
            | "x-7z-compressed"
            | "x-tar"
            | "x-gtar"
            | "x-compressed-tar"
            | "x-bzip-compressed-tar"
            | "x-bzip2-compressed-tar"
            | "x-bzip1-compressed-tar"
            | "x-xz-compressed-tar"
            | "x-lzma-compressed-tar"
            | "x-lz4-compressed-tar"
            | "x-zstd-compressed-tar"
            | "gzip"
            | "x-gzip"
            | "bzip2"
            | "x-bzip"
            | "x-bzip1"
            | "x-bzip2"
            | "xz"
            | "x-xz"
            | "x-lzma"
            | "zstd"
            | "x-zstd"
            | "x-lz4"
            | "vnd.rar"
            | "x-rar"
            | "x-rar-compressed"
            | "x-cd-image"
            | "x-iso9660-image"
            | "vnd.efi.iso"
            | "vnd.debian.binary-package"
            | "x-deb"
            | "x-debian-package"
            | "x-rpm"
            | "x-redhat-package-manager"
            | "vnd.ms-cab-compressed"
            | "x-cpio"
            | "x-java-archive"
            | "java-archive"
            | "vnd.android.package-archive"
    )
}

fn read_folder(path: &Path, control: &Control) -> Result<Content> {
    let mut names: Vec<String> = Vec::new();
    let mut total = 0;
    let order = |name: &String| (name.starts_with('.'), natural_key(name, false));
    for item in fs::read_dir(path).at(path)? {
        control.check()?;
        names.push(item.at(path)?.file_name().to_string_lossy().into_owned());
        total += 1;
        if names.len() >= NAME_LIMIT * 40 {
            names.sort_by_cached_key(order);
            names.truncate(NAME_LIMIT);
        }
    }
    names.sort_by_cached_key(order);
    names.truncate(NAME_LIMIT);
    Ok(Content::Folder { names, total })
}

fn archive_preview(listing: Result<archive::Listing>) -> Result<Preview> {
    match listing {
        Ok(archive::Listing {
            mut items,
            encrypted,
        }) => {
            let total = items.len();
            items.truncate(ITEM_LIMIT);
            Ok(Preview {
                content: Content::Archive { items, total },
                details: encrypted
                    .then(|| detail("Encrypted", "Yes"))
                    .into_iter()
                    .collect(),
            })
        }
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(Error::PasswordNeeded | Error::WrongPassword) => Ok(Preview {
            content: Content::None,
            details: vec![detail("Encrypted", "Yes")],
        }),
        Err(_) => Ok(Content::None.into()),
    }
}

fn read_text(bytes: &[u8], limit: usize, expected: bool) -> Option<(String, bool)> {
    let truncated = bytes.len() > limit;
    let bytes = &bytes[..bytes.len().min(limit)];
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => decode_wide(rest, u16::from_le_bytes)?,
        [0xFE, 0xFF, rest @ ..] => decode_wide(rest, u16::from_be_bytes)?,
        _ => decode_narrow(
            bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes),
            truncated,
            expected,
        )?,
    };
    Some((clean(&text), truncated))
}

fn decode_wide(bytes: &[u8], join: fn([u8; 2]) -> u16) -> Option<String> {
    let mut units: Vec<u16> = bytes.as_chunks::<2>().0.iter().copied().map(join).collect();
    if units
        .last()
        .is_some_and(|unit| (0xD800..0xDC00).contains(unit))
    {
        units.pop();
    }
    String::from_utf16(&units)
        .ok()
        .filter(|text| !text.contains('\0'))
}

fn decode_narrow(bytes: &[u8], truncated: bool, expected: bool) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).ok()?
        }
        Err(_) if expected => return Some(String::from_utf8_lossy(bytes).into_owned()),
        Err(_) => return None,
    };
    let odd = text
        .bytes()
        .filter(|byte| byte.is_ascii_control() && !b"\t\n\r\x0c\x08\x1b".contains(byte))
        .count();
    (expected || odd * 20 <= text.len()).then(|| text.to_string())
}

fn clean(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '\r' if letters.peek() == Some(&'\n') => {}
            '\r' => cleaned.push('\n'),
            '\n' | '\t' => cleaned.push(letter),
            _ if letter.is_control() => {}
            _ => cleaned.push(letter),
        }
    }
    cleaned
}

fn one_line(text: &str) -> String {
    text.split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn detail(label: &str, value: impl AsRef<str>) -> (String, String) {
    (label.to_string(), one_line(value.as_ref()))
}

fn dimensions(width: u32, height: u32) -> (String, String) {
    detail("Dimensions", format!("{width} × {height}"))
}

fn read_image(path: &Path, mime: &str, control: &Control) -> Option<Preview> {
    let size = if mime.starts_with("image/svg+xml") {
        svg_size(path)
    } else {
        raster_size(path, mime, control).or_else(|| {
            let probe = probe(path, control).ok()??;
            picture_stream(&probe).and_then(stream_size)
        })
    };
    let (width, height) = size?;
    let mut details = vec![dimensions(width, height)];
    details.extend(exif_details(path, control));
    Some(Preview {
        content: Content::Image { width, height },
        details,
    })
}

fn raster_size(path: &Path, mime: &str, control: &Control) -> Option<(u32, u32)> {
    let format = thumbs::built_in_format(mime)?;
    let file = thumbs::open_regular(path).ok()?;
    thumbs::quietly(|| {
        let mut decoder = thumbs::open_image(file, Some(format), control)?;
        Some(thumbs::upright(&mut decoder).1)
    })
}

fn svg_size(path: &Path) -> Option<(u32, u32)> {
    let mut bytes = Vec::new();
    let read = |bytes: &mut Vec<u8>, source: &mut dyn Read| {
        source.take(HEADER_LIMIT).read_to_end(bytes).ok()
    };
    read(&mut bytes, &mut thumbs::open_regular(path).ok()?)?;
    if bytes.starts_with(&[0x1F, 0x8B]) {
        bytes.clear();
        let mut plain = GzDecoder::new(thumbs::open_regular(path).ok()?);
        let _ = read(&mut bytes, &mut plain);
    }
    let mut reader = quick_xml::Reader::from_reader(bytes.as_slice());
    let mut buffer = Vec::new();
    loop {
        match reader.read_event_into(&mut buffer).ok()? {
            Event::Start(tag) | Event::Empty(tag) => {
                return (tag.local_name().as_ref() == "svg")
                    .then(|| svg_tag_size(&tag))
                    .flatten();
            }
            Event::Eof => return None,
            _ => buffer.clear(),
        }
    }
}

fn svg_tag_size(tag: &BytesStart) -> Option<(u32, u32)> {
    let value = |name: &str| Some(tag.try_get_attribute(name).ok()??.value.into_owned());
    let view: Vec<f64> = value("viewBox")
        .unwrap_or_default()
        .split([' ', ',', '\t', '\n', '\r'])
        .filter_map(|number| number.parse().ok())
        .collect();
    let view = match view[..] {
        [_, _, width, height] if width > 0.0 && height > 0.0 => Some((width, height)),
        _ => None,
    };
    let width = value("width").and_then(|text| svg_length(&text));
    let height = value("height").and_then(|text| svg_length(&text));
    let (width, height) = match (width, height, view) {
        (Some(width), Some(height), _) => (width, height),
        (Some(width), None, Some(view)) => (width, width * view.1 / view.0),
        (None, Some(height), Some(view)) => (height * view.0 / view.1, height),
        (None, None, Some(view)) => view,
        _ => return None,
    };
    Some((
        width.round().max(1.0) as u32,
        height.round().max(1.0) as u32,
    ))
}

fn svg_length(text: &str) -> Option<f64> {
    let text = text.trim();
    let split = text
        .find(|letter: char| letter.is_ascii_alphabetic() || letter == '%')
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let scale = match unit.trim() {
        "" | "px" => 1.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        _ => return None,
    };
    let number: f64 = number.trim().parse().ok()?;
    (number > 0.0 && number.is_finite()).then_some(number * scale)
}

fn exif_details(path: &Path, control: &Control) -> Vec<(String, String)> {
    let Ok(file) = thumbs::open_regular(path) else {
        return Vec::new();
    };
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.len() <= EXIF_LIMIT)
    {
        return Vec::new();
    }
    thumbs::quietly(|| {
        let mut source = BufReader::new(thumbs::Watched {
            inner: file,
            control,
        });
        Some(describe_exif(&read_exif(&mut source)?))
    })
    .unwrap_or_default()
}

pub(crate) fn read_exif(source: &mut (impl BufRead + Seek)) -> Option<exif::Exif> {
    exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(source)
        .or_else(|error| error.distill_partial_result(|_| {}))
        .ok()
}

pub(crate) fn exif_text(exif: &exif::Exif, tag: Tag) -> Option<String> {
    match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Ascii(parts) => {
            let text = one_line(&String::from_utf8_lossy(parts.first()?));
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

fn describe_exif(exif: &exif::Exif) -> Vec<(String, String)> {
    let value = |tag| exif.get_field(tag, In::PRIMARY).map(|field| &field.value);
    let text = |tag| exif_text(exif, tag);
    let number = |tag| {
        match value(tag)? {
            Value::Rational(parts) => Some(parts.first()?.to_f64()),
            _ => None,
        }
        .filter(|number| number.is_finite() && *number > 0.0)
    };
    let camera = match (text(Tag::Make), text(Tag::Model)) {
        (Some(make), Some(model)) => {
            Some(if model.to_lowercase().starts_with(&make.to_lowercase()) {
                model
            } else {
                format!("{make} {model}")
            })
        }
        (make, model) => model.or(make),
    };
    let taken = [Tag::DateTimeOriginal, Tag::DateTimeDigitized]
        .into_iter()
        .find_map(|tag| exif_date(&text(tag)?));
    let exposure = number(Tag::ExposureTime).map(|seconds| {
        if seconds < 0.5 {
            format!("1/{} s", (1.0 / seconds).round())
        } else {
            format!("{} s", short_number(seconds))
        }
    });
    let speed = value(Tag::PhotographicSensitivity)
        .and_then(|value| value.get_uint(0))
        .filter(|speed| *speed > 0);
    [
        ("Camera", camera),
        ("Lens", text(Tag::LensModel)),
        ("Taken", taken),
        ("Exposure", exposure),
        (
            "Aperture",
            number(Tag::FNumber).map(|number| format!("f/{}", short_number(number))),
        ),
        ("ISO", speed.map(|speed| speed.to_string())),
        (
            "Focal length",
            number(Tag::FocalLength).map(|length| format!("{} mm", short_number(length))),
        ),
    ]
    .into_iter()
    .filter_map(|(label, value)| Some(detail(label, value?)))
    .collect()
}

pub(crate) fn exif_time(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, "%Y:%m:%d %H:%M:%S")
        .ok()
        .filter(|time| (0..=9999).contains(&time.year()))
}

fn exif_date(text: &str) -> Option<String> {
    Some(exif_time(text)?.format("%Y-%m-%d %H:%M").to_string())
}

fn short_number(number: f64) -> String {
    let text = format!("{number:.1}");
    text.strip_suffix(".0").unwrap_or(&text).to_string()
}

fn ask(
    program: &str,
    arguments: &[&str],
    path: &Path,
    control: &Control,
) -> Result<Option<String>> {
    let Some(program) = process::find_program(program) else {
        return Ok(None);
    };
    match thumbs::run_within(
        Command::new(program)
            .args(arguments)
            .arg(path)
            .env("LC_ALL", "C.UTF-8"),
        control,
        TOOL_TIME,
    ) {
        Ok(output) => Ok(Some(output.stdout_text())),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(_) => Ok(None),
    }
}

const PROBE: [&str; 9] = [
    "-v",
    "error",
    "-protocol_whitelist",
    "file",
    "-print_format",
    "json",
    "-show_format",
    "-show_streams",
    "-i",
];

pub(crate) fn probe(path: &Path, control: &Control) -> Result<Option<Json>> {
    Ok(ask("ffprobe", &PROBE, path, control)?.and_then(|text| serde_json::from_str(&text).ok()))
}

fn streams(probe: &Json) -> impl Iterator<Item = &Json> {
    probe["streams"].as_array().into_iter().flatten()
}

fn picture_stream(probe: &Json) -> Option<&Json> {
    streams(probe).find(|stream| {
        stream["codec_type"] == "video" && stream["disposition"]["attached_pic"] != 1
    })
}

fn stream_size(stream: &Json) -> Option<(u32, u32)> {
    let side = |name: &str| {
        stream[name]
            .as_u64()
            .and_then(|side| u32::try_from(side).ok())
            .filter(|side| *side > 0)
    };
    let (width, height) = (side("width")?, side("height")?);
    let turned = stream["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|data| data["rotation"].as_i64())
        .any(|angle| angle % 180 != 0);
    Some(if turned {
        (height, width)
    } else {
        (width, height)
    })
}

fn media_details(probe: &Json, audio_only: bool) -> Vec<(String, String)> {
    let video = picture_stream(probe).filter(|_| !audio_only);
    let audio = streams(probe).find(|stream| stream["codec_type"] == "audio");
    let number = |value: &Json| {
        value
            .as_str()
            .and_then(|text| text.parse::<f64>().ok())
            .or_else(|| value.as_f64())
            .filter(|number| number.is_finite() && *number > 0.0)
    };
    let format = &probe["format"];
    let codecs: Vec<String> = [video, audio]
        .into_iter()
        .flatten()
        .filter_map(|stream| stream["codec_name"].as_str())
        .map(codec_name)
        .collect();
    let tag = |name: &str| media_tag(probe, name);
    [
        ("Duration", number(&format["duration"]).map(duration)),
        (
            "Dimensions",
            video
                .and_then(stream_size)
                .map(|(width, height)| dimensions(width, height).1),
        ),
        ("Codec", (!codecs.is_empty()).then(|| codecs.join(", "))),
        ("Bitrate", number(&format["bit_rate"]).map(bitrate)),
        ("Title", tag("title")),
        ("Artist", tag("artist")),
        ("Album", tag("album")),
    ]
    .into_iter()
    .filter_map(|(label, value)| Some(detail(label, value?)))
    .collect()
}

pub(crate) fn media_tag(probe: &Json, name: &str) -> Option<String> {
    std::iter::once(&probe["format"])
        .chain(streams(probe))
        .filter_map(|part| part["tags"].as_object())
        .flatten()
        .filter(|(key, _)| key.eq_ignore_ascii_case(name))
        .filter_map(|(_, value)| value.as_str())
        .map(one_line)
        .find(|text| !text.is_empty())
}

fn codec_name(name: &str) -> String {
    match name {
        "h264" => "H.264".into(),
        "hevc" => "H.265".into(),
        "mpeg4" => "MPEG-4".into(),
        "mpeg2video" => "MPEG-2".into(),
        "mpeg1video" => "MPEG-1".into(),
        "theora" => "Theora".into(),
        "opus" => "Opus".into(),
        "vorbis" => "Vorbis".into(),
        "prores" => "ProRes".into(),
        "eac3" => "E-AC-3".into(),
        "ac3" => "AC-3".into(),
        _ if name.starts_with("pcm_") => "PCM".into(),
        _ => name.to_uppercase(),
    }
}

fn duration(seconds: f64) -> String {
    let seconds = seconds.round() as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn bitrate(bits: f64) -> String {
    if bits >= 1_000_000.0 {
        format!("{} Mbit/s", short_number(bits / 1_000_000.0))
    } else {
        format!("{} kbit/s", (bits / 1000.0).round().max(1.0))
    }
}

fn pdf_details(text: &str) -> Vec<(String, String)> {
    let value = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .map(one_line)
            .filter(|value| !value.is_empty())
    };
    [
        ("Pages", value("Pages")),
        ("Title", value("Title")),
        ("Author", value("Author")),
    ]
    .into_iter()
    .filter_map(|(label, value)| Some(detail(label, value?)))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry;
    use exif::experimental::Writer;
    use exif::{Field, Rational};
    use image::codecs::jpeg::JpegEncoder;
    use image::{DynamicImage, ImageEncoder, ImageFormat};
    use std::io::{Cursor, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn read(path: &Path, mime: &str) -> Entry {
        let mut entry = entry::read(path).unwrap();
        entry.mime = mime.into();
        entry
    }

    fn show(path: &Path, mime: &str) -> Preview {
        load(&read(path, mime), &Control::new()).unwrap()
    }

    fn preview(name: &str, mime: &str, bytes: &[u8]) -> Preview {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(name);
        fs::write(&path, bytes).unwrap();
        show(&path, mime)
    }

    fn content(mime: &str, bytes: &[u8]) -> Content {
        preview("file", mime, bytes).content
    }

    fn text(text: &str) -> Content {
        Content::Text(Text {
            text: text.into(),
            ..Text::default()
        })
    }

    fn pairs(details: &[(String, String)]) -> Vec<(&str, &str)> {
        details
            .iter()
            .map(|(label, value)| (label.as_str(), value.as_str()))
            .collect()
    }

    fn filled(count: usize) -> (TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        for number in 0..count {
            fs::write(folder.path().join(format!("f{number:05}")), "").unwrap();
        }
        let path = folder.path().to_path_buf();
        (folder, path)
    }

    fn sample_exif() -> Vec<u8> {
        let ascii = |tag, text: &str| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![text.as_bytes().to_vec()]),
        };
        let ratio = |tag, num, denom| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Rational(vec![Rational { num, denom }]),
        };
        let short = |tag, value| Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Short(vec![value]),
        };
        let fields = [
            ascii(Tag::Make, "Nikon "),
            ascii(Tag::Model, "NIKON D90"),
            ascii(Tag::LensModel, "50mm\tf/1.8"),
            ascii(Tag::DateTimeOriginal, "2023:04:05 12:34:56"),
            ratio(Tag::ExposureTime, 10, 2500),
            ratio(Tag::FNumber, 28, 10),
            ratio(Tag::FocalLength, 50, 1),
            short(Tag::PhotographicSensitivity, 200),
            short(Tag::Orientation, 6),
        ];
        let mut writer = Writer::new();
        for field in &fields {
            writer.push_field(field);
        }
        let mut bytes = Cursor::new(Vec::new());
        writer.write(&mut bytes, false).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn text_is_cleaned() {
        assert_eq!(
            content("text/plain", b"hello\n\tworld\n"),
            text("hello\n\tworld\n")
        );
        assert_eq!(
            content(
                "text/plain",
                b"\xEF\xBB\xBFa\r\nb\rc\x1b[1m\x07\x7f\xC2\x85d"
            ),
            text("a\nb\nc[1md")
        );
        assert_eq!(content("text/plain", "é中🎉".as_bytes()), text("é中🎉"));
        assert_eq!(content("text/plain", b""), text(""));
        assert!(preview("a", "text/plain", b"x").details.is_empty());
    }

    #[test]
    fn text_is_recognised_by_type_or_by_content() {
        for mime in [
            "application/json",
            "application/ld+json",
            "application/xhtml+xml",
            "application/xml",
            "application/toml",
            "application/yaml",
            "application/x-shellscript",
            "application/x-desktop",
            "application/javascript",
        ] {
            assert!(is_text(mime), "{mime}");
            assert_eq!(content(mime, b"caf\xE9"), text("caf\u{fffd}"), "{mime}");
        }
        for mime in [
            "application/octet-stream",
            "video/mp2t",
            "audio/x-mpegurl",
            "image/x-xpixmap-unknown",
            "application/x-unknown",
        ] {
            assert!(!is_text(mime), "{mime}");
            assert_eq!(
                content(mime, b"let a = 1;\n"),
                text("let a = 1;\n"),
                "{mime}"
            );
        }
        assert_eq!(
            content("application/octet-stream", b"caf\xE9"),
            Content::None
        );
    }

    #[test]
    fn binary_files_have_no_text() {
        for bytes in [
            &b"\x7fELF\x02\x01\x01\0\0"[..],
            b"abc\0def",
            b"\x01\x02\x03\x04\x05\x06",
            b"",
        ] {
            assert_eq!(content("application/octet-stream", bytes), Content::None);
        }
        assert_eq!(content("text/plain", b"abc\0def"), Content::None);
        assert_eq!(content("text/plain", b"\x01a"), text("a"));
    }

    #[test]
    fn wide_text_is_decoded() {
        let little: Vec<u8> = "\u{feff}hé🎉\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let big: Vec<u8> = "\u{feff}hé🎉\r\n"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        for bytes in [little.clone(), big] {
            assert_eq!(content("text/plain", &bytes), text("hé🎉\n"));
            assert_eq!(content("application/octet-stream", &bytes), text("hé🎉\n"));
        }
        assert_eq!(
            read_text(&little, 8, true),
            Some(("hé".to_string(), true)),
            "a cut pair is dropped"
        );
        assert_eq!(content("text/plain", b"\xFF\xFE\0\xDCa\0"), Content::None);
        assert_eq!(content("text/plain", b"\xFF\xFE\0\0a\0"), Content::None);
    }

    #[test]
    fn long_text_is_cut_between_letters() {
        let Content::Text(Text {
            text, truncated, ..
        }) = content("text/plain", "x".repeat(TEXT_LIMIT).as_bytes())
        else {
            panic!("no text");
        };
        assert_eq!((text.len(), truncated), (TEXT_LIMIT, false));
        for mime in ["text/plain", "application/octet-stream"] {
            let long = format!("x{}", "é".repeat(TEXT_LIMIT));
            let Content::Text(Text {
                text, truncated, ..
            }) = content(mime, long.as_bytes())
            else {
                panic!("no text");
            };
            assert!(truncated);
            assert_eq!(text.len(), TEXT_LIMIT - 1);
            assert!(long.starts_with(&text));
        }
        assert_eq!(read_text(b"abc\xC3", 8, false), None);
        assert_eq!(read_text(b"abc\xFFdefgh", 6, false), None);
        assert_eq!(read_text(b"abcd", 2, false), Some(("ab".into(), true)));
    }

    #[test]
    fn folders_list_the_first_names_with_hidden_ones_last() {
        let (_guard, path) = filled(0);
        for name in ["b.txt", "A.txt", ".hidden", "a b\n", "c"] {
            fs::write(path.join(name), "").unwrap();
        }
        fs::create_dir(path.join("Folder")).unwrap();
        fs::write(path.join(std::ffi::OsStr::from_bytes(b"z\xff")), "").unwrap();
        assert_eq!(
            show(&path, "inode/directory"),
            Preview {
                content: Content::Folder {
                    names: [
                        "a b\n",
                        "A.txt",
                        "b.txt",
                        "c",
                        "Folder",
                        "z\u{fffd}",
                        ".hidden"
                    ]
                    .map(str::to_string)
                    .to_vec(),
                    total: 7,
                },
                details: Vec::new(),
            }
        );
        let (_guard, empty) = filled(0);
        assert_eq!(
            show(&empty, "inode/directory").content,
            Content::Folder {
                names: Vec::new(),
                total: 0
            }
        );
    }

    #[test]
    fn large_folders_are_limited() {
        for count in [NAME_LIMIT, NAME_LIMIT + 1, NAME_LIMIT * 40 + 7] {
            let (_guard, path) = filled(count);
            let Content::Folder { names, total } = show(&path, "inode/directory").content else {
                panic!("no folder");
            };
            assert_eq!(total, count);
            let expected: Vec<String> = (0..NAME_LIMIT)
                .map(|number| format!("f{number:05}"))
                .collect();
            assert_eq!(names, expected);
        }
    }

    #[test]
    fn links_show_their_target() {
        let (_guard, path) = filled(2);
        let (_other, place) = filled(0);
        let folder = place.join("folder");
        symlink(&path, &folder).unwrap();
        assert!(matches!(
            show(&folder, "inode/directory").content,
            Content::Folder { total: 2, .. }
        ));
        fs::write(path.join("text"), "hi").unwrap();
        let file = place.join("file");
        symlink(path.join("text"), &file).unwrap();
        assert_eq!(show(&file, "text/plain").content, text("hi"));
        let broken = place.join("broken");
        symlink("missing", &broken).unwrap();
        assert_eq!(show(&broken, "text/plain"), Content::None.into());
    }

    #[test]
    fn special_files_are_never_opened() {
        let (_guard, path) = filled(0);
        let fifo = path.join("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        let mut entry = read(&fifo, "text/plain");
        for kind in [
            Kind::Fifo,
            Kind::Socket,
            Kind::CharDevice,
            Kind::BlockDevice,
            Kind::BrokenLink,
        ] {
            entry.kind = kind;
            assert_eq!(load(&entry, &Control::new()).unwrap(), Content::None.into());
        }
        entry.kind = Kind::File;
        assert!(matches!(
            load(&entry, &Control::new()),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn missing_and_locked_files_are_errors() {
        let (_guard, path) = filled(1);
        let file = path.join("f00000");
        let entry = read(&file, "text/plain");
        let folder = read(&path, "inode/directory");
        if !rustix::process::geteuid().is_root() {
            for (entry, path, mode) in [(&entry, &file, 0o600), (&folder, &path, 0o700)] {
                fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
                let result = load(entry, &Control::new());
                fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .ends_with("permission denied")
                );
            }
        }
        fs::remove_file(&file).unwrap();
        fs::remove_dir(&path).unwrap();
        for entry in [entry, folder] {
            assert!(matches!(
                load(&entry, &Control::new()),
                Err(Error::Io { .. })
            ));
        }
    }

    #[test]
    fn cancelled_previews_stop() {
        let (_guard, path) = filled(3);
        let control = Control::new();
        control.cancel();
        for (path, mime) in [
            (path.clone(), "inode/directory"),
            (path.join("f00000"), "text/plain"),
            (path.join("f00001"), "video/mp4"),
        ] {
            let entry = read(&path, mime);
            assert!(matches!(load(&entry, &control), Err(Error::Cancelled)));
            if entry.kind == Kind::Directory {
                assert!(matches!(
                    read_folder(&path, &control),
                    Err(Error::Cancelled)
                ));
            }
        }
        assert!(matches!(
            ask("sh", &["-c", "sleep 30"], Path::new("x"), &control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn images_give_their_dimensions() {
        for (mime, format) in [
            ("image/png", ImageFormat::Png),
            ("image/gif", ImageFormat::Gif),
            ("image/bmp", ImageFormat::Bmp),
            ("image/webp", ImageFormat::WebP),
            ("image/tiff", ImageFormat::Tiff),
            ("image/x-tga", ImageFormat::Tga),
        ] {
            let mut bytes = Cursor::new(Vec::new());
            DynamicImage::new_rgba8(30, 20)
                .write_to(&mut bytes, format)
                .unwrap();
            let preview = preview("file", mime, &bytes.into_inner());
            assert_eq!(
                preview.content,
                Content::Image {
                    width: 30,
                    height: 20
                },
                "{mime}"
            );
            assert_eq!(pairs(&preview.details), [("Dimensions", "30 × 20")]);
        }
        assert_eq!(
            preview("file", "image/png", b"\x89PNG\r\n\x1a\nbroken\0"),
            Content::None.into()
        );
    }

    #[test]
    fn only_the_header_of_an_image_is_needed() {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(500, 400)
            .write_to(&mut bytes, ImageFormat::Bmp)
            .unwrap();
        assert_eq!(
            content("image/bmp", &bytes.into_inner()[..100]),
            Content::Image {
                width: 500,
                height: 400
            }
        );
    }

    #[test]
    fn photos_give_the_camera_settings() {
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new(&mut bytes);
        encoder.set_exif_metadata(sample_exif()).unwrap();
        encoder
            .encode_image(&DynamicImage::new_rgb8(30, 20))
            .unwrap();
        let preview = preview("a.jpg", "image/jpeg", &bytes);
        assert_eq!(
            preview.content,
            Content::Image {
                width: 20,
                height: 30
            }
        );
        assert_eq!(
            pairs(&preview.details),
            [
                ("Dimensions", "20 × 30"),
                ("Camera", "NIKON D90"),
                ("Lens", "50mm f/1.8"),
                ("Taken", "2023-04-05 12:34"),
                ("Exposure", "1/250 s"),
                ("Aperture", "f/2.8"),
                ("ISO", "200"),
                ("Focal length", "50 mm"),
            ]
        );
    }

    #[test]
    fn exif_dates_and_numbers_are_formatted() {
        assert_eq!(exif_date("0000:00:00 00:00:00"), None);
        assert_eq!(exif_date("    :  :     :  :  "), None);
        assert_eq!(
            exif_date("1999:12:31 23:59:59").as_deref(),
            Some("1999-12-31 23:59")
        );
        assert_eq!(short_number(2.0), "2");
        assert_eq!(short_number(2.84), "2.8");
        assert_eq!(short_number(10.0), "10");
    }

    #[test]
    fn vector_images_give_their_dimensions() {
        let size = |attributes: &str| {
            let text = format!("<?xml version=\"1.0\"?>\n<svg:svg {attributes}><a/></svg:svg>");
            match content("image/svg+xml", text.as_bytes()) {
                Content::Image { width, height } => Some((width, height)),
                Content::Text(Text { text, .. }) => {
                    assert!(text.contains("svg"));
                    None
                }
                other => panic!("{other:?}"),
            }
        };
        for (attributes, expected) in [
            ("width='30' height='20'", Some((30, 20))),
            ("width='30px' height=' 20.4 px'", Some((30, 20))),
            ("width='1in' height='2.54cm'", Some((96, 96))),
            ("width='72pt' height='6pc'", Some((96, 96))),
            ("width='25.4mm' height='0.1'", Some((96, 1))),
            ("viewBox='0 0 48 24'", Some((48, 24))),
            (
                "viewBox='0,0,48,24' width='100%' height='100%'",
                Some((48, 24)),
            ),
            ("viewBox='0 0 48 24' width='96'", Some((96, 48))),
            ("viewBox='0 0 48 24' height='96'", Some((192, 96))),
            ("width='30'", None),
            ("viewBox='0 0 0 0'", None),
            ("width='-3' height='x'", None),
            ("", None),
        ] {
            assert_eq!(size(attributes), expected, "{attributes}");
        }
        let mut squeezed = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        squeezed
            .write_all(b"<svg viewBox='0 0 5 6'></svg>")
            .unwrap();
        assert_eq!(
            content("image/svg+xml-compressed", &squeezed.finish().unwrap()),
            Content::Image {
                width: 5,
                height: 6
            }
        );
        let Content::Text(html) = content("image/svg+xml", b"<html/>") else {
            panic!("no text");
        };
        assert_eq!(html.text, "<html/>");
        assert_eq!(content("image/svg+xml", b"just words"), text("just words"));
    }

    #[test]
    fn archives_are_recognised_by_type() {
        for mime in [
            "application/zip",
            "application/x-7z-compressed",
            "application/x-compressed-tar",
            "application/x-xz-compressed-tar",
            "application/x-zstd-compressed-tar",
            "application/gzip",
            "application/zstd",
            "application/vnd.rar",
            "application/x-cd-image",
            "application/vnd.debian.binary-package",
            "application/x-rpm",
            "application/vnd.ms-cab-compressed",
            "application/x-cpio",
            "application/x-java-archive",
        ] {
            assert!(is_archive(mime), "{mime}");
        }
        for mime in ["zip", "text/zip", "application/pdf", "application/", ""] {
            assert!(!is_archive(mime), "{mime}");
        }
    }

    #[test]
    fn archive_listings_are_limited_and_never_fail() {
        let item = |number: usize| archive::Item {
            path: format!("{number}"),
            size: 1,
            modified: None,
            is_dir: false,
        };
        let preview = archive_preview(Ok(archive::Listing {
            items: (0..450).map(item).collect(),
            encrypted: false,
        }))
        .unwrap();
        let Content::Archive { items, total } = preview.content else {
            panic!("no archive");
        };
        assert_eq!((items.len(), total), (ITEM_LIMIT, 450));
        assert_eq!(items[199], item(199));
        for error in [Error::PasswordNeeded, Error::WrongPassword] {
            let preview = archive_preview(Err(error)).unwrap();
            assert_eq!(preview.content, Content::None);
            assert_eq!(pairs(&preview.details), [("Encrypted", "Yes")]);
        }
        for error in [
            Error::MissingProgram("7z".into()),
            Error::Invalid("broken".into()),
        ] {
            assert_eq!(archive_preview(Err(error)).unwrap(), Content::None.into());
        }
        assert!(matches!(
            archive_preview(Err(Error::Cancelled)),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn media_details_are_read_from_the_probe() {
        let probe = serde_json::json!({
            "streams": [
                {"codec_type": "audio", "codec_name": "aac"},
                {"codec_type": "video", "codec_name": "png", "width": 9, "height": 9,
                 "disposition": {"attached_pic": 1}},
                {"codec_type": "video", "codec_name": "h264", "width": 1920, "height": 1080,
                 "disposition": {"attached_pic": 0},
                 "side_data_list": [{"side_data_type": "x"}, {"rotation": -90}]},
                {"codec_type": "audio", "codec_name": "opus"},
            ],
            "format": {"duration": "3725.6", "bit_rate": "5260000",
                       "tags": {"TITLE": "A\n title ", "artist": " ", "album": "Best"}}
        });
        assert_eq!(
            pairs(&media_details(&probe, false)),
            [
                ("Duration", "1:02:06"),
                ("Dimensions", "1080 × 1920"),
                ("Codec", "H.264, AAC"),
                ("Bitrate", "5.3 Mbit/s"),
                ("Title", "A title"),
                ("Album", "Best"),
            ]
        );
        assert_eq!(
            pairs(&media_details(&probe, true)),
            [
                ("Duration", "1:02:06"),
                ("Codec", "AAC"),
                ("Bitrate", "5.3 Mbit/s"),
                ("Title", "A title"),
                ("Album", "Best"),
            ]
        );
        let tagged = serde_json::json!({
            "streams": [{"codec_type": "audio", "codec_name": "vorbis",
                         "tags": {"Artist": "Me"}}],
            "format": {"duration": "N/A", "bit_rate": 0}
        });
        assert_eq!(
            pairs(&media_details(&tagged, true)),
            [("Codec", "Vorbis"), ("Artist", "Me")]
        );
        for empty in ["{}", "[]", "null", r#"{"streams":3,"format":[]}"#] {
            let probe = serde_json::from_str(empty).unwrap();
            assert!(media_details(&probe, false).is_empty(), "{empty}");
        }
    }

    #[test]
    fn times_rates_and_codecs_are_formatted() {
        for (seconds, expected) in [
            (0.2, "0:00"),
            (59.6, "1:00"),
            (61.0, "1:01"),
            (3600.0, "1:00:00"),
            (360_000.0, "100:00:00"),
        ] {
            assert_eq!(duration(seconds), expected);
        }
        for (bits, expected) in [
            (320_000.0, "320 kbit/s"),
            (10.0, "1 kbit/s"),
            (1_000_000.0, "1 Mbit/s"),
            (12_340_000.0, "12.3 Mbit/s"),
        ] {
            assert_eq!(bitrate(bits), expected);
        }
        for (name, expected) in [
            ("hevc", "H.265"),
            ("av1", "AV1"),
            ("pcm_s16le", "PCM"),
            ("flac", "FLAC"),
        ] {
            assert_eq!(codec_name(name), expected);
        }
    }

    #[test]
    fn sound_files_are_probed() {
        if process::find_program("ffprobe").is_none() {
            return;
        }
        let rate = 8000u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + rate).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend(rate.to_le_bytes());
        bytes.extend(rate.to_le_bytes());
        bytes.extend(b"\x01\0\x08\0data");
        bytes.extend(rate.to_le_bytes());
        bytes.extend(vec![0; rate as usize]);
        let sound = preview("-a: b%03d.wav", "audio/x-wav", &bytes);
        assert_eq!(sound.content, Content::None);
        assert_eq!(
            pairs(&sound.details)[..2],
            [("Duration", "0:01"), ("Codec", "PCM")]
        );
        assert_eq!(
            preview("a.mp3", "audio/mpeg", b"\0\0\0broken"),
            Content::None.into()
        );
    }

    #[test]
    fn pdf_details_are_parsed() {
        let text = "Title:           My\tReport \nAuthor:\nCreator: x\nPages:           12\n\
                    Page size:       595 x 842 pts (A4)\n";
        assert_eq!(
            pairs(&pdf_details(text)),
            [("Pages", "12"), ("Title", "My Report")]
        );
        assert!(pdf_details("").is_empty());
    }

    #[test]
    fn pdf_files_give_their_page_count() {
        let broken = preview("a.pdf", "application/pdf", b"%PDF-1.4 text only");
        assert_eq!(broken, Content::None.into());
        if process::find_program("pdfinfo").is_none() {
            return;
        }
        let pdf = preview(
            "-a b.pdf",
            "application/pdf",
            b"%PDF-1.1\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
              2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
              3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 200]>>endobj\n\
              trailer<</Root 1 0 R>>\n",
        );
        assert_eq!(pairs(&pdf.details), [("Pages", "1")]);
    }

    #[test]
    fn missing_tools_are_no_error() {
        let answer = ask(
            "zestfiles-no-such-program",
            &[],
            Path::new("/x"),
            &Control::new(),
        );
        assert_eq!(answer.unwrap(), None);
        let failed = ask("false", &[], Path::new("/x"), &Control::new());
        assert_eq!(failed.unwrap(), None);
    }

    #[test]
    fn damaged_files_are_described_without_a_crash() {
        let exif = sample_exif();
        crate::damage::damaged(&[&exif], 3000, |bytes| {
            let reader = exif::Reader::new();
            if let Ok(exif) = reader.read_raw(bytes.to_vec()) {
                describe_exif(&exif);
            }
        });
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.svg");
        let svg = "<?xml version=\"1.0\"?><!DOCTYPE svg [<!ENTITY a \"9\">]>\
                   <svg width=\"1e3mm\" height=\"50%\" viewBox=\"0,0 &a;0 -20\"/>";
        crate::damage::damaged_text(
            &[svg, "<svg viewBox='0 0 1e-300 1e300' width='1in'/>"],
            3000,
            |text| {
                fs::write(&path, text).unwrap();
                if let Some((width, height)) = svg_size(&path) {
                    assert!(width > 0 && height > 0);
                }
                pdf_details(text);
                for limit in [0, 1, 7, 4096] {
                    for expected in [true, false] {
                        read_text(text.as_bytes(), limit, expected);
                    }
                }
            },
        );
        let probe = r#"{"streams":[{"codec_type":"video","codec_name":"h264","width":-1,"height":1e9,
            "sample_aspect_ratio":"0:0","side_data_list":[{"rotation":-90}],"disposition":{"attached_pic":1}},
            {"codec_type":"audio","tags":{"TITLE":"x"}}],"format":{"duration":"1e300","bit_rate":"NaN"}}"#;
        crate::damage::damaged_text(&[probe], 3000, |text| {
            if let Ok(probe) = serde_json::from_str(text) {
                media_details(&probe, false);
                media_details(&probe, true);
            }
        });
    }

    #[test]
    fn media_files_may_name_only_other_files() {
        let limited = PROBE
            .windows(2)
            .any(|pair| pair == ["-protocol_whitelist", "file"]);
        assert!(limited, "{PROBE:?}");
        assert_eq!(PROBE.last(), Some(&"-i"));
    }

    #[test]
    fn a_long_text_is_cut() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.txt");
        fs::write(&path, "0123456789abcde\n".repeat(10_000)).unwrap();
        let entry = crate::entry::read(&path).unwrap();
        let preview = load(&entry, &Control::default()).unwrap();
        let Content::Text(Text {
            text, truncated, ..
        }) = preview.content
        else {
            panic!("{preview:?}");
        };
        assert!(truncated);
        assert_eq!(text.len(), 64 * 1024);
    }

    #[test]
    fn details_of_huge_pictures_are_not_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.tif");
        fs::write(&path, sample_exif()).unwrap();
        let control = Control::default();
        assert!(!exif_details(&path, &control).is_empty());
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_len(EXIF_LIMIT + 1).unwrap();
        assert!(exif_details(&path, &control).is_empty());
    }
}
