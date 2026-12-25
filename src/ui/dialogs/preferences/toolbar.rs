use super::page::{Item, Page, text};
use crate::ui::kit::{Element, nothing};
use iced::widget::column;
use zestfiles_core::config::ToolbarItem;

const ITEMS: [(ToolbarItem, &str, &str); 16] = [
    (ToolbarItem::Back, "Back", "go-previous"),
    (ToolbarItem::Forward, "Forward", "go-next"),
    (ToolbarItem::Up, "Parent folder", "go-up"),
    (ToolbarItem::Home, "Home", "go-home"),
    (ToolbarItem::Reload, "Reload", "view-refresh"),
    (ToolbarItem::Location, "Location", "folder"),
    (ToolbarItem::Search, "Search", "edit-find"),
    (ToolbarItem::NewFolder, "New folder", "folder-new"),
    (ToolbarItem::ViewMode, "View", "view-grid"),
    (ToolbarItem::DiskUsage, "Disk usage", "chart-pie"),
    (
        ToolbarItem::SplitView,
        "Split view",
        "view-split-left-right",
    ),
    (ToolbarItem::Preview, "Preview", "view-preview"),
    (ToolbarItem::Hidden, "Hidden files", "eye"),
    (ToolbarItem::Undo, "Undo", "edit-undo"),
    (ToolbarItem::Terminal, "Terminal", "utilities-terminal"),
    (ToolbarItem::Menu, "Menu", "menu"),
];

pub fn view<'a>(page: Page<'a>) -> Element<'a> {
    let interface = &page.config().interface;
    let items = ITEMS
        .iter()
        .map(|(value, title, symbol)| Item {
            value: *value,
            key: title.to_string(),
            title: title.to_string(),
            symbol,
            fixed: false,
            extra: nothing(),
        })
        .collect();
    column![
        page.group(
            "Buttons",
            vec![page.toggle(
                text("interface.toolbar-labels", "Show text on the buttons", ""),
                interface.toolbar_labels,
                |config, on| config.interface.toolbar_labels = on,
            )],
        ),
        page.group(
            "Items",
            vec![page.ordered(
                "interface.toolbar",
                items,
                interface.toolbar.clone(),
                |config, list| config.interface.toolbar = list,
            )],
        ),
    ]
    .into()
}
