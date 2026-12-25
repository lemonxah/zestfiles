use super::{
    EXIF_LIMIT, is_media, one_line, picture_stream, probe, raster_size, stream_size, streams,
    svg_size,
};
use crate::view::{SortKey, Value};
use crate::{Control, Entry, Kind, Result, process, thumbs};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use exif::{In, Tag};
use serde_json::Value as Json;
use std::io::BufReader;
use std::path::Path;
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub size: Option<(u32, u32)>,
    pub duration: Option<Duration>,
    pub taken: Option<SystemTime>,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub album: Option<String>,
}

impl Media {
    pub fn value(&self, key: SortKey) -> Option<Value> {
        let text = |text: &Option<String>| text.clone().map(Value::Text);
        match key {
            SortKey::Dimensions => self.size.map(|(width, height)| {
                Value::Number(
                    i128::from(width) * i128::from(height) * (1 << 32) + i128::from(width),
                )
            }),
            SortKey::Duration => self
                .duration
                .map(|duration| Value::Number(duration.as_millis() as i128)),
            SortKey::Taken => self.taken.map(Value::from),
            SortKey::Artist => text(&self.artist),
            SortKey::Title => text(&self.title),
            SortKey::Album => text(&self.album),
            _ => None,
        }
    }
}

pub fn has_details(entry: &Entry) -> bool {
    entry.kind == Kind::File
        && entry.size > 0
        && (entry.mime.starts_with("image/") || is_media(&entry.mime))
}

pub fn needs_program(entry: &Entry) -> bool {
    is_media(&entry.mime) && process::find_program("ffprobe").is_none()
}

pub fn clock(duration: Duration) -> String {
    super::duration(duration.as_secs_f64())
}

pub fn read(entry: &Entry, control: &Control) -> Result<Media> {
    control.check()?;
    if !has_details(entry) {
        return Ok(Media::default());
    }
    let path = std::path::absolute(&entry.path).unwrap_or_else(|_| entry.path.clone());
    drop(thumbs::open_regular(&path)?);
    let media = if entry.mime.starts_with("image/") {
        picture(&path, &entry.mime, control)?
    } else {
        probe(&path, control)?
            .map(|probe| recording(&probe, entry.mime.starts_with("audio/")))
            .unwrap_or_default()
    };
    control.check()?;
    Ok(media)
}

fn picture(path: &Path, mime: &str, control: &Control) -> Result<Media> {
    if mime.starts_with("image/svg+xml") {
        return Ok(Media {
            size: svg_size(path),
            ..Media::default()
        });
    }
    let size = match raster_size(path, mime, control) {
        Some(size) => Some(size),
        None => {
            control.check()?;
            probe(path, control)?
                .as_ref()
                .and_then(picture_stream)
                .and_then(stream_size)
        }
    };
    Ok(Media {
        size,
        taken: taken(path, control),
        ..Media::default()
    })
}

fn taken(path: &Path, control: &Control) -> Option<SystemTime> {
    let file = thumbs::open_regular(path).ok()?;
    if file.metadata().ok()?.len() > EXIF_LIMIT {
        return None;
    }
    thumbs::quietly(|| {
        let mut source = BufReader::new(thumbs::Watched {
            inner: file,
            control,
        });
        let exif = exif::Reader::new()
            .continue_on_error(true)
            .read_from_container(&mut source)
            .or_else(|error| error.distill_partial_result(|_| {}))
            .ok()?;
        [Tag::DateTimeOriginal, Tag::DateTimeDigitized]
            .into_iter()
            .filter_map(|tag| exif.get_field(tag, In::PRIMARY))
            .find_map(|field| match &field.value {
                exif::Value::Ascii(parts) => {
                    let text = one_line(&String::from_utf8_lossy(parts.first()?));
                    local(&NaiveDateTime::parse_from_str(&text, "%Y:%m:%d %H:%M:%S").ok()?)
                }
                _ => None,
            })
    })
}

fn local(time: &NaiveDateTime) -> Option<SystemTime> {
    Local
        .from_local_datetime(time)
        .earliest()
        .map(SystemTime::from)
}

