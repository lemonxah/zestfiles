use crate::app::{App, Thumb};
use std::path::{Path, PathBuf};
use zestfiles_core::{icons, mime};

pub const SIDE: u32 = 48;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn from_svg(bytes: &[u8]) -> Option<Picture> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let mut pixels = tiny_skia::Pixmap::new(SIDE, SIDE)?;
    let scale = SIDE as f32 / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    Some(Picture {
        width: SIDE,
        height: SIDE,
        rgba: pixels
            .pixels()
            .iter()
            .flat_map(|pixel| {
                let plain = pixel.demultiply();
                [plain.red(), plain.green(), plain.blue(), plain.alpha()]
            })
            .collect(),
    })
}

pub fn load(file: &Path) -> Option<Picture> {
    let vector = file
        .extension()
        .is_some_and(|extension| extension == "svg" || extension == "svgz");
    if vector {
        return from_svg(&std::fs::read(file).ok()?);
    }
    let image = image::open(file).ok()?.thumbnail(SIDE, SIDE).into_rgba8();
    Some(Picture {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

pub fn picture(app: &App, paths: &[PathBuf]) -> Option<Picture> {
    let first = paths.first()?;
    if paths.len() == 1
        && let Some(Thumb::Ready(file, _)) = app.thumbs.get(first)
        && let Some(picture) = load(file)
    {
        return Some(picture);
    }
    let known = app.pane().find(first);
    let remote = || app.env.outside.is_remote(first);
    let is_folder = match known {
        Some(entry) => entry.is_dir(),
        None => !remote() && first.is_dir(),
    };
    let names = match known {
        _ if is_folder => icons::for_folder(first),
        Some(entry) => mime::icon_names(&entry.mime),
        None if remote() => mime::icon_names("application/octet-stream"),
        None => mime::icon_names(&mime::for_path(first)),
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    app.icons.path(&names, SIDE).and_then(|file| load(&file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vector_icon_is_drawn_at_the_drag_size() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.svg");
        std::fs::write(
            &file,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="8" fill="#ff0000"/></svg>"##,
        )
        .unwrap();
        let picture = load(&file).unwrap();
        assert_eq!((picture.width, picture.height), (SIDE, SIDE));
        assert_eq!(picture.rgba[..4], [255, 0, 0, 255]);
        assert_eq!(picture.rgba[picture.rgba.len() - 4..], [0, 0, 0, 0]);
    }

    #[test]
    fn a_picture_keeps_its_shape() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.png");
        image::RgbaImage::from_pixel(200, 100, image::Rgba([1, 2, 3, 255]))
            .save(&file)
            .unwrap();
        let picture = load(&file).unwrap();
        assert_eq!((picture.width, picture.height), (48, 24));
        assert_eq!(picture.rgba.len(), 48 * 24 * 4);
    }

    #[test]
    fn a_broken_file_has_no_picture() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["a.svg", "a.png"] {
            let file = folder.path().join(name);
            std::fs::write(&file, "nonsense").unwrap();
            assert_eq!(load(&file), None);
        }
        assert_eq!(load(Path::new("/nonexistent.png")), None);
    }
}
