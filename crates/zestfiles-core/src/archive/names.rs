use super::Format;
use crate::{IoContext, Result};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const EXTENSIONS: &[(&str, Format)] = &[
    (".pkg.tar.zst", Format::TarZst),
    (".pkg.tar.xz", Format::TarXz),
    (".pkg.tar.gz", Format::TarGz),
    (".tar.gz", Format::TarGz),
    (".tar.z", Format::TarGz),
    (".tgz", Format::TarGz),
    (".taz", Format::TarGz),
    (".tar.bz2", Format::TarBz2),
    (".tbz2", Format::TarBz2),
    (".tbz", Format::TarBz2),
    (".tb2", Format::TarBz2),
    (".tar.xz", Format::TarXz),
    (".tar.lzma", Format::TarXz),
    (".txz", Format::TarXz),
    (".tlz", Format::TarXz),
    (".tar.zst", Format::TarZst),
    (".tar.zstd", Format::TarZst),
    (".tzst", Format::TarZst),
    (".tar.lz4", Format::TarLz4),
    (".tlz4", Format::TarLz4),
    (".tar", Format::Tar),
    (".cbt", Format::Tar),
    (".zip", Format::Zip),
    (".zipx", Format::Zip),
    (".cbz", Format::Zip),
    (".jar", Format::Jar),
    (".7z", Format::SevenZip),
    (".cb7", Format::SevenZip),
    (".rar", Format::Rar),
    (".cbr", Format::Rar),
    (".gz", Format::Gz),
    (".xz", Format::Xz),
    (".lzma", Format::Xz),
    (".zst", Format::Zst),
    (".bz2", Format::Bz2),
    (".lz4", Format::Lz4),
    (".iso", Format::Iso),
    (".deb", Format::Deb),
    (".rpm", Format::Rpm),
    (".cab", Format::Cab),
    (".cpio", Format::Cpio),
];

const NOT_OFFERED: &[&str] = &[
    "3mf",
    "aab",
    "als",
    "apk",
    "apkm",
    "apks",
    "aria2",
    "blend",
    "crdownload",
    "crx",
    "dia",
    "docm",
    "docx",
    "dotm",
    "dotx",
    "download",
    "epub",
    "fig",
    "ggb",
    "idml",
    "ipa",
    "key",
    "kmz",
    "kra",
    "mscz",
    "numbers",
    "nupkg",
    "odb",
    "odf",
    "odg",
    "odp",
    "ods",
    "odt",
    "ora",
    "otg",
    "otp",
    "ots",
    "ott",
    "pages",
    "part",
    "partial",
    "potm",
    "potx",
    "ppsm",
    "ppsx",
    "pptm",
    "pptx",
    "sb2",
    "sb3",
    "sketch",
    "svgz",
    "usdz",
    "vsdx",
    "vsix",
    "vrm",
    "whl",
    "xapk",
    "xlsb",
    "xlsm",
    "xlsx",
    "xltm",
    "xltx",
    "xmind",
    "xopp",
    "xpi",
    "xps",
];

