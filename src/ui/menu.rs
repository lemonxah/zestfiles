use crate::app::App;
use crate::app::menu::Menu;
use crate::ui::kit::{Element, nothing};

pub fn view<'a>(_app: &'a App, _menu: &'a Menu) -> Element<'a> {
    nothing()
}
