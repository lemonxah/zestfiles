use super::tool::{self, Tools};
use crate::{Control, process};
use chrono::{Local, NaiveDate, TimeZone};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime};

const END: &[u8] = b"PK\x05\x06";
const END64: &[u8] = b"PK\x06\x06";
const LOCATOR64: &[u8] = b"PK\x06\x07";
const HEADER: &[u8] = b"PK\x01\x02";
const DIRECTORY_LIMIT: u64 = 1 << 30;
const UNIX: u8 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) name: Vec<u8>,
    pub(super) flagged_utf8: bool,
    pub(super) host: u8,
    pub(super) encrypted: bool,
    pub(super) method: u16,
    pub(super) size: u64,
    pub(super) modified: Option<SystemTime>,
    pub(super) is_dir: bool,
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

fn read_at(file: &mut File, offset: u64, length: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.take(length).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == length).then_some(bytes)
}

struct Directory {
    bytes: Vec<u8>,
    count: u64,
    wraps: bool,
}

fn directory(file: &mut File) -> Option<Directory> {
    let length = file.metadata().ok()?.len();
    let tail_length = length.min(65557);
    let tail_start = length - tail_length;
    let tail = read_at(file, tail_start, tail_length)?;
    let end = (0..=tail.len().checked_sub(22)?).rev().find(|offset| {
        tail[*offset..].starts_with(END)
            && u16_at(&tail, offset + 20)
                .is_some_and(|comment| offset + 22 + usize::from(comment) <= tail.len())
    })?;
    let mut count = u64::from(u16_at(&tail, end + 10)?);
    let mut size = u64::from(u32_at(&tail, end + 12)?);
    let mut offset = u64::from(u32_at(&tail, end + 16)?);
    let mut stop = tail_start + end as u64;
    let mut wraps = true;
    let locator = end
        .checked_sub(20)
        .filter(|start| tail[*start..].starts_with(LOCATOR64));
    if let Some(locator) = locator {
        let claimed = u64_at(&tail, locator + 8)?;
        let adjacent = (tail_start + locator as u64).checked_sub(56);
        let (position, record) = [Some(claimed), adjacent]
            .into_iter()
            .flatten()
            .filter_map(|position| Some((position, read_at(file, position, 56)?)))
            .find(|(_, record)| record.starts_with(END64))?;
        if u32_at(&record, 16)? != 0 || u32_at(&record, 20)? != 0 {
            return None;
        }
        count = u64_at(&record, 32)?;
        size = u64_at(&record, 40)?;
        offset = u64_at(&record, 48)?;
        stop = position;
        wraps = false;
    } else if u16_at(&tail, end + 4)? != 0 || u16_at(&tail, end + 6)? != 0 {
        return None;
    }
    if size > DIRECTORY_LIMIT {
        return None;
    }
    let bytes = [stop.checked_sub(size), Some(offset)]
        .into_iter()
        .flatten()
        .filter_map(|start| read_at(file, start, size))
        .find(|bytes| count == 0 || bytes.starts_with(HEADER))?;
    Some(Directory {
        bytes,
        count,
        wraps,
    })
}

fn dos_time(date: u16, time: u16) -> Option<SystemTime> {
    let day = NaiveDate::from_ymd_opt(
        1980 + i32::from(date >> 9),
        u32::from(date >> 5 & 15),
        u32::from(date & 31),
    )?;
    let moment = day.and_hms_opt(
        u32::from(time >> 11),
        u32::from(time >> 5 & 63),
        u32::from(time & 31) * 2,
    )?;
    Some(Local.from_local_datetime(&moment).earliest()?.into())
}

fn windows_time(ticks: u64) -> Option<SystemTime> {
    let since = ticks.checked_sub(116_444_736_000_000_000)?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(
        since / 10_000_000,
        (since % 10_000_000) as u32 * 100,
    ))
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut sum = flate2::Crc::new();
    sum.update(bytes);
    sum.sum()
}

