use super::item::Row;
use crate::app::App;
use crate::app::message::SidebarItem;
use crate::ui::kit::Element;
use crate::ui::searchnotes::describe;

pub fn searches(app: &App) -> impl Iterator<Item = Element<'_>> {
    app.sidebar.searches.iter().map(|search| {
        Row::new(
            app,
            search.name.clone(),
            SidebarItem::Search(Box::new(search.clone())),
        )
        .icon(Vec::new(), "edit-find")
        .hint(describe(app, search))
        .view()
    })
}
