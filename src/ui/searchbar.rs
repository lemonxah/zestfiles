use crate::app::App;
use crate::app::pane::Pane;
use crate::ui::kit::{Element, nothing};

pub fn view<'a>(_app: &'a App, _pane: &'a Pane) -> Element<'a> {
    nothing()
}