fn recording(probe: &Json, audio_only: bool) -> Media {
    let format = &probe["format"];
    let seconds = format["duration"]
        .as_str()
        .and_then(|text| text.parse::<f64>().ok())
        .or_else(|| format["duration"].as_f64())
        .filter(|seconds| *seconds > 0.0);
    let tag = |name: &str| {
        std::iter::once(format)
            .chain(streams(probe))
            .filter_map(|part| part["tags"].as_object())
            .flatten()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .filter_map(|(_, value)| value.as_str())
            .map(one_line)
            .find(|text| !text.is_empty())
    };
    Media {
        size: picture_stream(probe)
            .filter(|_| !audio_only)
            .and_then(stream_size),
        duration: seconds.and_then(|seconds| Duration::try_from_secs_f64(seconds).ok()),
        taken: tag("creation_time")
            .filter(|_| !audio_only)
            .and_then(|text| DateTime::parse_from_rfc3339(&text).ok())
            .map(SystemTime::from)
            .filter(|time| *time > SystemTime::UNIX_EPOCH),
        artist: tag("artist"),
        title: tag("title"),
        album: tag("album"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry;
    use exif::Field;
    use exif::experimental::Writer;
    use image::codecs::jpeg::JpegEncoder;
    use image::{DynamicImage, ImageEncoder};
    use serde_json::json;
    use std::fs;
    use std::io::Cursor;
    use tempfile::tempdir;

    fn named(path: &Path, mime: &str) -> Entry {
        let mut entry = entry::read(path).unwrap();
        entry.mime = mime.into();
        entry
    }

    fn photo(path: &Path, taken: &str) {
        let field = Field {
            tag: Tag::DateTimeOriginal,
            ifd_num: In::PRIMARY,
            value: exif::Value::Ascii(vec![taken.as_bytes().to_vec()]),
        };
        let mut writer = Writer::new();
        writer.push_field(&field);
        let mut exif = Cursor::new(Vec::new());
        writer.write(&mut exif, false).unwrap();
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new(&mut bytes);
        encoder.set_exif_metadata(exif.into_inner()).unwrap();
        DynamicImage::new_rgb8(40, 30)
            .write_with_encoder(encoder)
            .unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn pictures_have_a_size_and_a_date() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("-a photo\n.jpg");
        photo(&path, "2023:04:05 12:34:56");
        let media = read(&named(&path, "image/jpeg"), &Control::new()).unwrap();
        assert_eq!(media.size, Some((40, 30)));
        let taken: DateTime<Local> = media.taken.unwrap().into();
        assert_eq!(
            taken.naive_local().to_string(),
            "2023-04-05 12:34:56".to_string()
        );
        photo(&path, "0000:00:00 00:00:00");
        let media = read(&named(&path, "image/jpeg"), &Control::new()).unwrap();
        assert_eq!((media.size, media.taken), (Some((40, 30)), None));
        let path = folder.path().join("a.svg");
        fs::write(&path, "<svg width='20' height='10'/>").unwrap();
        let media = read(&named(&path, "image/svg+xml"), &Control::new()).unwrap();
        assert_eq!(media.size, Some((20, 10)));
    }

    #[test]
    fn broken_and_other_files_have_no_details() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("a.png");
        fs::write(&path, "not a picture").unwrap();
        let read = |mime: &str| read(&named(&path, mime), &Control::new()).unwrap();
        assert_eq!(read("image/png"), Media::default());
        assert_eq!(read("text/plain"), Media::default());
        assert!(!has_details(&named(&path, "text/plain")));
        assert!(!has_details(&named(folder.path(), "image/png")));
        fs::write(&path, "").unwrap();
        assert!(!has_details(&named(&path, "image/png")));
    }

    #[test]
    fn recordings_have_tags_and_a_length() {
        let probe = json!({
            "format": {
                "duration": "3725.40",
                "tags": {"ARTIST": " The\nBand ", "title": "Song", "creation_time": "2024-02-03T04:05:06.000000Z"},
            },
            "streams": [
                {"codec_type": "audio", "tags": {"album": "Live"}},
                {"codec_type": "video", "width": 1920, "height": 1080},
            ],
        });
        let video = recording(&probe, false);
        assert_eq!(video.size, Some((1920, 1080)));
        assert_eq!(video.duration.map(clock).as_deref(), Some("1:02:05"));
        assert_eq!(video.artist.as_deref(), Some("The Band"));
        assert_eq!(video.title.as_deref(), Some("Song"));
        assert_eq!(video.album.as_deref(), Some("Live"));
        assert_eq!(
            video.taken,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_706_933_106))
        );
        let audio = recording(&probe, true);
        assert_eq!((audio.size, audio.taken), (None, None));
        for duration in [json!("N/A"), json!(-1), json!("inf"), json!("1e300")] {
            assert_eq!(
                recording(&json!({"format": {"duration": duration}}), true),
                Media::default()
            );
        }
        assert_eq!(recording(&json!([]), false), Media::default());
    }

    #[test]
    fn values_are_compared_by_area_time_and_text() {
        let media = |size| Media {
            size: Some(size),
            ..Media::default()
        };
        let area = |size| match media(size).value(SortKey::Dimensions) {
            Some(Value::Number(number)) => number,
            other => panic!("{other:?}"),
        };
        assert!(area((100, 100)) > area((1000, 9)));
        assert!(area((20, 10)) > area((10, 20)));
        assert_eq!(media((1, 1)).value(SortKey::Title), None);
        assert_eq!(media((1, 1)).value(SortKey::Name), None);
        let song = Media {
            duration: Some(Duration::from_millis(1500)),
            artist: Some("A".into()),
            ..Media::default()
        };
        assert_eq!(song.value(SortKey::Duration), Some(Value::Number(1500)));
        assert_eq!(song.value(SortKey::Artist), Some(Value::Text("A".into())));
    }
}
