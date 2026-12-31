use crate::{Control, Entry, Error, IoContext, Kind, Result, places, process};
use flate2::read::ZlibDecoder;
use font::Sample;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use md5::{Digest, Md5};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, BufReader, Cursor, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub mod font;
pub mod large;

const PROGRAM_TIME: Duration = Duration::from_secs(20);
const PROGRAM_MEMORY: u64 = 4 << 30;
const MAX_SIDE: u32 = 65_535;
const MAX_ALLOC: u64 = 512 * 1024 * 1024;
const MAX_FILE: u64 = 512 * 1024 * 1024;
const HEAVY: u64 = 64 * 1024 * 1024;
const MAX_THUMBNAIL_FILE: u64 = 32 * 1024 * 1024;
const MAX_TEXT: u64 = 64 * 1024;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const FAIL_FOLDER: &str = concat!("zestfiles-", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    Normal,
    Large,
    XLarge,
    XxLarge,
}

impl Size {
    pub const ALL: [Size; 4] = [Self::Normal, Self::Large, Self::XLarge, Self::XxLarge];

    pub fn for_pixels(pixels: u32) -> Self {
        match pixels {
            0..=128 => Self::Normal,
            129..=256 => Self::Large,
            257..=512 => Self::XLarge,
            _ => Self::XxLarge,
        }
    }

    pub fn pixels(self) -> u32 {
        match self {
            Self::Normal => 128,
            Self::Large => 256,
            Self::XLarge => 512,
            Self::XxLarge => 1024,
        }
    }

    pub fn folder(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Large => "large",
            Self::XLarge => "x-large",
            Self::XxLarge => "xx-large",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Thumbnailer {
    pub cache: PathBuf,
    pub programs: Vec<Program>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub exec: String,
    pub mimes: Vec<String>,
}

impl Program {
    pub fn handles(&self, mime: &str) -> bool {
        self.mimes.iter().any(|pattern| {
            if pattern.contains(['*', '?']) {
                wildcard(pattern.as_bytes(), mime.as_bytes())
            } else {
                pattern.eq_ignore_ascii_case(mime)
            }
        })
    }
}

impl Thumbnailer {
    pub fn system() -> Self {
        let mut folders = vec![places::data_dir()];
        folders.extend(places::system_data_dirs());
        let folders: Vec<PathBuf> = folders
            .iter()
            .map(|folder| folder.join("thumbnailers"))
            .collect();
        Self::from_folders(places::cache_dir().join("thumbnails"), &folders, &|name| {
            process::find_program(name).is_some()
        })
    }

    pub fn from_folders(
        cache: PathBuf,
        folders: &[PathBuf],
        installed: &dyn Fn(&str) -> bool,
    ) -> Self {
        let mut programs = read_programs(folders, installed);
        programs.extend(
            [
                (
                    "pdftoppm",
                    "-f 1 -l 1 -singlefile -png -scale-to %s %i",
                    &["application/pdf"][..],
                ),
                (
                    "rsvg-convert",
                    "--width %s --height %s --keep-aspect-ratio --format png --output %o %i",
                    &["image/svg+xml", "image/svg+xml-compressed"][..],
                ),
            ]
            .into_iter()
            .filter(|(name, _, _)| installed(name))
            .map(|(name, arguments, mimes)| Program {
                exec: format!("{name} {arguments}"),
                mimes: mimes.iter().map(|mime| mime.to_string()).collect(),
            }),
        );
        Self { cache, programs }
    }

    pub fn supports(&self, mime: &str) -> bool {
        is_built_in(mime)
            || font::is_font(mime)
            || self.programs.iter().any(|program| program.handles(mime))
    }

    pub fn cached(&self, entry: &Entry, size: Size) -> Option<PathBuf> {
        if entry.kind != Kind::File || self.holds(&entry.path) {
            return None;
        }
        self.lookup(&file_uri(&entry.path), seconds(entry.modified?), size)
    }

    pub fn has_failed(&self, entry: &Entry) -> bool {
        entry.modified.is_some_and(|modified| {
            let uri = file_uri(&entry.path);
            is_current(&self.fail_path(&uri), &uri, seconds(modified))
        })
    }

    pub fn create(&self, entry: &Entry, size: Size, control: &Control) -> Result<PathBuf> {
        control.check()?;
        let path = std::path::absolute(&entry.path).at(&entry.path)?;
        if !self.supports(&entry.mime) {
            return Err(Error::Invalid("This type of file has no thumbnail.".into()));
        }
        let metadata = open_regular(&path)?.metadata().at(&path)?;
        if self.holds(&path) {
            return Err(Error::Invalid(
                "Files in the thumbnail folder have no thumbnail.".into(),
            ));
        }
        let uri = file_uri(&path);
        let modified = seconds(metadata.modified().at(&path)?);
        if let Some(found) = self.lookup(&uri, modified, size) {
            return Ok(found);
        }
        let failed = self.fail_path(&uri);
        if is_current(&failed, &uri, modified) {
            return Err(Error::Invalid(
                "No thumbnail could be made of this file.".into(),
            ));
        }
        let mut facts = vec![
            ("Thumb::URI", uri.clone()),
            ("Thumb::MTime", modified.to_string()),
            ("Thumb::Size", metadata.len().to_string()),
            ("Thumb::Mimetype", entry.mime.to_string()),
            ("Software", "zestfiles".to_string()),
        ];
        let folder = self.cache.join(size.folder());
        private_folder(&folder)?;
        match self.draw(&path, &uri, &entry.mime, size.pixels(), &folder, control) {
            Ok(picture) => {
                if let Some((width, height)) = picture.original {
                    facts.push(("Thumb::Image::Width", width.to_string()));
                    facts.push(("Thumb::Image::Height", height.to_string()));
                }
                let target = folder.join(file_name(&uri));
                store(&target, &picture.image, &facts)?;
                Ok(target)
            }
            Err(error) => {
                if matches!(error, Error::Invalid(_) | Error::Command { .. }) {
                    let _ = mark_failed(&failed, &facts);
                }
                Err(error)
            }
        }
    }

    fn holds(&self, path: &Path) -> bool {
        path.starts_with(&self.cache)
            || match (fs::canonicalize(path), fs::canonicalize(&self.cache)) {
                (Ok(path), Ok(cache)) => path.starts_with(cache),
                _ => false,
            }
    }

    fn lookup(&self, uri: &str, modified: i64, size: Size) -> Option<PathBuf> {
        let name = file_name(uri);
        Size::ALL
            .iter()
            .filter(|other| other.pixels() >= size.pixels())
            .map(|other| self.cache.join(other.folder()).join(&name))
            .find(|path| is_current(path, uri, modified))
    }

    fn fail_path(&self, uri: &str) -> PathBuf {
        self.cache
            .join("fail")
            .join(FAIL_FOLDER)
            .join(file_name(uri))
    }

    fn draw(
        &self,
        path: &Path,
        uri: &str,
        mime: &str,
        pixels: u32,
        folder: &Path,
        control: &Control,
    ) -> Result<Picture> {
        let mut failure = None;
        if is_built_in(mime) {
            match decode(open_regular(path)?, built_in_format(mime), pixels, control) {
                Ok(picture) => return Ok(picture),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => failure = Some(error),
            }
        }
        if font::is_font(mime) {
            match font::draw(open_regular(path)?, Sample::Letters, pixels) {
                Some(image) => {
                    return Ok(Picture {
                        image,
                        original: None,
                    });
                }
                None => failure = Some(Error::Invalid("This font cannot be read.".into())),
            }
            control.check()?;
        }
        let started = Instant::now();
        for program in self.programs.iter().filter(|program| program.handles(mime)) {
            match render(program, path, uri, pixels, folder, control) {
                Ok(image) => {
                    return Ok(Picture {
                        image,
                        original: None,
                    });
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
            if started.elapsed() >= PROGRAM_TIME {
                break;
            }
        }
        Err(failure
            .unwrap_or_else(|| Error::Invalid("No thumbnail could be made of this file.".into())))
    }
}

struct Picture {
    image: DynamicImage,
    original: Option<(u32, u32)>,
}

fn wildcard(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|start| wildcard(rest, &text[start..])),
        Some((b'?', rest)) => !text.is_empty() && wildcard(rest, &text[1..]),
        Some((byte, rest)) => text
            .split_first()
            .is_some_and(|(first, text)| first.eq_ignore_ascii_case(byte) && wildcard(rest, text)),
    }
}

pub(crate) fn built_in_format(mime: &str) -> Option<ImageFormat> {
    ImageFormat::from_mime_type(mime)
        .or(match mime {
            "image/apng" | "image/vnd.mozilla.apng" => Some(ImageFormat::Png),
            "image/jpg" | "image/pjpeg" => Some(ImageFormat::Jpeg),
            "image/x-bmp" | "image/x-ms-bmp" => Some(ImageFormat::Bmp),
            "image/ico" | "image/x-ico" => Some(ImageFormat::Ico),
            "image/qoi" => Some(ImageFormat::Qoi),
            _ => None,
        })
        .filter(|format| format.reading_enabled() && *format != ImageFormat::Avif)
}

fn is_built_in(mime: &str) -> bool {
    built_in_format(mime).is_some()
}

fn read_programs(folders: &[PathBuf], installed: &dyn Fn(&str) -> bool) -> Vec<Program> {
    let mut known = Vec::new();
    let mut programs = Vec::new();
    for folder in folders {
        let mut files: Vec<PathBuf> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|item| item.path())
            .filter(|path| path.extension().is_some_and(|name| name == "thumbnailer"))
            .collect();
        files.sort();
        for file in files {
            let name = file.file_name().map(OsStr::to_os_string);
            if known.contains(&name) {
                continue;
            }
            known.push(name);
            if let Ok(text) = fs::read(&file) {
                programs.extend(parse_thumbnailer(
                    &String::from_utf8_lossy(&text),
                    installed,
                ));
            }
        }
    }
    programs
}

pub fn parse_thumbnailer(text: &str, installed: &dyn Fn(&str) -> bool) -> Option<Program> {
    let mut inside = false;
    let mut exec = None;
    let mut needs = None;
    let mut mimes = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Thumbnailer Entry]";
        } else if let Some((key, value)) = line.split_once('=').filter(|_| inside) {
            let value = value.trim();
            match key.trim() {
                "Exec" => exec = Some(value),
                "TryExec" => needs = Some(value),
                "MimeType" => mimes.extend(
                    value
                        .split(';')
                        .map(|mime| mime.trim().to_ascii_lowercase())
                        .filter(|mime| !mime.is_empty()),
                ),
                _ => {}
            }
        }
    }
    let exec = exec?;
    let words = split_words(exec)?;
    let ready = !mimes.is_empty()
        && needs.is_none_or(|name| name.is_empty() || installed(name))
        && installed(words.first()?);
    ready.then(|| Program {
        exec: exec.to_string(),
        mimes,
    })
}