fn read_extra(mut extra: &[u8], entry: &mut Entry, large: bool) {
    while let (Some(id), Some(length)) = (u16_at(extra, 0), u16_at(extra, 2)) {
        let Some(data) = extra.get(4..4 + usize::from(length)) else {
            return;
        };
        match id {
            0x0001 if large => entry.size = u64_at(data, 0).unwrap_or(entry.size),
            0x5455 if data.first().is_some_and(|flags| flags & 1 != 0) => {
                if let Some(seconds) = u32_at(data, 1) {
                    entry.modified = tool::unix_time(i64::from(seconds as i32), 0);
                }
            }
            0x000a if u16_at(data, 4) == Some(1) => {
                entry.modified = u64_at(data, 8).and_then(windows_time).or(entry.modified);
            }
            0x7075
                if data.first() == Some(&1) && u32_at(data, 1) == Some(checksum(&entry.name)) =>
            {
                if let Some(name) = data.get(5..).filter(|name| !name.is_empty()) {
                    entry.name = name.to_vec();
                    entry.flagged_utf8 = true;
                }
            }
            _ => {}
        }
        extra = &extra[4 + usize::from(length)..];
    }
}

pub(super) fn read(path: &Path) -> Option<Vec<Entry>> {
    let mut file = File::open(path).ok()?;
    let directory = directory(&mut file)?;
    let mut rest = directory.bytes.as_slice();
    let mut entries = Vec::new();
    while rest.starts_with(HEADER) {
        let host = *rest.get(5)?;
        let flags = u16_at(rest, 8)?;
        let size = u32_at(rest, 24)?;
        let name_end = 46 + usize::from(u16_at(rest, 28)?);
        let extra_end = name_end + usize::from(u16_at(rest, 30)?);
        let end = extra_end + usize::from(u16_at(rest, 32)?);
        let attributes = u32_at(rest, 38)?;
        let mut entry = Entry {
            name: rest.get(46..name_end)?.to_vec(),
            flagged_utf8: flags & 0x800 != 0,
            host,
            encrypted: flags & 1 != 0,
            method: u16_at(rest, 10)?,
            size: u64::from(size),
            modified: dos_time(u16_at(rest, 14)?, u16_at(rest, 12)?),
            is_dir: false,
        };
        read_extra(rest.get(name_end..extra_end)?, &mut entry, size == u32::MAX);
        entry.is_dir = entry.name.ends_with(b"/")
            || match host {
                UNIX => attributes >> 16 & 0o170000 == 0o040000,
                _ => attributes & 0x10 != 0,
            };
        entries.push(entry);
        rest = rest.get(end..)?;
    }
    let found = entries.len() as u64;
    let complete = if directory.wraps {
        found & 0xffff == directory.count
    } else {
        found == directory.count
    };
    complete.then_some(entries)
}

fn convert(names: &[&[u8]], charset: &str, control: &Control) -> Option<Vec<String>> {
    let mut command = tool::command(&process::find_program("iconv")?);
    command.args(["-f", charset, "-t", "UTF-8"]);
    let output = process::capture(&mut command, Some(&names.join(&0)), control).ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let result: Vec<String> = text.split('\0').map(str::to_string).collect();
    (output.success && result.len() == names.len()).then_some(result)
}

fn is_japanese(name: &str) -> bool {
    let wide = |letter: char| matches!(letter, '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}');
    name.chars()
        .zip(name.chars().skip(1))
        .any(|(first, second)| wide(first) && wide(second))
}

pub(super) fn charset(entries: &[Entry], control: &Control) -> Option<&'static str> {
    let odd: Vec<&Entry> = entries
        .iter()
        .filter(|entry| !entry.flagged_utf8 && std::str::from_utf8(&entry.name).is_err())
        .collect();
    if odd.is_empty() {
        return None;
    }
    let names: Vec<&[u8]> = odd.iter().map(|entry| entry.name.as_slice()).collect();
    let japanese = convert(&names, "CP932", control)
        .is_some_and(|names| names.iter().any(|name| is_japanese(name)));
    if japanese {
        Some("CP932")
    } else {
        odd.iter()
            .all(|entry| entry.host != UNIX)
            .then_some("CP437")
    }
}

