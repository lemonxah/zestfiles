use crate::app::pane::{Pane, Status};
use crate::app::{App, Thumb};
use crate::ui::fresh::fresh;
use crate::ui::kit::{self, Element, SMALL, filled, nothing};
use crate::ui::style::Style;
use crate::ui::tags::{colour, dot};
use crate::ui::{document, shorten, statusbar};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{Id, Row, column, container, image, responsive, row, scrollable};
use iced::{Alignment, Color, ContentFit, Length, Padding, Size};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::time::{Duration, SystemTime};
use zestfiles_core::Entry;
use zestfiles_core::entry::Kind;
use zestfiles_core::format::{self, count};
use zestfiles_core::nav::Location;
use zestfiles_core::preview::markdown::Document;
use zestfiles_core::preview::{Content, Preview, Text};
use zestfiles_core::tags::label;
use zestfiles_core::{mime, vcs};

const PATIENCE: Duration = Duration::from_millis(300);
const MARGIN: f32 = 12.0;
const NAMES: usize = 200;

pub fn picture_id() -> Id {
    Id::new("preview:picture")
}

pub fn information_id() -> Id {
    Id::new("preview:information")
}

pub fn content_id() -> Id {
    Id::new("preview:content")
}

struct Subject<'a> {
    key: u64,
    icons: Vec<String>,
    symbol: &'static str,
    name: String,
    kind: String,
    picture: Option<Element<'a>>,
    rows: Vec<(String, Value)>,
    content: Option<Body<'a>>,
}

