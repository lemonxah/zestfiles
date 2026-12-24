use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    First,
    Last,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub columns: usize,
    pub rows_per_page: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    selected: HashSet<PathBuf>,
    anchor: Option<PathBuf>,
    cursor: Option<PathBuf>,
}

impl Selection {
    pub fn contains(&self, path: &Path) -> bool {
        self.selected.contains(path)
    }

    pub fn len(&self) -> usize {
        self.selected.len()
    }

    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn cursor(&self) -> Option<&Path> {
        self.cursor.as_deref()
    }

    pub fn in_order<'a>(&self, order: &[&'a Path]) -> Vec<&'a Path> {
        let _ = order;
        todo!()
    }

    pub fn set_only(&mut self, path: &Path) {
        let _ = path;
        todo!()
    }

    pub fn set_many(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let _ = paths.into_iter();
        todo!()
    }

    pub fn toggle(&mut self, path: &Path) {
        let _ = path;
        todo!()
    }

    pub fn extend_to(&mut self, order: &[&Path], path: &Path, keep: bool) {
        let _ = (order, path, keep);
        todo!()
    }

    pub fn select_all(&mut self, order: &[&Path]) {
        let _ = order;
        todo!()
    }

    pub fn invert(&mut self, order: &[&Path]) {
        let _ = order;
        todo!()
    }

    pub fn clear(&mut self) {
        todo!()
    }

    pub fn retain_existing(&mut self, order: &[&Path]) {
        let _ = order;
        todo!()
    }

    pub fn select_pattern(&mut self, order: &[&Path], pattern: &str) -> usize {
        let _ = (order, pattern);
        todo!()
    }

    pub fn step(
        &mut self,
        order: &[&Path],
        motion: Motion,
        layout: Layout,
        extend: bool,
    ) -> Option<usize> {
        let _ = (order, motion, layout, extend);
        todo!()
    }

    pub fn type_ahead(&mut self, order: &[&Path], typed: &str) -> Option<usize> {
        let _ = (order, typed);
        todo!()
    }
}