pub(super) fn decode(names: &[&[u8]], charset: Option<&str>, control: &Control) -> Vec<String> {
    let odd: Vec<&[u8]> = names
        .iter()
        .copied()
        .filter(|name| std::str::from_utf8(name).is_err())
        .collect();
    let mut converted = charset
        .and_then(|charset| convert(&odd, charset, control))
        .unwrap_or_default()
        .into_iter();
    names
        .iter()
        .map(|name| match std::str::from_utf8(name) {
            Ok(name) => name.to_string(),
            Err(_) => converted
                .next()
                .unwrap_or_else(|| String::from_utf8_lossy(name).into_owned()),
        })
        .collect()
}

pub(super) fn display_names(
    entries: &[Entry],
    charset: Option<&str>,
    control: &Control,
) -> Vec<String> {
    let names: Vec<&[u8]> = entries.iter().map(|entry| entry.name.as_slice()).collect();
    decode(&names, charset, control)
        .into_iter()
        .zip(entries)
        .map(|(name, entry)| {
            let name = if entry.host != UNIX && !name.contains('/') {
                name.replace('\\', "/")
            } else {
                name
            };
            name.trim_end_matches('/').to_string()
        })
        .collect()
}

pub(super) fn suits_bsdtar(entries: &[Entry]) -> bool {
    let mut names: Vec<&[u8]> = entries.iter().map(|entry| entry.name.as_slice()).collect();
    names.sort_unstable();
    entries
        .iter()
        .all(|entry| !entry.encrypted && matches!(entry.method, 0 | 8))
        && names.windows(2).all(|pair| pair[0] != pair[1])
}

