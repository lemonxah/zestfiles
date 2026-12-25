use crate::preview::{EXIF_LIMIT, exif_text, exif_time, is_media, media_tag, probe, read_exif};
use crate::{Control, mime, process, thumbs};
use chrono::NaiveDateTime;
use exif::Tag;
use serde_json::Value as Json;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub const LARGEST_PHOTO: u64 = EXIF_LIMIT;

const PHOTO_TIME: Duration = Duration::from_secs(10);
const WORKERS: usize = 4;
const REPORT_EVERY: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    TooLarge,
    TooLong,
    NoProgram,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Photo {
    pub original: Option<NaiveDateTime>,
    pub digitised: Option<NaiveDateTime>,
    pub trouble: Option<Trouble>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Song {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track: Option<u32>,
    pub trouble: Option<Trouble>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub photos: bool,
    pub songs: bool,
}

impl Wanted {
    pub fn nothing(self) -> bool {
        self == Self::default()
    }

    pub fn without(self, other: Self) -> Self {
        Self {
            photos: self.photos && !other.photos,
            songs: self.songs && !other.songs,
        }
    }

    pub fn with(self, other: Self) -> Self {
        Self {
            photos: self.photos || other.photos,
            songs: self.songs || other.songs,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub photos: HashMap<PathBuf, Photo>,
    pub songs: HashMap<PathBuf, Song>,
}

impl Found {
    pub fn add(&mut self, other: Self) {
        self.photos.extend(other.photos);
        self.songs.extend(other.songs);
    }

    pub fn has(&self, path: &Path, wanted: Wanted) -> bool {
        (!wanted.photos || self.photos.contains_key(path))
            && (!wanted.songs || self.songs.contains_key(path))
    }
}

struct Timed<'a> {
    file: File,
    control: &'a Control,
    until: Instant,
}

impl Read for Timed<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.control.check().map_err(io::Error::other)?;
        if Instant::now() >= self.until {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.file.read(buffer)
    }
}

impl Seek for Timed<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

fn photo(path: &Path, largest: u64, time: Duration, control: &Control) -> Photo {
    if !mime::for_path(path).starts_with("image/") {
        return Photo::default();
    }
    let Ok(file) = thumbs::open_regular(path) else {
        return Photo::default();
    };
    if file
        .metadata()
        .is_ok_and(|metadata| metadata.len() > largest)
    {
        return Photo {
            trouble: Some(Trouble::TooLarge),
            ..Photo::default()
        };
    }
    let until = Instant::now() + time;
    let exif = thumbs::quietly(|| {
        read_exif(&mut BufReader::new(Timed {
            file,
            control,
            until,
        }))
    });
    let Some(exif) = exif else {
        return Photo {
            trouble: (Instant::now() >= until).then_some(Trouble::TooLong),
            ..Photo::default()
        };
    };
    let time = |tag| exif_time(&exif_text(&exif, tag)?);
    Photo {
        original: time(Tag::DateTimeOriginal),
        digitised: time(Tag::DateTimeDigitized),
        trouble: None,
    }
}

fn song(path: &Path, control: &Control) -> Song {
    let regular = fs::metadata(path).is_ok_and(|metadata| metadata.is_file());
    if !regular || !is_media(&mime::for_path(path)) {
        return Song::default();
    }
    if process::find_program("ffprobe").is_none() {
        return Song {
            trouble: Some(Trouble::NoProgram),
            ..Song::default()
        };
    }
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    match probe(&path, control) {
        Ok(Some(probe)) => tags(&probe),
        _ => Song::default(),
    }
}

fn tags(probe: &Json) -> Song {
    Song {
        title: media_tag(probe, "title"),
        artist: media_tag(probe, "artist"),
        album: media_tag(probe, "album"),
        track: media_tag(probe, "track").and_then(|text| {
            let digits = text
                .find(|letter: char| !letter.is_ascii_digit())
                .unwrap_or(text.len());
            text[..digits].parse().ok()
        }),
        trouble: None,
    }
}

pub fn read(paths: &[PathBuf], wanted: Wanted, control: &Control, report: &(dyn Fn(Found) + Sync)) {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut found = Found::default();
        let mut reported = Instant::now();
        while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
            if wanted.photos {
                let photo = photo(path, LARGEST_PHOTO, PHOTO_TIME, control);
                found.photos.insert(path.clone(), photo);
            }
            if wanted.songs {
                found.songs.insert(path.clone(), song(path, control));
            }
            if control.is_cancelled() {
                return;
            }
            if reported.elapsed() >= REPORT_EVERY {
                report(std::mem::take(&mut found));
                reported = Instant::now();
            }
        }
        if found != Found::default() {
            report(found);
        }
    };
    thread::scope(|scope| {
        for _ in 0..WORKERS.min(paths.len()) {
            scope.spawn(work);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rename::{
        DateSource, Note, Part, Place, Problem, Rule, apply, preview, preview_with, wanted,
    };
    use crate::{Entry, entry};
    use exif::experimental::Writer;
    use exif::{Field, In, Value};
    use image::codecs::jpeg::JpegEncoder;
    use image::{DynamicImage, ImageEncoder};
    use std::io::Cursor;
    use std::os::unix::fs::symlink;
    use std::sync::Mutex;
    use tempfile::TempDir;

    fn moment(text: &str) -> Option<NaiveDateTime> {
        Some(NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap())
    }

    fn picture(dates: &[(Tag, &str)]) -> Vec<u8> {
        let fields: Vec<Field> = dates
            .iter()
            .map(|(tag, text)| Field {
                tag: *tag,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![text.as_bytes().to_vec()]),
            })
            .collect();
        let mut writer = Writer::new();
        fields.iter().for_each(|field| writer.push_field(field));
        let mut exif = Cursor::new(Vec::new());
        writer.write(&mut exif, false).unwrap();
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new(&mut bytes);
        encoder.set_exif_metadata(exif.into_inner()).unwrap();
        encoder.encode_image(&DynamicImage::new_rgb8(3, 2)).unwrap();
        bytes
    }

    fn folder(files: &[(&str, Vec<u8>)]) -> TempDir {
        let folder = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            fs::write(folder.path().join(name), bytes).unwrap();
        }
        folder
    }

    fn look(path: &Path) -> Photo {
        photo(path, LARGEST_PHOTO, PHOTO_TIME, &Control::new())
    }

    #[test]
    fn both_dates_of_a_photo_are_read() {
        let folder = folder(&[
            (
                "both.jpg",
                picture(&[
                    (Tag::DateTimeOriginal, "2021:02:03 04:05:06"),
                    (Tag::DateTimeDigitized, "2022:02:03 04:05:06"),
                    (Tag::DateTime, "2023:02:03 04:05:06"),
                ]),
            ),
            (
                "scan",
                picture(&[
                    (Tag::DateTimeOriginal, "0000:00:00 00:00:00"),
                    (Tag::DateTimeDigitized, "2022:02:03 04:05:06"),
                ]),
            ),
            (
                "edited.jpg",
                picture(&[(Tag::DateTime, "2023:02:03 04:05:06")]),
            ),
            ("broken.jpg", b"\xff\xd8\xff\xe1".to_vec()),
            ("text.txt", b"2021:02:03 04:05:06".to_vec()),
        ]);
        let at = |name: &str| look(&folder.path().join(name));
        let both = at("both.jpg");
        assert_eq!(both.original, moment("2021-02-03 04:05:06"));
        assert_eq!(both.digitised, moment("2022-02-03 04:05:06"));
        assert_eq!(at("scan").original, None);
        assert_eq!(at("scan").digitised, moment("2022-02-03 04:05:06"));
        for name in ["edited.jpg", "broken.jpg", "text.txt", "missing.jpg", "."] {
            assert_eq!(at(name), Photo::default(), "{name}");
        }
        let link = folder.path().join("link");
        symlink("both.jpg", &link).unwrap();
        assert_eq!(look(&link), both);
    }

    #[test]
    fn size_and_time_are_limited() {
        let bytes = picture(&[(Tag::DateTimeOriginal, "2021:02:03 04:05:06")]);
        let size = bytes.len() as u64;
        let folder = folder(&[("a.jpg", bytes)]);
        let path = folder.path().join("a.jpg");
        let read = |largest, time| photo(&path, largest, time, &Control::new());
        assert_eq!(read(size - 1, PHOTO_TIME).trouble, Some(Trouble::TooLarge));
        assert_eq!(read(size, PHOTO_TIME).trouble, None);
        assert!(read(size, PHOTO_TIME).original.is_some());
        let late = read(size, Duration::ZERO);
        assert_eq!(late.trouble, Some(Trouble::TooLong));
        assert_eq!(late.original, None);
    }

    #[test]
    fn tags_of_music_are_cleaned() {
        let probe = |tags: &str| {
            serde_json::from_str(&format!("{{\"format\":{{\"tags\":{tags}}}}}")).unwrap()
        };
        let song = tags(&probe(
            r#"{"TITLE":" One\nTwo ","artist":"AC/DC","track":"03/12"}"#,
        ));
        assert_eq!(song.title.as_deref(), Some("One Two"));
        assert_eq!(song.artist.as_deref(), Some("AC/DC"));
        assert_eq!((song.album, song.track), (None, Some(3)));
        for text in ["", "x", "-1", "99999999999"] {
            let probe = probe(&format!("{{\"track\":\"{text}\"}}"));
            assert_eq!(tags(&probe).track, None, "{text}");
        }
    }

    #[test]
    fn a_sound_file_gives_its_tags() {
        if process::find_program("ffprobe").is_none() {
            return;
        }
        let mut list = b"INFO".to_vec();
        for (name, text) in [
            (b"INAM", "Song\0"),
            (b"IART", "Band\0"),
            (b"IPRD", "Record"),
            (b"IPRT", "7\0"),
        ] {
            list.extend(name);
            list.extend((text.len() as u32).to_le_bytes());
            list.extend(text.as_bytes());
            if text.len() % 2 == 1 {
                list.push(0);
            }
        }
        let mut body =
            b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0".to_vec();
        body.extend(b"LIST");
        body.extend((list.len() as u32).to_le_bytes());
        body.extend(list);
        body.extend(b"data\x40\x1f\0\0");
        body.extend([128; 8000]);
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((body.len() as u32).to_le_bytes());
        bytes.extend(body);
        let folder = folder(&[("-a: 1.wav", bytes), ("notes.txt", b"x".to_vec())]);
        let read = |name: &str| song(&folder.path().join(name), &Control::new());
        assert_eq!(
            read("-a: 1.wav"),
            Song {
                title: Some("Song".into()),
                artist: Some("Band".into()),
                album: Some("Record".into()),
                track: Some(7),
                trouble: None,
            }
        );
        assert_eq!(read("notes.txt"), Song::default());
        assert_eq!(read("."), Song::default());
    }

    #[test]
    fn every_file_is_reported_once_unless_cancelled() {
        let names: Vec<String> = (0..30).map(|number| format!("{number}.txt")).collect();
        let files: Vec<(&str, Vec<u8>)> = names
            .iter()
            .map(|name| (name.as_str(), Vec::new()))
            .collect();
        let folder = folder(&files);
        let paths: Vec<PathBuf> = names.iter().map(|name| folder.path().join(name)).collect();
        let wanted = Wanted {
            photos: true,
            songs: true,
        };
        let collect = |control: &Control| {
            let all = Mutex::new((Found::default(), 0));
            read(&paths, wanted, control, &|found| {
                let mut all = all.lock().unwrap();
                all.1 += found.photos.len();
                all.0.add(found);
            });
            all.into_inner().unwrap()
        };
        let (found, count) = collect(&Control::new());
        assert_eq!(count, 30);
        assert!(paths.iter().all(|path| found.has(path, wanted)));
        assert!(!found.has(Path::new("/other"), wanted));
        assert!(found.has(Path::new("/other"), Wanted::default()));
        let control = Control::new();
        control.cancel();
        assert_eq!(collect(&control).1, 0);
    }

    fn taken(format: &str) -> Rule {
        Rule::Date {
            source: DateSource::Taken,
            format: format.into(),
            place: Place::Start,
            separator: " ".into(),
        }
    }

    fn entries(folder: &TempDir, names: &[&str]) -> Vec<Entry> {
        let modified = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        names
            .iter()
            .map(|name| Entry {
                modified: Some(modified),
                ..entry::read(folder.path().join(name)).unwrap()
            })
            .collect()
    }

    fn all(entries: &[Entry], wanted: Wanted) -> Found {
        let paths: Vec<PathBuf> = entries.iter().map(|entry| entry.path.clone()).collect();
        let found = Mutex::new(Found::default());
        read(&paths, wanted, &Control::new(), &|more| {
            found.lock().unwrap().add(more);
        });
        found.into_inner().unwrap()
    }

    #[test]
    fn photos_are_renamed_by_the_date_they_were_taken() {
        let folder = folder(&[
            (
                "a.jpg",
                picture(&[(Tag::DateTimeOriginal, "2021:03:28 02:30:59")]),
            ),
            (
                "b.jpg",
                picture(&[(Tag::DateTimeDigitized, "2022:02:03 04:05:06")]),
            ),
            ("c.jpg", b"no picture".to_vec()),
        ]);
        let entries = entries(&folder, &["a.jpg", "b.jpg", "c.jpg"]);
        let rules = [taken("%Y%m%d-%H%M%S")];
        assert!(wanted(&rules[0]).photos && !wanted(&rules[0]).songs);
        let unread = preview(&entries, &rules, Part::Name).unwrap();
        assert!(unread.iter().all(|preview| {
            preview.note == Some(Note::Unread) && !preview.changed() && preview.problem.is_none()
        }));
        let found = all(&entries, wanted(&rules[0]));
        let previews = preview_with(&entries, &rules, Part::Name, &found).unwrap();
        assert_eq!(previews[0].new, "20210328-023059 a.jpg");
        assert_eq!(previews[1].new, "20220203-040506 b.jpg");
        assert!(previews[2].new.starts_with("20010909-") && previews[2].new.ends_with(" c.jpg"));
        assert_eq!(
            previews
                .iter()
                .map(|preview| preview.note)
                .collect::<Vec<_>>(),
            [None, Some(Note::Digitised), Some(Note::Changed(None))]
        );
        let zoned = preview_with(&entries[..1], &[taken("%H%M%z")], Part::Name, &found).unwrap();
        assert!(zoned[0].new.starts_with("0230+") || zoned[0].new.starts_with("0230-"));
        let template = Rule::Template("{taken}_{n:2}".into());
        assert!(wanted(&template).photos);
        let previews = preview_with(&entries, &[template], Part::Name, &found).unwrap();
        assert_eq!(previews[0].new, "2021-03-28_01.jpg");
        assert_eq!(previews[1].note, Some(Note::Digitised));
        apply(&previews).unwrap();
        assert!(folder.path().join("2022-02-03_02.jpg").is_file());
    }

    #[test]
    fn the_reason_for_another_date_is_kept() {
        let folder = folder(&[("a.jpg", Vec::new())]);
        let entries = entries(&folder, &["a.jpg"]);
        for trouble in [Trouble::TooLarge, Trouble::TooLong] {
            let photo = Photo {
                trouble: Some(trouble),
                ..Photo::default()
            };
            let found = Found {
                photos: [(entries[0].path.clone(), photo)].into(),
                ..Found::default()
            };
            let previews = preview_with(&entries, &[taken("%Y")], Part::Name, &found).unwrap();
            assert_eq!(previews[0].new, "2001 a.jpg");
            assert_eq!(previews[0].note, Some(Note::Changed(Some(trouble))));
        }
    }

    #[test]
    fn tags_of_music_fill_a_template() {
        let folder = folder(&[("a.mp3", Vec::new()), ("b.mp3", Vec::new())]);
        let entries = entries(&folder, &["a.mp3", "b.mp3"]);
        let song = Song {
            title: Some("Back/Front".into()),
            artist: Some("AC/DC".into()),
            album: None,
            track: Some(7),
            trouble: None,
        };
        let mut found = Found::default();
        found.songs.insert(entries[0].path.clone(), song);
        found.songs.insert(
            entries[1].path.clone(),
            Song {
                trouble: Some(Trouble::NoProgram),
                ..Song::default()
            },
        );
        let fill = |text: &str| {
            let rule = Rule::Template(text.into());
            assert!(wanted(&rule).songs && !wanted(&rule).photos);
            preview_with(&entries, &[rule], Part::Name, &found).unwrap()
        };
        let previews = fill("{track:2} {artist} - {title} {track}");
        assert_eq!(previews[0].new, "07 AC-DC - Back-Front 7.mp3");
        assert_eq!(previews[0].problem, None);
        let problem = |text: &str| Some(Problem::Invalid(text.into()));
        assert_eq!(
            previews[1].problem,
            problem("ffprobe is not installed, it reads the track number")
        );
        assert_eq!(
            fill("{album}")[0].problem,
            problem("The album is not known")
        );
        for broken in ["{track:x}", "{title:2}", "{n:}", "{Title}"] {
            let rule = Rule::Template(broken.into());
            assert!(wanted(&rule).nothing());
            assert!(preview(&entries, &[rule], Part::Name).is_err(), "{broken}");
        }
    }
}