enum Value {
    Text(String),
    State(&'static str, Color),
    Tags(Vec<(String, Color)>),
}

pub(super) enum Body<'a> {
    Text(&'a Text),
    Document(&'a Document),
    List { title: String, items: List<'a> },
    Note(&'static str),
}

pub(super) struct List<'a> {
    rows: Vec<(&'a str, String)>,
    more: usize,
}

pub fn view(app: &App) -> Element<'_> {
    responsive(move |size| {
        let pane = app.pane();
        let subject = match pane.selected().as_slice() {
            [] => folder(app, pane),
            [entry] => file(app, pane, entry, size),
            many => several(app, many),
        };
        arrange(app, subject, size)
    })
    .into()
}

pub(super) fn key(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn text_row(label: &str, value: impl Into<String>) -> (String, Value) {
    (label.into(), Value::Text(value.into()))
}

fn folder<'a>(app: &App, pane: &Pane) -> Subject<'a> {
    let units = app.config.view.units;
    let location = pane.location();
    let (icons, symbol, kind) = match location {
        Location::Path(path) => (
            app.folder_names(path),
            "folder",
            path.to_string_lossy().into_owned(),
        ),
        Location::Trash => (
            vec!["user-trash-full".into(), "user-trash".into()],
            "user-trash",
            "Deleted files".into(),
        ),
        Location::Recent => (
            vec!["document-open-recent".into(), "folder-recent".into()],
            "clock",
            "Recently used files".into(),
        ),
        Location::Network => (
            vec!["network-workgroup".into(), "folder-network".into()],
            "network",
            "Servers and shared folders".into(),
        ),
        Location::Search { root, .. } => (
            vec!["folder-saved-search".into()],
            "edit-find",
            place(app, root),
        ),
        Location::Archive { inside, .. } => {
            let place = app.place_of(location).unwrap_or_default();
            if inside.as_os_str().is_empty() {
                (
                    vec!["package-x-generic".into()],
                    "package-x-generic",
                    place.to_string_lossy().into_owned(),
                )
            } else {
                (
                    app.folder_names(&place),
                    "folder",
                    place.to_string_lossy().into_owned(),
                )
            }
        }
        Location::Largest(folder) | Location::Duplicates(folder) => (
            app.folder_names(folder),
            "folder",
            folder.to_string_lossy().into_owned(),
        ),
        Location::Tag(_) => (
            vec!["tag".into(), "folder-tag".into()],
            "tag",
            "Files with this tag".into(),
        ),
    };
    let mut rows = Vec::new();
    match &pane.status {
        Status::Loading if pane.entries.is_empty() => {}
        Status::Failed(problem) => rows.push(text_row("Problem", problem)),
        _ => {
            let entries: Vec<&Entry> = pane.top().collect();
            let folders = entries.iter().filter(|entry| entry.is_dir()).count();
            let files = entries.len() - folders;
            rows.push(text_row("Contents", statusbar::numbers(folders, files)));
            if files > 0 {
                let bytes = entries.iter().map(|entry| entry.size).sum();
                rows.push(text_row("Size of files", format::size(bytes, units)));
            }
            let hidden = statusbar::hidden(app, pane);
            if hidden > 0 {
                rows.push(text_row("Hidden", count(hidden, "item", "items")));
            }
            if pane.folder().is_some() || matches!(location, Location::Archive { .. }) {
                rows.push(text_row(
                    "Access",
                    if pane.administrator {
                        "As administrator"
                    } else if pane.writable {
                        "Read and write"
                    } else {
                        "Read only"
                    },
                ));
            }
            if let Some(usage) = pane.usage.filter(|usage| usage.total > 0) {
                rows.push(text_row(
                    "Free space",
                    format!(
                        "{} of {}",
                        format::size(usage.available, units),
                        format::size(usage.total, units)
                    ),
                ));
            }
            if let Some(repository) = &pane.repository {
                rows.push(text_row("Git branch", repository.branch.as_str()));
                let commits = |number| count(number as usize, "commit", "commits");
                let distance = match (repository.ahead, repository.behind) {
                    (0, 0) => None,
                    (ahead, 0) => Some(format!("{} ahead", commits(ahead))),
                    (0, behind) => Some(format!("{} behind", commits(behind))),
                    (ahead, behind) => Some(format!("{} ahead, {behind} behind", commits(ahead))),
                };
                if let Some(distance) = distance {
                    rows.push(text_row("Upstream", distance));
                }
            }
        }
    }
    Subject {
        key: key(location),
        icons,
        symbol,
        name: location.title(&app.env.home),
        kind,
        picture: None,
        rows,
        content: None,
    }
}

fn several<'a>(app: &App, entries: &[&'a Entry]) -> Subject<'a> {
    let folders = entries.iter().filter(|entry| entry.is_dir()).count();
    let files = entries.len() - folders;
    let mut rows = vec![text_row("Contents", statusbar::numbers(folders, files))];
    if files > 0 {
        let bytes = entries.iter().map(|entry| entry.size).sum();
        rows.push(text_row(
            if folders > 0 { "Size of files" } else { "Size" },
            format::size(bytes, app.config.view.units),
        ));
    }
    Subject {
        key: key("several"),
        icons: Vec::new(),
        symbol: "edit-select-all",
        name: format!("{} selected", count(entries.len(), "item", "items")),
        kind: String::new(),
        picture: None,
        rows,
        content: Some(Body::List {
            title: "Selected".into(),
            items: List {
                rows: entries
                    .iter()
                    .take(NAMES)
                    .map(|entry| (entry.name.as_str(), String::new()))
                    .collect(),
                more: entries.len().saturating_sub(NAMES),
            },
        }),
    }
}

fn file<'a>(app: &'a App, pane: &'a Pane, entry: &'a Entry, size: Size) -> Subject<'a> {
    let units = app.config.view.units;
    let now = SystemTime::now();
    let date = |time: SystemTime| format::date(time, &app.config.view.date_style, now);
    let preview = app
        .preview
        .as_ref()
        .filter(|(path, _)| *path == entry.path)
        .map(|(_, preview)| preview);

    let mut rows = Vec::new();
    if entry.kind == Kind::File {
        rows.push(text_row("Size", format::size(entry.size, units)));
    }
    for (label, value) in preview.iter().flat_map(|preview| &preview.details) {
        rows.push(text_row(label, value.as_str()));
    }
    if let Some(target) = &entry.link_target {
        rows.push(text_row("Links to", target.to_string_lossy()));
    }
    if let Some(item) = pane.trashed.get(&entry.path) {
        if let Some(folder) = item.original.parent() {
            rows.push(text_row("Deleted from", place(app, folder)));
        }
        if let Some(time) = item.deleted {
            rows.push(text_row("Deleted", date(time)));
        }
    } else if let Some(folder) = entry.path.parent()
        && app.place_of(pane.location()).as_deref() != Some(folder)
    {
        rows.push(text_row("Folder", place(app, folder)));
    }
    for (label, time) in [
        ("Modified", entry.modified),
        ("Created", entry.created),
        ("Accessed", entry.accessed),
    ] {
        if let Some(time) = time {
            rows.push(text_row(label, date(time)));
        }
    }
    let archived = matches!(pane.location(), Location::Archive { .. });
    if entry.kind != Kind::BrokenLink && entry.modified.is_some() && !archived {
        rows.push(text_row("Permissions", format::permissions(entry.mode)));
    }
    if let Some(tags) = pane.tags.get(&entry.path).filter(|tags| !tags.is_empty()) {
        let tags = tags
            .iter()
            .map(|tag| (label(tag), colour(app, tag)))
            .collect();
        rows.push(("Tags".into(), Value::Tags(tags)));
    }
    if let Some(status) = pane
        .repository
        .as_ref()
        .and_then(|repository| repository.statuses.get(&entry.path))
    {
        let (state, colour) = git(app.style, *status);
        rows.push(("Git".into(), Value::State(state, colour)));
    }

    let late = app.now.duration_since(app.preview_since) > PATIENCE;
    let content = contents(app, preview, late);
    Subject {
        key: key(&entry.path),
        icons: if entry.is_dir() {
            app.folder_names(&entry.path)
        } else {
            mime::icon_names(&entry.mime)
        },
        symbol: if entry.is_dir() { "folder" } else { "file" },
        name: entry.name.clone(),
        kind: mime::description(&entry.mime),
        picture: picture(app, entry, size),
        rows,
        content,
    }
}

