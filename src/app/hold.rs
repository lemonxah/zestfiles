use super::message::PaneId;
use super::pane::Pane;
use super::{App, ToastKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use zestfiles_core::Entry;
use zestfiles_core::entry::display_name;
use zestfiles_core::ops::check_name;
use zestfiles_core::view::{Arrangement, Group};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hold {
    places: Vec<(PathBuf, usize)>,
    labels: Vec<String>,
    expected: HashMap<PathBuf, PathBuf>,
    stale: bool,
}

impl Hold {
    fn new(order: &[&Path], groups: &[Group]) -> Self {
        let group = |index: usize| {
            groups
                .iter()
                .position(|group| group.range.contains(&index))
                .unwrap_or(0)
        };
        Self {
            places: order
                .iter()
                .enumerate()
                .map(|(index, path)| (path.to_path_buf(), group(index)))
                .collect(),
            labels: groups.iter().map(|group| group.label.clone()).collect(),
            ..Self::default()
        }
    }

    fn expect(&mut self, from: &Path, to: PathBuf) {
        self.expected.insert(from.to_path_buf(), to);
    }

    fn renamed(&mut self, from: &Path, to: &Path) {
        self.expected.remove(from);
        for (path, _) in &mut self.places {
            if path == from {
                *path = to.to_path_buf();
            }
        }
    }

    pub fn apply(&self, entries: &[Entry], fresh: &Arrangement) -> Arrangement {
        let mut left: HashMap<&Path, usize> = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.path.as_path(), index))
            .collect();
        let mut order = Vec::with_capacity(entries.len());
        let mut groups: Vec<Group> = self
            .labels
            .iter()
            .map(|label| Group {
                label: label.clone(),
                range: 0..0,
            })
            .collect();
        for (path, group) in &self.places {
            let index = left.remove(path.as_path()).or_else(|| {
                let expected = self.expected.get(path)?;
                left.remove(expected.as_path())
            });
            let Some(index) = index else {
                continue;
            };
            if let Some(group) = groups.get_mut(*group) {
                if group.range.is_empty() {
                    group.range = order.len()..order.len();
                }
                group.range.end += 1;
            }
            order.push(index);
        }
        let added = fresh
            .order
            .iter()
            .filter(|index| left.contains_key(entries[**index].path.as_path()));
        order.extend(added);
        groups.retain(|group| !group.range.is_empty());
        if let Some(last) = groups.last_mut() {
            last.range.end = order.len();
        }
        Arrangement { order, groups }
    }
}

impl Pane {
    fn renamed(&mut self, from: &Path, to: &Path) {
        let Some(hold) = &mut self.hold else {
            return;
        };
        hold.renamed(from, to);
        let there = self.entries.iter().any(|entry| entry.path == to);
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.path == from && !there)
        {
            entry.path = to.to_path_buf();
            entry.name = display_name(to);
        }
        if self.selection.contains(from) {
            self.selection.set_only(to);
        }
        if let Some(rename) = &mut self.rename
            && rename.path == from
        {
            if rename.text == display_name(from) {
                rename.text = display_name(to);
            }
            rename.path = to.to_path_buf();
        }
    }

    pub fn waits_for_renaming(&mut self) -> bool {
        let lists_a_folder = self.folder().is_some() && self.search.is_none();
        match &mut self.hold {
            Some(hold) if !lists_a_folder => {
                hold.stale = true;
                true
            }
            _ => false,
        }
    }

    fn problem_with_name(&self) -> Option<String> {
        let rename = self.rename.as_ref()?;
        if rename.text.is_empty() || rename.text == display_name(&rename.path) {
            return None;
        }
        if let Err(error) = check_name(&rename.text) {
            return Some(error.to_string());
        }
        let wanted = rename.path.with_file_name(&rename.text);
        self.entries
            .iter()
            .any(|entry| entry.path == wanted)
            .then(|| format!("“{}” already exists", rename.text))
    }
}

impl App {
    pub(super) fn rename_beside(&mut self, forward: bool) {
        let pane = self.pane_mut();
        if let Some(problem) = pane.problem_with_name() {
            self.toast(ToastKind::Error, problem);
            return;
        }
        let Some(rename) = &pane.rename else {
            return;
        };
        let (path, text) = (rename.path.clone(), rename.text.clone());
        let next = pane
            .index_of(&path)
            .and_then(|at| at.checked_add_signed(if forward { 1 } else { -1 }))
            .and_then(|index| pane.entry(index))
            .map(|entry| entry.path.clone());
        let mut hold = pane
            .hold
            .take()
            .unwrap_or_else(|| Hold::new(&pane.order(), &pane.arrangement.groups));
        if !text.is_empty() {
            hold.expect(&path, path.with_file_name(&text));
        }
        pane.hold = Some(hold);
        let id = pane.id;
        self.finish_rename(id);
        if let Some(next) = next {
            self.pane_mut().selection.set_only(&next);
            self.start_rename();
        }
    }

