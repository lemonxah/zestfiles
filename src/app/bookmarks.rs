use super::message::DropZone;
use super::{App, DropTarget};
use iced::{Point, Rectangle};
use std::path::PathBuf;
use zestfiles_core::places::Bookmark;

const EDGE: f32 = 0.28;
const CHECKED: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub before: Option<String>,
}

fn placed(bookmarks: &[Bookmark], moved: Vec<Bookmark>, place: &Place) -> Vec<Bookmark> {
    let at = place
        .before
        .as_ref()
        .and_then(|uri| bookmarks.iter().position(|known| known.uri == *uri))
        .unwrap_or(bookmarks.len());
    let stays = |bookmark: &&Bookmark| moved.iter().all(|moved| moved.uri != bookmark.uri);
    let above = bookmarks[..at].iter().filter(stays).cloned();
    let below = bookmarks[at..].iter().filter(stays).cloned();
    let below: Vec<Bookmark> = below.collect();
    above.chain(moved.iter().cloned()).chain(below).collect()
}

impl App {
    pub(super) fn place_bookmark(&mut self, uri: &str, place: &Place) {
        let known = &self.sidebar.bookmarks;
        if let Some(bookmark) = known.iter().find(|known| known.uri == uri).cloned() {
            self.put_bookmarks(vec![bookmark], place);
        }
    }

    pub(super) fn insert_bookmarks(&mut self, folders: Vec<PathBuf>, place: &Place) {
        let mut moved: Vec<Bookmark> = Vec::new();
        for folder in folders {
            let new = Bookmark::for_path(&folder);
            if moved.iter().any(|known| known.uri == new.uri) {
                continue;
            }
            let mut known = self.sidebar.bookmarks.iter();
            let known = known.find(|known| known.uri == new.uri).cloned();
            moved.push(known.unwrap_or(new));
        }
        self.put_bookmarks(moved, place);
    }

    fn put_bookmarks(&mut self, moved: Vec<Bookmark>, place: &Place) {
        let bookmarks = placed(&self.sidebar.bookmarks, moved, place);
        if bookmarks != self.sidebar.bookmarks {
            self.save_bookmarks(bookmarks);
        }
    }

    pub(super) fn place_of_gap(&self, gap: usize) -> Place {
        let below = self.sidebar.bookmarks.get(gap);
        Place {
            before: below.map(|bookmark| bookmark.uri.clone()),
        }
    }

    pub(super) fn bookmark_gap(
        &self,
        point: Point,
        zones: &[(DropZone, Rectangle)],
    ) -> Option<DropTarget> {
        let (index, bounds) = zones.iter().find_map(|(zone, bounds)| match zone {
            DropZone::BookmarkRow(index) if bounds.contains(point) => Some((*index, bounds)),
            _ => None,
        })?;
        let bookmark = self.sidebar.bookmarks.get(index)?;
        let takes_files = bookmark
            .path()
            .is_some_and(|path| !self.sidebar.missing.contains(&path));
        let edge = bounds.height * if takes_files { EDGE } else { 0.5 };
        let gap = if point.y < bounds.y + edge {
            index
        } else if point.y >= bounds.y + bounds.height - edge {
            index + 1
        } else {
            return None;
        };
        let drag = self.drag.as_ref()?;
        if self.in_archive(&drag.paths) {
            return None;
        }
        let gaps = |target: &DropTarget| matches!(target.zone, DropZone::BookmarkGap(_));
        let fits = drag.over.as_ref().is_some_and(gaps) && drag.action.is_some()
            || self.carries_folder_among(CHECKED);
        fits.then_some(DropTarget {
            zone: DropZone::BookmarkGap(gap),
            folder: None,
            item: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(name: &str) -> Bookmark {
        Bookmark {
            uri: name.into(),
            label: Some(name.to_uppercase()),
        }
    }

    fn list(names: &str) -> Vec<Bookmark> {
        names.split_whitespace().map(bookmark).collect()
    }

    #[test]
    fn bookmarks_are_put_before_the_wanted_one() {
        let known = list("a b c d");
        for (moved, before, expected) in [
            ("a", "c", "b a c d"),
            ("d", "a", "d a b c"),
            ("b", "b", "a b c d"),
            ("b", "c", "a b c d"),
            ("a", "", "b c d a"),
            ("a", "gone", "b c d a"),
            ("x", "b", "a x b c d"),
            ("x c a", "b", "x c a b d"),
            ("b c", "c", "a b c d"),
        ] {
            let place = Place {
                before: (!before.is_empty()).then(|| before.into()),
            };
            let result = placed(&known, list(moved), &place);
            assert_eq!(result, list(expected), "{moved} before {before}");
        }
        assert_eq!(placed(&[], list("x"), &Place { before: None }), list("x"));
    }
}