fn split_words(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match (quote, letter) {
            (Some(open), _) if letter == open => quote = None,
            (Some('\''), _) => word.get_or_insert_default().push(letter),
            (Some(_), '\\') => {
                let next = letters.next()?;
                let word = word.get_or_insert_default();
                if !matches!(next, '"' | '\\' | '$' | '`') {
                    word.push('\\');
                }
                word.push(next);
            }
            (None, '\\') => word.get_or_insert_default().push(letters.next()?),
            (None, '\'' | '"') => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            (None, _) if letter.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    (quote.is_none() && !words.is_empty()).then_some(words)
}

fn fill_word(word: &str, path: &Path, uri: &str, output: &Path, pixels: u32) -> OsString {
    let mut filled = Vec::new();
    let mut bytes = word.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            filled.push(byte);
            continue;
        }
        match bytes.next() {
            Some(b'i') => filled.extend(path.as_os_str().as_bytes()),
            Some(b'u') => filled.extend(uri.as_bytes()),
            Some(b'o') => filled.extend(output.as_os_str().as_bytes()),
            Some(b's') => filled.extend(pixels.to_string().as_bytes()),
            Some(b'%') | None => filled.push(b'%'),
            Some(other) => filled.extend([b'%', other]),
        }
    }
    OsString::from_vec(filled)
}

fn render(
    program: &Program,
    path: &Path,
    uri: &str,
    pixels: u32,
    folder: &Path,
    control: &Control,
) -> Result<DynamicImage> {
    let words = split_words(&program.exec)
        .ok_or_else(|| Error::Invalid(format!("The command is not valid: {}", program.exec)))?;
    let output = tempfile::Builder::new()
        .prefix(".zestfiles-")
        .suffix(".png")
        .tempfile_in(folder)
        .at(folder)?;
    let mut filled = words
        .iter()
        .map(|word| fill_word(word, path, uri, output.path(), pixels));
    let mut command = Command::new(filled.next().unwrap_or_default());
    command.args(filled);
    let printed = run_within(&mut command, control, PROGRAM_TIME)?.stdout;
    let picture = if words.iter().any(|word| word.contains("%o")) {
        open_regular(output.path()).and_then(|file| decode(file, None, pixels, control))
    } else {
        decode(Cursor::new(printed), None, pixels, control)
    };
    match picture {
        Ok(picture) => Ok(picture.image),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(_) => Err(Error::Command {
            program: words.first().cloned().unwrap_or_default(),
            message: "made no picture".into(),
        }),
    }
}

pub(crate) fn run_within(
    command: &mut Command,
    control: &Control,
    limit: Duration,
) -> Result<process::Output> {
    let program = Path::new(command.get_program())
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let inner = Control::new();
    let (finished, waiting) = mpsc::channel::<()>();
    let (result, late) = thread::scope(|scope| {
        let watched = &inner;
        let watcher = scope.spawn(move || {
            let step = Duration::from_millis(20);
            let mut used = Duration::ZERO;
            loop {
                let before = Instant::now();
                if waiting.recv_timeout(step) != Err(mpsc::RecvTimeoutError::Timeout) {
                    return false;
                }
                if control.is_cancelled() {
                    watched.cancel();
                    return false;
                }
                if control.is_paused() {
                    watched.pause();
                    continue;
                }
                watched.resume();
                used += before.elapsed();
                if used >= limit {
                    watched.cancel();
                    return true;
                }
            }
        });
        let limits = process::Limits {
            data: Some(PROGRAM_MEMORY),
            ..process::Limits::default()
        };
        let result = process::run_limited(command, &inner, limits);
        drop(finished);
        (result, watcher.join().unwrap_or(false))
    });
    match result {
        Err(Error::Cancelled) if late => Err(Error::Command {
            program,
            message: "took too long".into(),
        }),
        other => other,
    }
}

pub(crate) struct Watched<'a, R> {
    pub inner: R,
    pub control: &'a Control,
}

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.control.check().map_err(io::Error::other)?;
        self.inner.read(buffer)
    }
}

impl<R: Seek> Seek for Watched<'_, R> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}

pub(crate) fn open_regular(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .at(path)?;
    if file.metadata().at(path)?.is_file() {
        Ok(file)
    } else {
        Err(Error::Invalid(format!(
            "{} is not a regular file.",
            path.display()
        )))
    }
}

pub(crate) fn quietly<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok().flatten()
}

pub(crate) fn open_image<'a, R: Read + Seek + 'a>(
    mut source: R,
    format: Option<ImageFormat>,
    control: &'a Control,
) -> Option<impl ImageDecoder + 'a> {
    let length = source.seek(SeekFrom::End(0)).ok()?;
    source.rewind().ok()?;
    if length > MAX_FILE {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = ImageReader::new(BufReader::new(Watched {
        inner: source,
        control,
    }));
    if let Some(format) = format {
        reader.set_format(format);
    }
    reader.limits(limits);
    let decoder = reader.with_guessed_format().ok()?.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    (width > 0 && height > 0).then_some(decoder)
}

