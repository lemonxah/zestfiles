use super::dialog::{
    Confirm, Dialog, LauncherQuestion, OpenHow, OpenWithDialog, Opening, RunChoice,
};
use super::effect::Effect;
use super::errands::Errand;
use super::menu::MenuEntry;
use super::message::{Failure, FailureKind, OpenIn, PaneId};
use super::{App, ToastKind};
use std::path::{Path, PathBuf};
use zestfiles_core::apps::launcher::{Launcher, Shown, is_launcher};
use zestfiles_core::apps::{self, App as Program};
use zestfiles_core::config::Executables;
use zestfiles_core::format::count;
use zestfiles_core::nav::Location;
use zestfiles_core::{Entry, Kind};

pub const OPENED_AT_ONCE: usize = 10;
const FOLDER: &str = "inode/directory";
const TEXT: &str = "text/plain";
const SHOWN_LIMIT: usize = 4000;

fn is_own(app: &Program) -> bool {
    let program = app.exec.split_whitespace().next().unwrap_or_default();
    app.id == "zestfiles.desktop"
        || Path::new(program.trim_matches('"'))
            .file_name()
            .is_some_and(|name| name == "zestfiles")
}

pub(super) fn launchers<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<PathBuf> {
    entries
        .into_iter()
        .filter(|entry| entry.kind == Kind::File && is_launcher(&entry.name))
        .map(|entry| entry.path.clone())
        .collect()
}

pub(super) fn offered(mime: &str, app: &Program) -> bool {
    mime != FOLDER || !is_own(app)
}

impl App {
    fn ask_opening(&mut self, paths: Vec<PathBuf>, how: OpenHow) {
        self.dialogs
            .push(Dialog::Confirm(Confirm::Open(Opening { paths, how })));
    }

    pub(super) fn before_opening(
        &mut self,
        entries: Vec<Entry>,
        agreed: bool,
    ) -> Option<Vec<Entry>> {
        if entries.len() > OPENED_AT_ONCE && !agreed {
            let paths = entries.into_iter().map(|entry| entry.path).collect();
            self.ask_opening(paths, OpenHow::Default);
            return None;
        }
        if let [entry] = entries.as_slice() {
            if entry.kind == Kind::BrokenLink {
                self.dialogs.push(Dialog::BrokenLink {
                    removable: self.pane().can_remove(&entry.path),
                    path: entry.path.clone(),
                    target: entry.link_target.clone().unwrap_or_default(),
                });
                return None;
            }
            if entry.kind == Kind::File
                && is_launcher(&entry.name)
                && self.config.behaviour.executables != Executables::Open
            {
                let errand = Errand::ReadLauncher(entry.path.clone());
                self.effects.push(Effect::Errand(errand));
                return None;
            }
        }
        let (broken, mut rest): (Vec<Entry>, Vec<Entry>) = entries
            .into_iter()
            .partition(|entry| entry.kind == Kind::BrokenLink);
        if !broken.is_empty() {
            let links = count(broken.len(), "broken link", "broken links");
            let verb = if broken.len() == 1 { "was" } else { "were" };
            self.toast(ToastKind::Info, format!("{links} {verb} not opened"));
        }
        if self.config.behaviour.executables != Executables::Open {
            for entry in rest.iter_mut().filter(|entry| is_launcher(&entry.name)) {
                entry.mime = TEXT.into();
            }
        }
        Some(rest)
    }

    pub(super) fn asks_places(&mut self, open: OpenIn, folders: &[PathBuf]) -> bool {
        let many = folders.len() > OPENED_AT_ONCE;
        if many {
            self.ask_opening(folders.to_vec(), OpenHow::In(open));
        }
        many
    }

    pub(super) fn asks_programs(&mut self, app: &Program, paths: &[PathBuf]) -> bool {
        let started = apps::command_args(app, paths, &["terminal".to_string()])
            .map_or(0, |commands| commands.len());
        let many = started > OPENED_AT_ONCE;
        if many {
            self.ask_opening(paths.to_vec(), OpenHow::With(app.id.clone()));
        }
        many
    }

    pub(super) fn open_agreed(&mut self, opening: Opening) {
        match opening.how {
            OpenHow::Default => {
                let entries = self.entries_for(&opening.paths);
                if let Some(entries) = self.before_opening(entries, true) {
                    self.open_entries(entries);
                }
            }
            OpenHow::In(open) => {
                for path in opening.paths {
                    self.open_behind(open, Location::Path(path));
                }
            }
            OpenHow::With(id) => {
                if let Some(app) = self.apps.get(&id).cloned() {
                    self.effects.push(Effect::OpenWith(
                        Box::new(app),
                        opening.paths,
                        self.config.behaviour.terminal.clone(),
                    ));
                }
            }
        }
    }

