use super::page::{Item, Page, text};
use crate::app::dialog::DialogMessage;
use crate::app::hidden::{hide_device, show_device};
use crate::app::ids;
use crate::app::menus::section_title;
use crate::app::message::Message;
use crate::ui::dialogs::sheet::{small_button, tool};
use crate::ui::dialogs::shorten::shortened;
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Alignment, Length};
use zestfiles_core::config::{Config, SIDEBAR_WIDTH, Section};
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
        page.group("Drives and servers", vec![devices(page)]),
        page.group("Tags", vec![super::tags::list(page)]),
        page.group("Servers", vec![servers(page)]),
    ]
    .into()
}

fn places(page: Page<'_>) -> Element<'_> {
    let hidden = &page.config().interface.hidden_places;
    let places = page.app.known_places().into_iter().map(|place| {
        let shown = !hidden.contains(&place.entry);
        (place.entry, place.name, shown)
    });
    switches(
        page,
        "interface.hidden-places",
        places,
        |config, place, on| {
            let hidden = &mut config.interface.hidden_places;
            hidden.retain(|known| known != place);
            if !on {
                hidden.push(place.to_string());
            }
        },
    )
}

fn devices(page: Page<'_>) -> Element<'_> {
    let devices: Vec<_> = page
        .app
        .known_devices()
        .into_iter()
        .map(|device| {
            let shown = !page.app.hides_device(&device.entry);
            (device.entry, device.name, shown)
        })
        .collect();
    if devices.is_empty() {
        let note = kit::small(page.style(), "No drives or servers");
        return container(note)
            .id(ids::setting("interface.hidden-devices"))
            .into();
    }
    switches(
        page,
        "interface.hidden-devices",
        devices.into_iter(),
        |config, device, on| {
            let interface = &mut config.interface;
            if on {
                show_device(interface, device);
            } else {
                hide_device(interface, device);
            }
        },
    )
}

fn switches<'a>(
    page: Page<'a>,
    name: &str,
    entries: impl Iterator<Item = (String, String, bool)>,
    change: fn(&mut Config, &str, bool),
) -> Element<'a> {
    let rows = entries.map(|(entry, title, shown)| {
        let style = page.style();
        let id = ids::setting(&format!("{name}:{title}"));
        container(
            row![
                kit::switch(style, shown, move |on| page
                    .change(|config| change(config, &entry, on))),
                shortened(
                    style,
                    &title,
                    style.size,
                    if shown { style.text } else { style.muted },
                    Length::Fill
                ),
            ]
            .spacing(12)
            .padding([5, 0])
            .align_y(Alignment::Center),
        )
        .id(id)
        .into()
    });
    container(column(rows)).id(ids::setting(name)).into()
}

fn servers(page: Page<'_>) -> Element<'_> {
    let style = page.style();
    let app = page.app;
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
            let names = row![
                kit::symbol("network-server", style.size, style.text),
                column![
                    shortened(style, title, style.size, style.text, Length::Fill),
                    shortened(
                        style,
                        &server.uri,
                        style.size * kit::SMALL,
                        style.muted,
                        Length::Fill
                    ),
                ]
                .width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            let tools = row![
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
            ];
            container(page.tooled(names.into(), tools.into()))
                .padding([4, 0])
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
