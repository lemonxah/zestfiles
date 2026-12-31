use super::page::{Item, Page, Text, named, text};
use crate::app::dialog::DialogMessage;
use crate::app::ids;
use crate::app::menus::{self, GROUPS, column_title};
use crate::app::message::Message;
use crate::ui::kit::{self, Element, nothing};
use iced::Length;
use iced::widget::column;
use iced::widget::text::Wrapping;
use zestfiles_core::config::{
    COLUMN_WIDTH, Column, ColumnWidth, Config, FolderSizes, PREVIEW_WIDTH, ViewMode,
};
use zestfiles_core::format::{DateStyle, Units, is_date_format};
use zestfiles_core::view::SortKey;

pub const MODES: [(ViewMode, &str); 3] = [
    (ViewMode::Icons, "Icons"),
    (ViewMode::Compact, "Compact"),
    (ViewMode::Details, "Details"),
];
const DATE_FORMAT: &str = "%Y-%m-%d %H:%M";
const LIMITS: [u64; 8] = [10, 50, 100, 200, 500, 1000, 5000, 20000];

pub fn view<'a>(page: Page<'a>) -> Element<'a> {
    let view = &page.config().view;
    let interface = &page.config().interface;
    let icons = |text: Text, most: f32, size: u32, set: fn(&mut Config, u32)| {
        page.slide(
            text,
            16.0..=most,
            if most > 128.0 { 4.0 } else { 2.0 },
            size as f32,
            format!("{size} px"),
            move |config, size| set(config, size.round() as u32),
        )
    };
    column![
        page.group(
            "Default view",
            vec![
                page.pick(
                    text("view.mode", "View", ""),
                    MODES
                        .iter()
                        .map(|(mode, title)| named(*mode, title))
                        .collect(),
                    view.mode,
                    |config, mode| config.view.mode = mode,
                ),
                page.pick(
                    text("view.sort.key", "Sort by", ""),
                    menus::sorts(view.sort.key == SortKey::Deleted)
                        .map(|(key, title)| named(*key, title))
                        .collect(),
                    view.sort.key,
                    |config, key| config.view.sort.key = key,
                ),
                page.pick(
                    text("view.group", "Group by", ""),
                    GROUPS
                        .iter()
                        .map(|(key, title)| named(*key, title))
                        .collect(),
                    view.group,
                    |config, key| config.view.group = key,
                ),
                page.toggle(
                    text("view.sort.descending", "Reverse order", ""),
                    view.sort.descending,
                    |config, on| config.view.sort.descending = on,
                ),
                page.toggle(
                    text("view.sort.folders-first", "Folders before files", ""),
                    view.sort.folders_first,
                    |config, on| config.view.sort.folders_first = on,
                ),
                page.toggle(
                    text(
                        "view.sort.natural",
                        "Sort numbers by value",
                        "File 2 comes before file 10"
                    ),
                    view.sort.natural,
                    |config, on| config.view.sort.natural = on,
                ),
                page.toggle(
                    text(
                        "view.sort.case-sensitive",
                        "Capital letters matter when sorting",
                        ""
                    ),
                    view.sort.case_sensitive,
                    |config, on| config.view.sort.case_sensitive = on,
                ),
            ],
        ),
        page.group(
            "Files",
            vec![
                page.toggle(
                    text("view.show-hidden", "Show hidden files", ""),
                    view.show_hidden,
                    |config, on| config.view.show_hidden = on,
                ),
                page.toggle(
                    text("view.show-extensions", "Show file extensions", ""),
                    view.show_extensions,
                    |config, on| config.view.show_extensions = on,
                ),
                page.pick(
                    text(
                        "view.folder-sizes",
                        "Size of folders",
                        "Sizes are added up on local disks only"
                    ),
                    vec![
                        named(FolderSizes::Items, "Number of items"),
                        named(FolderSizes::Size, "Size of the contents"),
                        named(FolderSizes::Off, "Not shown"),
                    ],
                    view.folder_sizes,
                    |config, sizes| config.view.folder_sizes = sizes,
                ),
                page.toggle(
                    text("view.git-status", "Show the Git status", ""),
                    view.git_status,
                    |config, on| config.view.git_status = on,
                ),
                page.pick(
                    text("view.units", "Units of sizes", ""),
                    vec![
                        named(Units::Binary, "KiB, MiB, GiB"),
                        named(Units::Decimal, "kB, MB, GB"),
                        named(Units::Bytes, "Bytes"),
                    ],
                    view.units,
                    |config, units| config.view.units = units,
                ),
                dates(page),
                date_format(page),
            ],
        ),
        page.group(
            "Icon size",
            vec![
                icons(
                    text("view.icon-size", "Icon view", ""),
                    256.0,
                    view.icon_size,
                    |config, size| config.view.icon_size = size,
                ),
                icons(
                    text("view.compact-icon-size", "Compact view", ""),
                    128.0,
                    view.compact_icon_size,
                    |config, size| config.view.compact_icon_size = size,
                ),
                icons(
                    text("view.details-icon-size", "Details view", ""),
                    128.0,
                    view.details_icon_size,
                    |config, size| config.view.details_icon_size = size,
                ),
            ],
        ),
        page.group(
            "Thumbnails",
            vec![
                page.toggle(
                    text("view.thumbnails", "Show thumbnails", ""),
                    view.thumbnails,
                    |config, on| config.view.thumbnails = on,
                ),
                page.toggle(
                    text(
                        "view.remote-thumbnails",
                        "Also read files on network folders",
                        "For thumbnails, item counts, tags and media columns"
                    ),
                    view.remote_thumbnails,
                    |config, on| config.view.remote_thumbnails = on,
                ),
                page.toggle(
                    text(
                        "view.folder-previews",
                        "Pictures on folder icons",
                        "In the icon view, on local disks"
                    ),
                    view.folder_previews,
                    |config, on| config.view.folder_previews = on,
                ),
                page.toggle(
                    text(
                        "view.format-markdown",
                        "Format Markdown files in the preview",
                        "Otherwise the preview shows their source"
                    ),
                    view.format_markdown,
                    |config, on| config.view.format_markdown = on,
                ),
                limit(page),
            ],
        ),
        page.group(
            "Window",
            vec![
                page.toggle(
                    text(
                        "interface.always-show-tabs",
                        "Show the tab bar for one tab",
                        ""
                    ),
                    interface.always_show_tabs,
                    |config, on| config.interface.always_show_tabs = on,
                ),
                page.toggle(
                    text("interface.status-bar", "Show the status bar", ""),
                    interface.status_bar,
                    |config, on| config.interface.status_bar = on,
                ),
                page.toggle(
                    text("interface.preview", "Show the preview", ""),
                    interface.preview,
                    |config, on| config.interface.preview = on,
                ),
                page.slide(
                    text("interface.preview-width", "Preview width", ""),
                    PREVIEW_WIDTH,
                    10.0,
                    interface.preview_width,
                    format!("{:.0} px", interface.preview_width),
                    |config, width| config.interface.preview_width = width,
                ),
            ],
        ),
        page.group("Columns of the details view", vec![columns(page, false)]),
        page.group("Columns in the trash", vec![columns(page, true)]),
    ]
    .into()
}