    pub(super) fn paths_to_open_with(&self) -> Vec<PathBuf> {
        let selected = self.pane().selected();
        let of = |folders: bool| -> Vec<PathBuf> {
            selected
                .iter()
                .filter(|entry| entry.is_dir() == folders)
                .map(|entry| entry.path.clone())
                .collect()
        };
        if selected.is_empty() {
            return self
                .pane()
                .folder()
                .map(Path::to_path_buf)
                .into_iter()
                .collect();
        }
        let files = of(false);
        if files.is_empty() { of(true) } else { files }
    }

    pub(super) fn first_choice(&self, mime: &str) -> Option<String> {
        self.apps
            .for_mime(mime)
            .into_iter()
            .find(|app| offered(mime, app))
            .map(|app| app.id.clone())
    }

    pub(super) fn open_folder_with(&self, folder: &Path) -> MenuEntry {
        self.open_with_entries(FOLDER, vec![folder.to_path_buf()])
    }

    pub(super) fn look_at_launchers(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        let paths = launchers(&pane.entries);
        self.show_launchers(id, paths);
    }

    pub(super) fn show_launchers(&mut self, id: PaneId, paths: Vec<PathBuf>) {
        if !paths.is_empty()
            && let Some(control) = self.find_pane(id).map(|pane| pane.control.clone())
        {
            self.effects
                .push(Effect::Errand(Errand::ShowLaunchers(paths, control)));
        }
    }

    pub(super) fn launchers_shown(&mut self, shown: Vec<(PathBuf, Option<Shown>)>) {
        if self.launchers.len() + shown.len() > SHOWN_LIMIT {
            self.launchers.clear();
        }
        for (path, shown) in shown {
            match shown {
                Some(shown) => self.launchers.insert(path, shown),
                None => self.launchers.remove(&path),
            };
        }
    }

    pub(super) fn launcher_read(&mut self, path: PathBuf, found: Result<Launcher, Failure>) {
        match found {
            Ok(launcher) => {
                self.dialogs
                    .push(Dialog::Launcher(Box::new(LauncherQuestion {
                        path,
                        launcher,
                    })));
            }
            Err(failure) => {
                let kind = failure.kind;
                let program = path
                    .extension()
                    .is_some_and(|ending| ending.eq_ignore_ascii_case("desktop"));
                if program && kind == FailureKind::Other {
                    self.open_as_text(path);
                } else {
                    self.toast(ToastKind::Error, failure.text);
                }
            }
        }
    }

    fn open_as_text(&mut self, path: PathBuf) {
        self.effects.push(Effect::Open(
            vec![(path, TEXT.into())],
            self.apps.clone(),
            self.config.behaviour.terminal.clone(),
        ));
    }

    pub(super) fn answer_launcher(&mut self, choice: RunChoice) {
        let Some(Dialog::Launcher(question)) = self.dialogs.pop() else {
            return;
        };
        let terminal = self.config.behaviour.terminal.clone();
        match (choice, question.launcher) {
            (RunChoice::Open, _) => self.open_as_text(question.path),
            (_, Launcher::Program(program)) => {
                let errand = Errand::RunLauncher(program, terminal);
                self.effects.push(Effect::Errand(errand));
            }
            (_, Launcher::Address(address)) => {
                let errand = Errand::OpenAddress(address, self.apps.clone(), terminal);
                self.effects.push(Effect::Errand(errand));
            }
        }
    }

    pub fn launcher_name(&self, entry: &Entry) -> Option<&str> {
        self.launchers.get(&entry.path)?.name.as_deref()
    }

    pub fn launcher_icon(&self, entry: &Entry) -> Option<&str> {
        self.launchers.get(&entry.path)?.icon.as_deref()
    }

    pub(super) fn open_with_message(&mut self, id: &str, paths: Vec<PathBuf>) {
        let Some(app) = self.apps.get(id).cloned() else {
            return;
        };
        if !self.asks_programs(&app, &paths) {
            self.effects.push(Effect::OpenWith(
                Box::new(app),
                paths,
                self.config.behaviour.terminal.clone(),
            ));
        }
    }
}

impl OpenWithDialog {
    pub fn for_folders(&self) -> bool {
        self.mime == FOLDER
    }
}
