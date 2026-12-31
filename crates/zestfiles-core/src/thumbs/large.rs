use super::font::{self, Sample, is_font};
use super::{
    Thumbnailer, built_in_format, file_uri, is_built_in, open_image, open_regular, quietly, shrink,
    upright,
};
use crate::{Control, Entry, Error, IoContext, Result};
use std::fmt;

pub const LARGEST: u32 = 4096;
pub const LARGEST_OF_PROGRAMS: u32 = 3072;

#[derive(Clone, PartialEq, Eq)]
pub struct Large {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub opaque: bool,
    pub original: Option<(u32, u32)>,
}

impl fmt::Debug for Large {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter
            .debug_struct("Large")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("opaque", &self.opaque)
            .field("original", &self.original)
            .finish_non_exhaustive()
    }
}

fn within((width, height): (u32, u32), bounds: (u32, u32)) -> u32 {
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = (f64::from(bounds.0) / width)
        .min(f64::from(bounds.1) / height)
        .min(1.0);
    (width.max(height) * scale).round().max(1.0) as u32
}

pub fn largest(mime: &str) -> u32 {
    if is_built_in(mime) {
        LARGEST
    } else {
        LARGEST_OF_PROGRAMS
    }
}

impl Thumbnailer {
    pub fn large(&self, entry: &Entry, bounds: (u32, u32), control: &Control) -> Result<Large> {
        control.check()?;
        let path = std::path::absolute(&entry.path).at(&entry.path)?;
        if !self.supports(&entry.mime) {
            return Err(Error::Invalid(
                "This type of file cannot be shown as a picture.".into(),
            ));
        }
        let file = open_regular(&path)?;
        if is_font(&entry.mime) {
            let pixels = bounds.0.min(bounds.1.saturating_mul(4) / 3);
            let pixels = pixels.clamp(1, LARGEST_OF_PROGRAMS);
            let image = font::draw(file, Sample::Page, pixels)
                .ok_or_else(|| Error::Invalid("This font cannot be read.".into()))?;
            control.check()?;
            return Ok(Large {
                width: image.width(),
                height: image.height(),
                opaque: true,
                original: None,
                pixels: image.into_rgba8().into_raw(),
            });
        }
        let folder = tempfile::tempdir().at(std::env::temp_dir())?;
        let known = is_built_in(&entry.mime)
            .then(|| {
                quietly(|| {
                    let mut decoder = open_image(file, built_in_format(&entry.mime), control)?;
                    Some(upright(&mut decoder).1)
                })
            })
            .flatten();
        let pixels = known
            .map_or(bounds.0.max(bounds.1), |size| within(size, bounds))
            .clamp(1, largest(&entry.mime));
        let mut picture = self.draw(
            &path,
            &file_uri(&path),
            &entry.mime,
            pixels,
            folder.path(),
            control,
        )?;
        let size = (picture.image.width(), picture.image.height());
        let longest = within(size, bounds);
        if longest < size.0.max(size.1) {
            picture.image = shrink(picture.image, longest);
        }
        Ok(Large {
            width: picture.image.width(),
            height: picture.image.height(),
            opaque: !picture.image.has_alpha(),
            original: picture.original,
            pixels: picture.image.into_rgba8().into_raw(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Program;
    use super::*;
    use image::{DynamicImage, Rgb, RgbImage, Rgba, RgbaImage};
    use std::path::Path;
    use tempfile::{TempDir, tempdir};

    fn thumbnailer(folder: &TempDir, programs: &[(&str, &str)]) -> Thumbnailer {
        Thumbnailer {
            cache: folder.path().join("cache"),
            programs: programs
                .iter()
                .map(|(exec, mime)| Program {
                    exec: exec.to_string(),
                    mimes: vec![mime.to_string()],
                })
                .collect(),
        }
    }

    fn entry(path: &Path, mime: &str) -> Entry {
        let mut entry = crate::entry::read(path).unwrap();
        entry.mime = mime.into();
        entry
    }

    #[test]
    fn pictures_are_scaled_down_and_never_up() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("wide.png");
        let image: DynamicImage = RgbImage::from_pixel(1200, 300, Rgb([10, 20, 30])).into();
        image.save(&path).unwrap();
        let entry = entry(&path, "image/png");
        let thumbnailer = thumbnailer(&folder, &[]);
        let control = Control::new();
        let small = thumbnailer.large(&entry, (600, 600), &control).unwrap();
        assert_eq!((small.width, small.height), (600, 150));
        assert_eq!(small.original, Some((1200, 300)));
        assert_eq!(small.pixels.len(), 600 * 150 * 4);
        assert_eq!(small.pixels[..4], [10, 20, 30, 255]);
        assert!(small.opaque);
        let low = thumbnailer.large(&entry, (900, 100), &control).unwrap();
        assert_eq!((low.width, low.height), (400, 100));
        let whole = thumbnailer.large(&entry, (u32::MAX, u32::MAX), &control);
        let whole = whole.unwrap();
        assert_eq!((whole.width, whole.height), (1200, 300));
        assert!(!thumbnailer.cache.exists());
        control.cancel();
        assert!(matches!(
            thumbnailer.large(&entry, (600, 600), &control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn transparency_is_kept() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("glass.png");
        let image: DynamicImage = RgbaImage::from_pixel(4, 4, Rgba([200, 0, 0, 100])).into();
        image.save(&path).unwrap();
        let entry = entry(&path, "image/png");
        let large = thumbnailer(&folder, &[]).large(&entry, (64, 64), &Control::new());
        let large = large.unwrap();
        assert!(!large.opaque);
        assert_eq!(large.pixels[..4], [200, 0, 0, 100]);
    }

    #[test]
    fn programs_are_asked_for_the_size_within_a_limit() {
        let folder = tempdir().unwrap();
        let page = folder.path().join("page.png");
        let image: DynamicImage = RgbImage::from_pixel(40, 80, Rgb([1, 2, 3])).into();
        image.save(&page).unwrap();
        let asked = folder.path().join("asked");
        let path = folder.path().join("a b.pdf");
        std::fs::write(&path, "").unwrap();
        let entry = entry(&path, "application/pdf");
        let exec = format!(
            "sh -c 'echo $1 >> {}; cat {}' x %s %i",
            asked.display(),
            page.display()
        );
        let thumbnailer = thumbnailer(&folder, &[(&exec, "application/pdf")]);
        for (bounds, width, height) in [
            ((900, 100), 40, 80),
            ((20_000, 10), 5, 10),
            ((20, 700), 20, 40),
        ] {
            let large = thumbnailer.large(&entry, bounds, &Control::new()).unwrap();
            assert_eq!(
                (large.width, large.height, large.original),
                (width, height, None)
            );
        }
        assert_eq!(std::fs::read_to_string(asked).unwrap(), "900\n3072\n700\n");
    }

    #[test]
    fn other_files_and_broken_pictures_are_refused() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("broken.png");
        std::fs::write(&path, "no picture").unwrap();
        let thumbnailer = thumbnailer(&folder, &[]);
        let control = Control::new();
        for mime in ["image/png", "text/plain"] {
            assert!(
                thumbnailer
                    .large(&entry(&path, mime), (600, 600), &control)
                    .is_err()
            );
        }
        let folder = entry(folder.path(), "image/png");
        assert!(thumbnailer.large(&folder, (600, 600), &control).is_err());
    }
}