pub(super) fn contents<'a>(
    app: &App,
    preview: Option<&'a Preview>,
    late: bool,
) -> Option<Body<'a>> {
    let units = app.config.view.units;
    match preview.map(|preview| &preview.content) {
        None => late.then_some(Body::Note("Loading")),
        Some(Content::Text(text)) if text.text.is_empty() => Some(Body::Note("Empty file")),
        Some(Content::Text(text)) => {
            let document = text.document.as_ref();
            let formatted = document
                .filter(|document| app.config.view.format_markdown && !document.blocks.is_empty());
            Some(formatted.map_or(Body::Text(text), Body::Document))
        }
        Some(Content::Document(document)) if document.blocks.is_empty() => {
            Some(Body::Note("No text"))
        }
        Some(Content::Document(document)) => Some(Body::Document(document)),
        Some(Content::Folder { total: 0, .. }) => Some(Body::Note("Empty folder")),
        Some(Content::Folder { names, total }) => Some(Body::List {
            title: count(*total, "item", "items"),
            items: List {
                rows: names
                    .iter()
                    .map(|name| (name.as_str(), String::new()))
                    .collect(),
                more: total.saturating_sub(names.len()),
            },
        }),
        Some(Content::Archive { total: 0, .. }) => Some(Body::Note("Empty archive")),
        Some(Content::Archive { items, total }) => Some(Body::List {
            title: count(*total, "item", "items"),
            items: List {
                rows: items
                    .iter()
                    .map(|item| {
                        let size = if item.is_dir {
                            String::new()
                        } else {
                            format::size(item.size, units)
                        };
                        (item.path.as_str(), size)
                    })
                    .collect(),
                more: total.saturating_sub(items.len()),
            },
        }),
        Some(Content::Image { .. } | Content::None) => None,
    }
}

fn picture<'a>(app: &App, entry: &Entry, size: Size) -> Option<Element<'a>> {
    let large = app
        .preview_picture
        .as_ref()
        .filter(|(path, _)| *path == entry.path)
        .map(|(_, handle)| handle);
    let small = match app.thumbs.get(&entry.path) {
        Some(Thumb::Ready(_, handle)) => Some(handle),
        _ => None,
    };
    let handle = large.or(small)?;
    let most = (size.width * 0.75).min(size.height * 0.5);
    let known = match app.preview.as_ref().map(|(_, preview)| &preview.content) {
        Some(Content::Image { width, height }) => Some((*width, *height)),
        _ => picture_size(handle),
    };
    let height = known.map_or(most, |(width, height)| {
        let (width, height) = (width as f32, height as f32);
        let wide = (size.width - 2.0 * MARGIN).min(width);
        (wide * height / width.max(1.0)).min(most)
    });
    Some(
        container(
            image(handle.clone())
                .content_fit(ContentFit::ScaleDown)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .id(picture_id())
        .width(Length::Fill)
        .height(height)
        .into(),
    )
}

fn picture_size(handle: &image::Handle) -> Option<(u32, u32)> {
    let bytes = match handle {
        image::Handle::Bytes(_, bytes) => bytes,
        image::Handle::Rgba { width, height, .. } => return Some((*width, *height)),
        image::Handle::Path(..) => return None,
    };
    let number = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    Some((number(16)?, number(20)?))
}

fn place(app: &App, path: &Path) -> String {
    match path.strip_prefix(&app.env.home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.to_string_lossy()),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

fn git(style: Style, status: vcs::Status) -> (&'static str, Color) {
    match status {
        vcs::Status::Ignored => ("Ignored", style.muted),
        vcs::Status::Untracked => ("Not tracked", style.muted),
        vcs::Status::Added => ("Added", style.success),
        vcs::Status::Modified => ("Modified", style.warning),
        vcs::Status::Deleted => ("Deleted", style.danger),
        vcs::Status::Conflicted => ("In conflict", style.danger),
    }
}

fn arrange<'a>(app: &App, subject: Subject<'a>, size: Size) -> Element<'a> {
    let style = app.style;
    let names: Vec<&str> = subject.icons.iter().map(String::as_str).collect();
    let wide = size.width >= style.size * 13.5;
    let icon = (style.size * if wide { 2.8 } else { 2.0 }).round();
    let header = row![
        kit::themed(app, &names, subject.symbol, icon),
        column![
            shorten::name(style, subject.name)
                .font(kit::strong(style))
                .lines(3),
            if subject.kind.is_empty() {
                nothing()
            } else {
                shorten::name(style, subject.kind)
                    .size(style.size * SMALL)
                    .colour(style.muted)
                    .into()
            },
        ]
        .spacing(2)
        .width(Length::Fill),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    let picture = subject.picture.map_or_else(nothing, |picture| {
        container(picture).padding(Padding::ZERO.top(MARGIN)).into()
    });
    let rows = column(
        subject
            .rows
            .into_iter()
            .map(|(label, value)| detail(style, label, value, wide)),
    )
    .spacing(if wide { 4 } else { 8 });
    let most = match subject.content {
        None => size.height,
        Some(Body::Note(_)) => (size.height - style.size * 2.0).round(),
        Some(_) => (size.height * 0.55).round(),
    };
    let information = container(
        kit::scroll(
            style,
            column![
                header,
                picture,
                container(rows).padding(Padding::ZERO.top(MARGIN)),
            ]
            .padding(MARGIN)
            .width(Length::Fill),
        )
        .id(information_id()),
    )
    .max_height(most);
    let content = subject
        .content
        .map_or_else(nothing, |content| body(style, content, content_id()));
    fresh(
        subject.key,
        column![information, content]
            .width(Length::Fill)
            .height(Length::Fill),
    )
}

fn detail<'a>(style: Style, label: String, value: Value, wide: bool) -> Element<'a> {
    let small = style.size * SMALL;
    let value: Element<'a> = match value {
        Value::Text(text) => shorten::name(style, text)
            .size(small)
            .lines(4)
            .width(Length::Fill)
            .into(),
        Value::State(text, colour) => shorten::line(style, text)
            .size(small)
            .colour(colour)
            .width(Length::Fill)
            .into(),
        Value::Tags(tags) => Row::with_children(tags.into_iter().map(|tag| named_tag(style, tag)))
            .spacing(12)
            .width(Length::Fill)
            .wrap()
            .vertical_spacing(4)
            .into(),
    };
    let label = shorten::line(style, label).size(small).colour(style.muted);
    if wide {
        row![label.width((small * 6.6).round()), value]
            .spacing(8)
            .into()
    } else {
        column![label, value].into()
    }
}

