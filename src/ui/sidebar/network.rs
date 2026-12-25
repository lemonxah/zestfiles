use super::item::{Row, action, busy, path_text, secondary, tool};
use super::{PADDING, ROOMY, ids, note};
use crate::app::App;
use crate::app::message::{Message, SidebarItem, SidebarMessage};
use crate::ui::keyed::keyed;
use crate::ui::kit::{self, Element, nothing};
use iced::Padding;
use iced::widget::{container, tooltip::Position};
use std::collections::HashSet;
use zestfiles_core::keymap::Command;
use zestfiles_core::network::{Host, Origin, Protocol, Share, normalise_uri};

pub fn search(app: &App) -> Element<'_> {
    let running = app.sidebar.discovering;
    let content: Element<'_> = if running {
        busy(app)
    } else {
        container(kit::hint(
            app.style,
            tool(app, "view-refresh", SidebarMessage::Discover),
            "Search the network",
            Position::Right,
        ))
        .id(ids::discover())
        .into()
    };
    keyed(app.style, content)
        .ring_inside()
        .enabled(!running)
        .on_press(|| Message::Sidebar(SidebarMessage::Discover))
        .into()
}

pub fn network(app: &App) -> Vec<Element<'_>> {
    let sidebar = &app.sidebar;
    let address = |uri: &str| {
        normalise_uri(uri)
            .unwrap_or_else(|_| uri.to_string())
            .trim_end_matches('/')
            .to_string()
    };
    let servers = app.servers();
    let mut known: HashSet<String> = servers
        .iter()
        .map(|server| address(&server.uri))
        .chain(sidebar.shares.iter().map(|share| address(&share.source)))
        .collect();
    let hosts: Vec<&Host> = sidebar
        .hosts
        .iter()
        .filter(|host| known.insert(address(&host.uri)))
        .collect();

    let mut rows: Vec<Element<'_>> = sidebar
        .shares
        .iter()
        .filter(|share| app.shows_address(&share.source))
        .map(|share| view_share(app, share))
        .collect();
    let others = servers.into_iter().chain(hosts.iter().copied().cloned());
    rows.extend(
        others
            .filter(|host| app.shows_address(&host.uri))
            .map(|host| view_host(app, host)),
    );
    let nothing_found = sidebar.discovered && !sidebar.discovering && hosts.is_empty();
    if nothing_found {
        rows.push(note(
            app,
            if known.is_empty() {
                "No servers found"
            } else {
                "No other servers found"
            },
        ));
    }
    rows.push(
        Row::plain(
            app,
            "Connect to server",
            Message::Command(Command::ConnectServer),
        )
        .icon(Vec::new(), "network-connect")
        .view(),
    );
    rows
}

fn view_share<'a>(app: &'a App, share: &'a Share) -> Element<'a> {
    let disconnect = (share.mounted && share.origin != Origin::Fstab)
        .then(|| SidebarMessage::Disconnect(share.clone()));
    let running = app.sidebar.busy.contains(&share.path);
    let mut row = Row::new(app, &share.label, SidebarItem::Share(share.clone())).icon(
        vec!["folder-remote".into(), "folder-network".into()],
        "folder-remote",
    );
    if share.mounted {
        row = row.folder(&share.path);
    }
    row.hint(format!("{}\n{}", share.source, path_text(&share.path)))
        .end(action(app, &share.path, running, disconnect))
        .view()
}

fn protocol(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Smb => "SMB",
        Protocol::Sftp => "SFTP",
        Protocol::Nfs => "NFS",
        Protocol::Ftp => "FTP",
        Protocol::Ftps => "FTPS",
        Protocol::Dav | Protocol::Davs => "WebDAV",
        Protocol::Afp => "AFP",
        Protocol::Mtp => "MTP",
        Protocol::Other => "",
    }
}

fn view_host<'a>(app: &'a App, host: Host) -> Element<'a> {
    let label = protocol(host.protocol);
    let end = if label.is_empty() || app.panels().sidebar < ROOMY {
        nothing()
    } else {
        container(kit::small(app.style, label).color(secondary(app, false)))
            .padding(Padding::default().left(PADDING))
            .into()
    };
    Row::new(app, &host.name, SidebarItem::Host(host.clone()))
        .icon(vec!["network-server".into()], "network-server")
        .hint(host.uri)
        .end(end)
        .view()
}
