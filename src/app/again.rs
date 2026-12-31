use super::effect::JobSpec;
use super::jobs::Job;
use super::message::{JobDone, Message};
use super::{App, ToastKind};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

const OFFERED: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub struct GoOn {
    pub spec: JobSpec,
    pub cut: bool,
}

impl JobSpec {
    pub fn copied(&self) -> Option<(Vec<&Path>, &Path)> {
        match self.plain() {
            Self::Transfer {
                sources, folder, ..
            } => Some((sources.iter().map(PathBuf::as_path).collect(), folder)),
            Self::GoOn { items, folder, .. } => Some((
                items.iter().map(|item| item.source.as_path()).collect(),
                folder,
            )),
            Self::FillIn { items, folder, .. } => Some((
                items.iter().map(|item| item.source.as_path()).collect(),
                folder,
            )),
            _ => None,
        }
    }
}

pub(super) fn offer(job: &Job, done: &JobDone) -> Option<(String, Message)> {
    if matches!(job.spec, JobSpec::Download { .. }) && done.error.is_some() && !done.cancelled {
        return Some((
            "Retry".into(),
            Message::GoOn(Box::new(GoOn {
                spec: job.spec.clone(),
                cut: false,
            })),
        ));
    }
    let (action, folder) = match &job.spec {
        JobSpec::Transfer { action, folder, .. } | JobSpec::GoOn { action, folder, .. } => {
            (*action, folder)
        }
        _ => return None,
    };
    let given = job.spec.copied().map_or(0, |(sources, _)| sources.len());
    let begun = done.again.len() < given || done.again.iter().any(|item| item.target.is_some());
    if done.again.is_empty() || (done.cancelled && !begun) {
        return None;
    }
    let label = if done.cancelled { "Continue" } else { "Retry" };
    let spec = JobSpec::GoOn {
        action,
        items: done.again.clone(),
        folder: folder.clone(),
    };
    Some((
        label.into(),
        Message::GoOn(Box::new(GoOn {
            spec,
            cut: job.clears_clipboard,
        })),
    ))
}

impl App {
    pub(super) fn go_on(&mut self, wanted: GoOn) {
        let clears = wanted.cut
            && wanted.spec.copied().is_some_and(|(sources, _)| {
                self.clipboard.as_ref().is_some_and(|files| {
                    let cut: HashSet<&Path> = files.paths.iter().map(PathBuf::as_path).collect();
                    files.cut && sources.iter().all(|source| cut.contains(source))
                })
            });
        let id = self.start_job(wanted.spec);
        if let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) {
            job.clears_clipboard = clears;
        }
    }

    pub(super) fn toast_offer(
        &mut self,
        kind: ToastKind,
        text: impl Into<String>,
        action: Option<(String, Message)>,
    ) {
        let stays = action.is_some();
        self.toast_with(kind, text, action);
        if let Some(toast) = self.toasts.last_mut().filter(|_| stays) {
            toast.expires = self.now + OFFERED;
        }
    }
}
