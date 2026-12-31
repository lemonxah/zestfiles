use crate::app::App;
use crate::app::message::{Message, PaneMessage};
use crate::app::pane::{Pane, Status};
use crate::ui::files::fit::{Cut, fit};
use crate::ui::files::names::plain;
use crate::ui::files::watch::Spinner;
use crate::ui::kit::{self, Element, Look, SMALL, fade, nothing};
use crate::ui::shorten;
use iced::alignment::Horizontal;
use iced::widget::{column, container};
use iced::{Alignment, Length, Padding};
use zestfiles_core::entry::display_name;
use zestfiles_core::format::count;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

const WIDEST: f32 = 520.0;
const TALL: f32 = 14.0;
const AROUND: f32 = 16.0;

enum Picture {
    Symbol(&'static str),
    Spinner,
}

struct Notice {
    picture: Picture,
    text: String,
    note: Option<String>,
    problem: bool,
    action: Option<(&'static str, Message)>,
}

impl Notice {
    fn new(symbol: &'static str, text: impl Into<String>) -> Self {
        Self {
            picture: Picture::Symbol(symbol),
            text: text.into(),
            note: None,
            problem: false,
            action: None,
        }
    }

    fn problem(text: &str) -> Self {
        Self {
            problem: true,
            action: Some(("Try again", Message::Command(Command::Reload))),
            ..Self::new("error", plain(text))
        }
    }

    fn busy(text: &str) -> Self {
        Self {
            picture: Picture::Spinner,
            ..Self::new("", text)
        }
    }
}

fn notice(app: &App, pane: &Pane) -> Option<Notice> {
    if let Status::Failed(text) = &pane.status {
        return Some(Notice::problem(text));
    }
    if !pane.is_empty() {
        return None;
    }
    let searching = pane.search.as_ref().is_some_and(|search| search.running);
    if pane.is_waiting() {
        return pane.slow.then(|| {
            Notice::busy(if searching || pane.is_duplicates() {
                "Searching"
            } else {
                "Loading"
            })
        });
    }
    if let Some(filter) = pane.filter.as_deref().filter(|filter| !filter.is_empty())
        && !pane.entries.is_empty()
    {
        return Some(Notice {
            action: Some((
                "Clear filter",
                Message::Pane(pane.id, PaneMessage::FilterClosed),
            )),
            ..Notice::new(
                "view-filter",
                format!("Nothing matches “{}”", plain(filter)),
            )
        });
    }
    if let Some(search) = &pane.search
        && search.is_asking()
        && pane.entries.is_empty()
    {
        return Some(match &search.problem {
            Some(problem) => Notice::problem(problem),
            None => Notice::new("edit-find", "Nothing found"),
        });
    }
    if let Some(text) = app.nothing_fits() {
        return Some(Notice::new("folder-open", text));
    }
    let hidden = pane.entries.iter().filter(|entry| entry.hidden).count();
    let hidden = (hidden > 0 && !app.config.view.show_hidden)
        .then(|| count(hidden, "hidden item", "hidden items"));
    Some(match pane.location() {
        Location::Trash => Notice::new("user-trash", "The trash is empty"),
        Location::Recent => Notice::new("clock", "No recent files"),
        Location::Tag(tag) => Notice::new("tag", format!("No files are tagged “{}”", plain(tag))),
        Location::Largest(_) => Notice::new("chart-pie", "No files take up space here"),
        Location::Duplicates(_) => Notice::new("duplicates", "No duplicate files"),
        Location::Network => Notice::new("network", "Servers are listed in the sidebar"),
        Location::Archive { file, inside } if inside.as_os_str().is_empty() => Notice::new(
            "package-x-generic",
            format!("“{}” is empty", plain(&display_name(file))),
        ),
        Location::Path(_) | Location::Search { .. } | Location::Archive { .. } => Notice {
            note: hidden,
            ..Notice::new("folder-open", "This folder is empty")
        },
    })
}

pub fn view<'a>(app: &App, pane: &Pane) -> Element<'a> {
    let style = app.style;
    let Some(notice) = notice(app, pane) else {
        return nothing();
    };
    let size = (style.size * 3.0).round();
    let colour = if notice.problem {
        style.danger
    } else {
        fade(style.muted, 0.6)
    };
    let picture = if pane.viewport.height < style.size * TALL {
        nothing()
    } else {
        let picture = match notice.picture {
            Picture::Symbol(name) => kit::symbol(name, size, colour),
            Picture::Spinner => Spinner {
                size: (size * 0.7).round(),
                colour: style.accent,
            }
            .into(),
        };
        container(picture)
            .padding(Padding::default().bottom(12))
            .into()
    };
    let colour = if notice.problem {
        style.text
    } else {
        style.muted
    };
    let text: Element<'a> = if shorten::is_sentence(&notice.text) {
        kit::wrapped(style, notice.text)
            .color(colour)
            .align_x(Horizontal::Center)
            .width(Length::Fill)
            .into()
    } else {
        fit(style, notice.text)
            .lines(4)
            .cut(if notice.problem {
                Cut::Start
            } else {
                Cut::Middle
            })
            .align(Horizontal::Center)
            .width(Length::Fill)
            .colour(colour)
            .into()
    };
    let note = notice.note.map_or_else(nothing, |note| {
        container(kit::muted(style, note).size(style.size * SMALL))
            .padding(Padding::default().top(4))
            .into()
    });
    let line = style.size * 1.3;
    let button = if notice.action.is_some() {
        line + 24.0
    } else {
        0.0
    };
    let room = if pane.viewport.height > 0.0 {
        (pane.viewport.height - 2.0 * AROUND - button).max(line)
    } else {
        f32::INFINITY
    };
    let said = column![picture, text, note]
        .align_x(Alignment::Center)
        .padding(Padding::ZERO.left(AROUND).right(AROUND));
    container(
        column![
            container(kit::scroll(style, said)).max_height(room),
            notice.action.map_or_else(nothing, |(label, message)| {
                container(kit::text_button(
                    style,
                    label,
                    Look::Outlined,
                    Some(message),
                ))
                .padding(Padding::default().top(12))
                .into()
            }),
        ]
        .align_x(Alignment::Center)
        .max_width(WIDEST),
    )
    .padding(Padding::ZERO.top(AROUND).bottom(AROUND))
    .center(Length::Fill)
    .into()
}