pub(crate) fn upright(decoder: &mut impl ImageDecoder) -> (Orientation, (u32, u32)) {
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let (width, height) = decoder.dimensions();
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (orientation, (height, width)),
        _ => (orientation, (width, height)),
    }
}

fn decode<R: Read + Seek>(
    source: R,
    format: Option<ImageFormat>,
    pixels: u32,
    control: &Control,
) -> Result<Picture> {
    static TURN: Mutex<()> = Mutex::new(());
    let picture = quietly(|| {
        let mut decoder = open_image(source, format, control)?;
        let (orientation, original) = upright(&mut decoder);
        let bytes = decoder.total_bytes();
        if bytes > MAX_ALLOC {
            return None;
        }
        let _turn = (bytes > HEAVY).then(|| TURN.lock().unwrap_or_else(PoisonError::into_inner));
        control.check().ok()?;
        let image = DynamicImage::from_decoder(decoder).ok()?;
        control.check().ok()?;
        let mut image = shrink(image, pixels);
        image.apply_orientation(orientation);
        Some(Picture {
            image,
            original: Some(original),
        })
    });
    control.check()?;
    picture.ok_or_else(|| Error::Invalid("The image could not be read.".into()))
}

fn shrink(image: DynamicImage, pixels: u32) -> DynamicImage {
    let longest = image.width().max(image.height());
    let alpha = image.has_alpha();
    if longest <= pixels {
        return if alpha {
            image.into_rgba8().into()
        } else {
            image.into_rgb8().into()
        };
    }
    let mut image = if alpha {
        let mut image = image.into_rgba8();
        multiply_alpha(&mut image);
        image.into()
    } else {
        image
    };
    if longest > pixels * 2 {
        image = image.thumbnail(pixels * 2, pixels * 2);
    }
    image = image.resize(pixels, pixels, FilterType::CatmullRom);
    if alpha {
        let mut image = image.into_rgba8();
        divide_alpha(&mut image);
        image.into()
    } else {
        image.into_rgb8().into()
    }
}

