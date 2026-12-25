use super::item::{Row, blank, icon_size, line_height, marks, tool_style};
use super::sort::sort;
use super::{PADDING, ids, note};
use crate::app::App;
use crate::app::message::{DropZone, Message, SidebarItem, SidebarMessage};
use crate::app::pane::Status;
use crate::ui::kit::{self, Element};
use iced::Length;
use iced::widget::{button, column, container, row};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use zestfiles_core::config::Section;
use zestfiles_core::entry::display_name;
use zestfiles_core::icons::for_folder_in;
use zestfiles_core::nav::Location;
use zestfiles_core::view::natural_cmp;

const EXPANDER: f32 = 16.0;
const LEAD: f32 = EXPANDER + 4.0;
const STEP: f32 = 12.0;
const NAME: f32 = 56.0;

pub fn folder_icon(app: &App, path: &Path) -> (Vec<String>, &'static str) {
    let place = app.sidebar.places.iter().find(|place| place.path == path);
    let mut names = for_folder_in(path, &app.env.home, &[]);
    if let Some(place) = place {
        names.insert(0, place.icon.clone());
    }
    let symbol = match names[0].as_str() {
        "user-home" => "go-home",
        "user-desktop" => "desktop",
        "folder-documents" => "documents",
        "folder-download" => "downloads",
        "folder-music" => "music",
        "folder-pictures" => "pictures",
        "folder-videos" => "videos",
        "folder-publicshare" => "public",
        "folder-templates" => "templates",
        "folder-root" => "drive",
        "folder-remote" => "folder-remote",
        _ => "folder",
    };
    if let Some(own) = app.folder_icons.chosen.get(path) {
        names.insert(0, own.clone());
    }
    (names, symbol)
}

pub fn places<'a>(app: &'a App, follow: Option<&Path>) -> Vec<Element<'a>> {
    let interface = &app.config.interface;
    let all = interface.sections.contains(&Section::Places);
    let home = &app.env.home;
    let root = Path::new("/");
    let mut rows = Vec::new();
    let lead = || {
        if interface.tree {
            blank(LEAD)
        } else {
            kit::nothing()
        }
    };
    let folder = |rows: &mut Vec<Element<'a>>, name: &str, path: &Path| {
        let location = Location::Path(path.to_path_buf());
        if !app.shows_place(&location) {
            return;
        }
        if interface.tree && (path == home || path == root) {
            Tree::new(app, path).add(rows, follow, path, name, 0);
            return;
        }
        let (icons, symbol) = folder_icon(app, path);
        rows.push(
            Row::place(app, name, location)
                .icon(icons, symbol)
                .folder(path)
                .lead(lead())
                .view(),
        );
    };

    folder(&mut rows, "Home", home);
    if all {
        for place in &app.sidebar.places {
            if place.path != *home && (!interface.tree || !place.path.starts_with(home)) {
                folder(&mut rows, &place.label, &place.path);
            }
        }
        if app.shows_place(&Location::Recent) {
            rows.push(
                Row::place(app, "Recent", Location::Recent)
                    .icon(
                        vec!["document-open-recent".into(), "folder-recent".into()],
                        "clock",
                    )
                    .lead(lead())
                    .view(),
            );
        }
        if app.shows_place(&Location::Trash) {
            let (icons, symbol) = if app.sidebar.trash_empty {
                (vec!["user-trash".into()], "user-trash-empty")
            } else {
                (
                    vec!["user-trash-full".into(), "user-trash".into()],
                    "user-trash",
                )
            };
            rows.push(
                Row::place(app, "Trash", Location::Trash)
                    .icon(icons, symbol)
                    .zone(DropZone::Trash)
                    .lead(lead())
                    .view(),
            );
        }
    }
    if home != root {
        folder(&mut rows, "File system", root);
    }
    rows
}

pub fn bookmarks(app: &App) -> Vec<Element<'_>> {
    if app.sidebar.bookmarks.is_empty() {
        return vec![note(app, "Drop folders here to add them")];
    }
    let rows: Vec<Element<'_>> = app
        .sidebar
        .bookmarks
        .iter()
        .enumerate()
        .map(|(index, bookmark)| {
            let row = Row::new(
                app,
                bookmark.title(),
                SidebarItem::Bookmark(bookmark.clone()),
            );
            let row = match bookmark.path() {
                Some(path) => {
                    let (icons, symbol) = folder_icon(app, &path);
                    row.icon(icons, symbol)
                        .folder(&path)
                        .faded(app.sidebar.missing.contains(&path))
                }
                None => row
                    .icon(
                        vec!["folder-remote".into(), "folder-network".into()],
                        "folder-remote",
                    )
                    .hint(bookmark.uri.clone()),
            };
            container(row.view())
                .id(crate::app::ids::zone(&DropZone::BookmarkRow(index)))
                .into()
        })
        .collect();
    let bookmarks = app.sidebar.bookmarks.iter();
    let uris = bookmarks.map(|bookmark| bookmark.uri.clone()).collect();
    let gap = app
        .drag
        .as_ref()
        .and_then(|drag| match drag.over.as_ref()?.zone {
            DropZone::BookmarkGap(gap) => drag.action.map(|_| gap),
            _ => None,
        });
    let rows = column(rows).width(Length::Fill);
    vec![sort(app.style, rows, uris, gap)]
}

