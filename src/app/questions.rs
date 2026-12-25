use super::App;
use super::dialog::{Confirm, Dialog};
use super::effect::Answer;
use super::jobs::Job;
use super::message::{JobId, JobMessage};
use std::time::Duration;
use zestfiles_core::ops::{self, Answered, Question, Reply};

pub const READ_AFTER: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq)]
pub struct Asking {
    pub job: JobId,
    pub question: Question,
    pub name: String,
    pub for_all: bool,
}

impl Asking {
    pub fn new(job: JobId, question: Question) -> Self {
        let name = match &question {
            Question::Name { suggested, .. } => suggested.clone(),
            _ => String::new(),
        };
        Self {
            job,
            question,
            name,
            for_all: false,
        }
    }

    pub fn new_name(&self) -> Result<String, String> {
        let Question::Name { suggested, .. } = &self.question else {
            return Err(String::new());
        };
        if self.name.is_empty() {
            return Ok(suggested.clone());
        }
        ops::check_name(&self.name).map_err(|error| error.to_string())?;
        match ops::name_problem(&self.name) {
            Some(reason) => Err(format!("This name is not allowed either, {reason}")),
            None => Ok(self.name.clone()),
        }
    }

    pub(super) fn escape(&self) -> Reply {
        match self.question {
            Question::Partial { .. } => Reply::Keep,
            _ => Reply::Cancel,
        }
    }

    fn enter(&self) -> Option<Reply> {
        match &self.question {
            Question::Name { .. } => self.new_name().ok().map(Reply::Rename),
            Question::TooLarge { .. } => Some(Reply::Skip),
            Question::Partial { .. } => Some(Reply::Keep),
            Question::Room { .. } | Question::NoTrash { .. } => None,
        }
    }
}

pub(super) fn asks_in_vain(message: &JobMessage, closing: bool) -> bool {
    match message {
        JobMessage::Conflict(_) | JobMessage::Failed { .. } => true,
        JobMessage::Question(question) => {
            closing || !matches!(**question, Question::Partial { .. })
        }
        _ => false,
    }
}

pub(super) fn belongs(dialog: &Dialog, id: JobId) -> bool {
    match dialog {
        Dialog::Conflict { job, .. } | Dialog::Failure { job, .. } => *job == id,
        Dialog::Question(asking) => asking.job == id,
        _ => false,
    }
}

impl Job {
    pub fn reply(&mut self, reply: Reply, for_all: bool) {
        self.answer(Answer::Reply(Answered { reply, for_all }));
    }
}

impl App {
    pub(super) fn ask(&mut self, job: JobId, question: Question) {
        self.dialogs
            .push(Dialog::Question(Box::new(Asking::new(job, question))));
    }

    pub(super) fn reply(&mut self, reply: Reply) {
        let Some(Dialog::Question(asking)) = self.dialogs.last() else {
            return;
        };
        let (job, for_all) = (asking.job, asking.for_all);
        self.dialogs.pop();
        self.reply_to(job, reply, for_all);
    }

    pub(super) fn reply_to(&mut self, job: JobId, reply: Reply, for_all: bool) {
        if let Some(job) = self.jobs.iter_mut().find(|known| known.id == job) {
            job.reply(reply, for_all);
        }
    }

    pub(super) fn is_unread(&self) -> bool {
        let late = matches!(
            self.dialogs.last(),
            Some(
                Dialog::Conflict { .. }
                    | Dialog::Failure { .. }
                    | Dialog::Question(_)
                    | Dialog::Executable(_)
                    | Dialog::Launcher(_)
                    | Dialog::BrokenLink { .. }
                    | Dialog::Confirm(
                        Confirm::Leftovers(_) | Confirm::Overwrite(_) | Confirm::OldTrash { .. }
                    )
            )
        );
        late && self.has_just_changed()
    }

    pub(super) fn has_just_changed(&self) -> bool {
        self.asked_since
            .is_some_and(|since| self.now.duration_since(since) < READ_AFTER)
    }

    pub(super) fn strikes_twice(&mut self) -> bool {
        let twice = self.has_just_changed();
        if !twice {
            self.asked_since = Some(self.now);
        }
        twice
    }

    pub(super) fn reply_by_enter(&mut self) {
        let reply = match self.dialogs.last() {
            Some(Dialog::Question(asking)) => asking.enter(),
            _ => None,
        };
        if let Some(reply) = reply {
            self.reply(reply);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(typed: &str) -> Asking {
        let mut asking = Asking::new(
            1,
            Question::Name {
                path: "/a:b".into(),
                name: "a:b".into(),
                reason: "it contains :".into(),
                suggested: "a_b".into(),
                file_system: Some("exFAT"),
                can_stay: false,
            },
        );
        assert_eq!(asking.name, "a_b");
        asking.name = typed.into();
        asking
    }

    #[test]
    fn typed_names_are_checked_before_they_are_used() {
        assert_eq!(name("").new_name(), Ok("a_b".into()));
        assert_eq!(name("new").new_name(), Ok("new".into()));
        assert_eq!(
            name("a?").new_name().unwrap_err(),
            "This name is not allowed either, it contains ?"
        );
        assert!(name("a/b").new_name().is_err());
        assert_eq!(name("a?").enter(), None);
        assert_eq!(name("new").enter(), Some(Reply::Rename("new".into())));
    }

    #[test]
    fn enter_never_deletes_or_fills_a_drive() {
        for question in [
            Question::NoTrash {
                paths: vec!["/a".into()],
                total: 1,
                again: true,
            },
            Question::Room {
                folder: "/a".into(),
                needed: 2,
                free: 1,
            },
        ] {
            assert_eq!(Asking::new(1, question).enter(), None);
        }
    }
}
