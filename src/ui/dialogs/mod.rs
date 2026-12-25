pub mod preferences;
pub mod properties;
mod sheet;

use crate::app::App;
use crate::app::dialog::Dialog;
use crate::ui::kit::{Element, nothing};

pub fn view<'a>(app: &'a App, dialog: &'a Dialog) -> Element<'a> {
    match dialog {
        Dialog::Properties(state) => properties::view(app, state),
        Dialog::Preferences(state) => preferences::view(app, state),
        _ => nothing(),
    }
}