pub fn followed(app: &App) -> Option<PathBuf> {
    if !app.config.interface.tree {
        return None;
    }
    let root = app.tree_root_of(app.pane().folder()?)?;
    let tree = Tree::new(app, &root);
    let mut shown = root.clone();
    while let Some(next) = tree.next(&shown)
        && tree
            .children(&shown)
            .is_some_and(|children| children.iter().any(|(path, _)| *path == next))
    {
        shown = next;
    }
    Some(shown)
}

type Child<'a> = (Cow<'a, Path>, Cow<'a, str>);

struct Tree<'a> {
    app: &'a App,
    roots: Vec<PathBuf>,
    current: Option<&'a Path>,
}

impl<'a> Tree<'a> {
    fn new(app: &'a App, root: &Path) -> Self {
        let current = app
            .pane()
            .folder()
            .filter(|folder| app.tree_root_of(folder).as_deref() == Some(root));
        Self {
            app,
            roots: app.tree_roots(),
            current,
        }
    }

    fn next(&self, folder: &Path) -> Option<PathBuf> {
        let rest = self.current?.strip_prefix(folder).ok()?;
        Some(folder.join(rest.components().next()?))
    }

    fn children(&self, folder: &Path) -> Option<Vec<Child<'a>>> {
        let sidebar = &self.app.sidebar;
        if !sidebar.tree_open.contains(folder) {
            return None;
        }
        let mut children: Vec<Child<'a>> = sidebar
            .tree
            .get(folder)?
            .iter()
            .map(|(path, name)| (path.into(), name.into()))
            .collect();
        let next = self
            .next(folder)
            .filter(|_| !matches!(self.app.pane().status, Status::Failed(_)))
            .filter(|next| children.iter().all(|(path, _)| path != next));
        if let Some(next) = next {
            let name = display_name(&next);
            let at =
                children.partition_point(|(_, known)| natural_cmp(known, &name, false).is_lt());
            children.insert(at, (next.into(), name.into()));
        }
        Some(children)
    }

    fn add(
        &self,
        rows: &mut Vec<Element<'a>>,
        follow: Option<&Path>,
        path: &Path,
        name: &str,
        depth: usize,
    ) {
        let app = self.app;
        let top = depth == 0;
        let elsewhere = !top && self.roots.iter().any(|root| root == path);
        let open = !elsewhere && app.sidebar.tree_open.contains(path);
        let children = if elsewhere {
            Some(Vec::new())
        } else {
            self.children(path)
        };
        let leaf = children.as_ref().is_some_and(Vec::is_empty);
        let expander = if leaf {
            blank(EXPANDER)
        } else {
            expander(app, path, open)
        };
        let (icons, symbol) = folder_icon(app, path);
        let item = if top {
            SidebarItem::Place(Location::Path(path.to_path_buf()))
        } else {
            SidebarItem::Folder(path.to_path_buf())
        };
        let followed = self.current.is_some() && follow == Some(path);
        let current = (followed && app.is_current_place(&item)) || marks(app, &item);
        let mut entry = Row::marked(app, name, item, current)
            .icon(icons, symbol)
            .folder(path)
            .followed(followed)
            .lead(row![blank(indent(app, depth)), expander, blank(LEAD - EXPANDER)].into());
        if !leaf {
            entry = entry.branch(path, open);
        }
        rows.push(entry.view());
        for (path, name) in children.into_iter().flatten() {
            self.add(rows, follow, &path, &name, depth + 1);
        }
    }
}

fn indent(app: &App, depth: usize) -> f32 {
    let taken = PADDING * 5.0 + LEAD + icon_size(app) + NAME;
    let room = (app.panels().sidebar - taken).max(0.0);
    (depth as f32 * STEP).min(room)
}

fn expander<'a>(app: &App, folder: &Path, open: bool) -> Element<'a> {
    let style = app.style;
    let symbol = if open {
        "chevron-down"
    } else {
        "chevron-right"
    };
    let message = Message::Sidebar(SidebarMessage::TreeToggle(folder.to_path_buf()));
    let content = container(kit::symbol(symbol, EXPANDER, style.muted))
        .center_x(EXPANDER)
        .center_y(line_height(app));
    container(
        button(content)
            .padding(0)
            .on_press(message)
            .style(move |_, status| tool_style(style, status)),
    )
    .id(ids::expander(folder))
    .into()
}
