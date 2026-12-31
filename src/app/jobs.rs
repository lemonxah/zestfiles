use crate::app::App;
use crate::app::archives::Purpose;
use crate::app::effect::{Answer, Answers, Effect, JobSpec};
use crate::app::message::{JobId, PaneId};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zestfiles_core::config::KeepAwake;
use zestfiles_core::nav::Location;
use zestfiles_core::{Control, Progress};

pub struct Job {
    pub id: JobId,
    pub title: String,
    pub spec: JobSpec,
    pub control: Control,
    pub progress: Progress,
    pub started: Instant,
    pub paused: bool,
    pub waiting: bool,
    pub queued: bool,
    pub clears_clipboard: bool,
    pub choices: HashMap<PaneId, u64>,
    samples: VecDeque<(Instant, u64)>,
    answer: Sender<Answer>,
}

const QUIET: Duration = Duration::from_secs(2);
const SOON: Duration = Duration::from_secs(2);

impl Job {
    pub fn new(id: JobId, title: String, spec: JobSpec, now: Instant) -> (Self, Answers) {
        let (answer, answers) = channel();
        (
            Self {
                id,
                title,
                spec,
                control: Control::default(),
                progress: Progress::default(),
                started: now,
                paused: false,
                waiting: false,
                queued: false,
                clears_clipboard: false,
                choices: HashMap::new(),
                samples: VecDeque::new(),
                answer,
            },
            Answers(Arc::new(Mutex::new(answers))),
        )
    }

    pub fn answer(&mut self, answer: Answer) {
        self.waiting = false;
        let _ = self.answer.send(answer);
    }

    pub fn start_now(&mut self) {
        if self.queued {
            let _ = self.answer.send(Answer::StartNow);
        }
    }

    pub fn update(&mut self, progress: Progress, now: Instant) {
        self.samples.push_back((now, progress.done_bytes));
        while self.samples.len() > 2
            && self
                .samples
                .front()
                .is_some_and(|(at, _)| now.duration_since(*at) > Duration::from_secs(5))
        {
            self.samples.pop_front();
        }
        self.progress = progress;
    }

    pub fn reset_speed(&mut self) {
        self.samples.clear();
    }

    pub fn speed(&self, now: Instant) -> Option<u64> {
        let (first, start) = self.samples.front()?;
        let (last, end) = self.samples.back()?;
        let last = if now.saturating_duration_since(*last) > QUIET {
            now
        } else {
            *last
        };
        let elapsed = last.duration_since(*first).as_secs_f64();
        (elapsed > 0.4 && end > start).then(|| ((end - start) as f64 / elapsed) as u64)
    }

    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        let left = self
            .progress
            .total_bytes
            .checked_sub(self.progress.done_bytes)?;
        let speed = self.speed(now).filter(|speed| *speed > 0)?;
        Some(Duration::from_secs(left / speed))
    }

    pub fn visible(&self, now: Instant) -> bool {
        self.waiting || self.queued || now.duration_since(self.started) > Duration::from_millis(400)
    }

    pub(super) fn moves(&self, now: Instant) -> bool {
        !(self.waiting || self.queued || self.paused) || !self.visible(now)
    }
}

impl App {
    pub fn tasks(&self) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(|job| !job.spec.ends_with_window())
    }

    pub(super) fn keep_awake(&mut self) {
        let works = |job: &Job| {
            !job.waiting
                && !job.queued
                && !job.paused
                && self.now.saturating_duration_since(job.started) > SOON
        };
        let wanted = if self.jobs.iter().any(works) {
            self.config.behaviour.keep_awake
        } else {
            KeepAwake::No
        };
        if self.awake != wanted {
            self.awake = wanted;
            self.effects.push(Effect::KeepAwake(wanted));
        }
    }
}

impl JobSpec {
    pub fn ends_with_window(&self) -> bool {
        matches!(self, Self::Unpack { purpose, .. } if !matches!(purpose, Purpose::Folder(_)))
    }

