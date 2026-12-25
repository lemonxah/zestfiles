use crate::entry::{self, Entry, Kind};
use crate::view::natural_cmp;
use crate::{Control, measure, mime};
use std::fs;
use std::path::{Path, PathBuf};

const NAMES: usize = 5000;
const TRIES: usize = 40;

pub fn inside(
    folder: &Path,
    most: usize,
    fits: impl Fn(&Entry) -> bool,
    control: &Control,
) -> Vec<Entry> {
    if !measure::is_allowed(folder) || fs::symlink_metadata(folder).is_ok_and(|own| !own.is_dir()) {
        return Vec::new();
    }
    let Ok(listing) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<(String, PathBuf)> = Vec::new();
    for found in listing.flatten().take(NAMES) {
        if control.is_cancelled() {
            return Vec::new();
        }
        let name = found.file_name().to_string_lossy().into_owned();
        let picture = !name.starts_with('.')
            && found.file_type().is_ok_and(|kind| kind.is_file())
            && mime::for_name(&name, Kind::File).starts_with("image/");
        if picture {
            names.push((name, found.path()));
        }
    }
    names.sort_by(|(one, _), (other, _)| natural_cmp(one, other, false));
    names
        .into_iter()
        .take(TRIES)
        .take_while(|_| !control.is_cancelled())
        .filter_map(|(_, path)| entry::read(path).ok())
        .filter(|entry| entry.kind == Kind::File && fits(entry))
        .take(most)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn the_first_pictures_are_found_in_the_order_of_their_names() {
        let root = tempdir().unwrap();
        for name in ["p10.png", "p2.jpg", "p1.png", "p3.webp", "p20.png"] {
            fs::write(root.path().join(name), name).unwrap();
        }
        fs::write(root.path().join(".p0.png"), "x").unwrap();
        fs::write(root.path().join("a.txt"), "x").unwrap();
        fs::create_dir(root.path().join("b.png")).unwrap();
        symlink(root.path().join("p1.png"), root.path().join("a.png")).unwrap();
        let control = Control::new();
        let found = inside(root.path(), 4, |_| true, &control);
        assert_eq!(names(&found), ["p1.png", "p2.jpg", "p3.webp", "p10.png"]);
        let found = inside(root.path(), 4, |entry| entry.size > 6, &control);
        assert_eq!(names(&found), ["p3.webp", "p10.png", "p20.png"]);
        control.cancel();
        assert!(inside(root.path(), 4, |_| true, &control).is_empty());
    }

    #[test]
    fn odd_names_links_and_missing_folders_are_no_problem() {
        let root = tempdir().unwrap();
        let folder = root.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(OsStr::from_bytes(b"\xff .png")), "x").unwrap();
        symlink(&folder, root.path().join("link")).unwrap();
        let control = Control::new();
        assert_eq!(inside(&folder, 4, |_| true, &control).len(), 1);
        assert!(inside(&root.path().join("link"), 4, |_| true, &control).is_empty());
        assert!(inside(&root.path().join("none"), 4, |_| true, &control).is_empty());
        assert!(inside(Path::new("/proc/self"), 4, |_| true, &control).is_empty());
    }
}