const NAME_LIMIT: usize = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Volume {
    start: usize,
    end: usize,
    number: u32,
    pub(super) split: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Named {
    pub(super) format: Format,
    stem: usize,
    pub(super) volume: Option<Volume>,
}

fn file_name(path: &Path) -> &[u8] {
    path.file_name().unwrap_or(path.as_os_str()).as_bytes()
}

fn trailing_digits(name: &[u8]) -> usize {
    name.iter()
        .rev()
        .take_while(|byte| byte.is_ascii_digit())
        .count()
}

fn number(digits: &[u8]) -> Option<u32> {
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn known(name: &[u8]) -> Option<(usize, Format)> {
    let lower = name.to_ascii_lowercase();
    EXTENSIONS
        .iter()
        .find(|(extension, _)| {
            lower.len() > extension.len() && lower.ends_with(extension.as_bytes())
        })
        .map(|(extension, format)| (name.len() - extension.len(), *format))
}

fn rar_part(name: &[u8], end: usize) -> Option<(usize, Volume)> {
    let head = &name[..end];
    let digits = trailing_digits(head);
    let start = end - digits;
    let marker = b".part";
    let stem = start.checked_sub(marker.len())?;
    if digits == 0 || stem == 0 || !head[stem..start].eq_ignore_ascii_case(marker) {
        return None;
    }
    let volume = Volume {
        start,
        end,
        number: number(&head[start..])?,
        split: false,
    };
    Some((stem, volume))
}

pub(super) fn parse(name: &[u8]) -> Option<Named> {
    if let Some((stem, format)) = known(name) {
        let part = (format == Format::Rar)
            .then(|| rar_part(name, stem))
            .flatten();
        return Some(match part {
            Some((stem, volume)) => Named {
                format,
                stem,
                volume: Some(volume),
            },
            None => Named {
                format,
                stem,
                volume: None,
            },
        });
    }
    let digits = trailing_digits(name);
    let start = name.len() - digits;
    if digits < 3 || start == 0 || name[start - 1] != b'.' {
        return None;
    }
    let (stem, format) = known(&name[..start - 1])?;
    let volume = Volume {
        start,
        end: name.len(),
        number: number(&name[start..])?,
        split: true,
    };
    matches!(format, Format::Zip | Format::SevenZip | Format::Rar).then_some(Named {
        format,
        stem,
        volume: Some(volume),
    })
}

pub(super) fn by_name(path: &Path) -> Option<Named> {
    parse(file_name(path))
}

pub(super) fn is_split(path: &Path) -> bool {
    by_name(path).is_some_and(|named| named.volume.is_some_and(|volume| volume.split))
}

fn is_offered(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_none_or(|extension| {
            !NOT_OFFERED
                .iter()
                .any(|other| extension.eq_ignore_ascii_case(other))
        })
}

fn read_at(file: &mut File, offset: u64, length: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(offset))?;
    file.take(length).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn zip_kind(head: &[u8]) -> Option<Format> {
    let length = usize::from(u16::from_le_bytes([*head.get(26)?, *head.get(27)?]));
    let name = &head[30.min(head.len())..(30 + length).min(head.len())];
    if name == b"mimetype" || name == b"[Content_Types].xml" || name == b"AndroidManifest.xml" {
        None
    } else if name.starts_with(b"META-INF/") {
        Some(Format::Jar)
    } else {
        Some(Format::Zip)
    }
}

pub(super) fn is_tar(head: &[u8]) -> bool {
    head.get(257..262) == Some(b"ustar")
}

pub(super) fn from_head(head: &[u8]) -> Option<Format> {
    if head.starts_with(b"PK\x03\x04") {
        return zip_kind(head);
    }
    const STARTS: &[(&[u8], Format)] = &[
        (b"PK\x05\x06", Format::Zip),
        (b"PK\x07\x08PK\x03\x04", Format::Zip),
        (b"7z\xbc\xaf\x27\x1c", Format::SevenZip),
        (b"Rar!\x1a\x07", Format::Rar),
        (b"\x1f\x8b\x08", Format::Gz),
        (b"\xfd7zXZ\x00", Format::Xz),
        (b"\x28\xb5\x2f\xfd", Format::Zst),
        (b"\x04\x22\x4d\x18", Format::Lz4),
        (b"!<arch>\ndebian-binary", Format::Deb),
        (b"\xed\xab\xee\xdb", Format::Rpm),
        (b"MSCF\0\0\0\0", Format::Cab),
        (b"070701", Format::Cpio),
        (b"070702", Format::Cpio),
        (b"070707", Format::Cpio),
    ];
    if let Some((_, format)) = STARTS.iter().find(|(start, _)| head.starts_with(start)) {
        return Some(*format);
    }
    let block = head.get(4..10);
    if head.starts_with(b"BZh")
        && head
            .get(3)
            .is_some_and(|level| (b'1'..=b'9').contains(level))
        && (block == Some(b"1AY&SY") || block == Some(b"\x17\x72\x45\x38\x50\x90"))
    {
        return Some(Format::Bz2);
    }
    is_tar(head).then_some(Format::Tar)
}

pub(super) fn by_content(path: &Path) -> Option<Format> {
    let mut file = File::open(path).ok()?;
    let head = read_at(&mut file, 0, 512).ok()?;
    if head.starts_with(b"PK\x03\x04") {
        return zip_kind(&head);
    }
    if let Some(format) = from_head(&head) {
        return Some(format);
    }
    (read_at(&mut file, 32769, 5).ok()? == b"CD001").then_some(Format::Iso)
}

pub(super) fn has_udf(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    (16..48u64)
        .map_while(|sector| read_at(&mut file, sector * 2048 + 1, 5).ok())
        .take_while(|id| !id.is_empty())
        .any(|id| id == b"NSR02" || id == b"NSR03")
}

pub(super) fn detect(path: &Path) -> Option<Format> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    match by_name(path) {
        Some(named) => Some(named.format),
        None if is_offered(path) => by_content(path),
        None => None,
    }
}

fn usable(name: &[u8]) -> bool {
    !matches!(name, b"" | b"." | b"..")
}

pub(super) fn stem(path: &Path) -> OsString {
    let name = file_name(path);
    let stem = parse(name).map_or(name, |named| &name[..named.stem]);
    OsStr::from_bytes(if usable(stem) { stem } else { name }).to_os_string()
}

pub(super) fn folder_name(path: &Path) -> OsString {
    if by_name(path).is_some() {
        return stem(path);
    }
    path.file_stem()
        .filter(|stem| usable(stem.as_bytes()))
        .map_or_else(|| stem(path), OsStr::to_os_string)
}

pub(super) fn first_volume(path: &Path) -> PathBuf {
    let name = file_name(path);
    let Some(volume) = parse(name).and_then(|named| named.volume) else {
        return path.to_path_buf();
    };
    if volume.number == 1 {
        return path.to_path_buf();
    }
    let candidates: Vec<PathBuf> = (1..=volume.end - volume.start)
        .rev()
        .map(|width| {
            let mut first = name[..volume.start].to_vec();
            first.extend(format!("{:0width$}", 1).into_bytes());
            first.extend(&name[volume.end..]);
            path.with_file_name(OsString::from_vec(first))
        })
        .collect();
    candidates
        .iter()
        .find(|candidate| candidate.is_file())
        .or(candidates.first())
        .cloned()
        .unwrap_or_else(|| path.to_path_buf())
}

fn old_volume(format: Format, rest: &[u8]) -> Option<u32> {
    let [b'.', letter, digits @ ..] = rest else {
        return None;
    };
    if digits.len() < 2 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let number = number(digits)?;
    match (format, letter.to_ascii_lowercase()) {
        (Format::Zip, b'z') => Some(number),
        (Format::Rar, letter @ b'r'..=b'z') if digits.len() == 2 => {
            Some(u32::from(letter - b'r') * 100 + number + 1)
        }
        _ => None,
    }
}

fn place_after(first: &Path, path: &Path) -> Option<u32> {
    let named = by_name(first)?;
    if path == first {
        return None;
    }
    if let Some(volume) = named.volume {
        let later = by_name(path)?.volume?.number;
        return (first_volume(path) == first)
            .then(|| later.checked_sub(volume.number))
            .flatten();
    }
    let rest = file_name(path).strip_prefix(&file_name(first)[..named.stem])?;
    old_volume(named.format, rest)
}

pub(super) fn volumes(first: &Path) -> Result<Vec<PathBuf>> {
    let mut volumes = vec![first.to_path_buf()];
    let may_be_split = by_name(first).is_some_and(|named| {
        named.volume.is_some() || matches!(named.format, Format::Zip | Format::Rar)
    });
    let Some(folder) = first.parent().filter(|_| may_be_split) else {
        return Ok(volumes);
    };
    let mut later = BTreeMap::new();
    for entry in fs::read_dir(folder).at(folder)? {
        let path = entry.at(folder)?.path();
        if let Some(place) = place_after(first, &path) {
            later.insert(place, path);
        }
    }
    while let Some(next) = u32::try_from(volumes.len())
        .ok()
        .and_then(|place| later.remove(&place))
    {
        volumes.push(next);
    }
    Ok(volumes)
}

fn split_extension(name: &[u8], is_dir: bool) -> (&[u8], &[u8]) {
    if is_dir {
        return (name, b"");
    }
    if let Some(named) = parse(name) {
        return name.split_at(named.stem);
    }
    match name.iter().rposition(|byte| *byte == b'.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => name.split_at(dot),
        _ => (name, b""),
    }
}

fn shortened(base: &[u8], limit: usize) -> &[u8] {
    if base.len() <= limit {
        return base;
    }
    let mut end = limit;
    while end > 0 && base[end] & 0xc0 == 0x80 {
        end -= 1;
    }
    &base[..end]
}

pub(super) fn numbered(name: &OsStr, number: u32, is_dir: bool) -> OsString {
    if number < 2 {
        return name.to_os_string();
    }
    let (base, extension) = split_extension(name.as_bytes(), is_dir);
    let suffix = format!(" ({number})");
    let room = NAME_LIMIT.saturating_sub(suffix.len() + extension.len());
    let mut result = shortened(base, room).to_vec();
    result.extend(suffix.into_bytes());
    result.extend(extension);
    OsString::from_vec(result)
}

fn rename_exclusive(source: &Path, target: &Path, is_dir: bool) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags};
    use rustix::io::Errno;
    match rustix::fs::renameat_with(CWD, source, CWD, target, RenameFlags::NOREPLACE) {
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
            rename_reserved(source, target, is_dir)
        }
        result => result.map_err(io::Error::from),
    }
}

