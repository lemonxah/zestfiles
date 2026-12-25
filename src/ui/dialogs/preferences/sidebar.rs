use super::page::{Item, Page, text};
use crate::app::dialog::DialogMessage;
use crate::app::ids;
use crate::app::menus::section_title;
use crate::app::message::Message;
use crate::ui::dialogs::sheet::{small_button, tool};
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Alignment, Length};
use zestfiles_core::config::{SIDEBAR_WIDTH, Section};
use zestfiles_core::nav::Location;
use zestfiles_core::network::{Server, normalise_uri};

const SECTIONS: [(Section, &str); 5] = [
    (Section::Places, "go-home"),
    (Section::Bookmarks, "bookmark"),
    (Section::Devices, "drive"),
    (Section::Network, "network"),
    (Section::Tags, "tag"),
];

pub fn view<'a>(page: Page<'a>) -> Element<'a> {
    if let Some((index, server)) = &page.state.server {
        return form(page, index.is_some(), server);
    }
    let interface = &page.config().interface;
    let sections = SECTIONS
        .iter()
        .map(|(section, symbol)| Item {
            value: *section,
            key: section_title(*section).to_string(),
            title: section_title(*section).to_string(),
            symbol,
            fixed: false,
            extra: nothing(),
        })
        .collect();
    column![
        page.group(
            "Sidebar",
            vec![
                page.toggle(
                    text("interface.sidebar", "Show the sidebar", ""),
                    interface.sidebar,
                    |config, on| config.interface.sidebar = on,
                ),
                page.toggle(
                    text("interface.tree", "Show the folder tree", ""),
                    interface.tree,
                    |config, on| config.interface.tree = on,
                ),
                page.slide(
                    text("interface.sidebar-width", "Width", ""),
                    SIDEBAR_WIDTH,
                    10.0,
                    interface.sidebar_width,
                    format!("{:.0} px", interface.sidebar_width),
                    |config, width| config.interface.sidebar_width = width,
                ),
                page.slide(
                    text("interface.sidebar-icon-size", "Icon size", ""),
                    16.0..=64.0,
                    2.0,
                    interface.sidebar_icon_size as f32,
                    format!("{} px", interface.sidebar_icon_size),
                    |config, size| config.interface.sidebar_icon_size = size.round() as u32,
                ),
            ],
        ),
        page.group(
            "Sections",
            vec![page.ordered(
                "interface.sections",
                sections,
                interface.sections.clone(),
                |config, list| config.interface.sections = list,
            )],
        ),
        page.group("Places", vec![places(page)]),
        page.group("Tags", vec![super::tags::list(page)]),
        page.group("Servers", vec![servers(page)]),
    ]
    .into()
}