    pub fn title(&self, home: &Path) -> String {
        let count = |paths: &[PathBuf]| match paths {
            [one] => format!("“{}”", zestfiles_core::entry::display_name(one)),
            many => zestfiles_core::format::count(many.len(), "item", "items"),
        };
        let name = |path: &Path| zestfiles_core::entry::display_name(path);
        if let (Self::GoOn { action, .. }, Some((sources, folder))) = (self, self.copied()) {
            return Self::Transfer {
                action: *action,
                sources: sources.into_iter().map(Path::to_path_buf).collect(),
                folder: folder.to_path_buf(),
            }
            .title(home);
        }
        match self {
            Self::GoOn { folder, .. } => name(folder),
            Self::FillIn { items, folder, .. } => {
                let sources: Vec<PathBuf> = items.iter().map(|item| item.source.clone()).collect();
                let folder = Location::Path(folder.clone()).title(home);
                format!("Copy {} to {folder}", count(&sources))
            }
            Self::Leftovers(paths) => format!(
                "Remove {} of stopped tasks",
                zestfiles_core::format::count(paths.len(), "leftover", "leftovers")
            ),
            Self::Transfer {
                action,
                sources,
                folder,
            } => {
                use crate::app::message::DropAction;
                let verb = match action {
                    DropAction::Copy => "Copy",
                    DropAction::Move => "Move",
                    DropAction::Link => "Link",
                };
                let folder = Location::Path(folder.clone()).title(home);
                format!("{verb} {} to {folder}", count(sources))
            }
            Self::Duplicate(paths) => format!("Duplicate {}", count(paths)),
            Self::Trash(paths) => format!("Trash {}", count(paths)),
            Self::Delete(paths) => format!("Delete {}", count(paths)),
            Self::EmptyTrash => "Empty trash".into(),
            Self::Restore(items) => format!(
                "Restore {}",
                zestfiles_core::format::count(items.len(), "item", "items")
            ),
            Self::Erase(items) => format!(
                "Delete {}",
                zestfiles_core::format::count(items.len(), "item", "items")
            ),
            Self::Extract {
                archive,
                trash: true,
                ..
            } => format!("Extract and trash “{}”", name(archive)),
            Self::Extract { archive, .. } => format!("Extract “{}”", name(archive)),
            Self::Unpack {
                choice, purpose, ..
            } => match purpose {
                Purpose::Folder(folder) => {
                    let folder = Location::Path(folder.clone()).title(home);
                    format!("Extract {} to {folder}", count(&choice.paths()))
                }
                _ => format!("Extract {}", count(&choice.paths())),
            },
            Self::Compress { target, .. } => format!("Create “{}”", name(target)),
            Self::Gather { name, .. } => format!("Move to new folder “{name}”"),
            Self::Mode(changes) => format!(
                "Change permissions of {}",
                zestfiles_core::format::count(
                    changes.iter().map(|change| change.paths.len()).sum(),
                    "item",
                    "items"
                )
            ),
            Self::Retag { change, .. } => crate::app::tags::title(change),
            Self::Group(group, modes) => super::ownership::title(group, modes),
            Self::Download { address, .. } => {
                format!("Save “{}”", zestfiles_core::web::name(address))
            }
            Self::Undo(record) => format!("Undo {}", record.label),
            Self::Redo(record) => format!("Redo {}", record.label),
            Self::Administrator(task) => task.title(home),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(now: Instant) -> Job {
        Job::new(1, "Copy".into(), JobSpec::EmptyTrash, now).0
    }

    fn bytes(done: u64, total: u64) -> Progress {
        Progress {
            done_bytes: done,
            total_bytes: total,
            ..Progress::default()
        }
    }

    #[test]
    fn speed_and_time_left_come_from_recent_samples() {
        let start = Instant::now();
        let end = start + Duration::from_secs(19);
        let mut job = job(start);
        assert_eq!(job.speed(start), None);
        for second in 0..20 {
            let rate = if second < 10 { 1 } else { 100 };
            job.update(
                bytes(job.progress.done_bytes + rate, 2000),
                start + Duration::from_secs(second),
            );
        }
        assert_eq!(job.speed(end), Some(100));
        assert_eq!(job.remaining(end), Some(Duration::from_secs(9)));
        let later = end + Duration::from_secs(100);
        assert!(job.speed(later).unwrap() < 10);
        assert!(job.remaining(later).unwrap() > Duration::from_secs(90));
    }

    #[test]
    fn titles_name_places_as_the_window_does() {
        let title = |folder: &str| {
            JobSpec::Transfer {
                action: crate::app::message::DropAction::Move,
                sources: vec!["/a/one.txt".into()],
                folder: folder.into(),
            }
            .title(Path::new("/home/me"))
        };
        assert_eq!(title("/home/me"), "Move “one.txt” to Home");
        assert_eq!(title("/home/me/Music"), "Move “one.txt” to Music");
        assert_eq!(title("/"), "Move “one.txt” to File system");
    }

    #[test]
    fn a_stalled_job_shows_no_time_left() {
        let start = Instant::now();
        let mut job = job(start);
        job.update(bytes(10, 100), start);
        let end = start + Duration::from_secs(2);
        job.update(bytes(10, 100), end);
        assert_eq!(job.speed(end), None);
        assert_eq!(job.remaining(end), None);
    }

    #[test]
    fn short_jobs_stay_out_of_sight() {
        let start = Instant::now();
        let mut job = job(start);
        assert!(!job.visible(start + Duration::from_millis(100)));
        assert!(job.visible(start + Duration::from_secs(1)));
        job.waiting = true;
        assert!(job.visible(start));
    }
}
