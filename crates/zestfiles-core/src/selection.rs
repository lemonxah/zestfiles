use crate::view::{Pattern, fold, natural_cmp};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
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
    choices: u64,
}

fn position(order: &[&Path], path: &Path) -> Option<usize> {
    order.iter().position(|item| *item == path)
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn nearest(order: &[&Path], vanished: &Path) -> Option<usize> {
    let wanted = name(vanished);
    let sides: Vec<Ordering> = order
        .iter()
        .map(|path| natural_cmp(&name(path), &wanted, false))
        .collect();
    let mut slots = (1..order.len()).filter(|slot| sides[slot - 1] != sides[*slot]);
    let slot = if vanished.extension().is_some() {
        slots.next_back()
    } else {
        slots.next()
    };
    let ends = || match sides.first()? {
        Ordering::Less => Some(order.len() - 1),
        _ => Some(0),
    };
    slot.or_else(ends)
}

fn target(index: usize, length: usize, motion: Motion, layout: Layout) -> usize {
    let columns = layout.columns.max(1);
    let page = layout.rows_per_page.max(1);
    let last = length - 1;
    let (row, column) = (index / columns, index % columns);
    let last_row = last / columns;
    match motion {
        Motion::Up if row > 0 => index - columns,
        Motion::Down if row < last_row => (index + columns).min(last),
        Motion::Left if columns > 1 => index.saturating_sub(1),
        Motion::Right if columns > 1 => (index + 1).min(last),
        Motion::PageUp => row.saturating_sub(page) * columns + column,
        Motion::PageDown => {
            let below = row.saturating_add(page).min(last_row) * columns + column;
            match below {
                below if below <= last => below,
                below if below - columns > index => below - columns,
                _ => last,
            }
        }
        Motion::First => 0,
        Motion::Last => last,
        Motion::Up | Motion::Down | Motion::Left | Motion::Right => index,
    }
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

    pub fn anchor(&self) -> Option<&Path> {
        self.anchor.as_deref()
    }

    pub fn choices(&self) -> u64 {
        self.choices
    }

    pub fn in_order<'a>(&self, order: &[&'a Path]) -> Vec<&'a Path> {
        if self.is_empty() {
            return Vec::new();
        }
        order
            .iter()
            .copied()
            .filter(|path| self.contains(path))
            .collect()
    }

    pub fn set_only(&mut self, path: &Path) {
        self.selected.clear();
        self.selected.insert(path.to_path_buf());
        self.put_both(path);
    }

    fn put_both(&mut self, path: &Path) {
        self.choices += 1;
        self.cursor = Some(path.to_path_buf());
        self.anchor.clone_from(&self.cursor);
    }

    pub fn follow(&mut self, moved: impl Fn(&Path) -> Option<PathBuf>) {
        let current = |path: PathBuf| moved(&path).unwrap_or(path);
        self.selected = std::mem::take(&mut self.selected)
            .into_iter()
            .map(current)
            .collect();
        self.cursor = self.cursor.take().map(current);
        self.anchor = self.anchor.take().map(current);
    }

    pub fn set_many(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.choices += 1;
        self.show(paths);
    }

    pub fn show(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let mut first = None;
        self.selected = paths
            .into_iter()
            .inspect(|path| {
                first.get_or_insert_with(|| path.clone());
            })
            .collect();
        self.settle(first.as_deref());
    }

    fn settle(&mut self, fallback: Option<&Path>) {
        let Some(fallback) = fallback else {
            return;
        };
        for place in [&mut self.cursor, &mut self.anchor] {
            if !place
                .as_ref()
                .is_some_and(|path| self.selected.contains(path))
            {
                *place = Some(fallback.to_path_buf());
            }
        }
    }

    pub fn toggle(&mut self, path: &Path) {
        if !self.selected.remove(path) {
            self.selected.insert(path.to_path_buf());
        }
        self.put_both(path);
    }

    pub fn extend_to(&mut self, order: &[&Path], path: &Path, keep: bool) {
        if let Some(end) = position(order, path) {
            self.extend_to_index(order, end, keep);
        }
    }

    fn extend_to_index(&mut self, order: &[&Path], end: usize, keep: bool) {
        let start = [&self.anchor, &self.cursor]
            .into_iter()
            .flatten()
            .find_map(|path| position(order, path))
            .unwrap_or(0);
        if !keep {
            self.selected.clear();
        }
        self.selected.extend(
            order[start.min(end)..=start.max(end)]
                .iter()
                .map(|path| path.to_path_buf()),
        );
        self.anchor = Some(order[start].to_path_buf());
        self.cursor = Some(order[end].to_path_buf());
        self.choices += 1;
    }

    pub fn select_all(&mut self, order: &[&Path]) {
        self.choices += 1;
        self.selected = order.iter().map(|path| path.to_path_buf()).collect();
        self.settle(order.first().copied());
    }

    pub fn invert(&mut self, order: &[&Path]) {
        self.choices += 1;
        self.selected = order
            .iter()
            .filter(|path| !self.contains(path))
            .map(|path| path.to_path_buf())
            .collect();
        let first = order.iter().copied().find(|path| self.contains(path));
        for place in [&mut self.cursor, &mut self.anchor] {
            if !place
                .as_ref()
                .is_some_and(|path| position(order, path).is_some())
            {
                *place = first.map(Path::to_path_buf);
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Self {
            choices: self.choices + 1,
            ..Self::default()
        };
    }

    pub fn retain_existing(&mut self, order: &[&Path]) {
        self.retain(order, |vanished| nearest(order, vanished));
    }

    pub fn refresh(&mut self, old: &[&Path], new: &[&Path]) {
        self.retain(new, |vanished| {
            let Some(before) = position(old, vanished) else {
                return nearest(new, vanished);
            };
            let places: HashMap<&Path, usize> = new
                .iter()
                .enumerate()
                .map(|(index, path)| (*path, index))
                .collect();
            let place = |path: &&Path| places.get(path).copied();
            old[before..]
                .iter()
                .find_map(place)
                .or_else(|| old[..before].iter().rev().find_map(place))
                .or_else(|| (!new.is_empty()).then_some(0))
        });
    }

    fn retain(&mut self, order: &[&Path], neighbour: impl Fn(&Path) -> Option<usize>) {
        if !self.is_empty() {
            self.selected = self
                .in_order(order)
                .into_iter()
                .map(Path::to_path_buf)
                .collect();
        }
        let repaired = |place: &Option<PathBuf>| {
            let path = place.as_deref()?;
            let index = position(order, path).or_else(|| neighbour(path))?;
            order.get(index).map(|path| path.to_path_buf())
        };
        let same = self.cursor == self.anchor;
        self.cursor = repaired(&self.cursor);
        self.anchor = if same {
            self.cursor.clone()
        } else {
            repaired(&self.anchor)
        };
    }

    pub fn select_pattern(&mut self, order: &[&Path], pattern: &str) -> usize {
        let pattern = Pattern::new(pattern);
        if pattern.is_empty() {
            return 0;
        }
        self.set_many(
            order
                .iter()
                .filter(|path| pattern.matches(&name(path)))
                .map(|path| path.to_path_buf()),
        );
        self.len()
    }

    fn cursor_index(&self, order: &[&Path]) -> Option<usize> {
        self.cursor
            .as_deref()
            .and_then(|path| position(order, path))
    }

    fn beyond(&self, order: &[&Path], motion: Motion, layout: Layout) -> Option<usize> {
        let last = order.len().checked_sub(1)?;
        Some(match (self.cursor_index(order), motion) {
            (Some(index), _) => target(index, order.len(), motion, layout),
            (None, Motion::Last) => last,
            (None, _) => 0,
        })
    }

    pub fn move_cursor(
        &mut self,
        order: &[&Path],
        motion: Motion,
        layout: Layout,
    ) -> Option<usize> {
        let index = self.beyond(order, motion, layout)?;
        self.choices += 1;
        self.cursor = Some(order[index].to_path_buf());
        self.anchor
            .get_or_insert_with(|| order[index].to_path_buf());
        Some(index)
    }

    pub fn step(
        &mut self,
        order: &[&Path],
        motion: Motion,
        layout: Layout,
        extend: bool,
    ) -> Option<usize> {
        let current = self.cursor_index(order);
        let index = self.beyond(order, motion, layout)?;
        if extend && current.is_some() {
            self.extend_to_index(order, index, false);
        } else {
            self.set_only(order[index]);
        }
        Some(index)
    }

    pub fn type_ahead(&mut self, order: &[&Path], typed: &str) -> Option<usize> {
        let typed = fold(typed, false);
        let first = typed.chars().next()?;
        let repeated = typed.chars().all(|character| character == first);
        let prefix = if repeated {
            &typed[..first.len_utf8()]
        } else {
            &typed
        };
        let start = self
            .cursor
            .as_deref()
            .and_then(|path| position(order, path))
            .map_or(0, |index| index + usize::from(repeated));
        let (before, after) = order.split_at(start);
        let found = after
            .iter()
            .chain(before)
            .position(|path| fold(&name(path), false).starts_with(prefix))?;
        let index = (start + found) % order.len();
        self.set_only(order[index]);
        Some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    const GRID: Layout = Layout {
        columns: 4,
        rows_per_page: 2,
    };
    const LIST: Layout = Layout {
        columns: 1,
        rows_per_page: 3,
    };

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| Path::new("/data").join(name))
            .collect()
    }

    fn letters(count: usize) -> Vec<PathBuf> {
        ('a'..='z')
            .take(count)
            .map(|letter| Path::new("/data").join(letter.to_string()))
            .collect()
    }

    fn order(paths: &[PathBuf]) -> Vec<&Path> {
        paths.iter().map(PathBuf::as_path).collect()
    }

    #[test]
    fn only_choices_are_counted_and_not_changes_of_the_files() {
        let paths = ["/a", "/b", "/c"].map(PathBuf::from);
        let order: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
        let mut selection = Selection::default();
        selection.show(paths[..2].to_vec());
        selection.follow(|path| (path == paths[1]).then(|| paths[2].clone()));
        selection.retain_existing(&order[1..]);
        selection.refresh(&order, &order[2..]);
        assert_eq!((selection.len(), selection.choices()), (1, 0));
        let choices: [&dyn Fn(&mut Selection); 10] = [
            &|selection| selection.set_only(&paths[0]),
            &|selection| selection.set_only(&paths[0]),
            &|selection| selection.toggle(&paths[1]),
            &|selection| selection.extend_to(&order, &paths[2], false),
            &|selection| selection.set_many([paths[1].clone()]),
            &|selection| selection.invert(&order),
            &|selection| selection.select_all(&order),
            &|selection| assert_eq!(selection.type_ahead(&order, "c"), Some(2)),
            &|selection| assert!(selection.step(&order, Motion::First, GRID, false).is_some()),
            &|selection| selection.clear(),
        ];
        for (index, choice) in choices.iter().enumerate() {
            let before = selection.choices();
            choice(&mut selection);
            assert!(selection.choices() > before, "{index}");
        }
    }

    #[test]
    fn the_selection_follows_a_renamed_folder() {
        let old = paths(&["one/a", "one/b", "two"]);
        let new = paths(&["uno/a", "uno/b", "two"]);
        let mut selection = Selection::default();
        selection.set_many(old.clone());
        let mut wanted = Selection::default();
        wanted.set_many(new);
        selection.follow(|path| {
            let rest = path.strip_prefix("/data/one").ok()?;
            Some(Path::new("/data/uno").join(rest))
        });
        assert_eq!(selection, wanted);
        selection.follow(|_| None);
        assert_eq!(selection, wanted);
    }

    fn chosen(selection: &Selection, order: &[&Path]) -> String {
        selection
            .in_order(order)
            .into_iter()
            .map(name)
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn cursor(selection: &Selection) -> String {
        selection.cursor().map(name).unwrap_or_default()
    }

    fn anchor(selection: &Selection) -> String {
        selection.anchor().map(name).unwrap_or_default()
    }

    fn state(selection: &Selection) -> (String, String) {
        (anchor(selection), cursor(selection))
    }

    fn spots(first: &str, second: &str) -> (String, String) {
        (first.into(), second.into())
    }

    #[test]
    fn selecting_one_replaces_the_rest() {
        let all = letters(4);
        let order = order(&all);
        let mut selection = Selection::default();
        assert!(selection.is_empty() && selection.cursor().is_none());
        assert!(selection.in_order(&order).is_empty());
        selection.set_only(order[1]);
        selection.set_only(order[2]);
        assert_eq!(chosen(&selection, &order), "c");
        assert_eq!(selection.len(), 1);
        assert!(selection.contains(order[2]) && !selection.contains(order[1]));
        assert_eq!(state(&selection), spots("c", "c"));
    }

    #[test]
    fn the_cursor_moves_without_the_selection() {
        let all = letters(10);
        let order = order(&all);
        let mut selection = Selection::default();
        assert_eq!(selection.move_cursor(&[], Motion::Down, GRID), None);
        assert_eq!(selection.move_cursor(&order, Motion::Down, GRID), Some(0));
        assert!(selection.is_empty());
        assert_eq!(state(&selection), spots("a", "a"));

        selection.set_only(order[1]);
        assert_eq!(selection.move_cursor(&order, Motion::Down, GRID), Some(5));
        assert_eq!(selection.move_cursor(&order, Motion::Right, GRID), Some(6));
        assert_eq!(chosen(&selection, &order), "b");
        assert_eq!(state(&selection), spots("b", "g"));
        selection.toggle(order[6]);
        assert_eq!(chosen(&selection, &order), "b g");
        assert_eq!(state(&selection), spots("g", "g"));

        selection.move_cursor(&order, Motion::Last, GRID);
        assert_eq!(chosen(&selection, &order), "b g");
        selection.step(&order, Motion::Left, GRID, true);
        assert_eq!(chosen(&selection, &order), "g h i");
        selection.move_cursor(&order, Motion::First, GRID);
        selection.step(&order, Motion::Right, GRID, false);
        assert_eq!(chosen(&selection, &order), "b");
    }

    #[test]
    fn toggling_adds_and_removes_and_moves_the_anchor() {
        let all = letters(6);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.toggle(order[0]);
        selection.toggle(order[3]);
        assert_eq!(chosen(&selection, &order), "a d");
        selection.toggle(order[0]);
        assert_eq!(chosen(&selection, &order), "d");
        assert_eq!(state(&selection), spots("a", "a"));
        selection.extend_to(&order, order[2], false);
        assert_eq!(chosen(&selection, &order), "a b c");
    }

    #[test]
    fn ranges_run_from_the_anchor_in_display_order() {
        let all = paths(&["z", "m", "a", "q", "b"]);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.set_only(order[2]);
        selection.extend_to(&order, order[4], false);
        assert_eq!(chosen(&selection, &order), "a q b");
        assert_eq!(state(&selection), spots("a", "b"));
        selection.extend_to(&order, order[0], false);
        assert_eq!(chosen(&selection, &order), "z m a");
        assert_eq!(state(&selection), spots("a", "z"));
        selection.extend_to(&order, order[2], false);
        assert_eq!(chosen(&selection, &order), "a");
    }

    #[test]
    fn ranges_can_be_added() {
        let all = letters(8);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.set_only(order[0]);
        selection.toggle(order[4]);
        selection.extend_to(&order, order[6], true);
        assert_eq!(chosen(&selection, &order), "a e f g");
        selection.extend_to(&order, order[3], true);
        assert_eq!(chosen(&selection, &order), "a d e f g");
        selection.extend_to(&order, order[5], false);
        assert_eq!(chosen(&selection, &order), "e f");
    }

    #[test]
    fn a_range_without_an_anchor_starts_at_the_first_item() {
        let all = letters(4);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.extend_to(&order, order[2], false);
        assert_eq!(chosen(&selection, &order), "a b c");
        assert_eq!(state(&selection), spots("a", "c"));
        let before = selection.clone();
        selection.extend_to(&order, Path::new("/elsewhere"), false);
        assert_eq!(selection, before);
        selection.extend_to(&[], order[0], false);
        assert_eq!(selection, before);
    }

    #[test]
    fn selecting_many_keeps_a_cursor_that_is_still_selected() {
        let all = letters(5);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.set_many(all[1..3].to_vec());
        assert_eq!(state(&selection), spots("b", "b"));
        selection.set_only(order[2]);
        selection.set_many(all[1..4].to_vec());
        assert_eq!(state(&selection), spots("c", "c"));
        assert_eq!(chosen(&selection, &order), "b c d");
        selection.set_many(all[4..].to_vec());
        assert_eq!(state(&selection), spots("e", "e"));
        selection.set_many(Vec::new());
        assert!(selection.is_empty());
        assert_eq!(cursor(&selection), "e");
        selection.set_many([all[0].clone(), all[0].clone()]);
        assert_eq!(selection.len(), 1);
    }

    #[test]
    fn selecting_all_and_inverting() {
        let all = letters(4);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.select_all(&order);
        assert_eq!(chosen(&selection, &order), "a b c d");
        assert_eq!(state(&selection), spots("a", "a"));
        selection.set_only(order[2]);
        selection.select_all(&order);
        assert_eq!(state(&selection), spots("c", "c"));
        selection.invert(&order);
        assert!(selection.is_empty());
        selection.toggle(order[1]);
        selection.invert(&order);
        assert_eq!(chosen(&selection, &order), "a c d");
        assert_eq!(cursor(&selection), "b");
        let mut fresh = Selection::default();
        fresh.invert(&order);
        assert_eq!(fresh.len(), 4);
        assert_eq!(state(&fresh), spots("a", "a"));
        fresh.select_all(&[]);
        assert!(fresh.is_empty());
    }

    #[test]
    fn hidden_items_leave_the_selection_when_selecting_all() {
        let all = letters(3);
        let mut selection = Selection::default();
        selection.set_only(Path::new("/data/filtered"));
        selection.select_all(&order(&all));
        assert_eq!(selection.len(), 3);
        assert_eq!(cursor(&selection), "a");
        selection.toggle(Path::new("/data/filtered"));
        selection.invert(&order(&all));
        assert!(selection.is_empty());
    }

    #[test]
    fn clearing_forgets_everything() {
        let all = letters(3);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.set_only(order[2]);
        selection.clear();
        assert!(selection.is_empty());
        assert_eq!((selection.cursor(), selection.anchor()), (None, None));
        assert_eq!(selection.step(&order, Motion::Down, LIST, false), Some(0));
    }

    fn walk(count: usize, from: usize, motion: Motion, layout: Layout) -> usize {
        let all = letters(count);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.set_only(order[from]);
        let index = selection.step(&order, motion, layout, false).unwrap();
        assert_eq!(selection.cursor(), Some(order[index]));
        assert_eq!(selection.len(), 1);
        index
    }

    #[test]
    fn arrows_move_in_a_grid() {
        assert_eq!(walk(10, 5, Motion::Up, GRID), 1);
        assert_eq!(walk(10, 1, Motion::Up, GRID), 1);
        assert_eq!(walk(10, 1, Motion::Down, GRID), 5);
        assert_eq!(walk(10, 5, Motion::Down, GRID), 9);
        assert_eq!(walk(10, 7, Motion::Down, GRID), 9);
        assert_eq!(walk(10, 8, Motion::Down, GRID), 8);
        assert_eq!(walk(10, 5, Motion::Left, GRID), 4);
        assert_eq!(walk(10, 4, Motion::Left, GRID), 3);
        assert_eq!(walk(10, 0, Motion::Left, GRID), 0);
        assert_eq!(walk(10, 3, Motion::Right, GRID), 4);
        assert_eq!(walk(10, 9, Motion::Right, GRID), 9);
    }

    #[test]
    fn arrows_move_in_a_list() {
        assert_eq!(walk(5, 2, Motion::Up, LIST), 1);
        assert_eq!(walk(5, 0, Motion::Up, LIST), 0);
        assert_eq!(walk(5, 2, Motion::Down, LIST), 3);
        assert_eq!(walk(5, 4, Motion::Down, LIST), 4);
        assert_eq!(walk(5, 2, Motion::Left, LIST), 2);
        assert_eq!(walk(5, 2, Motion::Right, LIST), 2);
    }

    #[test]
    fn pages_keep_the_column() {
        assert_eq!(walk(26, 2, Motion::PageDown, GRID), 10);
        assert_eq!(walk(26, 18, Motion::PageDown, GRID), 22);
        assert_eq!(walk(26, 22, Motion::PageDown, GRID), 25);
        assert_eq!(walk(26, 17, Motion::PageDown, GRID), 25);
        assert_eq!(walk(26, 25, Motion::PageDown, GRID), 25);
        assert_eq!(walk(26, 22, Motion::PageUp, GRID), 14);
        assert_eq!(walk(26, 6, Motion::PageUp, GRID), 2);
        assert_eq!(walk(26, 2, Motion::PageUp, GRID), 2);
        assert_eq!(walk(10, 1, Motion::PageDown, LIST), 4);
        assert_eq!(walk(10, 8, Motion::PageDown, LIST), 9);
        assert_eq!(walk(10, 1, Motion::PageUp, LIST), 0);
    }

    #[test]
    fn first_and_last() {
        assert_eq!(walk(10, 5, Motion::First, GRID), 0);
        assert_eq!(walk(10, 5, Motion::Last, GRID), 9);
        assert_eq!(walk(1, 0, Motion::Last, LIST), 0);
    }

    #[test]
    fn every_motion_stays_inside() {
        for count in 1..12 {
            for from in 0..count {
                for columns in [0, 1, 3, 50] {
                    for rows_per_page in [0, 1, 100, usize::MAX] {
                        for motion in [
                            Motion::Up,
                            Motion::Down,
                            Motion::Left,
                            Motion::Right,
                            Motion::PageUp,
                            Motion::PageDown,
                            Motion::First,
                            Motion::Last,
                        ] {
                            let layout = Layout {
                                columns,
                                rows_per_page,
                            };
                            assert!(walk(count, from, motion, layout) < count);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stepping_without_a_selection_chooses_the_first_item() {
        let all = letters(5);
        let order = order(&all);
        for motion in [Motion::Down, Motion::Up, Motion::Right, Motion::PageDown] {
            for extend in [false, true] {
                let mut selection = Selection::default();
                assert_eq!(selection.step(&order, motion, GRID, extend), Some(0));
                assert_eq!(chosen(&selection, &order), "a");
                assert_eq!(state(&selection), spots("a", "a"));
            }
        }
        let mut selection = Selection::default();
        assert_eq!(selection.step(&order, Motion::Last, GRID, false), Some(4));
        assert_eq!(selection.step(&[], Motion::Down, GRID, false), None);
    }

    #[test]
    fn stepping_with_shift_selects_from_the_anchor() {
        let all = letters(10);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.set_only(order[5]);
        assert_eq!(selection.step(&order, Motion::Right, GRID, true), Some(6));
        assert_eq!(selection.step(&order, Motion::Right, GRID, true), Some(7));
        assert_eq!(chosen(&selection, &order), "f g h");
        assert_eq!(selection.step(&order, Motion::Up, GRID, true), Some(3));
        assert_eq!(chosen(&selection, &order), "d e f");
        assert_eq!(state(&selection), spots("f", "d"));
        assert_eq!(selection.step(&order, Motion::First, GRID, true), Some(0));
        assert_eq!(chosen(&selection, &order), "a b c d e f");
        assert_eq!(selection.step(&order, Motion::Down, GRID, false), Some(4));
        assert_eq!(chosen(&selection, &order), "e");
    }

    #[test]
    fn patterns_select_and_count() {
        let all = paths(&["a.jpg", "b.png", "c.JPG", "notes"]);
        let order = order(&all);
        let mut selection = Selection::default();
        assert_eq!(selection.select_pattern(&order, "*.jpg"), 2);
        assert_eq!(chosen(&selection, &order), "a.jpg c.JPG");
        assert_eq!(cursor(&selection), "a.jpg");
        assert_eq!(selection.select_pattern(&order, "OTE; *.png"), 2);
        assert_eq!(chosen(&selection, &order), "b.png notes");
        assert_eq!(selection.select_pattern(&order, " "), 0);
        assert_eq!(selection.len(), 2);
        assert_eq!(selection.select_pattern(&order, "absent"), 0);
        assert!(selection.is_empty());
    }

    #[test]
    fn typing_one_letter_cycles() {
        let all = paths(&["apple", "Avocado", "banana", "ábaco", "cherry"]);
        let order = order(&all);
        let mut selection = Selection::default();
        assert_eq!(selection.type_ahead(&order, "a"), Some(0));
        assert_eq!(selection.type_ahead(&order, "aa"), Some(1));
        assert_eq!(selection.type_ahead(&order, "aaa"), Some(3));
        assert_eq!(selection.type_ahead(&order, "aaaa"), Some(0));
        assert_eq!(chosen(&selection, &order), "apple");
        assert_eq!(selection.type_ahead(&order, "b"), Some(2));
        assert_eq!(selection.type_ahead(&order, "b"), Some(2));
    }

    #[test]
    fn typing_more_stays_on_a_match() {
        let all = paths(&["data", "demo", "den", "Desktop", "x"]);
        let order = order(&all);
        let mut selection = Selection::default();
        assert_eq!(selection.type_ahead(&order, "d"), Some(0));
        assert_eq!(selection.type_ahead(&order, "de"), Some(1));
        assert_eq!(selection.type_ahead(&order, "des"), Some(3));
        assert_eq!(selection.type_ahead(&order, "desk"), Some(3));
        assert_eq!(selection.type_ahead(&order, "desx"), None);
        assert_eq!(chosen(&selection, &order), "Desktop");
        assert_eq!(selection.type_ahead(&order, "DA"), Some(0));
        assert_eq!(selection.type_ahead(&order, ""), None);
        assert_eq!(selection.type_ahead(&[], "a"), None);
    }

    #[test]
    fn typing_a_repeated_letter_at_the_last_item_wraps() {
        let all = paths(&["a1", "b", "a2"]);
        let order = order(&all);
        let mut selection = Selection::default();
        selection.set_only(order[2]);
        assert_eq!(selection.type_ahead(&order, "a"), Some(0));
        assert_eq!(selection.type_ahead(&order, "z"), None);
    }

    #[test]
    fn vanished_items_leave_the_selection() {
        let all = letters(6);
        let mut selection = Selection::default();
        selection.set_many(all[1..5].to_vec());
        selection.extend_to(&order(&all), &all[4], false);
        let left: Vec<PathBuf> = [0, 1, 3, 5].map(|index| all[index].clone()).to_vec();
        let order = order(&left);
        selection.retain_existing(&order);
        assert_eq!(chosen(&selection, &order), "b d");
        assert_eq!(selection.len(), 2);
        assert_eq!(state(&selection), spots("b", "f"));
        let before = selection.clone();
        selection.retain_existing(&order);
        assert_eq!(selection, before);
    }

    #[test]
    fn the_cursor_moves_to_a_neighbour_by_name() {
        let after = |names: &[&str], vanished: &str| {
            let all = paths(names);
            let mut selection = Selection::default();
            selection.set_only(&Path::new("/data").join(vanished));
            selection.retain_existing(&order(&all));
            assert!(selection.is_empty());
            assert_eq!(selection.cursor(), selection.anchor());
            cursor(&selection)
        };
        assert_eq!(after(&["a", "c", "d"], "b"), "c");
        assert_eq!(after(&["d", "c", "a"], "b"), "a");
        assert_eq!(after(&["a", "b"], "z"), "b");
        assert_eq!(after(&["b", "c"], "a"), "b");
        assert_eq!(after(&["f2", "f10"], "f9"), "f10");
        assert_eq!(
            after(&["Alpha", "gamma", "a.txt", "c.txt"], "beta"),
            "gamma"
        );
        assert_eq!(
            after(&["Alpha", "gamma", "a.txt", "c.txt"], "b.txt"),
            "c.txt"
        );
        assert_eq!(after(&["only"], "x"), "only");
        assert_eq!(after(&[], "x"), "");
    }

    #[test]
    fn a_refresh_uses_the_old_order_for_the_neighbour() {
        let old = paths(&["q", "c", "z", "a", "m"]);
        let old = order(&old);
        let after = |vanished: &[usize], cursor_at: usize| {
            let new: Vec<&Path> = old
                .iter()
                .enumerate()
                .filter(|(index, _)| !vanished.contains(index))
                .map(|(_, path)| *path)
                .collect();
            let mut selection = Selection::default();
            selection.set_only(old[cursor_at]);
            selection.refresh(&old, &new);
            cursor(&selection)
        };
        assert_eq!(after(&[2], 2), "a");
        assert_eq!(after(&[1, 2, 3], 1), "m");
        assert_eq!(after(&[3, 4], 4), "z");
        assert_eq!(after(&[1], 2), "z");
        assert_eq!(after(&[0, 1, 2, 3, 4], 0), "");
        let new = paths(&["other"]);
        let mut selection = Selection::default();
        selection.set_only(old[0]);
        selection.refresh(&old, &order(&new));
        assert_eq!(cursor(&selection), "other");
        selection.set_only(Path::new("/data/unknown"));
        selection.refresh(&old, &order(&new));
        assert_eq!(cursor(&selection), "other");
    }

    #[test]
    fn stepping_after_a_deletion_continues_from_the_neighbour() {
        let all = letters(5);
        let old = order(&all);
        let new: Vec<&Path> = [0, 1, 3, 4].map(|index| old[index]).to_vec();
        let mut selection = Selection::default();
        selection.set_only(old[2]);
        selection.refresh(&old, &new);
        assert!(selection.is_empty());
        assert_eq!(cursor(&selection), "d");
        assert_eq!(selection.step(&new, Motion::Up, LIST, false), Some(1));
    }

    #[test]
    fn names_that_are_not_utf8_can_be_selected() {
        let all = [
            Path::new("/data").join(OsStr::from_bytes(b"\xff1")),
            Path::new("/data").join(OsStr::from_bytes(b"\xfe1")),
        ];
        let order = order(&all);
        let mut selection = Selection::default();
        selection.set_only(order[0]);
        assert!(selection.contains(order[0]) && !selection.contains(order[1]));
        assert_eq!(selection.step(&order, Motion::Down, LIST, true), Some(1));
        assert_eq!(selection.len(), 2);
    }
}
