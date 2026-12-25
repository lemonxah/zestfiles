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
use zestfiles_core::undo::Change;
use zestfiles_core::{Control, Error, ops, places};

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
    ShowFile(PathBuf),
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
    FileShown(PathBuf, Result<(), Failure>),
}

fn receiving(folder: &Path, env: &Env) -> Result<(), Error> {
    env.outside.visit(folder);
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

fn read_only(folders: &[PathBuf], control: &Control, env: &Env) -> HashSet<PathBuf> {
    folders
        .iter()
        .take_while(|_| !control.is_cancelled())
        .filter(|folder| {
            env.outside.visit(folder);
            !is_writable(folder)
        })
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
                read_only: read_only(&folders, &Control::default(), env),
                offer,
            });
        }
        Errand::Paste { pane, folder } => {
            let contents = receiving(&folder, env).and_then(|()| {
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
            let read_only = read_only(&folders, &control, env);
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
            let shown: Vec<_> = env
                .outside
                .near(paths)
                .into_iter()
                .take_while(|_| !control.is_cancelled())
                .map(|path| {
                    let shown = launcher::shown(&path);
                    (path, shown)
                })
                .collect();
            report(Report::Launchers(shown));
        }
        Errand::ReadLauncher(path) => {
            env.outside.visit(&path);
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
            env.outside.visit(&path);
            let result = ops::rename(&path, &name).map_err(Failure::from);
            report(Report::FolderRenamed(path, result));
        }
        Errand::ShowFile(file) => {
            let folder = file.parent().unwrap_or(Path::new("/"));
            let result = std::fs::create_dir_all(folder).map_err(|source| {
                Failure::from(Error::Io {
                    path: folder.to_path_buf(),
                    source,
                })
            });
            report(Report::FileShown(file, result));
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
            Report::FileShown(file, Ok(())) => self.show_containing(&file),
            Report::FileShown(_, Err(failure)) => self.report(Err(failure)),
        }
    }
}