    pub(super) fn settle_rename(&mut self, id: PaneId, from: &Path, to: &Path) {
        let config = self.config.clone();
        if let Some(pane) = self.find_pane_mut(id).filter(|pane| pane.hold.is_some()) {
            pane.renamed(from, to);
            pane.waits_for_renaming();
            pane.arrange(&config);
            self.thumbs_stale = true;
        }
    }

    pub(super) fn release_holds(&mut self) {
        let ended: Vec<(PaneId, bool)> = self
            .tabs
            .iter_mut()
            .flat_map(|tab| &mut tab.panes)
            .filter(|pane| pane.rename.is_none())
            .filter_map(|pane| Some((pane.id, pane.hold.take()?.stale)))
            .collect();
        let config = self.config.clone();
        for (id, stale) in ended {
            if let Some(pane) = self.find_pane_mut(id) {
                pane.arrange(&config);
            }
            self.scroll_to_cursor(id);
            self.thumbs_stale = true;
            if stale {
                self.load(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::Range;
    use zestfiles_core::entry::Kind;

    fn entry(name: &str) -> Entry {
        Entry {
            path: Path::new("/data").join(name),
            name: name.into(),
            kind: Kind::File,
            link_target: None,
            hidden: false,
            size: 0,
            modified: None,
            accessed: None,
            created: None,
            mode: 0o644,
            uid: 0,
            gid: 0,
            device: 0,
            inode: 0,
            links: 1,
            mime: "text/plain".into(),
        }
    }

    fn sorted(entries: &[Entry]) -> Arrangement {
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order.sort_by(|one, two| entries[*one].name.cmp(&entries[*two].name));
        Arrangement {
            order,
            groups: Vec::new(),
        }
    }

    fn held(names: &[&str], groups: &[(&str, Range<usize>)]) -> Hold {
        let entries: Vec<Entry> = names.iter().map(|name| entry(name)).collect();
        let order: Vec<&Path> = entries.iter().map(|entry| entry.path.as_path()).collect();
        let groups: Vec<Group> = groups
            .iter()
            .map(|(label, range)| Group {
                label: label.to_string(),
                range: range.clone(),
            })
            .collect();
        Hold::new(&order, &groups)
    }

    fn shown(hold: &Hold, names: &[&str]) -> (String, Vec<(String, Range<usize>)>) {
        let entries: Vec<Entry> = names.iter().map(|name| entry(name)).collect();
        let held = hold.apply(&entries, &sorted(&entries));
        let names: Vec<&str> = held
            .order
            .iter()
            .map(|index| entries[*index].name.as_str())
            .collect();
        let groups = held
            .groups
            .into_iter()
            .map(|group| (group.label, group.range))
            .collect();
        (names.join(" "), groups)
    }

    #[test]
    fn a_renamed_file_keeps_its_place() {
        let mut hold = held(&["a", "b", "c"], &[]);
        hold.renamed(Path::new("/data/a"), Path::new("/data/z"));
        assert_eq!(shown(&hold, &["b", "c", "z"]).0, "z b c");
        hold.renamed(Path::new("/data/b"), Path::new("/data/a"));
        assert_eq!(shown(&hold, &["a", "c", "z"]).0, "z a c");
    }

    #[test]
    fn a_listing_that_comes_before_the_answer_changes_nothing() {
        let mut hold = held(&["a", "b", "c"], &[]);
        hold.expect(Path::new("/data/a"), "/data/z".into());
        assert_eq!(shown(&hold, &["b", "c", "z"]).0, "z b c");
        assert_eq!(shown(&hold, &["a", "b", "c"]).0, "a b c");
    }

    #[test]
    fn new_files_come_last_and_gone_files_go() {
        let hold = held(&["c", "b", "a"], &[]);
        assert_eq!(shown(&hold, &["a", "b", "bb", "aa"]).0, "b a aa bb");
    }

    #[test]
    fn groups_keep_their_files() {
        let mut hold = held(
            &["a", "b", "k", "x"],
            &[("A", 0..2), ("K", 2..3), ("X", 3..4)],
        );
        hold.renamed(Path::new("/data/b"), Path::new("/data/y"));
        let (names, groups) = shown(&hold, &["a", "x", "y", "new"]);
        assert_eq!(names, "a y x new");
        assert_eq!(groups, [("A".to_string(), 0..2), ("X".to_string(), 2..4)]);
    }
}
