use super::effect::{Effect, Emit, Env, JobSpec};
use super::message::{Failure, Message, PaneId};
use super::pane::Pane;
use super::{App, Tab, ToastKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestfiles_core::compare::{self, Comparison, Counts, Mark, Progress, Side};
use zestfiles_core::nav::Location;
use zestfiles_core::ops::Missing;
use zestfiles_core::view::Arrangement;
use zestfiles_core::{Control, Entry, Error};

const SIDES: [Side; 2] = [Side::Left, Side::Right];

#[derive(Clone, Debug)]
pub enum CompareMessage {
    Counted(u64, Progress),
    Compared(u64, Result<Arc<Comparison>, Failure>),
    Only(bool),
    Newer(bool),
    CopyFrom(Side),
    Again,
    Close,
}

#[derive(Clone, Debug)]
pub struct Work {
    pub tab: u64,
    pub number: u64,
    pub folders: [PathBuf; 2],
    pub hidden: bool,
    pub known: Option<Arc<Comparison>>,
    pub control: Control,
}

pub fn run(work: Work, env: &Env, emit: &Emit) {
    for folder in &work.folders {
        env.outside.visit(folder);
    }
    let task = compare::Task {
        folders: work.folders.each_ref().map(PathBuf::as_path),
        hidden: work.hidden,
        drives: &env.drives,
        known: work.known.as_deref(),
    };
    let tell = |message| emit(Message::Compare(work.tab, message));
    let result = compare::compare(&task, &work.control, &|progress| {
        tell(CompareMessage::Counted(work.number, progress));
    });
    match result {
        Err(Error::Cancelled) => {}
        result => tell(CompareMessage::Compared(
            work.number,
            result.map(Arc::new).map_err(Failure::from),
        )),
    }
}

struct Task {
    number: u64,
    control: Control,
}

pub struct Comparing {
    pub folders: [PathBuf; 2],
    pub result: Option<Arc<Comparison>>,
    pub problem: Option<String>,
    pub progress: Progress,
    pub only: bool,
    pub newer: bool,
    task: Option<Task>,
    again: bool,
}

impl Drop for Comparing {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Comparing {
    fn new(folders: [PathBuf; 2]) -> Self {
        Self {
            folders,
            result: None,
            problem: None,
            progress: Progress::default(),
            only: false,
            newer: false,
            task: None,
            again: false,
        }
    }

    fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.control.cancel();
        }
    }

    pub fn is_running(&self) -> bool {
        self.task.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct Compared {
    side: Side,
    folder: PathBuf,
    result: Arc<Comparison>,
    only: bool,
}

impl Compared {
    pub fn mark(&self, path: &Path) -> Option<Mark> {
        let inside = path.strip_prefix(&self.folder).ok()?;
        self.result.mark(inside, self.side)
    }

    pub(super) fn keep(&self, entries: &[Entry], arrangement: Arrangement) -> Arrangement {
        if !self.only {
            return arrangement;
        }
        arrangement.keeping(|index| {
            entries.get(index).is_some_and(|entry| {
                !entry.path.starts_with(&self.folder) || self.mark(&entry.path).is_some()
            })
        })
    }
}

impl Tab {
    pub fn compared_folder(&self) -> Option<PathBuf> {
        let comparing = self.comparison.as_ref()?;
        let mut open = self.panes.iter().zip(&comparing.folders);
        let mut inside = || -> Option<&Path> {
            let (pane, root) = open.next()?;
            pane.folder()?.strip_prefix(root).ok()
        };
        let (one, other) = (inside()?, inside()?);
        Some(
            one.components()
                .zip(other.components())
                .take_while(|(one, other)| one == other)
                .map(|(one, _)| one)
                .collect(),
        )
    }

    pub fn compared_counts(&self) -> Option<Counts> {
        let folder = self.compared_folder()?;
        let result = self.comparison.as_ref()?.result.as_ref()?;
        Some(result.counts(&folder))
    }
}

impl App {
    fn tab_with(&self, pane: PaneId) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.panes.iter().any(|known| known.id == pane))
    }

    fn two_folders(&self) -> Option<[PathBuf; 2]> {
        let pane = self.pane();
        let [one, other] = &pane.selected()[..] else {
            return None;
        };
        let usable = one.is_dir()
            && other.is_dir()
            && *pane.location() != Location::Trash
            && !self.in_archive(&[one.path.clone(), other.path.clone()]);
        usable.then(|| [one.path.clone(), other.path.clone()])
    }

    pub(super) fn can_compare_selected(&self) -> bool {
        self.chooser.is_none() && self.two_folders().is_some()
    }

    pub(super) fn toggle_comparison(&mut self) {
        if self.tab().comparison.is_some() {
            self.close_comparison(self.active);
            return;
        }
        if let Some([one, other]) = self.two_folders() {
            self.show_two(one, other);
        }
        if self.tab().panes.len() < 2 {
            self.toast(
                ToastKind::Info,
                "Split the view or select two folders first",
            );
            return;
        }
        let folder = |pane: &Pane| {
            pane.folder()
                .filter(|_| !pane.searches_elsewhere())
                .map(Path::to_path_buf)
        };
        let panes = &self.tab().panes;
        let (Some(one), Some(other)) = (folder(&panes[0]), folder(&panes[1])) else {
            self.toast(ToastKind::Info, "Both sides have to show a folder");
            return;
        };
        self.tab_mut().comparison = Some(Box::new(Comparing::new([one, other])));
        self.run_comparison(self.active, true);
    }

    fn show_two(&mut self, one: PathBuf, other: PathBuf) {
        let first = self.tab().panes[0].id;
        if let Some(second) = self.tab().panes.get(1).map(|pane| pane.id) {
            self.navigate(second, Location::Path(other));
            self.navigate(first, Location::Path(one));
        } else {
            self.navigate(first, Location::Path(one));
            self.add_pane(Location::Path(other));
        }
    }

    pub(super) fn close_comparison(&mut self, at: usize) {
        let config = self.config.clone();
        let Some(tab) = self.tabs.get_mut(at) else {
            return;
        };
        if tab.comparison.take().is_none() {
            return;
        }
        for pane in &mut tab.panes {
            if pane.compared.take().is_some() {
                pane.arrange(&config);
            }
        }
        self.thumbs_stale = true;
    }

    fn run_comparison(&mut self, at: usize, fresh: bool) {
        let hidden = self.config.view.show_hidden;
        let number = self.surveys + 1;
        let Some(tab) = self.tabs.get_mut(at) else {
            return;
        };
        let id = tab.id;
        let Some(comparing) = &mut tab.comparison else {
            return;
        };
        comparing.stop();
        comparing.again = false;
        comparing.progress = Progress::default();
        let control = Control::new();
        comparing.task = Some(Task {
            number,
            control: control.clone(),
        });
        let work = Work {
            tab: id,
            number,
            folders: comparing.folders.clone(),
            hidden,
            known: comparing.result.clone().filter(|_| !fresh),
            control,
        };
        self.surveys = number;
        self.effects.push(Effect::Compare(Box::new(work)));
    }

    fn share_comparison(&mut self, at: usize) {
        let config = self.config.clone();
        let Some(tab) = self.tabs.get_mut(at) else {
            return;
        };
        let Some(comparing) = &tab.comparison else {
            return;
        };
        for ((pane, side), folder) in tab.panes.iter_mut().zip(SIDES).zip(&comparing.folders) {
            pane.compared = comparing.result.clone().map(|result| {
                Box::new(Compared {
                    side,
                    folder: folder.clone(),
                    result,
                    only: comparing.only,
                })
            });
            pane.arrange(&config);
        }
        self.thumbs_stale = true;
    }

    pub(super) fn follow_comparison(&mut self, id: PaneId) {
        let Some(at) = self.tab_with(id) else {
            return;
        };
        let tab = &self.tabs[at];
        let Some(comparing) = &tab.comparison else {
            return;
        };
        let side = tab.panes.iter().position(|pane| pane.id == id);
        let (Some(side), true) = (side, tab.panes.len() == 2) else {
            return;
        };
        let inside = tab.panes[side]
            .folder()
            .and_then(|folder| folder.strip_prefix(&comparing.folders[side]).ok());
        let Some(inside) = inside else {
            self.close_comparison(at);
            return;
        };
        let other = 1 - side;
        let here = tab.panes[other].folder();
        let place = if inside.as_os_str().is_empty() {
            comparing.folders[other].clone()
        } else {
            comparing.folders[other].join(inside)
        };
        let known = comparing.result.as_ref();
        let there = known.is_some_and(|result| !result.is_missing(inside, SIDES[other]));
        if there && here.is_some_and(|folder| folder != place) {
            let other = tab.panes[other].id;
            self.navigate(other, Location::Path(place));
        }
    }

    pub(super) fn touch_comparisons(&mut self, folders: &[PathBuf]) {
        let copying = self
            .jobs
            .iter()
            .any(|job| matches!(job.spec, JobSpec::FillIn { .. }));
        let touched: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| {
                tab.comparison.as_ref().is_some_and(|comparing| {
                    folders.iter().any(|folder| {
                        comparing
                            .folders
                            .iter()
                            .any(|root| folder.starts_with(root))
                    })
                })
            })
            .map(|(at, _)| at)
            .collect();
        for at in touched {
            let comparing = self.tabs[at].comparison.as_mut();
            let Some(comparing) = comparing else {
                continue;
            };
            if comparing.is_running() || copying {
                comparing.again = true;
            } else {
                self.run_comparison(at, false);
            }
        }
    }

    pub(super) fn renew_comparisons(&mut self, all: bool) {
        for at in 0..self.tabs.len() {
            if (all || at == self.active) && self.tabs[at].comparison.is_some() {
                self.run_comparison(at, !all);
            }
        }
    }

    fn copy_across(&mut self, at: usize, from: Side) {
        let Some(tab) = self.tabs.get(at) else {
            return;
        };
        let (Some(comparing), Some(folder)) = (&tab.comparison, tab.compared_folder()) else {
            return;
        };
        let Some(result) = &comparing.result else {
            return;
        };
        let source = &comparing.folders[from as usize];
        let target = &comparing.folders[from.other() as usize];
        let items: Vec<Missing> = result
            .wanted(&folder, from, comparing.newer)
            .into_iter()
            .map(|path| Missing {
                source: source.join(&path),
                folder: target.join(path.parent().unwrap_or(Path::new(""))),
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let spec = JobSpec::FillIn {
            items,
            folder: target.clone(),
            newer: comparing.newer,
        };
        self.start_job(spec);
    }

    pub(super) fn copy_missing(&mut self, from: Side) {
        if self.tab().comparison.is_some() {
            self.copy_across(self.active, from);
        } else {
            self.toast(ToastKind::Info, "Compare both sides first");
        }
    }

    pub(super) fn compare_message(&mut self, tab: u64, message: CompareMessage) {
        let Some(at) = self.tabs.iter().position(|known| known.id == tab) else {
            return;
        };
        let Some(comparing) = &mut self.tabs[at].comparison else {
            return;
        };
        match message {
            CompareMessage::Counted(number, progress) => {
                let running = comparing.task.as_ref();
                if running.is_some_and(|task| task.number == number) {
                    comparing.progress = progress;
                }
            }
            CompareMessage::Compared(number, result) => {
                let done = comparing.task.take_if(|task| task.number == number);
                if done.is_none() {
                    return;
                }
                match result {
                    Ok(result) => {
                        comparing.result = Some(result);
                        comparing.problem = None;
                    }
                    Err(failure) => {
                        comparing.result = None;
                        comparing.problem = Some(failure.text);
                    }
                }
                let again = std::mem::take(&mut comparing.again);
                self.share_comparison(at);
                if again {
                    self.run_comparison(at, false);
                }
            }
            CompareMessage::Only(only) => {
                comparing.only = only;
                self.share_comparison(at);
            }
            CompareMessage::Newer(newer) => comparing.newer = newer,
            CompareMessage::CopyFrom(side) => self.copy_across(at, side),
            CompareMessage::Again => self.run_comparison(at, true),
            CompareMessage::Close => self.close_comparison(at),
        }
    }
}