fn multiply_alpha(image: &mut RgbaImage) {
    for pixel in image.pixels_mut().filter(|pixel| pixel.0[3] != 255) {
        let alpha = u16::from(pixel.0[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
}

fn divide_alpha(image: &mut RgbaImage) {
    for pixel in image.pixels_mut().filter(|pixel| pixel.0[3] != 255) {
        let alpha = u16::from(pixel.0[3]);
        for channel in &mut pixel.0[..3] {
            *channel = (u16::from(*channel) * 255 + alpha / 2)
                .checked_div(alpha)
                .unwrap_or(0)
                .min(255) as u8;
        }
    }
}

pub fn file_uri(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"!$&'()*+,-./:=@_~".contains(byte) {
            uri.push(char::from(*byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

pub fn file_name(uri: &str) -> String {
    let mut name = String::with_capacity(36);
    for byte in Md5::digest(uri.as_bytes()) {
        let _ = write!(name, "{byte:02x}");
    }
    name.push_str(".png");
    name
}

fn seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_secs() as i64,
        Err(before) => {
            let before = before.duration();
            -(before.as_secs() as i64) - i64::from(before.subsec_nanos() > 0)
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Stamp {
    uri: Option<String>,
    modified: Option<i64>,
}

fn is_current(path: &Path, uri: &str, modified: i64) -> bool {
    let read = || {
        let file = open_regular(path).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_THUMBNAIL_FILE).read_to_end(&mut bytes).ok()?;
        read_stamp(&bytes)
    };
    read()
        .is_some_and(|stamp| stamp.uri.as_deref() == Some(uri) && stamp.modified == Some(modified))
}

fn read_stamp(png: &[u8]) -> Option<Stamp> {
    let mut rest = png.strip_prefix(PNG_SIGNATURE)?;
    let mut stamp = Stamp::default();
    loop {
        let (length, after) = rest.split_first_chunk::<4>()?;
        let (kind, after) = after.split_first_chunk::<4>()?;
        let (data, after) = after.split_at_checked(u32::from_be_bytes(*length) as usize)?;
        let (_, after) = after.split_first_chunk::<4>()?;
        if kind == b"IEND" {
            return Some(stamp);
        }
        rest = after;
        match read_text(kind, data) {
            Some(("Thumb::URI", text)) => stamp.uri = Some(text),
            Some(("Thumb::MTime", text)) => {
                stamp.modified = text.trim().split('.').next()?.parse().ok();
            }
            _ => {}
        }
    }
}

fn read_text<'a>(kind: &[u8; 4], data: &'a [u8]) -> Option<(&'a str, String)> {
    let cut = |data: &'a [u8]| {
        let end = data.iter().position(|byte| *byte == 0)?;
        Some((&data[..end], &data[end + 1..]))
    };
    let compressed = match kind {
        b"tEXt" => false,
        b"zTXt" | b"iTXt" => true,
        _ => return None,
    };
    let (key, rest) = cut(data)?;
    let key = std::str::from_utf8(key)
        .ok()
        .filter(|key| key.starts_with("Thumb::"))?;
    let (compressed, text) = if kind == b"iTXt" {
        let ([flag, _], rest) = rest.split_first_chunk::<2>()?;
        (*flag == 1, cut(cut(rest)?.1)?.1)
    } else if compressed {
        (true, rest.get(1..)?)
    } else {
        (false, rest)
    };
    let mut plain = Vec::new();
    if compressed {
        ZlibDecoder::new(text)
            .take(MAX_TEXT)
            .read_to_end(&mut plain)
            .ok()?;
    } else {
        plain.extend(text);
    }
    Some((key, String::from_utf8_lossy(&plain).into_owned()))
}

fn private_folder(path: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .at(path)
}

fn mark_failed(target: &Path, facts: &[(&str, String)]) -> Result<()> {
    if let Some(folder) = target.parent() {
        private_folder(folder)?;
    }
    store(target, &DynamicImage::new_rgba8(1, 1), facts)
}

fn store(target: &Path, image: &DynamicImage, facts: &[(&str, String)]) -> Result<()> {
    let bytes = encode(image, facts).map_err(io::Error::other).at(target)?;
    let folder = target.parent().unwrap_or(target);
    let mut file = tempfile::Builder::new()
        .prefix(".zestfiles-")
        .suffix(".tmp")
        .tempfile_in(folder)
        .at(folder)?;
    file.write_all(&bytes).at(target)?;
    file.persist(target)
        .map_err(|error| error.error)
        .at(target)?;
    Ok(())
}

fn encode(
    image: &DynamicImage,
    facts: &[(&str, String)],
) -> std::result::Result<Vec<u8>, png::EncodingError> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, image.width(), image.height());
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.set_color(if image.has_alpha() {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    for (key, value) in facts {
        encoder.add_text_chunk(key.to_string(), value.clone())?;
    }
    let mut writer = encoder.write_header()?;
    if image.has_alpha() {
        writer.write_image_data(image.to_rgba8().as_raw())?;
    } else {
        writer.write_image_data(image.to_rgb8().as_raw())?;
    }
    writer.finish()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use image::codecs::jpeg::JpegEncoder;
    use image::{ImageEncoder, Rgb, RgbImage, Rgba};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use tempfile::TempDir;

    struct Bench {
        folder: TempDir,
        thumbnailer: Thumbnailer,
        control: Control,
    }

    impl Bench {
        fn new(programs: &[(&str, &str)]) -> Self {
            let folder = tempfile::tempdir().unwrap();
            Self {
                thumbnailer: Thumbnailer {
                    cache: folder.path().join("cache"),
                    programs: programs
                        .iter()
                        .map(|(exec, mimes)| Program {
                            exec: exec.to_string(),
                            mimes: mimes.split(';').map(str::to_string).collect(),
                        })
                        .collect(),
                },
                folder,
                control: Control::new(),
            }
        }

        fn file(&self, name: impl AsRef<OsStr>, mime: &str, bytes: &[u8]) -> Entry {
            let path = self.folder.path().join(name.as_ref());
            fs::write(&path, bytes).unwrap();
            read(&path, mime)
        }

        fn picture(&self, name: &str, width: u32, height: u32) -> Entry {
            self.file(name, "image/png", &png(&gradient(width, height)))
        }

        fn create(&self, entry: &Entry, size: Size) -> Result<PathBuf> {
            self.thumbnailer.create(entry, size, &self.control)
        }

        fn leftovers(&self) -> usize {
            walkdir::WalkDir::new(&self.thumbnailer.cache)
                .into_iter()
                .flatten()
                .filter(|item| item.file_name().to_string_lossy().starts_with('.'))
                .count()
        }
    }

    fn read(path: &Path, mime: &str) -> Entry {
        let mut entry = entry::read(path).unwrap();
        entry.mime = mime.into();
        entry
    }

    fn set_modified(path: &Path, seconds: u64) {
        let file = File::options().write(true).open(path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    fn gradient(width: u32, height: u32) -> DynamicImage {
        RgbImage::from_fn(width, height, |x, y| {
            Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, 90])
        })
        .into()
    }

    fn png(image: &DynamicImage) -> Vec<u8> {
        encoded(image, ImageFormat::Png)
    }

    fn encoded(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    fn open(path: &Path) -> DynamicImage {
        ImageReader::open(path)
            .unwrap()
            .with_guessed_format()
            .unwrap()
            .decode()
            .unwrap()
    }

    fn facts(path: &Path) -> Vec<(String, String)> {
        let decoder = png::Decoder::new(BufReader::new(File::open(path).unwrap()));
        let reader = decoder.read_info().unwrap();
        reader
            .info()
            .uncompressed_latin1_text
            .iter()
            .map(|chunk| (chunk.keyword.clone(), chunk.text.clone()))
            .collect()
    }

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut bytes = (data.len() as u32).to_be_bytes().to_vec();
        bytes.extend(kind);
        bytes.extend(data);
        bytes.extend([0; 4]);
        bytes
    }

    fn exif_orientation(value: u8) -> Vec<u8> {
        let mut bytes = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        bytes.extend([value, 0, 0, 0, 0, 0, 0, 0]);
        bytes
    }

    #[test]
    fn sizes_are_the_ones_of_the_specification() {
        let all: Vec<_> = Size::ALL
            .iter()
            .map(|size| (size.folder(), size.pixels()))
            .collect();
        assert_eq!(
            all,
            [
                ("normal", 128),
                ("large", 256),
                ("x-large", 512),
                ("xx-large", 1024)
            ]
        );
        for (pixels, size) in [
            (0, Size::Normal),
            (128, Size::Normal),
            (129, Size::Large),
            (256, Size::Large),
            (257, Size::XLarge),
            (512, Size::XLarge),
            (513, Size::XxLarge),
            (u32::MAX, Size::XxLarge),
        ] {
            assert_eq!(Size::for_pixels(pixels), size);
        }
    }

    #[test]
    fn uris_are_escaped_like_glib_does() {
        let mut name: Vec<u8> = (1..127).filter(|byte| *byte != b'/').collect();
        name.extend("é中".as_bytes());
        name.extend([0x7F, 0xFF]);
        let path = Path::new("/a/b").join(OsStr::from_bytes(&name));
        assert_eq!(
            file_uri(&path),
            "file:///a/b/%01%02%03%04%05%06%07%08%09%0A%0B%0C%0D%0E%0F%10%11%12%13%14%15%16%17\
             %18%19%1A%1B%1C%1D%1E%1F%20!%22%23$%25&'()*+,-.0123456789:%3B%3C=%3E%3F\
             @ABCDEFGHIJKLMNOPQRSTUVWXYZ%5B%5C%5D%5E_%60abcdefghijklmnopqrstuvwxyz%7B%7C%7D~\
             %C3%A9%E4%B8%AD%7F%FF"
        );
        assert_eq!(file_uri(Path::new("/")), "file:///");
    }

    #[test]
    fn file_names_are_the_md5_sum_of_the_uri() {
        assert_eq!(
            file_name("file:///home/jens/photos/me.png"),
            "c6ee772d9e49320e97ec29a7eb5b1697.png"
        );
    }

    #[test]
    fn times_are_whole_seconds_rounded_down() {
        let at = |millis: u64| UNIX_EPOCH + Duration::from_millis(millis);
        assert_eq!(seconds(at(0)), 0);
        assert_eq!(seconds(at(1999)), 1);
        assert_eq!(seconds(UNIX_EPOCH - Duration::from_millis(1500)), -2);
        assert_eq!(seconds(UNIX_EPOCH - Duration::from_secs(3)), -3);
    }

    #[test]
    fn a_thumbnail_is_made_stored_and_found_again() {
        let bench = Bench::new(&[]);
        let entry = bench.picture("my photo #1.png", 600, 300);
        assert_eq!(bench.thumbnailer.cached(&entry, Size::Normal), None);
        let path = bench.create(&entry, Size::Normal).unwrap();
        let uri = file_uri(&entry.path);
        assert!(uri.ends_with("/my%20photo%20%231.png"));
        assert_eq!(
            path,
            bench.thumbnailer.cache.join("normal").join(file_name(&uri))
        );
        assert_eq!(
            bench.thumbnailer.cached(&entry, Size::Normal),
            Some(path.clone())
        );
        assert_eq!((open(&path).width(), open(&path).height()), (128, 64));
        assert_eq!(
            facts(&path),
            [
                ("Thumb::URI", uri),
                ("Thumb::MTime", seconds(entry.modified.unwrap()).to_string()),
                ("Thumb::Size", entry.size.to_string()),
                ("Thumb::Mimetype", "image/png".into()),
                ("Software", "zestfiles".into()),
                ("Thumb::Image::Width", "600".into()),
                ("Thumb::Image::Height", "300".into()),
            ]
            .map(|(key, value)| (key.to_string(), value))
        );
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        for folder in [&bench.thumbnailer.cache, path.parent().unwrap()] {
            assert_eq!(fs::metadata(folder).unwrap().mode() & 0o777, 0o700);
        }
        assert_eq!(bench.leftovers(), 0);
    }

    #[test]
    fn colours_survive_the_reduction() {
        let bench = Bench::new(&[]);
        let entry = bench.picture("a.png", 1000, 1000);
        let small = open(&bench.create(&entry, Size::Normal).unwrap()).into_rgb8();
        for (x, y) in [(5, 5), (64, 64), (120, 20)] {
            let Rgb([red, green, blue]) = *small.get_pixel(x, y);
            assert!(u32::from(red).abs_diff(x * 2) < 6, "{red} at {x}");
            assert!(u32::from(green).abs_diff(y * 2) < 6, "{green} at {y}");
            assert!(blue.abs_diff(90) < 3);
        }
    }

    #[test]
    fn small_images_keep_their_size() {
        let bench = Bench::new(&[]);
        let entry = bench.picture("a.png", 40, 7);
        let image = open(&bench.create(&entry, Size::XxLarge).unwrap());
        assert_eq!((image.width(), image.height()), (40, 7));
        assert_eq!(image.into_rgb8(), gradient(40, 7).into_rgb8());
    }

    #[test]
    fn extreme_shapes_keep_at_least_one_pixel() {
        let bench = Bench::new(&[]);
        let wide = bench.picture("wide.png", 5000, 1);
        let tall = bench.picture("tall.png", 2, 3000);
        let size = |entry| {
            let image = open(&bench.create(entry, Size::Normal).unwrap());
            (image.width(), image.height())
        };
        assert_eq!(size(&wide), (128, 1));
        assert_eq!(size(&tall), (1, 128));
    }

    #[test]
    fn transparent_edges_keep_their_colour() {
        let bench = Bench::new(&[]);
        let image: DynamicImage = RgbaImage::from_fn(513, 513, |x, _| {
            if x < 255 {
                Rgba([250, 200, 100, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        })
        .into();
        let entry = bench.file("a.png", "image/png", &png(&image));
        let small = open(&bench.create(&entry, Size::Normal).unwrap()).into_rgba8();
        assert_eq!(small.get_pixel(10, 10).0, [250, 200, 100, 255]);
        assert_eq!(small.get_pixel(120, 10).0[3], 0);
        let mixed: Vec<_> = small
            .pixels()
            .filter(|pixel| (30..250).contains(&pixel.0[3]))
            .collect();
        assert!(!mixed.is_empty());
        for pixel in mixed {
            assert!(pixel.0[0] > 235, "{pixel:?}");
        }
    }

    #[test]
    fn every_built_in_format_is_decoded() {
        let bench = Bench::new(&[]);
        for (mime, format) in [
            ("image/png", ImageFormat::Png),
            ("image/jpeg", ImageFormat::Jpeg),
            ("image/gif", ImageFormat::Gif),
            ("image/webp", ImageFormat::WebP),
            ("image/bmp", ImageFormat::Bmp),
            ("image/vnd.microsoft.icon", ImageFormat::Ico),
            ("image/tiff", ImageFormat::Tiff),
            ("image/qoi", ImageFormat::Qoi),
            ("image/x-tga", ImageFormat::Tga),
            ("image/x-portable-pixmap", ImageFormat::Pnm),
        ] {
            assert!(bench.thumbnailer.supports(mime), "{mime}");
            let image = match format {
                ImageFormat::Ico => gradient(200, 100).into_rgba8().into(),
                _ => gradient(200, 100),
            };
            let bytes = encoded(&image, format);
            let entry = bench.file(format!("{format:?}"), mime, &bytes);
            let path = bench.create(&entry, Size::Normal);
            assert!(path.is_ok(), "{mime}");
            let image = open(&path.unwrap());
            assert_eq!((image.width(), image.height()), (128, 64), "{mime}");
        }
        for mime in [
            "image/apng",
            "image/jpg",
            "image/pjpeg",
            "image/x-ms-bmp",
            "image/x-bmp",
            "image/ico",
            "image/x-icon",
            "image/x-qoi",
            "image/x-portable-anymap",
            "image/x-portable-bitmap",
            "image/x-portable-graymap",
        ] {
            assert!(bench.thumbnailer.supports(mime), "{mime}");
        }
        for mime in ["image/avif", "image/svg+xml", "text/plain", ""] {
            assert!(!bench.thumbnailer.supports(mime), "{mime}");
        }
    }

    #[test]
    fn wide_and_grey_colours_become_eight_bit() {
        let bench = Bench::new(&[]);
        let deep = DynamicImage::ImageRgba16(gradient(300, 300).into_rgba16());
        let grey = DynamicImage::ImageLuma8(gradient(30, 30).into_luma8());
        for (name, image, colour) in [
            ("deep.png", deep, image::ColorType::Rgba8),
            ("grey.png", grey, image::ColorType::Rgb8),
        ] {
            let entry = bench.file(name, "image/png", &png(&image));
            let path = bench.create(&entry, Size::Normal).unwrap();
            assert_eq!(open(&path).color(), colour);
        }
    }

    #[test]
    fn a_wrong_extension_does_not_matter() {
        let bench = Bench::new(&[]);
        let bytes = encoded(&gradient(20, 10), ImageFormat::Bmp);
        let entry = bench.file("a.jpg", "image/jpeg", &bytes);
        assert_eq!(
            open(&bench.create(&entry, Size::Normal).unwrap()).width(),
            20
        );
    }

    #[test]
    fn exif_orientation_is_applied() {
        let bench = Bench::new(&[]);
        let image: RgbImage = RgbImage::from_fn(64, 32, |x, _| {
            Rgb(if x < 32 { [255, 0, 0] } else { [0, 0, 255] })
        });
        for (value, size, first) in [
            (1, (64, 32), [255, 0, 0]),
            (3, (64, 32), [0, 0, 255]),
            (6, (32, 64), [255, 0, 0]),
            (8, (32, 64), [0, 0, 255]),
        ] {
            let mut bytes = Vec::new();
            let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 100);
            encoder.set_exif_metadata(exif_orientation(value)).unwrap();
            encoder.encode_image(&image).unwrap();
            let entry = bench.file(format!("{value}.jpg"), "image/jpeg", &bytes);
            let path = bench.create(&entry, Size::Normal).unwrap();
            let small = open(&path).into_rgb8();
            assert_eq!(small.dimensions(), size, "orientation {value}");
            for (got, wanted) in small.get_pixel(2, 2).0.iter().zip(first) {
                assert!(got.abs_diff(wanted) < 12, "orientation {value}");
            }
            assert!(facts(&path).contains(&("Thumb::Image::Width".into(), size.0.to_string())));
        }
    }

    #[test]
    fn huge_claims_are_refused_without_using_the_memory() {
        let bench = Bench::new(&[]);
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend(b"\0\0\0\x0dIHDR");
        let header = [
            &60_000u32.to_be_bytes()[..],
            &60_000u32.to_be_bytes(),
            &[8, 6, 0, 0, 0],
        ];
        bytes.extend(header.concat());
        let mut sum = flate2::Crc::new();
        sum.update(b"IHDR");
        sum.update(&header.concat());
        bytes.extend(sum.sum().to_be_bytes());
        bytes.extend(chunk(b"IDAT", &[0x78, 0x9C, 3, 0]));
        let entry = bench.file("bomb.png", "image/png", &bytes);
        let error = bench.create(&entry, Size::Normal).unwrap_err();
        assert_eq!(error.to_string(), "The image could not be read.");
        let zero = bench.file("zero.ppm", "image/x-portable-pixmap", b"P6 0 0 255\n");
        assert!(bench.create(&zero, Size::Normal).is_err());
    }

    #[test]
    fn larger_thumbnails_are_accepted_and_smaller_ones_are_not() {
        let bench = Bench::new(&[]);
        let entry = bench.picture("a.png", 700, 700);
        let large = bench.create(&entry, Size::Large).unwrap();
        for size in [Size::Normal, Size::Large] {
            assert_eq!(bench.thumbnailer.cached(&entry, size), Some(large.clone()));
            assert_eq!(bench.create(&entry, size).unwrap(), large);
        }
        assert_eq!(bench.thumbnailer.cached(&entry, Size::XLarge), None);
        let normal = bench.thumbnailer.cache.join("normal");
        assert!(!normal.exists());
        fs::create_dir(&normal).unwrap();
        fs::copy(&large, normal.join(large.file_name().unwrap())).unwrap();
        assert_eq!(
            bench
                .thumbnailer
                .cached(&entry, Size::Normal)
                .unwrap()
                .parent(),
            Some(normal.as_path())
        );
    }

    #[test]
    fn a_changed_file_needs_a_new_thumbnail() {
        let bench = Bench::new(&[]);
        let old = bench.picture("a.png", 200, 100);
        let path = bench.create(&old, Size::Normal).unwrap();
        fs::write(&old.path, png(&gradient(100, 200))).unwrap();
        set_modified(&old.path, 1_000_000);
        let new = read(&old.path, "image/png");
        assert_eq!(bench.thumbnailer.cached(&new, Size::Normal), None);
        assert_eq!(bench.create(&new, Size::Normal).unwrap(), path);
        assert_eq!(open(&path).height(), 128);
        assert_eq!(bench.thumbnailer.cached(&new, Size::Normal), Some(path));
        assert_eq!(bench.thumbnailer.cached(&old, Size::Normal), None);
    }

    #[test]
    fn a_stale_entry_is_stored_with_the_time_on_disk() {
        let bench = Bench::new(&[]);
        let mut entry = bench.picture("a.png", 20, 20);
        let real = entry.clone();
        entry.modified = Some(UNIX_EPOCH);
        bench.create(&entry, Size::Normal).unwrap();
        assert!(bench.thumbnailer.cached(&real, Size::Normal).is_some());
        assert_eq!(bench.thumbnailer.cached(&entry, Size::Normal), None);
        entry.modified = None;
        assert_eq!(bench.thumbnailer.cached(&entry, Size::Normal), None);
    }

    #[test]
    fn foreign_thumbnails_are_checked_for_address_and_time() {
        let stamp = |chunks: &[(&[u8; 4], Vec<u8>)]| {
            let mut bytes = PNG_SIGNATURE.to_vec();
            for (kind, data) in chunks {
                bytes.extend(chunk(kind, data));
            }
            bytes.extend(chunk(b"IEND", b""));
            bytes
        };
        let zipped = |text: &str| {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(text.as_bytes()).unwrap();
            encoder.finish().unwrap()
        };
        let good = Some(Stamp {
            uri: Some("file:///a".into()),
            modified: Some(12),
        });
        let plain = stamp(&[
            (b"tEXt", b"Thumb::URI\0file:///a".to_vec()),
            (b"IDAT", b"Thumb::URI\0file:///b".to_vec()),
            (b"tEXt", b"Thumb::MTime\x0012".to_vec()),
        ]);
        assert_eq!(read_stamp(&plain), good);
        let squeezed = stamp(&[
            (
                b"zTXt",
                [&b"Thumb::URI\0\0"[..], &zipped("file:///a")].concat(),
            ),
            (
                b"iTXt",
                [&b"Thumb::MTime\0\x01\0en\0\0"[..], &zipped("12.750000")].concat(),
            ),
        ]);
        assert_eq!(read_stamp(&squeezed), good);
        let wide = stamp(&[
            (b"iTXt", b"Thumb::URI\0\0\0\0\0file:///a".to_vec()),
            (b"tEXt", b"Thumb::MTime\0 12 ".to_vec()),
        ]);
        assert_eq!(read_stamp(&wide), good);
        for end in 0..plain.len() {
            assert_eq!(read_stamp(&plain[..end]), None, "cut at {end}");
        }
        let odd = stamp(&[
            (b"tEXt", b"Thumb::URI".to_vec()),
            (b"zTXt", b"Thumb::URI\0\0garbage".to_vec()),
            (b"iTXt", b"Thumb::URI\0".to_vec()),
            (b"tEXt", b"Thumb::MTime\0soon".to_vec()),
        ]);
        assert_eq!(read_stamp(&odd), Some(Stamp::default()));
        assert_eq!(read_stamp(b"GIF89a"), None);

        let bench = Bench::new(&[]);
        let entry = bench.file("a.xyz", "application/x-unknown", b"x");
        let uri = file_uri(&entry.path);
        let place = bench.thumbnailer.cache.join("large").join(file_name(&uri));
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        let time = seconds(entry.modified.unwrap());
        let write = |uri: &str, time: String| {
            let texts = [("Thumb::URI", uri), ("Thumb::MTime", &time)]
                .map(|(key, value)| (b"tEXt", format!("{key}\0{value}").into_bytes()));
            fs::write(&place, stamp(&texts)).unwrap();
            bench.thumbnailer.cached(&entry, Size::Normal).is_some()
        };
        assert!(write(&uri, time.to_string()));
        assert!(write(&uri, format!("{time}.123456")));
        assert!(!write(&uri, (time + 1).to_string()));
        assert!(!write("file:///other", time.to_string()));
    }

    #[test]
    fn names_that_are_not_utf8_work() {
        let bench = Bench::new(&[]);
        let name = OsStr::from_bytes(b"-r \n\"'$x\xff.png");
        let entry = bench.file(name, "image/png", &png(&gradient(10, 10)));
        let path = bench.create(&entry, Size::Normal).unwrap();
        assert_eq!(bench.thumbnailer.cached(&entry, Size::Normal), Some(path));
    }

    #[test]
    fn links_get_their_own_thumbnail_of_the_target() {
        let bench = Bench::new(&[]);
        let target = bench.picture("a.png", 30, 30);
        let link = bench.folder.path().join("link");
        symlink(&target.path, &link).unwrap();
        let link = read(&link, "image/png");
        let path = bench.create(&link, Size::Normal).unwrap();
        assert_ne!(path, bench.create(&target, Size::Normal).unwrap());
        assert_eq!(bench.thumbnailer.cached(&link, Size::Normal), Some(path));
    }

    #[test]
    fn broken_files_are_not_tried_twice() {
        let bench = Bench::new(&[]);
        let bytes = png(&gradient(50, 50));
        let entry = bench.file("a.png", "image/png", &bytes[..60]);
        assert!(!bench.thumbnailer.has_failed(&entry));
        let first = bench.create(&entry, Size::Normal).unwrap_err();
        assert_eq!(first.to_string(), "The image could not be read.");
        assert!(bench.thumbnailer.has_failed(&entry));
        let mark = bench
            .thumbnailer
            .cache
            .join("fail")
            .join(format!("zestfiles-{}", env!("CARGO_PKG_VERSION")))
            .join(file_name(&file_uri(&entry.path)));
        assert_eq!(fs::metadata(&mark).unwrap().mode() & 0o777, 0o600);
        assert_eq!(open(&mark).width(), 1);
        assert_eq!(
            bench.create(&entry, Size::Large).unwrap_err().to_string(),
            "No thumbnail could be made of this file."
        );
        assert_eq!(bench.thumbnailer.cached(&entry, Size::Normal), None);
        fs::write(&entry.path, bytes).unwrap();
        set_modified(&entry.path, 77);
        let fixed = read(&entry.path, "image/png");
        assert!(!bench.thumbnailer.has_failed(&fixed));
        assert!(bench.create(&fixed, Size::Normal).is_ok());
        assert_eq!(bench.leftovers(), 0);
    }

    #[test]
    fn only_readable_regular_files_are_tried() {
        let bench = Bench::new(&[]);
        let folder = bench.folder.path();
        let fifo = folder.join("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        for path in [fifo.as_path(), folder] {
            let entry = read(path, "image/png");
            assert!(matches!(
                bench.create(&entry, Size::Normal),
                Err(Error::Invalid(_))
            ));
            assert_eq!(bench.thumbnailer.cached(&entry, Size::Normal), None);
        }
        let gone = bench.picture("gone.png", 5, 5);
        fs::remove_file(&gone.path).unwrap();
        assert!(matches!(
            bench.create(&gone, Size::Normal),
            Err(Error::Io { .. })
        ));
        if !rustix::process::geteuid().is_root() {
            let locked = bench.picture("locked.png", 5, 5);
            fs::set_permissions(&locked.path, fs::Permissions::from_mode(0o000)).unwrap();
            assert!(matches!(
                bench.create(&locked, Size::Normal),
                Err(Error::Io { .. })
            ));
            fs::set_permissions(&locked.path, fs::Permissions::from_mode(0o600)).unwrap();
            assert!(bench.create(&locked, Size::Normal).is_ok());
        }
        assert!(!bench.thumbnailer.cache.join("fail").exists());
    }

    #[test]
    fn files_in_the_cache_get_no_thumbnail() {
        let bench = Bench::new(&[]);
        let entry = bench.picture("a.png", 300, 300);
        let path = bench.create(&entry, Size::Normal).unwrap();
        let alias = bench.folder.path().join("alias");
        symlink(&bench.thumbnailer.cache, &alias).unwrap();
        let other = alias.join("normal").join(path.file_name().unwrap());
        for path in [path, other] {
            let inside = read(&path, "image/png");
            assert!(matches!(
                bench.create(&inside, Size::Normal),
                Err(Error::Invalid(_))
            ));
            assert_eq!(bench.thumbnailer.cached(&inside, Size::Normal), None);
        }
    }

    #[test]
    fn unsupported_types_are_refused_without_a_mark() {
        let bench = Bench::new(&[]);
        let entry = bench.file("a.txt", "text/plain", b"hello");
        assert_eq!(
            bench.create(&entry, Size::Normal).unwrap_err().to_string(),
            "This type of file has no thumbnail."
        );
        assert!(!bench.thumbnailer.cache.exists());
    }

    #[test]
    fn cancelling_stops_and_leaves_no_mark() {
        let bench = Bench::new(&[("sh -c 'sleep 30' %i %o", "video/mp4")]);
        let image = bench.picture("a.png", 50, 50);
        let video = bench.file("a.mp4", "video/mp4", b"x");
        let other = bench.control.clone();
        let started = Instant::now();
        let error = thread::scope(|scope| {
            let worker = scope.spawn(|| bench.create(&video, Size::Normal));
            thread::sleep(Duration::from_millis(60));
            other.cancel();
            worker.join().unwrap().unwrap_err()
        });
        assert!(matches!(error, Error::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(matches!(
            bench.create(&image, Size::Normal),
            Err(Error::Cancelled)
        ));
        let file = File::open(&image.path).unwrap();
        assert!(matches!(
            decode(file, None, 128, &bench.control),
            Err(Error::Cancelled)
        ));
        assert!(!bench.thumbnailer.has_failed(&video));
        assert_eq!(bench.leftovers(), 0);
    }

    #[test]
    fn programs_make_the_other_thumbnails() {
        let bench = Bench::new(&[(
            "sh -c 'test \"$4\" = \"100%\" && test \"$2\" = 256 && cp -- \"${3#file://}\" \"$1\"' x %o %s %u 100%%",
            "video/mp4",
        )]);
        let picture = png(&gradient(500, 250));
        let entry = bench.file("clip.mp4", "video/mp4", &picture);
        assert!(bench.thumbnailer.supports("video/mp4"));
        let path = bench.create(&entry, Size::Large).unwrap();
        assert_eq!((open(&path).width(), open(&path).height()), (256, 128));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let facts = facts(&path);
        assert!(facts.contains(&("Thumb::URI".into(), file_uri(&entry.path))));
        assert!(facts.contains(&("Thumb::Mimetype".into(), "video/mp4".into())));
        assert_eq!(bench.leftovers(), 0);
    }

    #[test]
    fn a_program_without_an_output_file_prints_the_picture() {
        let bench = Bench::new(&[("cat %i", "x/y")]);
        let name = OsStr::from_bytes(b"-v ;'\"\n\xfe%i");
        let entry = bench.file(name, "x/y", &png(&gradient(9, 9)));
        assert_eq!(
            open(&bench.create(&entry, Size::Normal).unwrap()).width(),
            9
        );
    }

    #[test]
    fn the_next_program_is_tried_after_a_failure() {
        let bench = Bench::new(&[
            ("zestfiles-no-such-program %i %o", "image/*"),
            ("sh -c 'echo broken >&2; exit 3' %i %o", "image/*"),
            ("true %o", "image/*"),
            ("rm %o", "image/*"),
            ("cat %i", "image/avif"),
        ]);
        let picture = png(&gradient(9, 9));
        let good = bench.file("a.avif", "image/avif", &picture);
        assert!(bench.create(&good, Size::Normal).is_ok());
        let bad = bench.file("a.png", "image/png", b"not a picture");
        assert_eq!(
            bench.create(&bad, Size::Normal).unwrap_err().to_string(),
            "The image could not be read."
        );
        assert_eq!(bench.leftovers(), 0);
    }

    #[test]
    fn failures_of_programs_are_marked_but_missing_programs_are_not() {
        let bench = Bench::new(&[
            ("sh -c 'echo broken >&2; exit 3' %i", "a/broken"),
            ("true %i %o", "a/silent"),
            ("zestfiles-no-such-program %i", "a/missing"),
            ("sh -c 'unfinished %i", "a/invalid"),
        ]);
        for (mime, message, marked) in [
            ("a/broken", "sh: broken", true),
            ("a/silent", "true: made no picture", true),
            (
                "a/missing",
                "zestfiles-no-such-program is not installed",
                false,
            ),
            (
                "a/invalid",
                "The command is not valid: sh -c 'unfinished %i",
                true,
            ),
        ] {
            let entry = bench.file(&mime[2..], mime, b"x");
            let error = bench.create(&entry, Size::Normal).unwrap_err();
            assert_eq!(error.to_string(), message);
            assert_eq!(bench.thumbnailer.has_failed(&entry), marked, "{mime}");
        }
    }

    #[test]
    fn programs_are_stopped_after_the_limit() {
        let started = Instant::now();
        let error = run_within(
            Command::new("sleep").arg("30"),
            &Control::new(),
            Duration::from_millis(100),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "sleep: took too long");
        assert!(started.elapsed() < Duration::from_secs(10));
        let output = run_within(
            Command::new("echo").arg("x"),
            &Control::new(),
            Duration::from_secs(20),
        );
        assert_eq!(output.unwrap().stdout, b"x\n");
        let output = run_within(
            Command::new("sh").args(["-c", "sleep 0.3; ulimit -d"]),
            &Control::new(),
            Duration::from_secs(20),
        );
        assert_eq!(output.unwrap().stdout, b"4194304\n");
    }

    #[test]
    fn paused_time_does_not_count() {
        let control = Control::new();
        let output = thread::scope(|scope| {
            let worker = scope.spawn(|| {
                run_within(
                    Command::new("sh").args(["-c", "sleep 0.2; echo x"]),
                    &control,
                    Duration::from_secs(1),
                )
            });
            thread::sleep(Duration::from_millis(50));
            control.pause();
            thread::sleep(Duration::from_millis(1200));
            control.resume();
            worker.join().unwrap()
        });
        assert_eq!(output.unwrap().stdout, b"x\n");
    }

    #[test]
    fn thumbnailer_files_are_parsed() {
        let text = "[Other]\nExec=no\n[Thumbnailer Entry]\nName=x\nTryExec=tool\n\
                    Exec = tool -i %i -o %o -s %s = \nMimeType=video/mp4; Video/WebM ;;\n\
                    [More]\nExec=no\n";
        let parse = |text: &str| parse_thumbnailer(text, &|name| name == "tool");
        assert_eq!(
            parse(text),
            Some(Program {
                exec: "tool -i %i -o %o -s %s =".into(),
                mimes: vec!["video/mp4".into(), "video/webm".into()],
            })
        );
        for (from, to) in [
            ("TryExec=tool", "TryExec=/usr/bin/other"),
            ("Exec = tool", "Exec = other"),
            ("Exec = tool -i", "Exec = tool 'open"),
            ("video/mp4; Video/WebM ;;", ""),
            ("[Thumbnailer Entry]", "[Entry]"),
        ] {
            assert_eq!(parse(&text.replace(from, to)), None, "{to}");
        }
        assert!(parse(&text.replace("TryExec=tool\n", "")).is_some());
        assert_eq!(parse(""), None);
    }

    #[test]
    fn programs_are_read_from_the_folders_in_order() {
        let root = tempfile::tempdir().unwrap();
        let (user, system) = (root.path().join("user"), root.path().join("system"));
        let write = |folder: &Path, name: &str, exec: &str, mime: &str| {
            fs::create_dir_all(folder).unwrap();
            let text = format!("[Thumbnailer Entry]\nExec={exec} %i %o\nMimeType={mime};\n");
            fs::write(folder.join(name), text).unwrap();
        };
        write(&system, "b.thumbnailer", "b", "video/mp4");
        write(&system, "a.thumbnailer", "a", "video/mp4");
        write(&system, "same.thumbnailer", "system", "video/ogg");
        write(&system, "notes.txt", "notes", "video/ogg");
        write(&system, "gone.thumbnailer", "missing", "video/ogg");
        write(&user, "same.thumbnailer", "user", "video/ogg");
        let folders = [user, root.path().join("none"), system];
        let build = |absent: &'static [&'static str]| {
            Thumbnailer::from_folders("/cache".into(), &folders, &move |name| {
                !absent.contains(&name)
            })
        };
        let names = |thumbnailer: &Thumbnailer| -> Vec<String> {
            thumbnailer
                .programs
                .iter()
                .map(|program| program.exec.split(' ').next().unwrap().to_string())
                .collect()
        };
        let all = build(&["missing"]);
        assert_eq!(names(&all), ["user", "a", "b", "pdftoppm", "rsvg-convert"]);
        assert_eq!(all.cache, Path::new("/cache"));
        for mime in [
            "application/pdf",
            "image/svg+xml",
            "image/svg+xml-compressed",
            "video/ogg",
        ] {
            assert!(all.supports(mime), "{mime}");
        }
        let few = build(&["missing", "pdftoppm", "rsvg-convert"]);
        assert_eq!(names(&few), ["user", "a", "b"]);
        assert!(!few.supports("application/pdf"));
        assert!(!few.supports("image/svg+xml"));
    }

    #[test]
    fn mime_patterns_match_exactly_or_by_wildcard() {
        let program = Program {
            exec: "x".into(),
            mimes: vec!["video/*".into(), "image/x-?".into(), "a/B".into()],
        };
        for mime in ["video/mp4", "video/", "Video/MP4", "image/x-z", "a/b"] {
            assert!(program.handles(mime), "{mime}");
        }
        for mime in ["audio/video/mp4", "image/x-", "image/x-zz", "a/bc", ""] {
            assert!(!program.handles(mime), "{mime}");
        }
        assert!(wildcard(b"*", b"") && wildcard(b"*/*", b"a/b"));
        assert!(!wildcard(b"*/*", b"ab"));
    }

    #[test]
    fn commands_are_split_like_a_shell_does() {
        let split = |text| split_words(text).unwrap_or_default();
        assert_eq!(split("a  b\tc "), ["a", "b", "c"]);
        assert_eq!(
            split(r#"a 'b c' "d \"e\" \x" f\ g ''"#),
            ["a", "b c", r#"d "e" \x"#, "f g", ""]
        );
        assert_eq!(split("a'b'\"c\"d"), ["abcd"]);
        for broken in ["", "  ", "a 'b", "a \"b", "a \\"] {
            assert_eq!(split_words(broken), None, "{broken}");
        }
        let fill = |word| {
            fill_word(
                word,
                Path::new("/in %o"),
                "file:///in",
                Path::new("/out"),
                128,
            )
            .into_string()
            .unwrap()
        };
        assert_eq!(
            fill("--x=%i,%u,%o,%s,%%,%z,%"),
            "--x=/in %o,file:///in,/out,128,%,%z,%"
        );
    }

    #[test]
    fn the_fallback_for_svg_works() {
        if process::find_program("rsvg-convert").is_none() {
            return;
        }
        let mut bench = Bench::new(&[]);
        bench.thumbnailer =
            Thumbnailer::from_folders(bench.thumbnailer.cache.clone(), &[], &|name| {
                process::find_program(name).is_some()
            });
        let text = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 10'>\
                     <rect width='20' height='10' fill='#ff0000'/></svg>";
        let entry = bench.file("-a b.svg", "image/svg+xml", text);
        let image = open(&bench.create(&entry, Size::Normal).unwrap()).into_rgb8();
        assert_eq!(image.dimensions(), (128, 64));
        assert_eq!(image.get_pixel(60, 30).0, [255, 0, 0]);
    }

    #[test]
    fn the_fallback_for_pdf_works() {
        if process::find_program("pdftoppm").is_none() {
            return;
        }
        let mut bench = Bench::new(&[]);
        bench.thumbnailer =
            Thumbnailer::from_folders(bench.thumbnailer.cache.clone(), &[], &|name| {
                process::find_program(name).is_some()
            });
        let entry = bench.file(
            "a.pdf",
            "application/pdf",
            b"%PDF-1.1\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
              2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
              3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 200]>>endobj\n\
              trailer<</Root 1 0 R>>\n",
        );
        let image = open(&bench.create(&entry, Size::Normal).unwrap()).into_rgb8();
        assert_eq!(image.dimensions(), (64, 128));
        assert_eq!(image.get_pixel(30, 60).0, [255, 255, 255]);
    }

    #[test]
    fn damaged_pictures_and_settings_are_read_without_a_crash() {
        let image = DynamicImage::from(RgbaImage::from_fn(9, 7, |x, y| {
            image::Rgba([x as u8 * 20, y as u8 * 30, 5, 200])
        }));
        let plain = png(&image);
        let text = |kind: &[u8; 4], data: &[u8]| {
            let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
            chunk.extend(kind);
            chunk.extend(data);
            chunk.extend([0; 4]);
            chunk
        };
        let mut marked = plain[..33].to_vec();
        marked.extend(text(b"tEXt", b"Thumb::URI\0file:///a"));
        marked.extend(text(b"iTXt", b"Thumb::MTime\0\x01\0de\0x\x0012"));
        marked.extend(text(b"zTXt", b"Thumb::MTime\0\0x"));
        marked.extend(&plain[33..]);
        let encoded = |format: ImageFormat| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image.to_rgb8().write_to(&mut bytes, format).unwrap();
            bytes.into_inner()
        };
        let samples = [
            plain.clone(),
            marked,
            encoded(ImageFormat::Jpeg),
            encoded(ImageFormat::Gif),
            encoded(ImageFormat::Bmp),
            encoded(ImageFormat::Tiff),
        ];
        let samples: Vec<&[u8]> = samples.iter().map(Vec::as_slice).collect();
        crate::damage::damaged(&samples, 2500, |bytes| {
            read_stamp(bytes);
            let source = std::io::Cursor::new(bytes);
            if let Ok(picture) = decode(source, None, 8, &Control::default()) {
                let longest = picture.image.width().max(picture.image.height());
                assert!((1..=8).contains(&longest));
            }
        });
        let program =
            "[Thumbnailer Entry]\nTryExec=a\nExec=a -s %s %u %o '%i'\nMimeType=image/*;\n";
        crate::damage::damaged_text(&[program], 3000, |text| {
            if let Some(program) = parse_thumbnailer(text, &|_| true) {
                for word in split_words(&program.exec).unwrap() {
                    fill_word(&word, Path::new("/a"), "file:///a", Path::new("/b"), 8);
                }
            }
        });
    }

    struct Counted {
        inner: Cursor<Vec<u8>>,
        read: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl Read for Counted {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let count = self.inner.read(buffer)?;
            self.read.set(self.read.get() + count);
            Ok(count)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            self.inner.seek(position)
        }
    }

    #[test]
    fn a_picture_that_needs_too_much_memory_is_left_at_its_header() {
        let chunk = |kind: &[u8; 4], data: &[u8]| {
            let mut crc = flate2::Crc::new();
            crc.update(kind);
            crc.update(data);
            let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
            chunk.extend(kind);
            chunk.extend(data);
            chunk.extend(crc.sum().to_be_bytes());
            chunk
        };
        let file = |side: u32| {
            let mut header = side.to_be_bytes().to_vec();
            header.extend(side.to_be_bytes());
            header.extend([8, 0, 0, 0, 0]);
            let mut data = vec![0x78, 0x01];
            for _ in 0..8 {
                data.extend([0, 0xff, 0xff, 0, 0]);
                data.extend([0; 0xffff]);
            }
            let mut png = PNG_SIGNATURE.to_vec();
            png.extend(chunk(b"IHDR", &header));
            png.extend(chunk(b"IDAT", &data));
            png
        };
        let read = |side: u32| {
            let read = std::rc::Rc::new(std::cell::Cell::new(0));
            let source = Counted {
                inner: Cursor::new(file(side)),
                read: read.clone(),
            };
            assert!(decode(source, None, 64, &Control::default()).is_err());
            read.get()
        };
        assert!(read(1000) > 256 * 1024);
        assert!(read(30_000) < 64 * 1024);
    }

    #[test]
    fn a_text_in_a_thumbnail_is_read_up_to_a_limit() {
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        let zeros = vec![b'a'; 1 << 20];
        for _ in 0..4 {
            packed.write_all(&zeros).unwrap();
        }
        let mut data = b"Thumb::URI\0\0".to_vec();
        data.extend(packed.finish().unwrap());
        let (key, text) = read_text(b"zTXt", &data).unwrap();
        assert_eq!(key, "Thumb::URI");
        assert_eq!(text.len() as u64, MAX_TEXT);
    }
}
