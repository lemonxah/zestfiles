use super::App;
use super::effect::{Emit, Env};
use super::message::{Failure, Generation, Loaded, Message, PaneId};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use zestfiles_core::apps::launcher::{self, Launcher, Program, Shown};
use zestfiles_core::apps::{self, Apps};
use zestfiles_core::clipboard::{self, Contents, Offer};
use zestfiles_core::common::is_writable;
use zestfiles_core::entry::display_name;
use zestfiles_core::undo::Change;
use zestfiles_core::{Control, Entry, Error, entry, network, ops, places};

#[derive(Clone, Debug)]
pub enum Errand {
    CheckMenu {
        menu: u64,
        folders: Vec<PathBuf>,
        clipboard: bool,
    },
    Paste {
        pane: PaneId,
        folder: PathBuf,
    },
    CheckParents {
        pane: PaneId,
        generation: Generation,
        folders: Vec<PathBuf>,
        control: Control,
    },
    ShowLaunchers(Vec<PathBuf>, Control),
    ReadLauncher(PathBuf),
    RunLauncher(Box<Program>, String),
    OpenAddress(String, Arc<Apps>, String),
    RemoveRecent(Vec<PathBuf>),
    MoveRecent(Vec<(PathBuf, PathBuf)>),
    ClearRecent,
    RenameFolder(PathBuf, String),
    Describe(PathBuf),
}

#[derive(Clone, Debug)]
pub enum Report {
    MenuChecked {
        menu: u64,
        read_only: HashSet<PathBuf>,
        offer: Option<Offer>,
    },
    Pasted {
        pane: PaneId,
        folder: PathBuf,
        contents: Result<Option<Contents>, Failure>,
    },
    ParentsChecked {
        pane: PaneId,
        generation: Generation,
        folders: Vec<PathBuf>,
        read_only: HashSet<PathBuf>,
    },
    Launchers(Vec<(PathBuf, Option<Shown>)>),
    Launcher(PathBuf, Result<Launcher, Failure>),
    Recent {
        result: Result<(), Failure>,
        select: Vec<PathBuf>,
    },
    FolderRenamed(PathBuf, Result<(PathBuf, Change), Failure>),
    Described(Result<Box<Entry>, Failure>),
}

fn receiving(folder: &Path) -> Result<(), Error> {
    if !folder.is_dir() {
        return Err(Error::Invalid(format!(
            "{} does not exist",
            folder.display()
        )));
    }
    if !is_writable(folder) {
        return Err(Error::Invalid(format!("{} is read-only", folder.display())));
    }
    Ok(())
}

fn read_only(folders: &[PathBuf], control: &Control) -> HashSet<PathBuf> {
    folders
        .iter()
        .take_while(|_| !control.is_cancelled())
        .filter(|folder| !is_writable(folder))
        .cloned()
        .collect()
}

pub(super) fn work(errand: Errand, env: &Env, emit: &Emit) {
    let report = |report| emit(Message::Loaded(Loaded::Errand(report)));
    let launched = |result: Result<(), Error>| {
        emit(Message::Loaded(Loaded::Launched(
            result.map_err(Failure::from),
        )));
    };
    let held = || {
        env.clipboard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    };
    let recent = |result: Result<(), Error>, select| {
        report(Report::Recent {
            result: result.map_err(Failure::from),
            select,
        });
    };
    match errand {
        Errand::CheckMenu {
            menu,
            folders,
            clipboard,
        } => {
            let offer = clipboard
                .then(|| {
                    if env.system {
                        clipboard::offer_now().ok()
                    } else {
                        Some(Offer::from_contents(held().as_ref()))
                    }
                })
                .flatten();
            report(Report::MenuChecked {
                menu,
                read_only: read_only(&folders, &Control::default()),
                offer,
            });
        }
        Errand::Paste { pane, folder } => {
            let contents = receiving(&folder).and_then(|()| {
                if env.system {
                    clipboard::read()
                } else {
                    Ok(held())
                }
            });
            report(Report::Pasted {
                pane,
                folder,
                contents: contents.map_err(Failure::from),
            });
        }
        Errand::CheckParents {
            pane,
            generation,
            folders,
            control,
        } => {
            let read_only = read_only(&folders, &control);
            if !control.is_cancelled() {
                report(Report::ParentsChecked {
                    pane,
                    generation,
                    folders,
                    read_only,
                });
            }
        }
        Errand::ShowLaunchers(paths, control) => {
            let shown: Vec<_> = paths
                .into_iter()
                .take_while(|_| !control.is_cancelled())
                .filter(|path| !network::is_remote(path))
                .map(|path| {
                    let shown = launcher::shown(&path);
                    (path, shown)
                })
                .collect();
            report(Report::Launchers(shown));
        }
        Errand::ReadLauncher(path) => {
            let found = launcher::read(&path).map_err(Failure::from);
            report(Report::Launcher(path, found));
        }
        Errand::RunLauncher(program, terminal) => {
            if env.system {
                launched(program.run(&apps::detect_terminal(&terminal)));
            }
        }
        Errand::OpenAddress(address, installed, terminal) => {
            if env.system {
                launched(launcher::open_address(
                    &installed,
                    &address,
                    &apps::detect_terminal(&terminal),
                ));
            }
        }
        Errand::RemoveRecent(paths) => {
            recent(places::remove_recent(&env.recent_file, &paths), Vec::new());
        }
        Errand::MoveRecent(moves) => {
            let result = places::move_recent(&env.recent_file, &moves);
            recent(result, moves.into_iter().map(|(_, to)| to).collect());
        }
        Errand::ClearRecent => recent(places::clear_recent(&env.recent_file), Vec::new()),
        Errand::RenameFolder(path, name) => {
            let result = ops::rename(&path, &name).map_err(Failure::from);
            report(Report::FolderRenamed(path, result));
        }
        Errand::Describe(path) => {
            let entry = match entry::read(&path) {
                Ok(entry) => Ok(Box::new(entry)),
                Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                    Err(Failure::from(Error::Invalid(format!(
                        "{} does not exist",
                        display_name(&path)
                    ))))
                }
                Err(error) => Err(Failure::from(error)),
            };
            report(Report::Described(entry));
        }
    }
}

impl App {
    pub(super) fn errand_done(&mut self, report: Report) {
        match report {
            Report::MenuChecked {
                menu,
                read_only,
                offer,
            } => self.menu_checked(menu, &read_only, offer),
            Report::Pasted {
                pane,
                folder,
                contents,
            } => match contents {
                Ok(contents) => self.pasted_into(pane, folder, false, contents),
                Err(failure) => self.report(Err(failure)),
            },
            Report::ParentsChecked {
                pane,
                generation,
                folders,
                read_only,
            } => self.parents_checked(pane, generation, &folders, read_only),
            Report::Launchers(shown) => self.launchers_shown(shown),
            Report::Launcher(path, found) => self.launcher_read(path, found),
            Report::Recent { result, select } => self.recent_changed(result, &select),
            Report::FolderRenamed(path, result) => self.folder_renamed(&path, result),
            Report::Described(Ok(entry)) => self.open_properties(vec![*entry]),
            Report::Described(Err(failure)) => self.report(Err(failure)),
        }
    }
}