fn rename_reserved(source: &Path, target: &Path, is_dir: bool) -> io::Result<()> {
    if is_dir {
        fs::create_dir(target)?;
    } else {
        File::create_new(target)?;
    }
    fs::rename(source, target).inspect_err(|_| {
        let _ = if is_dir {
            fs::remove_dir(target)
        } else {
            fs::remove_file(target)
        };
    })
}

pub(super) fn place(source: &Path, folder: &Path, name: &OsStr, is_dir: bool) -> Result<PathBuf> {
    let mut number = 1;
    loop {
        let target = folder.join(numbered(name, number, is_dir));
        match rename_exclusive(source, &target, is_dir) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error).at(&target),
            Ok(()) => return Ok(target),
        }
    }
}

pub(super) fn is_free(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn write(folder: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = folder.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn every_known_extension_is_detected_by_name_in_any_case() {
        let folder = tempfile::tempdir().unwrap();
        let cases = [
            ("a.tar.gz", Format::TarGz),
            ("a.tgz", Format::TarGz),
            ("a.tar.zst", Format::TarZst),
            ("a.tzst", Format::TarZst),
            ("a.tar.xz", Format::TarXz),
            ("a.txz", Format::TarXz),
            ("a.tar.bz2", Format::TarBz2),
            ("a.tbz2", Format::TarBz2),
            ("a.tar.lz4", Format::TarLz4),
            ("a.tar", Format::Tar),
            ("a.zip", Format::Zip),
            ("a.cbz", Format::Zip),
            ("a.7z", Format::SevenZip),
            ("a.rar", Format::Rar),
            ("a.cbr", Format::Rar),
            ("a.iso", Format::Iso),
            ("a.deb", Format::Deb),
            ("a.rpm", Format::Rpm),
            ("a.cab", Format::Cab),
            ("a.cpio", Format::Cpio),
            ("a.jar", Format::Jar),
            ("a.gz", Format::Gz),
            ("a.xz", Format::Xz),
            ("a.zst", Format::Zst),
            ("a.bz2", Format::Bz2),
            ("a.lz4", Format::Lz4),
            ("a.pkg.tar.zst", Format::TarZst),
            ("a.part1.rar", Format::Rar),
            ("a.part02.rar", Format::Rar),
            ("a.7z.001", Format::SevenZip),
            ("a.zip.001", Format::Zip),
            ("UPPER.TAR.GZ", Format::TarGz),
            ("Mixed.Zip", Format::Zip),
        ];
        for (name, format) in cases {
            let path = write(folder.path(), name, b"");
            assert_eq!(detect(&path), Some(format), "{name}");
        }
    }

    #[test]
    fn documents_and_ordinary_files_are_not_offered() {
        let folder = tempfile::tempdir().unwrap();
        let zip = b"PK\x03\x04\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x01\0\0\0a";
        for name in ["a.epub", "a.odt", "a.docx", "a.APK", "a.xlsx", "a.zip.part"] {
            assert_eq!(detect(&write(folder.path(), name, zip)), None, "{name}");
        }
        assert_eq!(detect(&write(folder.path(), "a.txt", b"hello")), None);
        assert_eq!(detect(&write(folder.path(), "empty", b"")), None);
        assert_eq!(detect(&write(folder.path(), "a.001", b"x")), None);
        assert_eq!(detect(&folder.path().join("missing.zip")), None);
    }

    #[test]
    fn only_regular_files_are_detected() {
        let folder = tempfile::tempdir().unwrap();
        let directory = folder.path().join("folder.zip");
        fs::create_dir(&directory).unwrap();
        assert_eq!(detect(&directory), None);
        let pipe = folder.path().join("pipe");
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, rustix::fs::Mode::RWXU).unwrap();
        assert_eq!(detect(&pipe), None);
        let real = write(folder.path(), "real.zip", b"");
        let link = folder.path().join("link.zip");
        symlink(&real, &link).unwrap();
        assert_eq!(detect(&link), Some(Format::Zip));
        let broken = folder.path().join("broken.zip");
        symlink("nowhere", &broken).unwrap();
        assert_eq!(detect(&broken), None);
    }

    #[test]
    fn content_identifies_files_without_a_known_extension() {
        let folder = tempfile::tempdir().unwrap();
        let mut tar = vec![0u8; 512];
        tar[257..262].copy_from_slice(b"ustar");
        let mut iso = vec![0u8; 32774];
        iso[32769..].copy_from_slice(b"CD001");
        let mut zip = b"PK\x03\x04".to_vec();
        zip.resize(30, 0);
        zip[26] = 1;
        zip.push(b'a');
        let mut epub = b"PK\x03\x04".to_vec();
        epub.resize(30, 0);
        epub[26] = 8;
        epub.extend(b"mimetype");
        let mut jar = b"PK\x03\x04".to_vec();
        jar.resize(30, 0);
        jar[26] = 20;
        jar.extend(b"META-INF/MANIFEST.MF");
        let cases: Vec<(Vec<u8>, Option<Format>)> = vec![
            (tar, Some(Format::Tar)),
            (iso, Some(Format::Iso)),
            (zip, Some(Format::Zip)),
            (epub, None),
            (jar, Some(Format::Jar)),
            (b"PK\x05\x06\0\0".to_vec(), Some(Format::Zip)),
            (b"7z\xbc\xaf\x27\x1c\0".to_vec(), Some(Format::SevenZip)),
            (b"Rar!\x1a\x07\0".to_vec(), Some(Format::Rar)),
            (b"\x1f\x8b\x08\0".to_vec(), Some(Format::Gz)),
            (b"\xfd7zXZ\0".to_vec(), Some(Format::Xz)),
            (b"\x28\xb5\x2f\xfd".to_vec(), Some(Format::Zst)),
            (b"\x04\x22\x4d\x18".to_vec(), Some(Format::Lz4)),
            (b"BZh91AY&SY".to_vec(), Some(Format::Bz2)),
            (b"BZhello world".to_vec(), None),
            (b"!<arch>\ndebian-binary   ".to_vec(), Some(Format::Deb)),
            (b"!<arch>\nlibfoo.o/   ".to_vec(), None),
            (b"\xed\xab\xee\xdb".to_vec(), Some(Format::Rpm)),
            (b"MSCF\0\0\0\0".to_vec(), Some(Format::Cab)),
            (b"070701".to_vec(), Some(Format::Cpio)),
        ];
        for (index, (bytes, format)) in cases.into_iter().enumerate() {
            let path = write(folder.path(), &format!("file-{index}"), &bytes);
            assert_eq!(detect(&path), format, "case {index}");
        }
    }

    #[test]
    fn stems_lose_the_whole_archive_extension() {
        let cases = [
            ("a.tar.gz", "a"),
            ("a.b.tar.zst", "a.b"),
            ("x.part1.rar", "x"),
            ("x.part001.rar", "x"),
            ("x.partial.rar", "x.partial"),
            ("x.7z.001", "x"),
            ("foo-1.0-x86_64.pkg.tar.zst", "foo-1.0-x86_64"),
            ("notes.txt.gz", "notes.txt"),
            ("UPPER.ZIP", "UPPER"),
            ("plain", "plain"),
            ("notes.txt", "notes.txt"),
            (".zip", ".zip"),
            ("...zip", "...zip"),
            ("..zip", "..zip"),
            ("...tar.gz", "...tar.gz"),
            ("with space.zip", "with space"),
            ("-dash.zip", "-dash"),
        ];
        for (name, expected) in cases {
            assert_eq!(
                stem(&Path::new("/some/where").join(name)),
                OsStr::new(expected),
                "{name}"
            );
        }
    }

    #[test]
    fn folder_names_differ_from_the_archive_when_the_extension_is_unknown() {
        assert_eq!(folder_name(Path::new("/a/pack.unitypackage")), "pack");
        assert_eq!(folder_name(Path::new("/a/pack")), "pack");
        assert_eq!(folder_name(Path::new("/a/pack.v2.zip")), "pack.v2");
        assert_eq!(folder_name(Path::new("/a/...x")), "...x");
    }

    #[test]
    fn stems_keep_bytes_that_are_not_utf8() {
        let path = PathBuf::from(OsString::from_vec(b"/a/raw\xff.zip".to_vec()));
        assert_eq!(stem(&path).as_bytes(), b"raw\xff");
    }

    #[test]
    fn an_archive_is_followed_by_its_volumes_in_order() {
        let cases: &[(&[&str], &[&str])] = &[
            (
                &["x.part01.rar", "x.part02.rar", "x.part03.rar"],
                &["x.part05.rar", "y.part02.rar", "x.rar", "x.r00"],
            ),
            (
                &["x.7z.001", "x.7z.002", "x.7z.003"],
                &["x.7z", "x.7z.005", "x.zip.002", "x.7z.2", "x.7z.0x4"],
            ),
            (
                &["x.zip", "x.z01", "x.z02", "x.Z03"],
                &["x.z05", "x.zip.001", "x.r00", "xy.z04", "x.z4", "x.zoo"],
            ),
            (
                &["x.rar", "x.r00", "x.r01"],
                &["x.r03", "x.s00", "x.part2.rar", "x.z01", "x.r002", "x.txt"],
            ),
            (&["x.tar.gz"], &["x.z01", "x.r00", "x.tar.gz.002"]),
            (&["x.zip"], &["x.txt"]),
        ];
        for (parts, others) in cases {
            let folder = tempfile::tempdir().unwrap();
            let made: Vec<PathBuf> = parts
                .iter()
                .map(|name| write(folder.path(), name, b""))
                .collect();
            for name in *others {
                write(folder.path(), name, b"");
            }
            assert_eq!(volumes(&made[0]).unwrap(), made, "{parts:?}");
        }
        let folder = tempfile::tempdir().unwrap();
        let first = write(folder.path(), "x.rar", b"");
        for number in 0..=101 {
            let letter = if number < 100 { 'r' } else { 's' };
            write(
                folder.path(),
                &format!("x.{letter}{:02}", number % 100),
                b"",
            );
        }
        assert_eq!(volumes(&first).unwrap().len(), 103);
    }

    #[test]
    fn later_volumes_lead_to_the_first_one() {
        let folder = tempfile::tempdir().unwrap();
        let first = write(folder.path(), "x.part01.rar", b"");
        let later = write(folder.path(), "x.part02.rar", b"");
        assert_eq!(first_volume(&later), first);
        assert_eq!(first_volume(&first), first);
        let first = write(folder.path(), "y.part1.rar", b"");
        let later = write(folder.path(), "y.part10.rar", b"");
        assert_eq!(first_volume(&later), first);
        let split = write(folder.path(), "z.7z.003", b"");
        assert_eq!(first_volume(&split), folder.path().join("z.7z.001"));
        let plain = folder.path().join("plain.zip");
        assert_eq!(first_volume(&plain), plain);
        assert!(is_split(&split));
        assert!(!is_split(&later));
    }

    #[test]
    fn numbers_go_before_the_extension() {
        let cases = [
            ("a.txt", 2, false, "a (2).txt"),
            ("a.txt", 1, false, "a.txt"),
            ("a.tar.gz", 3, false, "a (3).tar.gz"),
            ("v1.2", 2, true, "v1.2 (2)"),
            (".bashrc", 2, false, ".bashrc (2)"),
            ("noext", 2, false, "noext (2)"),
            ("dot.", 2, false, "dot. (2)"),
        ];
        for (name, number, is_dir, expected) in cases {
            assert_eq!(numbered(OsStr::new(name), number, is_dir), expected);
        }
    }

    #[test]
    fn numbered_names_stay_within_the_name_limit() {
        let long = format!("{}.txt", "é".repeat(125));
        let result = numbered(OsStr::new(&long), 12, false);
        assert!(result.len() <= 255);
        let text = result.to_str().unwrap();
        assert!(text.ends_with("é (12).txt"));
    }

    #[test]
    fn placing_never_replaces_anything() {
        let folder = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(folder.path()).unwrap();
        write(folder.path(), "a.txt", b"old");
        symlink("nowhere", folder.path().join("a (2).txt")).unwrap();
        let source = write(staging.path(), "a.txt", b"new");
        let placed = place(&source, folder.path(), OsStr::new("a.txt"), false).unwrap();
        assert_eq!(placed, folder.path().join("a (3).txt"));
        assert_eq!(fs::read(folder.path().join("a.txt")).unwrap(), b"old");
        assert_eq!(fs::read(placed).unwrap(), b"new");

        fs::create_dir(folder.path().join("dir")).unwrap();
        let source = staging.path().join("dir");
        fs::create_dir(&source).unwrap();
        let placed = place(&source, folder.path(), OsStr::new("dir"), true).unwrap();
        assert_eq!(placed, folder.path().join("dir (2)"));
    }

    #[test]
    fn reserving_works_without_kernel_support_for_exclusive_renames() {
        let folder = tempfile::tempdir().unwrap();
        let old = write(folder.path(), "old", b"old");
        let new = write(folder.path(), "new", b"new");
        let error = rename_reserved(&new, &old, false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&old).unwrap(), b"old");
        let free = folder.path().join("free");
        rename_reserved(&new, &free, false).unwrap();
        assert_eq!(fs::read(&free).unwrap(), b"new");

        let directory = folder.path().join("directory");
        fs::create_dir(&directory).unwrap();
        write(&directory, "inside", b"x");
        assert!(rename_reserved(&directory, &free, true).is_err());
        let moved = folder.path().join("moved");
        rename_reserved(&directory, &moved, true).unwrap();
        assert!(moved.join("inside").is_file());
        let gone = folder.path().join("gone");
        assert!(rename_reserved(&gone, &folder.path().join("target"), false).is_err());
        assert!(is_free(&folder.path().join("target")));
    }

    #[test]
    fn udf_images_are_recognised() {
        let folder = tempfile::tempdir().unwrap();
        let mut image = vec![0u8; 2048 * 20];
        image[2048 * 16 + 1..2048 * 16 + 6].copy_from_slice(b"CD001");
        let plain = write(folder.path(), "plain.iso", &image);
        assert!(!has_udf(&plain));
        image[2048 * 18 + 1..2048 * 18 + 6].copy_from_slice(b"NSR02");
        assert!(has_udf(&write(folder.path(), "udf.iso", &image)));
        assert!(!has_udf(&folder.path().join("missing")));
    }

    #[test]
    fn odd_names_and_contents_are_judged_without_a_crash() {
        let samples: Vec<&[u8]> = vec![
            b"a.tar.gz",
            b"a.part01.rar",
            b"a.r00",
            b"a.7z.001",
            b"\xff.zip.\xfe",
            b".zip",
            b"PK\x03\x04\x14\0\0\0\x08\0mimetypeapplication/epub+zip",
            b"Rar!\x1a\x07\x01\0",
            b"7z\xbc\xaf\x27\x1c",
            b"\x1f\x8b\x08",
        ];
        crate::damage::damaged(&samples, 5000, |bytes| {
            parse(bytes);
            from_head(bytes);
            is_tar(bytes);
            if usable(bytes) && !bytes.contains(&b'/') && !bytes.contains(&0) {
                let path = Path::new("/x").join(OsStr::from_bytes(bytes));
                by_name(&path);
                assert!(usable(stem(&path).as_bytes()), "{path:?}");
                assert!(usable(folder_name(&path).as_bytes()), "{path:?}");
                for number in [1, 2, 4_000_000_000] {
                    let name = numbered(OsStr::from_bytes(bytes), number, false);
                    assert!(name.len() <= bytes.len().max(255), "{name:?}");
                }
            }
        });
    }
}
