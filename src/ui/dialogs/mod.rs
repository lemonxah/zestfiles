mod choose;
mod compress;
mod confirm;
mod conflict;
mod connect;
mod folder_icon;
mod frame;
mod name;
mod open_with;
mod password;
mod pieces;
pub mod preferences;
pub mod properties;
mod rename;
mod sheet;
mod shorten;
mod web_drop;

use crate::app::App;
use crate::app::dialog::Dialog;
use crate::ui::kit::Element;

pub use frame::margin;

pub fn view<'a>(app: &'a App, dialog: &'a Dialog) -> Element<'a> {
    match dialog {
        Dialog::Conflict {
            job,
            conflict,
            name,
            for_all,
        } => conflict::view(app, *job, conflict, name, *for_all),
        Dialog::Failure { job, path, text } => conflict::failure(app, *job, path, text),
        Dialog::ChangeIcon(state) => folder_icon::view(app, state),
        Dialog::WebDrop(state) => web_drop::view(app, state),
        Dialog::Confirm(confirm) => confirm::view(app, confirm),
        Dialog::New(new) => name::new_item(app, new),
        Dialog::BulkRename(state) => rename::view(app, state),
        Dialog::Compress(state) => compress::view(app, state),
        Dialog::Password(state) => password::view(app, state),
        Dialog::Connect(state) => connect::view(app, state),
        Dialog::OpenWith(state) => open_with::view(app, state),
        Dialog::Executable(path) => confirm::executable(app, path),
        Dialog::Choose(state) => choose::view(app, state),
        Dialog::Pattern(pattern) => name::pattern(app, pattern),
        Dialog::BookmarkName { uri, name } => name::bookmark(app, uri, name),
        Dialog::Properties(state) => properties::view(app, state),
        Dialog::Preferences(state) => preferences::view(app, state),
    }
}
