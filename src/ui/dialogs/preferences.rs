use crate::app::App;
use crate::app::dialog::Preferences;
use crate::ui::kit::{Element, nothing};

pub fn view<'a>(_app: &'a App, _state: &'a Preferences) -> Element<'a> {
    nothing()
}