fn places(page: Page<'_>) -> Element<'_> {
    let hidden = &page.config().interface.hidden_places;
    let home = Location::Path(page.app.env.home.clone());
    let mut known: Vec<(String, String)> = page
        .app
        .sidebar
        .places
        .iter()
        .map(|place| {
            (
                Location::Path(place.path.clone()).to_text(),
                place.label.clone(),
            )
        })
        .collect();
    if known.iter().all(|(place, _)| *place != home.to_text()) {
        known.insert(0, (home.to_text(), "Home".into()));
    }
    known.extend([
        (Location::Recent.to_text(), "Recent".into()),
        (Location::Trash.to_text(), "Trash".into()),
        (Location::Network.to_text(), "Network".into()),
    ]);
    for place in hidden {
        if known.iter().all(|(known, _)| known != place) {
            known.push((place.clone(), place.clone()));
        }
    }
    let rows = known.into_iter().map(|(place, title)| {
        let style = page.style();
        let shown = !hidden.contains(&place);
        let id = ids::setting(&format!("interface.hidden-places:{title}"));
        container(
            row![
                kit::switch(style, shown, move |on| page.change(|config| {
                    let hidden = &mut config.interface.hidden_places;
                    hidden.retain(|known| *known != place);
                    if !on {
                        hidden.push(place.clone());
                    }
                })),
                kit::clipped(
                    kit::label(style, page.fit(&title, style.size * 2.8 + 12.0, 1.0))
                        .color(if shown { style.text } else { style.muted })
                ),
            ]
            .spacing(12)
            .padding([5, 0])
            .align_y(Alignment::Center),
        )
        .id(id)
        .into()
    });
    container(column(rows))
        .id(ids::setting("interface.hidden-places"))
        .into()
}

fn servers(page: Page<'_>) -> Element<'_> {
    let style = page.style();
    let app = page.app;
    let taken = style.size * 3.0 + 48.0;
    let rows = page
        .config()
        .servers
        .iter()
        .enumerate()
        .map(|(index, server)| {
            let title = if server.name.is_empty() {
                &server.uri
            } else {
                &server.name
            };
            row![
                kit::symbol("network-server", style.size, style.text),
                column![
                    kit::clipped(kit::label(style, page.fit(title, taken, 1.0))),
                    kit::clipped(kit::small(style, page.fit(&server.uri, taken, kit::SMALL))),
                ]
                .width(Length::Fill),
                row![
                    part(
                        index,
                        "edit",
                        tool(
                            app,
                            "document-edit",
                            "Edit",
                            Some(Message::Dialog(DialogMessage::EditServer(Some(index)))),
                        )
                    ),
                    part(
                        index,
                        "remove",
                        tool(
                            app,
                            "edit-delete",
                            "Remove",
                            Some(page.change(|config| {
                                config.servers.remove(index);
                            })),
                        )
                    ),
                ],
            ]
            .spacing(12)
            .padding([4, 0])
            .align_y(Alignment::Center)
            .into()
        });
    container(
        column![
            kit::small(style, "Addresses in the network section of the sidebar")
                .wrapping(Wrapping::Word),
            column(rows),
            container(small_button(
                app,
                "plus",
                "Add a server",
                Some(Message::Dialog(DialogMessage::EditServer(None))),
            ))
            .id(ids::setting("servers:add")),
        ]
        .spacing(GAP),
    )
    .id(ids::setting("servers"))
    .into()
}

fn edited(server: &Server, change: fn(&mut Server, String)) -> impl Fn(String) -> Message + '_ {
    move |text| {
        let mut server = server.clone();
        change(&mut server, text);
        Message::Dialog(DialogMessage::ServerEdited(Box::new(server)))
    }
}

fn form<'a>(page: Page<'a>, known: bool, server: &'a Server) -> Element<'a> {
    let style = page.style();
    let valid = normalise_uri(&server.uri).is_ok();
    let fields = column![
        column![
            kit::wrapped(style, "Name"),
            kit::input(
                style,
                ids::dialog(),
                "The address is shown without a name",
                &server.name,
                edited(server, |server, text| server.name = text),
            ),
        ]
        .spacing(4),
        column![
            kit::wrapped(style, "Address"),
            kit::input(
                style,
                ids::setting("servers:address"),
                "Such as smb://server/share",
                &server.uri,
                edited(server, |server, text| server.uri = text),
            ),
        ]
        .spacing(4),
        row![
            space().width(Length::Fill),
            kit::text_button(
                style,
                "Cancel",
                Look::Flat,
                Some(Message::Dialog(DialogMessage::ServerClosed)),
            ),
            kit::text_button(
                style,
                if known { "Save server" } else { "Add server" },
                Look::Primary,
                valid.then_some(Message::Dialog(DialogMessage::ServerSaved)),
            ),
        ]
        .spacing(GAP),
    ]
    .spacing(12);
    page.group("Server", vec![fields.into()])
}

fn part<'a>(index: usize, part: &str, content: Element<'a>) -> Element<'a> {
    container(content)
        .id(ids::setting(&format!("servers:{index}:{part}")))
        .into()
}