fn named_tag<'a>(style: Style, (tag, colour): (String, Color)) -> Element<'a> {
    row![
        dot(colour, (style.size * 0.6).round()),
        shorten::name(style, tag).size(style.size * SMALL),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .into()
}

pub(super) fn body<'a>(style: Style, content: Body<'a>, id: Id) -> Element<'a> {
    let small = style.size * SMALL;
    let note = |note: String| {
        container(kit::wrapped(style, note).size(small).color(style.muted))
            .padding(Padding::from([4.0, MARGIN]))
            .into()
    };
    let (title, area, more) = match content {
        Body::Note(text) => (nothing(), note(text.into()), nothing()),
        Body::Text(text) => (
            nothing(),
            container(
                scrollable(
                    container(document::code(style, &text.text, &text.pieces, small))
                        .padding([8.0, MARGIN]),
                )
                .id(id)
                .direction(Direction::Both {
                    vertical: bar(),
                    horizontal: bar(),
                })
                .style(move |_, status| kit::scroll_style(style, status))
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .height(Length::Fill)
            .style(move |_| filled(style.background))
            .into(),
            if text.truncated {
                note("Only the beginning is shown".into())
            } else {
                nothing()
            },
        ),
        Body::Document(document) => (
            nothing(),
            container(
                kit::scroll(style, document::document(style, document, small, MARGIN))
                    .id(id)
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .height(Length::Fill)
            .style(move |_| filled(style.background))
            .into(),
            if document.cut {
                note("Only the beginning is shown".into())
            } else {
                nothing()
            },
        ),
        Body::List { title, items } => {
            let more = if items.more > 0 {
                note(count(items.more, "more", "more"))
            } else {
                nothing()
            };
            let rows = column(items.rows.into_iter().map(|(name, size)| {
                row![
                    shorten::name(style, name).size(small).width(Length::Fill),
                    shorten::line(style, size).size(small).colour(style.muted),
                ]
                .spacing(8)
                .into()
            }))
            .spacing(4)
            .push(more)
            .padding(Padding::from([8.0, MARGIN]));
            (
                container(
                    shorten::line(style, title)
                        .size(small)
                        .font(kit::strong(style))
                        .colour(style.muted),
                )
                .padding(Padding::from([4.0, MARGIN]))
                .into(),
                container(
                    kit::scroll(style, rows)
                        .id(id)
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .height(Length::Fill)
                .into(),
                nothing(),
            )
        }
    };
    column![kit::line(style), title, area, more]
        .height(Length::Fill)
        .into()
}

fn bar() -> Scrollbar {
    Scrollbar::new().width(8).scroller_width(6).margin(2)
}
