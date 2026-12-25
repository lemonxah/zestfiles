use super::App;
use super::dialog::Dialog;
use super::effect::{Effect, JobSpec};
use std::path::PathBuf;
use std::sync::Arc;
use zestfiles_core::web::SentPicture;
use zestfiles_core::{process, web};

#[derive(Clone, Debug, PartialEq)]
pub struct WebDrop {
    pub address: String,
    pub title: Option<String>,
    pub folder: PathBuf,
    pub curl: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug)]
pub enum WebDropMessage {
    SaveFile,
    SaveLink,
}

impl App {
    pub(super) fn link_dropped(&mut self, folder: PathBuf, url: &str, title: Option<String>) {
        let Some(address) = web::address(url) else {
            return;
        };
        self.menu = None;
        self.dialogs
            .retain(|dialog| !matches!(dialog, Dialog::WebDrop(_)));
        self.dialogs.push(Dialog::WebDrop(WebDrop {
            address,
            title,
            folder,
            curl: process::find_program(&self.env.curl),
        }));
    }

    pub(super) fn picture_dropped(
        &mut self,
        folder: PathBuf,
        address: Option<String>,
        picture: SentPicture,
    ) {
        match address.as_deref().and_then(web::address) {
            Some(address) => {
                self.menu = None;
                self.start_job(JobSpec::Download {
                    address,
                    folder,
                    picture: Some(Arc::new(picture)),
                });
            }
            None => self.write_dropped(folder, picture.file_name(), picture.data),
        }
    }

    pub(super) fn write_dropped(&mut self, parent: PathBuf, name: String, contents: Vec<u8>) {
        self.effects.push(Effect::NewFile {
            pane: self.pane().id,
            parent,
            name,
            template: None,
            contents: Some(contents),
        });
    }

    pub(super) fn web_drop_message(&mut self, message: WebDropMessage) {
        self.save_dropped(matches!(message, WebDropMessage::SaveFile));
    }

    pub(super) fn save_dropped(&mut self, file: bool) {
        if !matches!(self.dialogs.last(), Some(Dialog::WebDrop(_))) {
            return;
        }
        let Some(Dialog::WebDrop(dropped)) = self.dialogs.pop() else {
            return;
        };
        if file {
            self.start_job(JobSpec::Download {
                address: dropped.address,
                folder: dropped.folder,
                picture: None,
            });
        } else {
            let name = web::link_name(&dropped.address, dropped.title.as_deref());
            let contents = web::link_contents(&dropped.address);
            self.write_dropped(dropped.folder, name, contents);
        }
    }
}
