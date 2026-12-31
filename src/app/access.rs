use super::App;
use super::effect::{Effect, next_id};
use super::errands::Errand;
use super::folders::FolderMessage;
use super::menu::{Basis, MenuEntry};
use super::message::{DropAction, Generation, Message, PaneId};
use super::pane::Pane;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use zestfiles_core::clipboard::Offer;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::{Entry, Kind};

fn changes_entries(command: Command) -> bool {
    matches!(
        command,
        Command::Cut
            | Command::Rename
            | Command::Duplicate
            | Command::Trash
            | Command::Delete
            | Command::MoveTo
            | Command::MoveToOtherPane
            | Command::ExtractHere
            | Command::ExtractToFolder
            | Command::ExtractAndTrash
            | Command::NewFolderWithSelection
    )
}

fn needs_folder(command: Command) -> bool {
    matches!(
        command,
        Command::Compress | Command::CreateLink | Command::NewFolderWithSelection
    )
}

pub(super) fn read_only(folder: &Path) -> String {
    format!("{} is read-only", folder.display())
}

struct Identity {
    user: u32,
    groups: Vec<u32>,
}

static IDENTITY: LazyLock<Identity> = LazyLock::new(|| {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let ids = |name: &str| -> Vec<u32> {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .map(|line| {
                line.split_whitespace()
                    .filter_map(|id| id.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    };
    let own = fs::metadata("/proc/self").ok();
    let mut groups = ids("Groups:");
    groups.extend(own.as_ref().map(MetadataExt::gid));
    Identity {
        user: own.map_or(0, |own| own.uid()),
        groups,
    }
});

pub(super) fn is_of_others(entry: &Entry) -> bool {
    IDENTITY.user != 0 && entry.uid != IDENTITY.user
}

pub fn may_change(entry: &Entry) -> bool {
    let who = &*IDENTITY;
    let needed = if who.user == 0 {
        return true;
    } else if entry.uid == who.user {
        0o200
    } else if who.groups.contains(&entry.gid) {
        0o020
    } else {
        0o002
    };
    entry.mode & needed != 0
}

pub(super) fn granted(entries: &[Entry], writable: impl Fn(&Path) -> bool) -> HashSet<PathBuf> {
    entries
        .iter()
        .filter(|entry| entry.kind != Kind::BrokenLink && !may_change(entry))
        .filter(|entry| writable(&entry.path))
        .map(|entry| entry.path.clone())
        .collect()
}

impl Pane {
    fn lists_many_folders(&self) -> bool {
        self.folder().is_none() || self.is_asking()
    }

    fn parent_problem(&self, parent: Option<&Path>) -> Option<String> {
        let Some(parent) = parent else {
            return Some("This folder cannot be changed".into());
        };
        let locked = if self.folder() == Some(parent) && !self.searches_elsewhere() {
            !self.can_change()
        } else {
            self.read_only.contains(parent) && !self.administers(parent)
        };
        locked.then(|| read_only(parent))
    }

    pub(super) fn can_remove(&self, path: &Path) -> bool {
        !matches!(self.location(), Location::Trash | Location::Archive { .. })
            && self.parent_problem(path.parent()).is_none()
    }

    fn removal_problem(&self, command: Command) -> Option<String> {
        self.selected().into_iter().find_map(|entry| {
            let problem = self.parent_problem(entry.path.parent())?;
            let mut above = entry.path.ancestors().skip(1);
            let goes_along =
                command != Command::Rename && above.any(|folder| self.selection.contains(folder));
            (!goes_along).then_some(problem)
        })
    }

    fn receiving(&self, command: Command) -> Result<PathBuf, String> {
        if let Some(folder) = self.folder().filter(|_| !self.is_asking()) {
            return if self.can_change() {
                Ok(folder.to_path_buf())
            } else {
                Err(read_only(folder))
            };
        }
        let selected = self.selected();
        let parents: BTreeSet<&Path> = selected
            .iter()
            .filter_map(|entry| entry.path.parent())
            .collect();
        let first = selected.first().and_then(|entry| entry.path.parent());
        match first {
            None => Err("Files cannot be added here".into()),
            Some(_) if parents.len() > 1 && command != Command::Compress => {
                Err("The selected items are in different folders".into())
            }
            Some(parent) => match self.parent_problem(Some(parent)) {
                Some(problem) => Err(problem),
                None => Ok(parent.to_path_buf()),
            },
        }
    }
}

fn each_item(entries: &mut [MenuEntry], change: &mut impl FnMut(&Message, &mut bool)) {
    for entry in entries {
        match entry {
            MenuEntry::Item {
                message, enabled, ..
            } => change(message, enabled),
            MenuEntry::Submenu { entries, .. } => each_item(entries, change),
            MenuEntry::Separator => {}
        }
    }
}

impl App {
    pub(super) fn refusal(&self, command: Command) -> Option<String> {
        let pane = self.pane();
        let changes = changes_entries(command);
        let receives = needs_folder(command);
        if !(changes || receives)
            || *pane.location() == Location::Trash
            || pane.selection.is_empty()
        {
            return None;
        }
        changes
            .then(|| pane.removal_problem(command))
            .flatten()
            .or_else(|| receives.then(|| pane.receiving(command).err()).flatten())
    }

    pub(super) fn receiving_folder(&mut self, command: Command) -> Option<PathBuf> {
        match self.pane().receiving(command) {
            Ok(folder) => Some(folder),
            Err(problem) => {
                self.toast_read_only(problem);
                None
            }
        }
    }

    pub(super) fn permitted(&self, mut entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
        let locked = self.refusal(Command::Cut).is_some();
        each_item(&mut entries, &mut |message, enabled| match message {
            Message::Command(command) => *enabled &= self.refusal(*command).is_none(),
            Message::Folder(FolderMessage::Send {
                action: DropAction::Move,
                ..
            }) => *enabled &= !locked,
            _ => {}
        });
        entries
    }

    fn written_folder(&self, message: &Message) -> Option<PathBuf> {
        let folder = match message {
            Message::Folder(
                FolderMessage::Paste(folder)
                | FolderMessage::New(folder)
                | FolderMessage::Send { folder, .. },
            ) => Some(folder.as_path()),
            Message::Folder(FolderMessage::Rename(path) | FolderMessage::Trash(path)) => {
                path.parent()
            }
            Message::Command(Command::PasteInto) => self.selected_folder(),
            Message::Command(
                Command::ExtractHere | Command::ExtractToFolder | Command::ExtractAndTrash,
            )
            | Message::Here(
                Command::ExtractHere | Command::ExtractToFolder | Command::ExtractAndTrash,
            ) if matches!(self.pane().location(), Location::Archive { .. }) => {
                return self.beside(self.pane());
            }
            _ => None,
        };
        folder.map(Path::to_path_buf)
    }

    pub(super) fn selected_folder(&self) -> Option<&Path> {
        let pane = self.pane();
        let elsewhere = matches!(pane.location(), Location::Trash | Location::Archive { .. });
        match pane.selected().as_slice() {
            [entry] if entry.is_dir() && !elsewhere => Some(&entry.path),
            _ => None,
        }
    }

    fn menu_basis(&self) -> Box<Basis> {
        let pane = self.pane();
        Box::new(Basis {
            tabs: self.tabs.iter().map(|tab| tab.id).collect(),
            pane: pane.id,
            location: pane.location().clone(),
            selected: pane.every_selected(),
            actions: self.config.actions.clone(),
        })
    }

    pub(super) fn has_menu_on(&self, id: PaneId) -> bool {
        self.menu.is_some() && self.pane().id == id
    }

    fn close_stale_menu(&mut self) {
        if self.menu.is_none() || self.tabs.is_empty() {
            return;
        }
        let basis = self.menu_basis();
        self.menu = self
            .menu
            .take()
            .filter(|menu| menu.basis.is_none() || menu.basis.as_ref() == Some(&basis));
        if let Some(menu) = &mut self.menu {
            menu.basis = Some(basis);
        }
    }

    pub(super) fn check_menu(&mut self) {
        self.close_stale_menu();
        let Some(menu) = self.menu.as_mut().filter(|menu| menu.check.is_none()) else {
            return;
        };
        let id = next_id();
        menu.check = Some(id);
        let mut entries = menu.entries.clone();
        let mut folders: BTreeSet<PathBuf> = BTreeSet::new();
        let mut clipboard = false;
        each_item(&mut entries, &mut |message, enabled| {
            if *enabled {
                folders.extend(self.written_folder(message));
                clipboard |= pastes(message);
            }
        });
        if clipboard || !folders.is_empty() {
            self.effects.push(Effect::Errand(Errand::CheckMenu {
                menu: id,
                folders: folders.into_iter().collect(),
                clipboard,
            }));
        }
    }

    pub(super) fn menu_checked(
        &mut self,
        id: u64,
        read_only: &HashSet<PathBuf>,
        offer: Option<Offer>,
    ) {
        let Some(mut menu) = self.menu.take_if(|menu| menu.check == Some(id)) else {
            return;
        };
        each_item(&mut menu.entries, &mut |message, enabled| {
            let locked = self.written_folder(message).is_some_and(|folder| {
                read_only.contains(&folder) && !self.is_administered(&folder)
            });
            let empty = offer.is_some_and(|offer| match message {
                Message::Command(Command::PasteLink) => !offer.files,
                message => pastes(message) && !offer.anything,
            });
            *enabled &= !locked && !empty;
        });
        self.menu = Some(menu);
    }

    pub(super) fn check_listed(&mut self, id: PaneId) {
        let folders = self
            .find_pane(id)
            .filter(|pane| pane.lists_many_folders())
            .map(|pane| parents(&pane.entries))
            .unwrap_or_default();
        self.check_parents(id, folders);
    }

    pub(super) fn check_parents(&mut self, id: PaneId, folders: BTreeSet<PathBuf>) {
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        if folders.is_empty() || *pane.location() == Location::Trash {
            return;
        }
        let errand = Errand::CheckParents {
            pane: id,
            generation: pane.generation,
            folders: folders.into_iter().collect(),
            control: pane.control.clone(),
        };
        self.effects.push(Effect::Errand(errand));
    }

    pub(super) fn parents_checked(
        &mut self,
        id: PaneId,
        generation: Generation,
        folders: &[PathBuf],
        read_only: HashSet<PathBuf>,
    ) {
        if let Some(pane) = self
            .find_pane_mut(id)
            .filter(|pane| pane.generation == generation)
        {
            for folder in folders {
                pane.read_only.remove(folder);
            }
            pane.read_only.extend(read_only);
        }
    }
}

pub(super) fn parents<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> BTreeSet<PathBuf> {
    let folders: BTreeSet<&Path> = entries
        .into_iter()
        .filter_map(|entry| entry.path.parent())
        .collect();
    folders.into_iter().map(Path::to_path_buf).collect()
}

fn pastes(message: &Message) -> bool {
    matches!(
        message,
        Message::Command(Command::Paste | Command::PasteLink | Command::PasteInto)
            | Message::Folder(FolderMessage::Paste(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_locked_files_that_can_be_written_are_granted() {
        let folder = tempfile::tempdir().unwrap();
        for (name, mode) in [("open", 0o666), ("listed", 0o444), ("locked", 0o444)] {
            let path = folder.path().join(name);
            fs::write(&path, "x").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        }
        let read = |name: &str| {
            let mut entry = zestfiles_core::entry::read(folder.path().join(name)).unwrap();
            entry.uid = IDENTITY.user + 1;
            entry.gid = IDENTITY.groups.iter().max().unwrap_or(&0) + 1;
            entry
        };
        let entries = ["open", "listed", "locked"].map(read);
        let found = granted(&entries, |path| !path.ends_with("locked"));
        let expected = if IDENTITY.user == 0 {
            HashSet::new()
        } else {
            HashSet::from([folder.path().join("listed")])
        };
        assert_eq!(found, expected);
    }
}
