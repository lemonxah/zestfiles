mod actions;
mod appearance;
mod behaviour;
mod defaults;
pub mod fixed;
mod page;
mod shortcuts;
mod sidebar;
mod tags;
mod toolbar;
mod view;

use super::sheet::{EDGE, room, sheet, slots};
use crate::app::dialog::{DialogMessage, Preferences, PreferencesPage};
use crate::app::message::Message;
use crate::app::{App, ids};
use crate::ui::area::group;
use crate::ui::focus;
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use iced::widget::{column, container, row, space, tooltip};
use iced::{Alignment, Length};
use page::Page;

const WIDTH: f32 = 58.0;
const HEIGHT: f32 = 44.0;
const LIST: f32 = 11.2;
const WIDE: f32 = 42.0;
const STACKED: f32 = 34.0;

fn icon(page: PreferencesPage) -> &'static str {
    match page {
        PreferencesPage::Appearance => "preferences-appearance",
        PreferencesPage::View => "view-grid",
        PreferencesPage::Behaviour => "preferences-behaviour",
        PreferencesPage::Sidebar => "view-sidebar",
        PreferencesPage::Toolbar => "preferences-toolbar",
        PreferencesPage::Shortcuts => "preferences-keyboard",
        PreferencesPage::Actions => "preferences-actions",
    }
}

pub fn view<'a>(app: &'a App, state: &'a Preferences) -> Element<'a> {
    let style = app.style;
    let size = room(app, WIDTH, HEIGHT);
    let wide = size.width >= style.size * WIDE;
    let list = if wide {
        style.size * LIST + 44.0
    } else {
        style.size + 40.0
    };
    let page = Page {
        app,
        state,
        width: size.width - list - 2.0 * EDGE,
        stacked: size.width - list < style.size * STACKED,
    };
    let (top, rows) = match state.page {
        PreferencesPage::Appearance => (nothing(), appearance::view(page)),
        PreferencesPage::View => (nothing(), view::view(page)),
        PreferencesPage::Behaviour => (nothing(), behaviour::view(page)),
        PreferencesPage::Sidebar => (nothing(), sidebar::view(page)),
        PreferencesPage::Toolbar => (nothing(), toolbar::view(page)),
        PreferencesPage::Shortcuts => (shortcuts::top(page), shortcuts::view(page)),
        PreferencesPage::Actions => (nothing(), actions::view(page)),
    };
    let editing = state.action.is_some() || state.server.is_some();
    let body = row![
        container(pages(app, state, wide)).width(list),
        kit::upright(style),
        column![
            top,
            slots(
                state.page as usize * 2 + usize::from(editing),
                PreferencesPage::ALL.len() * 2,
                kit::scroll(
                    style,
                    container(rows).width(Length::Fill).padding([12.0, EDGE])
                )
                .id(ids::setting(&format!("page:{}", state.page.title())))
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
            ),
        ]
        .width(Length::Fill),
    ]
    .height(Length::Fill);
    let title = if wide {
        "Preferences"
    } else {
        state.page.title()
    };
    sheet(app, title, body.into(), size)
}

fn pages<'a>(app: &'a App, state: &'a Preferences, wide: bool) -> Element<'a> {
    let style = app.style;
    let entry = |symbol: &'static str, title: &'static str, on: bool, message: DialogMessage| {
        let colour = if on { style.selection_text } else { style.text };
        let content = row![
            kit::symbol(symbol, style.size * 1.1, colour),
            if wide {
                kit::clipped(kit::label(style, title).color(colour)).into()
            } else {
                nothing()
            },
        ]
        .spacing(if wide { GAP + 2.0 } else { 0.0 })
        .align_y(Alignment::Center);
        let button = kit::push(
            style,
            content,
            if on { Look::Selected } else { Look::Flat },
            Some(Message::Dialog(message)),
        )
        .padding([7.0, 8.0])
        .width(Length::Fill)
        .ring_inside();
        let button = if on { button.id(focus::here()) } else { button };
        let entry: Element<'a> = if wide {
            button.into()
        } else {
            kit::hint(style, button, title, tooltip::Position::Right).into()
        };
        container(entry)
            .id(ids::setting(&format!("open:{title}")))
            .width(Length::Fill)
    };
    let mut list = column![].spacing(2);
    for page in PreferencesPage::ALL {
        list = list.push(entry(
            icon(page),
            page.title(),
            state.page == page,
            DialogMessage::PreferencesPage(page),
        ));
    }
    list = list.push(space().height(GAP)).push(entry(
        "folder-open",
        "Configuration folder",
        false,
        DialogMessage::ConfigFolder,
    ));
    let inset = iced::Padding {
        top: GAP,
        right: if wide { GAP } else { 14.0 },
        bottom: GAP,
        left: if wide { GAP } else { 10.0 },
    };
    let list = kit::scroll(style, container(list).padding(inset))
        .id(ids::setting("pages"))
        .width(Length::Fill)
        .height(Length::Fill);
    group(list).into()
}
