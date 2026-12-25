use super::App;
use super::dialog::{BulkRename, Dialog, DialogMessage};
use super::effect::{Effect, Emit, Env};
use super::files::refresh_rename;
use super::message::Message;
use std::path::PathBuf;
use zestfiles_core::Control;
use zestfiles_core::rename::media::{self, Found, Wanted};
use zestfiles_core::rename::{Note, wanted};

impl BulkRename {
    fn wants(&self) -> Wanted {
        wanted(&self.form.rule())
    }

    pub fn unread(&self) -> usize {
        let wanted = self.wants();
        if wanted.nothing() {
            return 0;
        }
        self.entries
            .iter()
            .filter(|entry| !self.found.has(&entry.path, wanted))
            .count()
    }

    pub fn other_dates(&self) -> usize {
        self.previews
            .iter()
            .filter(|preview| matches!(preview.note, Some(Note::Digitised | Note::Changed(_))))
            .count()
    }
}

pub(super) fn request(rename: &mut BulkRename, control: &Control) -> Option<Effect> {
    let missing = rename.wants().without(rename.asked);
    if missing.nothing() {
        return None;
    }
    rename.asked = rename.asked.with(missing);
    Some(Effect::ReadMedia {
        paths: rename
            .entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect(),
        wanted: missing,
        control: control.clone(),
    })
}

pub(super) fn work(paths: &[PathBuf], wanted: Wanted, control: &Control, env: &Env, emit: &Emit) {
    paths.iter().for_each(|path| env.outside.visit(path));
    media::read(paths, wanted, control, &|found| {
        emit(Message::Dialog(DialogMessage::Media(Box::new(found))));
    });
}

impl App {
    pub(super) fn media_read(&mut self, found: Found) {
        let rename = self.dialogs.iter_mut().find_map(|dialog| match dialog {
            Dialog::BulkRename(rename) => Some(rename),
            _ => None,
        });
        if let Some(rename) = rename {
            rename.found.add(found);
            if !rename.wants().nothing() && rename.unread() == 0 {
                refresh_rename(rename);
            }
        }
    }
}
