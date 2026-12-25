use super::dialog::Dialog;
use super::effect::{Effect, Env, JobSpec};
use super::message::{Failure, JobDone, Message, PaneId};
use super::{App, ToastKind, ids};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestfiles_core::folder_icons::{self, Chosen, Edit, Offered};
use zestfiles_core::icons::{self, IconTheme};
use zestfiles_core::nav::Location;
use zestfiles_core::undo::{self, Change};
use zestfiles_core::{Control, Entry, Kind, entry, view::natural_cmp};

pub const MOST: usize = 300;

#[derive(Clone, Debug, Default)]
pub struct FolderIcons {
    pub chosen: Chosen,
    pub described: HashMap<PathBuf, String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Icons,
    Picture,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shelf {
    pub folders: Vec<(PathBuf, String)>,
    pub pictures: Vec<(PathBuf, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChangeIcon {
    pub folders: Vec<PathBuf>,
    pub page: Page,
    pub filter: String,
    pub offered: Option<Offered>,
    pub matching: Vec<String>,
    pub place: PathBuf,
    pub shelf: Option<Result<Shelf, String>>,
}

#[derive(Clone, Debug)]
pub enum FolderIconMessage {
    Page(Page),
    Filter(String),
    Browse(PathBuf),
    Choose(String),
    Picture(PathBuf),
    Reset,
    Offered(Offered),
    Listed(PathBuf, Result<Shelf, Failure>),
    Loaded(Result<Chosen, Failure>),
    Described(Vec<PathBuf>, Vec<(PathBuf, String)>),
}

pub(super) fn folders<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<PathBuf> {
    entries
        .into_iter()
        .filter(|entry| entry.is_dir())
        .map(|entry| entry.path.clone())
        .collect()
}

#[derive(Clone, Debug)]
pub enum Task {
    Load,
    Change(Edit),
    Offer(Arc<IconTheme>),
    List(PathBuf, bool),
    Describe {
        folders: Vec<PathBuf>,
        remote: bool,
        control: Control,
    },
}

fn shelf(folder: &Path, hidden: bool, env: &Env) -> zestfiles_core::Result<Shelf> {
    let mut found = entry::list(folder, &Control::default())?;
    found.retain(|entry| hidden || !entry.hidden);
    found.sort_by(|one, other| natural_cmp(&one.name, &other.name, false));
    let pick = |wanted: &dyn Fn(&Entry) -> bool| {
        found
            .iter()
            .filter(|entry| wanted(entry))
            .map(|entry| (entry.path.clone(), entry.name.clone()))
            .collect()
    };
    Ok(Shelf {
        folders: pick(&Entry::is_dir),
        pictures: pick(&|entry| {
            entry.kind == Kind::File
                && entry.mime.starts_with("image/")
                && env.thumbnailer.supports(&entry.mime)
        }),
    })
}

pub fn work(task: Task, env: &Env, emit: &dyn Fn(Message)) {
    let message = match task {
        Task::Load => FolderIconMessage::Loaded(env.folder_icons.read().map_err(Failure::from)),
        Task::Change(edit) => {
            if let Edit::Picture(_, picture) = &edit {
                env.outside.visit(picture);
            }
            FolderIconMessage::Loaded(
                env.folder_icons
                    .change(&edit, &env.thumbnailer)
                    .map_err(Failure::from),
            )
        }
        Task::Offer(theme) => FolderIconMessage::Offered(folder_icons::offered(&theme)),
        Task::List(folder, hidden) => {
            env.outside.visit(&folder);
            let shelf = shelf(&folder, hidden, env).map_err(Failure::from);
            FolderIconMessage::Listed(folder, shelf)
        }
        Task::Describe {
            folders,
            remote,
            control,
        } => {
            let folders = if remote {
                folders
            } else {
                env.outside.near(folders)
            };
            let mut found = Vec::new();
            for folder in &folders {
                if control.is_cancelled() {
                    return;
                }
                env.outside.visit(folder);
                found.extend(folder_icons::described(folder).map(|icon| (folder.clone(), icon)));
            }
            FolderIconMessage::Described(folders, found)
        }
    };
    emit(Message::FolderIcon(message));
}

impl App {
    pub fn folder_icon(&self, path: &Path) -> Option<&str> {
        let own = &self.folder_icons;
        own.chosen
            .get(path)
            .or_else(|| own.described.get(path))
            .map(String::as_str)
    }

    pub fn folder_names(&self, path: &Path) -> Vec<String> {
        let mut names = icons::for_folder(path);
        if let Some(own) = self.folder_icon(path) {
            names.insert(0, own.to_string());
        }
        names
    }

    pub(super) fn describe_folders(&mut self, id: PaneId, folders: Vec<PathBuf>) {
        let Some(pane) = self.find_pane(id).filter(|_| !folders.is_empty()) else {
            return;
        };
        let task = Task::Describe {
            folders,
            remote: self.config.view.remote_thumbnails,
            control: pane.control.clone(),
        };
        self.effects.push(Effect::FolderIcon(Box::new(task)));
    }

    fn icon_edit(&mut self, edit: Edit) {
        self.effects
            .push(Effect::FolderIcon(Box::new(Task::Change(edit))));
    }

    pub(super) fn change_icon(&mut self) {
        let pane = self.pane();
        if *pane.location() == Location::Trash {
            self.toast(
                ToastKind::Info,
                "Restore the folder first to change its icon",
            );
            return;
        }
        let mut folders: Vec<PathBuf> = pane
            .selected()
            .into_iter()
            .filter(|entry| entry.is_dir())
            .map(|entry| entry.path.clone())
            .collect();
        if pane.selection.is_empty() {
            let shown = pane.folder().filter(|_| !pane.searches_elsewhere());
            folders.extend(shown.map(Path::to_path_buf));
        }
        if folders.is_empty() {
            self.toast(ToastKind::Info, "Select a folder first");
            return;
        }
        let place = self
            .sidebar
            .places
            .iter()
            .find(|place| place.icon == "folder-pictures")
            .map_or_else(|| self.env.home.clone(), |place| place.path.clone());
        self.dialogs.push(Dialog::ChangeIcon(Box::new(ChangeIcon {
            folders,
            page: Page::Icons,
            filter: String::new(),
            offered: None,
            matching: Vec::new(),
            place,
            shelf: None,
        })));
        self.effects.push(Effect::Focus(ids::dialog()));
        match self.icons.theme() {
            Some(theme) => self
                .effects
                .push(Effect::FolderIcon(Box::new(Task::Offer(theme)))),
            None => self.folder_icon_message(FolderIconMessage::Offered(Offered::default())),
        }
    }

    fn change_icon_dialog(&mut self) -> Option<&mut ChangeIcon> {
        self.dialogs
            .iter_mut()
            .rev()
            .find_map(|dialog| match dialog {
                Dialog::ChangeIcon(state) => Some(&mut **state),
                _ => None,
            })
    }

    fn browse_pictures(&mut self, folder: PathBuf) {
        let hidden = self.config.view.show_hidden;
        self.effects
            .push(Effect::FolderIcon(Box::new(Task::List(folder, hidden))));
    }

    fn finish_icon(&mut self, edit: impl FnOnce(Vec<PathBuf>) -> Edit) {
        let Some(state) = self.change_icon_dialog() else {
            return;
        };
        let folders = std::mem::take(&mut state.folders);
        self.dialogs
            .retain(|dialog| !matches!(dialog, Dialog::ChangeIcon(_)));
        self.icon_edit(edit(folders));
    }

    pub(super) fn folder_icon_message(&mut self, message: FolderIconMessage) {
        match message {
            FolderIconMessage::Page(page) => {
                let Some(state) = self.change_icon_dialog() else {
                    return;
                };
                state.page = page;
                if page == Page::Picture && state.shelf.is_none() {
                    let place = state.place.clone();
                    self.browse_pictures(place);
                }
            }
            FolderIconMessage::Filter(filter) => {
                if let Some(state) = self.change_icon_dialog() {
                    state.matching = matching(state.offered.as_ref(), &filter);
                    state.filter = filter;
                }
            }
            FolderIconMessage::Browse(folder) => {
                if let Some(state) = self.change_icon_dialog() {
                    state.place.clone_from(&folder);
                    state.shelf = None;
                    self.browse_pictures(folder);
                }
            }
            FolderIconMessage::Choose(icon) => {
                self.finish_icon(|folders| Edit::Icon(folders, icon));
            }
            FolderIconMessage::Picture(picture) => {
                self.finish_icon(|folders| Edit::Picture(folders, picture));
            }
            FolderIconMessage::Reset => self.finish_icon(Edit::Reset),
            FolderIconMessage::Offered(offered) => {
                if let Some(state) = self.change_icon_dialog() {
                    state.matching = matching(Some(&offered), &state.filter);
                    state.offered = Some(offered);
                }
            }
            FolderIconMessage::Listed(folder, shelf) => {
                if let Some(state) = self.change_icon_dialog()
                    && state.place == folder
                {
                    state.shelf = Some(shelf.map_err(|failure| failure.text));
                }
            }
            FolderIconMessage::Loaded(Ok(chosen)) => self.folder_icons.chosen = chosen,
            FolderIconMessage::Loaded(Err(failure)) => self.toast(ToastKind::Error, failure.text),
            FolderIconMessage::Described(folders, found) => {
                let known = &mut self.folder_icons.described;
                for folder in &folders {
                    known.remove(folder);
                }
                known.extend(found);
            }
        }
    }

    pub(super) fn move_icons(&mut self, moves: &[(PathBuf, PathBuf)]) {
        let mut moves = moves.to_vec();
        if self.folder_icons.chosen.is_empty() || moves.is_empty() {
            return;
        }
        let mut places: Vec<PathBuf> = self.folder_icons.chosen.keys().cloned().collect();
        moves.retain(|(from, to)| {
            let mut follows = false;
            for place in &mut places {
                if let Ok(rest) = place.strip_prefix(from) {
                    *place = to.join(rest);
                    follows = true;
                }
            }
            follows
        });
        if !moves.is_empty() {
            self.icon_edit(Edit::Moved(moves));
        }
    }

    pub(super) fn icons_after_job(&mut self, spec: &JobSpec, done: &JobDone) {
        match spec {
            JobSpec::Transfer { .. } | JobSpec::GoOn { .. } | JobSpec::Gather { .. } => {
                self.move_icons(&undo::moves(&done.changes, false));
            }
            JobSpec::Delete(paths) => self.forget_icons(paths),
            JobSpec::Trash(paths) => {
                let trashed: HashSet<&Path> = done
                    .changes
                    .iter()
                    .filter_map(|change| match change {
                        Change::Trashed(item) => Some(item.original.as_path()),
                        _ => None,
                    })
                    .collect();
                let mut deleted = paths.clone();
                deleted.retain(|path| !trashed.contains(path.as_path()));
                self.forget_icons(&deleted);
            }
            JobSpec::Erase(items) => {
                let paths: Vec<PathBuf> = items.iter().map(|item| item.original.clone()).collect();
                self.forget_icons(&paths);
            }
            JobSpec::EmptyTrash => self.forget_icons(&done.touched),
            _ => {}
        }
    }

    pub(super) fn forget_icons(&mut self, deleted: &[PathBuf]) {
        let gone: Vec<PathBuf> = deleted
            .iter()
            .filter(|path| {
                self.folder_icons
                    .chosen
                    .keys()
                    .any(|folder| folder.starts_with(path))
            })
            .cloned()
            .collect();
        if !gone.is_empty() {
            self.icon_edit(Edit::Deleted(gone));
        }
    }
}

fn matching(offered: Option<&Offered>, filter: &str) -> Vec<String> {
    let filter = filter.trim().to_lowercase();
    let Some(offered) = offered.filter(|_| !filter.is_empty()) else {
        return Vec::new();
    };
    let words: Vec<&str> = filter.split_whitespace().collect();
    offered
        .all
        .iter()
        .filter(|name| {
            let name = name.to_lowercase();
            words.iter().all(|word| name.contains(word))
        })
        .take(MOST)
        .cloned()
        .collect()
}