pub(super) fn needs_seven_zip(tools: &Tools, entries: &[Entry]) -> bool {
    tools.seven_zip.is_some() && !suits_bsdtar(entries)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::fs;

    pub(crate) struct Sample<'a> {
        pub(crate) name: &'a [u8],
        pub(crate) data: &'a [u8],
        pub(crate) host: u8,
        pub(crate) mode: u32,
        pub(crate) flags: u16,
        pub(crate) extra: &'a [u8],
    }

    impl<'a> Sample<'a> {
        pub(crate) fn file(name: &'a [u8], data: &'a [u8]) -> Self {
            Self {
                name,
                data,
                host: UNIX,
                mode: 0o100644,
                flags: 0,
                extra: b"",
            }
        }

        pub(crate) fn link(name: &'a [u8], target: &'a [u8]) -> Self {
            Self {
                mode: 0o120777,
                ..Self::file(name, target)
            }
        }
    }

    fn crc32(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
            })
        })
    }

    pub(crate) fn build(samples: &[Sample]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for sample in samples {
            let offset = out.len() as u32;
            let mut shared = Vec::new();
            shared.extend(20u16.to_le_bytes());
            shared.extend(sample.flags.to_le_bytes());
            shared.extend(0u16.to_le_bytes());
            shared.extend(0x6000u16.to_le_bytes());
            shared.extend(0x5752u16.to_le_bytes());
            shared.extend(crc32(sample.data).to_le_bytes());
            shared.extend((sample.data.len() as u32).to_le_bytes());
            shared.extend((sample.data.len() as u32).to_le_bytes());
            shared.extend((sample.name.len() as u16).to_le_bytes());
            out.extend(b"PK\x03\x04");
            out.extend(&shared);
            out.extend(0u16.to_le_bytes());
            out.extend(sample.name);
            out.extend(sample.data);
            directory.extend(HEADER);
            directory.extend([20, sample.host]);
            directory.extend(&shared);
            directory.extend((sample.extra.len() as u16).to_le_bytes());
            directory.extend([0; 6]);
            directory.extend((sample.mode << 16).to_le_bytes());
            directory.extend(offset.to_le_bytes());
            directory.extend(sample.name);
            directory.extend(sample.extra);
        }
        let start = out.len() as u32;
        out.extend(&directory);
        out.extend(END);
        out.extend([0; 4]);
        out.extend((samples.len() as u16).to_le_bytes());
        out.extend((samples.len() as u16).to_le_bytes());
        out.extend((directory.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    fn parse(bytes: &[u8]) -> Option<Vec<Entry>> {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.zip");
        fs::write(&path, bytes).unwrap();
        read(&path)
    }

    #[test]
    fn reads_names_sizes_and_kinds() {
        let entries = parse(&build(&[
            Sample::file(b"dir/", b""),
            Sample::file(b"dir/new\nline", b"abc"),
            Sample {
                mode: 0o040755,
                ..Sample::file(b"other", b"")
            },
        ]))
        .unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].is_dir);
        assert!(entries[2].is_dir);
        assert_eq!(entries[1].name, b"dir/new\nline");
        assert_eq!(entries[1].size, 3);
        assert!(!entries[1].is_dir && !entries[1].encrypted);
        assert!(entries[1].modified.is_some());
    }

    #[test]
    fn tolerates_a_prefix_and_trailing_bytes() {
        let zip = build(&[Sample::file(b"a", b"1")]);
        let mut wrapped = b"#!/bin/sh\nexit\n".to_vec();
        wrapped.extend(&zip);
        wrapped.extend(b"trailing");
        assert_eq!(parse(&wrapped).unwrap()[0].name, b"a");
        assert_eq!(parse(&build(&[])).unwrap(), []);
    }

    #[test]
    fn refuses_damaged_directories() {
        let zip = build(&[Sample::file(b"a", b"1"), Sample::file(b"b", b"2")]);
        assert_eq!(parse(&zip[..zip.len() - 30]), None);
        assert_eq!(parse(b""), None);
        assert_eq!(parse(b"PK\x05\x06"), None);
        let mut wrong = zip.clone();
        let end = wrong.len() - 22;
        wrong[end + 10] = 9;
        assert_eq!(parse(&wrong), None);
        let mut disk = zip;
        disk[end + 4] = 1;
        assert_eq!(parse(&disk), None);
    }

    #[test]
    fn extra_fields_override_the_basic_values() {
        let mut extra = Vec::new();
        extra.extend(0x5455u16.to_le_bytes());
        extra.extend(5u16.to_le_bytes());
        extra.push(1);
        extra.extend(1_700_000_000u32.to_le_bytes());
        extra.extend(0x7075u16.to_le_bytes());
        extra.extend(8u16.to_le_bytes());
        extra.push(1);
        extra.extend(crc32(b"raw").to_le_bytes());
        extra.extend("日".as_bytes());
        let entries = parse(&build(&[Sample {
            extra: &extra,
            ..Sample::file(b"raw", b"x")
        }]))
        .unwrap();
        assert_eq!(entries[0].name, "日".as_bytes());
        assert!(entries[0].flagged_utf8);
        assert_eq!(entries[0].modified, tool::unix_time(1_700_000_000, 0));
    }

    #[test]
    fn a_second_name_that_belongs_to_another_name_is_ignored() {
        let mut extra = vec![0x75, 0x70, 14, 0, 1];
        extra.extend(crc32(b"old name").to_le_bytes());
        extra.extend(b"photo.jpg");
        let zip = build(&[Sample {
            extra: &extra,
            ..Sample::file(b"evil.desktop", b"x")
        }]);
        let entries = parse(&zip).unwrap();
        assert_eq!(entries[0].name, b"evil.desktop");
        assert!(!entries[0].flagged_utf8);
    }

    #[test]
    fn large_sizes_and_windows_times_are_read() {
        let mut entry = Entry {
            name: b"a".to_vec(),
            flagged_utf8: false,
            host: 0,
            encrypted: false,
            method: 0,
            size: u64::from(u32::MAX),
            modified: None,
            is_dir: false,
        };
        let mut extra = vec![1, 0, 8, 0];
        extra.extend(6_000_000_000u64.to_le_bytes());
        extra.extend([0x0a, 0, 32, 0, 0, 0, 0, 0, 1, 0, 24, 0]);
        extra.extend(133_444_736_000_000_000u64.to_le_bytes());
        extra.extend([0; 16]);
        read_extra(&extra, &mut entry, true);
        assert_eq!(entry.size, 6_000_000_000);
        assert_eq!(entry.modified, tool::unix_time(1_700_000_000, 0));
        read_extra(b"\x01\x00\xff\xff", &mut entry, true);
        assert_eq!(entry.size, 6_000_000_000);
    }

    #[test]
    fn old_encodings_are_recognised() {
        if process::find_program("iconv").is_none() {
            return;
        }
        let control = Control::default();
        let japanese = b"\x93\xfa\x96{\x8c\xea.txt";
        let dos = |name: &'static [u8]| Sample {
            host: 0,
            ..Sample::file(name, b"")
        };
        let entries = parse(&build(&[dos(japanese), dos(b"plain.txt")])).unwrap();
        let found = charset(&entries, &control);
        assert_eq!(found, Some("CP932"));
        assert_eq!(
            display_names(&entries, found, &control),
            ["日本語.txt", "plain.txt"]
        );
        let entries = parse(&build(&[dos(b"W\x94rter.txt"), dos(b"caf\x82")])).unwrap();
        let found = charset(&entries, &control);
        assert_eq!(found, Some("CP437"));
        assert_eq!(
            display_names(&entries, found, &control),
            ["Wörter.txt", "café"]
        );
        let entries = parse(&build(&[Sample::file(b"raw\xff", b"")])).unwrap();
        assert_eq!(charset(&entries, &control), None);
        assert_eq!(display_names(&entries, None, &control), ["raw\u{fffd}"]);
    }

    #[test]
    fn backslashes_separate_folders_only_in_archives_from_windows() {
        let control = Control::default();
        let entries = parse(&build(&[
            Sample {
                host: 0,
                ..Sample::file(b"dir\\file", b"")
            },
            Sample::file(b"back\\slash", b""),
        ]))
        .unwrap();
        assert_eq!(
            display_names(&entries, None, &control),
            ["dir/file", "back\\slash"]
        );
    }

    #[test]
    fn duplicates_encryption_and_rare_methods_need_seven_zip() {
        let plain = parse(&build(&[Sample::file(b"a", b""), Sample::file(b"b", b"")])).unwrap();
        assert!(suits_bsdtar(&plain));
        let twice = parse(&build(&[Sample::file(b"a", b""), Sample::file(b"a", b"")])).unwrap();
        assert!(!suits_bsdtar(&twice));
        let secret = parse(&build(&[Sample {
            flags: 1,
            ..Sample::file(b"a", b"")
        }]))
        .unwrap();
        assert!(secret[0].encrypted && !suits_bsdtar(&secret));
        let mut rare = plain;
        rare[0].method = 9;
        assert!(!suits_bsdtar(&rare));
    }

    #[test]
    fn impossible_dates_are_left_out() {
        assert_eq!(dos_time(0, 0), None);
        assert_eq!(dos_time(0x5752, 0xffff), None);
        assert_eq!(windows_time(0), None);
    }

    #[test]
    fn damaged_archives_are_read_without_a_crash() {
        let mut extra = vec![0x55, 0x54, 5, 0, 1, 0, 0, 0, 0, 1, 0, 8, 0];
        extra.extend([0xff; 8]);
        extra.extend([0x0a, 0, 32, 0, 0, 0, 0, 0, 1, 0, 24, 0]);
        extra.extend([0xff; 24]);
        extra.extend([0x75, 0x70, 6, 0, 1, 0, 0, 0, 0, b'x']);
        let zip = build(&[
            Sample::file(b"dir/", b""),
            Sample {
                extra: &extra,
                ..Sample::file(b"dir/\x93\xfa.txt", b"abc")
            },
        ]);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.zip");
        crate::damage::damaged(&[&zip, &build(&[])], 3000, |bytes| {
            fs::write(&path, bytes).unwrap();
            if let Some(entries) = read(&path) {
                assert!(entries.len() <= bytes.len() / 46);
                let _ = suits_bsdtar(&entries);
            }
        });
    }
}