fn dates(page: Page<'_>) -> Element<'_> {
    let current = &page.config().view.date_style;
    let custom = match current {
        DateStyle::Custom(_) => current.clone(),
        _ => DateStyle::Custom(DATE_FORMAT.into()),
    };
    page.pick(
        text("view.date-style", "Dates", ""),
        vec![
            named(DateStyle::Relative, "Yesterday 14:05"),
            named(DateStyle::Iso, "2026-06-18 14:05"),
            named(DateStyle::Long, "18 June 2026 14:05"),
            named(custom, "Own format"),
        ],
        current.clone(),
        |config, style| config.view.date_style = style,
    )
}

fn date_format(page: Page<'_>) -> Element<'_> {
    let style = page.style();
    let DateStyle::Custom(saved) = &page.config().view.date_style else {
        return nothing();
    };
    let draft = page
        .state
        .date_format
        .as_ref()
        .filter(|draft| !is_date_format(draft));
    page.setting(
        text(
            "view.date-style:format",
            "Date format",
            "%Y year, %m month, %d day, %H hour, %M minute",
        ),
        false,
        column![
            kit::input(
                style,
                ids::setting("view.date-style:input"),
                DATE_FORMAT,
                draft.unwrap_or(saved),
                |text| Message::Dialog(DialogMessage::DateFormat(text)),
            ),
            if draft.is_some() {
                kit::small(style, "This is not a date format")
                    .color(style.danger)
                    .wrapping(Wrapping::Word)
                    .into()
            } else {
                nothing()
            },
        ]
        .spacing(4)
        .into(),
    )
}

fn limit(page: Page<'_>) -> Element<'_> {
    let current = page.config().view.thumbnail_limit_mb;
    let mut limits = LIMITS.to_vec();
    if !limits.contains(&current) {
        limits.push(current);
        limits.sort_unstable();
    }
    page.pick(
        text(
            "view.thumbnail-limit-mb",
            "Largest file with a thumbnail",
            "",
        ),
        limits
            .into_iter()
            .map(|limit| named(limit, format!("{limit} MiB")))
            .collect(),
        current,
        |config, limit| config.view.thumbnail_limit_mb = limit,
    )
}

fn chosen_columns(config: &mut Config, trash: bool) -> &mut Vec<ColumnWidth> {
    if trash {
        &mut config.view.trash_columns
    } else {
        &mut config.view.columns
    }
}

fn columns(page: Page<'_>, trash: bool) -> Element<'_> {
    let view = &page.config().view;
    let (name, known) = if trash {
        ("view.trash-columns", &view.trash_columns)
    } else {
        ("view.columns", &view.columns)
    };
    let items = menus::columns(trash)
        .map(|(column, _)| {
            let column = *column;
            let title = column_title(column, trash);
            let extra = match known.iter().find(|known| known.column == column) {
                Some(entry) => {
                    let width = entry.width.round();
                    let to = |by: f32| {
                        let next = (width + by).clamp(*COLUMN_WIDTH.start(), *COLUMN_WIDTH.end());
                        (next != width).then(|| {
                            page.change(|config| {
                                for entry in chosen_columns(config, trash) {
                                    if entry.column == column {
                                        entry.width = next;
                                    }
                                }
                            })
                        })
                    };
                    page.stepper(
                        &format!("{name}:{title}"),
                        format!("{width:.0} px"),
                        to(-10.0),
                        to(10.0),
                    )
                }
                None => nothing(),
            };
            Item {
                value: column,
                key: title.to_string(),
                title: title.to_string(),
                symbol: "",
                fixed: column == Column::Name,
                extra,
            }
        })
        .collect();
    let set = move |config: &mut Config, order: Vec<Column>| {
        let columns = chosen_columns(config, trash);
        let old = std::mem::take(columns);
        *columns = order
            .into_iter()
            .map(|column| {
                old.iter()
                    .find(|known| known.column == column)
                    .cloned()
                    .unwrap_or_else(|| ColumnWidth::from(column))
            })
            .collect();
    };
    column![page.ordered(
        name,
        items,
        known.iter().map(|entry| entry.column).collect(),
        set,
    )]
    .width(Length::Fill)
    .into()
}
