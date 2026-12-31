use super::{
    Appearance, Behaviour, COLUMN_WIDTH, Column, ColumnWidth, Config, FONT_SIZE, FolderSizes,
    ICON_SIZE, Interface, OPACITY, PREVIEW_WIDTH, RADIUS, SCALE, SIDEBAR_WIDTH, TRASH_DAYS, View,
};
use crate::actions::Action;
use crate::format::{DateStyle, is_date_format};
use crate::network::Server;
use crate::tags::{self, Tag, Tags};
use crate::view::Sort;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::fmt::Display;
use std::ops::{Range, RangeInclusive};
use toml::{Table, Value};

pub fn describe_syntax(text: &str, span: Option<Range<usize>>, message: &str) -> String {
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = span.map_or(0, |span| span.start.min(text.len()));
    let line = 1 + text.as_bytes()[..end]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count();
    format!("line {line}: {message}")
}

struct Notes<'a> {
    path: String,
    warnings: &'a mut Vec<String>,
}

impl Notes<'_> {
    fn say(&mut self, message: impl Display) {
        self.warnings.push(format!("{}: {message}", self.path));
    }

    fn below(&mut self, name: &str) -> Notes<'_> {
        Notes {
            path: if self.path.is_empty() {
                name.to_string()
            } else {
                format!("{}.{name}", self.path)
            },
            warnings: self.warnings,
        }
    }

    fn again(&mut self) -> Notes<'_> {
        Notes {
            path: self.path.clone(),
            warnings: self.warnings,
        }
    }

    fn item(&mut self, index: usize) -> Notes<'_> {
        Notes {
            path: format!("{}[{}]", self.path, index + 1),
            warnings: self.warnings,
        }
    }
}

struct Fields<'a> {
    table: Table,
    known: Vec<&'static str>,
    notes: Notes<'a>,
}

impl<'a> Fields<'a> {
    fn new(table: Table, notes: Notes<'a>) -> Self {
        Self {
            table,
            known: Vec::new(),
            notes,
        }
    }

    fn read<T>(
        &mut self,
        key: &'static str,
        target: &mut T,
        convert: impl FnOnce(Value, &mut Notes) -> Option<T>,
    ) {
        self.known.push(key);
        if let Some(value) = self.table.remove(key)
            && let Some(value) = convert(value, &mut self.notes.below(key))
        {
            *target = value;
        }
    }

    fn group(&mut self, key: &'static str, read: impl FnOnce(&mut Fields)) {
        self.known.push(key);
        match self.table.remove(key) {
            Some(Value::Table(table)) => {
                let mut fields = Fields::new(table, self.notes.below(key));
                read(&mut fields);
                fields.finish();
            }
            Some(_) => self.notes.below(key).say("expected a group of settings"),
            None => {}
        }
    }

    fn finish(mut self) {
        for (key, _) in self.table {
            let plain = key.replace('_', "-");
            let mut notes = self.notes.below(&key);
            if self.known.contains(&plain.as_str()) {
                notes.say(format!("unknown key, use {plain}"));
            } else {
                notes.say("unknown key");
            }
        }
    }
}

fn flag(value: Value, notes: &mut Notes) -> Option<bool> {
    let flag = value.as_bool();
    if flag.is_none() {
        notes.say("expected true or false");
    }
    flag
}

fn text(value: Value, notes: &mut Notes) -> Option<String> {
    match value {
        Value::String(text) => Some(text),
        _ => {
            notes.say("expected text in quotes");
            None
        }
    }
}

fn texts(value: Value, notes: &mut Notes) -> Option<Vec<String>> {
    match value {
        Value::String(text) => Some(vec![text]),
        Value::Array(values) => Some(
            values
                .into_iter()
                .enumerate()
                .filter_map(|(index, value)| text(value, &mut notes.item(index)))
                .collect(),
        ),
        _ => {
            notes.say("expected a list of texts");
            None
        }
    }
}

fn number(range: RangeInclusive<f32>) -> impl FnOnce(Value, &mut Notes) -> Option<f32> {
    move |value, notes| {
        let number = match value {
            Value::Integer(number) => number as f64,
            Value::Float(number) if number.is_finite() => number,
            _ => {
                notes.say("expected a number");
                return None;
            }
        } as f32;
        Some(limited(number, range, notes))
    }
}

fn whole<T>(range: RangeInclusive<T>) -> impl FnOnce(Value, &mut Notes) -> Option<T>
where
    T: Copy + PartialOrd + Display + TryFrom<i64>,
{
    move |value, notes| {
        let number = match value {
            Value::Integer(number) => number,
            Value::Float(number) if number.fract() == 0.0 && number.abs() < 1e15 => number as i64,
            Value::Float(_) => {
                notes.say("expected a whole number");
                return None;
            }
            _ => {
                notes.say("expected a number");
                return None;
            }
        };
        Some(match T::try_from(number) {
            Ok(number) => limited(number, range, notes),
            Err(_) => {
                let nearest = if number < 0 {
                    *range.start()
                } else {
                    *range.end()
                };
                outside(&range, nearest, notes);
                nearest
            }
        })
    }
}

fn limited<T: Copy + PartialOrd + Display>(
    number: T,
    range: RangeInclusive<T>,
    notes: &mut Notes,
) -> T {
    let nearest = if number < *range.start() {
        *range.start()
    } else if number > *range.end() {
        *range.end()
    } else {
        return number;
    };
    outside(&range, nearest, notes);
    nearest
}

fn outside<T: Display>(range: &RangeInclusive<T>, nearest: T, notes: &mut Notes) {
    notes.say(format!(
        "must be between {} and {}, {nearest} is used",
        range.start(),
        range.end()
    ));
}

fn choice<T: DeserializeOwned>(value: Value, notes: &mut Notes) -> Option<T> {
    match value.try_into() {
        Ok(value) => Some(value),
        Err(_) => {
            notes.say(options::<T>());
            None
        }
    }
}

fn options<T: DeserializeOwned>() -> String {
    let names = match Value::String(String::new()).try_into::<T>() {
        Ok(_) => String::new(),
        Err(error) => error
            .message()
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
    };
    format!("expected one of {names}")
}

fn choices<T: DeserializeOwned + PartialEq>(value: Value, notes: &mut Notes) -> Option<Vec<T>> {
    let Value::Array(values) = value else {
        notes.say("expected a list");
        return None;
    };
    let mut list = Vec::new();
    for (index, value) in values.into_iter().enumerate() {
        let mut notes = notes.item(index);
        if let Some(value) = choice(value, &mut notes) {
            if list.contains(&value) {
                notes.say("listed twice");
            } else {
                list.push(value);
            }
        }
    }
    Some(list)
}

fn date_style(value: Value, notes: &mut Notes) -> Option<DateStyle> {
    match value.try_into() {
        Ok(DateStyle::Custom(format)) if !is_date_format(&format) => {
            notes.say(format!("\"{format}\" is not a date format"));
            None
        }
        Ok(style) => Some(style),
        Err(_) => {
            notes.say("expected relative, iso, long or { custom = \"%Y-%m-%d\" }");
            None
        }
    }
}

fn sort(sort: &mut Sort) -> impl FnOnce(&mut Fields) {
    move |fields| {
        fields.read("key", &mut sort.key, choice);
        fields.read("descending", &mut sort.descending, flag);
        fields.read("folders-first", &mut sort.folders_first, flag);
        fields.read("natural", &mut sort.natural, flag);
        fields.read("case-sensitive", &mut sort.case_sensitive, flag);
    }
}

fn column(value: Value, notes: &mut Notes) -> Option<ColumnWidth> {
    let Value::Table(table) = value else {
        return choice::<Column>(value, notes).map(ColumnWidth::from);
    };
    let mut column = None;
    let mut width = None;
    if !table.contains_key("column") {
        notes.below("column").say("missing");
    }
    let mut fields = Fields::new(table, notes.again());
    fields.read("column", &mut column, |value, notes| {
        choice::<Column>(value, notes).map(Some)
    });
    fields.read("width", &mut width, |value, notes| {
        number(COLUMN_WIDTH)(value, notes).map(Some)
    });
    fields.finish();
    let mut column = ColumnWidth::from(column?);
    if let Some(width) = width {
        column.width = width;
    }
    Some(column)
}

fn column_items(values: Vec<Value>, notes: &mut Notes) -> Vec<Option<ColumnWidth>> {
    let mut seen = Vec::new();
    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            let mut notes = notes.item(index);
            let column = column(value, &mut notes)?;
            if seen.contains(&column.column) {
                notes.say("listed twice");
                return None;
            }
            seen.push(column.column);
            Some(column)
        })
        .collect()
}

fn server(value: Value, notes: &mut Notes) -> Option<Server> {
    let Value::Table(table) = value else {
        notes.say("expected a group of settings");
        return None;
    };
    let mut server = Server::default();
    let mut fields = Fields::new(table, notes.again());
    fields.read("name", &mut server.name, text);
    fields.read("uri", &mut server.uri, text);
    fields.finish();
    if server.uri.is_empty() {
        notes.below("uri").say("missing");
    }
    Some(server)
}

fn action(value: Value, notes: &mut Notes) -> Option<Action> {
    let Value::Table(table) = value else {
        notes.say("expected a group of settings");
        return None;
    };
    let mut action = Action::default();
    let mut fields = Fields::new(table, notes.again());
    fields.read("name", &mut action.name, text);
    fields.read("command", &mut action.command, text);
    fields.read("icon", &mut action.icon, text);
    fields.read("patterns", &mut action.patterns, texts);
    fields.read("mimes", &mut action.mimes, texts);
    fields.read("files", &mut action.files, flag);
    fields.read("folders", &mut action.folders, flag);
    fields.read("background", &mut action.background, flag);
    fields.read("min", &mut action.min, whole(0..=i64::MAX as usize));
    fields.read("max", &mut action.max, |value, notes| {
        whole(0..=i64::MAX as usize)(value, notes).map(Some)
    });
    fields.read("submenu", &mut action.submenu, text);
    fields.read("shortcut", &mut action.shortcut, text);
    fields.read("terminal", &mut action.terminal, flag);
    fields.finish();
    for (key, value) in [("name", &action.name), ("command", &action.command)] {
        if value.is_empty() {
            notes.below(key).say("missing");
        }
    }
    Some(action)
}

fn tag_items(values: Vec<Value>, notes: &mut Notes) -> Vec<Option<Tag>> {
    let mut seen = Vec::new();
    items(values, notes, |value, notes| {
        let Value::Table(table) = value else {
            notes.say("expected a group of settings");
            return None;
        };
        let mut tag = Tag::default();
        let mut fields = Fields::new(table, notes.again());
        fields.read("name", &mut tag.name, text);
        fields.read("colour", &mut tag.colour, |value, notes| {
            text(value, notes).and_then(|text| {
                tags::Colour::try_from(text)
                    .map_err(|problem| notes.say(problem))
                    .ok()
            })
        });
        fields.finish();
        let label = match tags::check_name(&tag.name) {
            Ok(name) => tags::label(name),
            Err(error) => {
                notes.below("name").say(error);
                return None;
            }
        };
        if seen.contains(&label) {
            notes.say("listed twice");
            return None;
        }
        seen.push(label);
        tag.name = tag.name.trim().to_string();
        Some(tag)
    })
}

fn items<T>(
    values: Vec<Value>,
    notes: &mut Notes,
    mut read: impl FnMut(Value, &mut Notes) -> Option<T>,
) -> Vec<Option<T>> {
    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| read(value, &mut notes.item(index)))
        .collect()
}

fn list<T>(
    read: impl FnOnce(Vec<Value>, &mut Notes) -> Vec<Option<T>>,
) -> impl FnOnce(Value, &mut Notes) -> Option<Vec<T>> {
    move |value, notes| match value {
        Value::Array(values) => Some(read(values, notes).into_iter().flatten().collect()),
        _ => {
            notes.say("expected a list");
            None
        }
    }
}

pub fn known_items(path: &str, values: Vec<Value>) -> Vec<Option<Value>> {
    let mut ignored = Vec::new();
    let mut notes = Notes {
        path: String::new(),
        warnings: &mut ignored,
    };
    fn plain<T: serde::Serialize>(items: Vec<Option<T>>) -> Vec<Option<Value>> {
        items
            .into_iter()
            .map(|item| Value::try_from(item?).ok())
            .collect()
    }
    match path {
        "view.columns" | "view.trash-columns" => plain(column_items(values, &mut notes)),
        "servers" => plain(items(values, &mut notes, server)),
        "actions" => plain(items(values, &mut notes, action)),
        "tags" => plain(tag_items(values, &mut notes)),
        _ => values.into_iter().map(Some).collect(),
    }
}

fn keys(value: Value, notes: &mut Notes) -> Option<BTreeMap<String, Vec<String>>> {
    let Value::Table(table) = value else {
        notes.say("expected a group of settings");
        return None;
    };
    Some(
        table
            .into_iter()
            .filter_map(|(name, value)| {
                let keys = texts(value, &mut notes.below(&name))?;
                Some((name, keys))
            })
            .collect(),
    )
}

fn appearance(appearance: &mut Appearance) -> impl FnOnce(&mut Fields) {
    move |fields| {
        fields.read("theme", &mut appearance.theme, text);
        fields.read("icon-theme", &mut appearance.icon_theme, text);
        fields.read("font", &mut appearance.font, text);
        fields.read("font-size", &mut appearance.font_size, number(FONT_SIZE));
        fields.read("scale", &mut appearance.scale, number(SCALE));
        fields.read("radius", &mut appearance.radius, |value, notes| {
            number(RADIUS)(value, notes).map(Some)
        });
        fields.read("opacity", &mut appearance.opacity, number(OPACITY));
        fields.read("compact-rows", &mut appearance.compact_rows, flag);
    }
}

fn behaviour(behaviour: &mut Behaviour) -> impl FnOnce(&mut Fields) {
    move |fields| {
        fields.read("start-in", &mut behaviour.start_in, choice);
        fields.read("single-click", &mut behaviour.single_click, flag);
        fields.read("confirm-trash", &mut behaviour.confirm_trash, flag);
        fields.read("confirm-delete", &mut behaviour.confirm_delete, flag);
        fields.read("trash-replaced", &mut behaviour.trash_replaced, flag);
        fields.read("executables", &mut behaviour.executables, choice);
        fields.read("archives", &mut behaviour.archives, choice);
        fields.read("terminal", &mut behaviour.terminal, text);
        fields.read("remember-folders", &mut behaviour.remember_folders, flag);
        fields.read(
            "middle-click-opens-tab",
            &mut behaviour.middle_click_opens_tab,
            flag,
        );
        fields.read("open-extracted", &mut behaviour.open_extracted, flag);
        fields.read("ask-on-drop", &mut behaviour.ask_on_drop, flag);
        fields.read("one-at-a-time", &mut behaviour.one_at_a_time, choice);
        fields.read("keep-awake", &mut behaviour.keep_awake, choice);
        fields.read(
            "notify-after-seconds",
            &mut behaviour.notify_after_seconds,
            whole(0..=i64::MAX as u64),
        );
        fields.read("trash-days", &mut behaviour.trash_days, whole(TRASH_DAYS));
        fields.read("on-connect", &mut behaviour.on_connect, choice);
        fields.read("start-folder", &mut behaviour.start_folder, text);
        fields.read("open-folders-in", &mut behaviour.open_folders_in, choice);
        fields.read(
            "confirm-close-tabs",
            &mut behaviour.confirm_close_tabs,
            flag,
        );
        fields.read("wallpaper-command", &mut behaviour.wallpaper_command, text);
    }
}

fn view(view: &mut View) -> impl FnOnce(&mut Fields) {
    move |fields| {
        fields.read("mode", &mut view.mode, choice);
        fields.read("show-hidden", &mut view.show_hidden, flag);
        fields.group("sort", sort(&mut view.sort));
        fields.read("group", &mut view.group, choice);
        fields.read("icon-size", &mut view.icon_size, whole(ICON_SIZE));
        fields.read(
            "compact-icon-size",
            &mut view.compact_icon_size,
            whole(ICON_SIZE),
        );
        fields.read(
            "details-icon-size",
            &mut view.details_icon_size,
            whole(ICON_SIZE),
        );
        fields.read("columns", &mut view.columns, list(column_items));
        fields.read("trash-columns", &mut view.trash_columns, list(column_items));
        fields.read("thumbnails", &mut view.thumbnails, flag);
        fields.read("remote-thumbnails", &mut view.remote_thumbnails, flag);
        fields.read(
            "thumbnail-limit-mb",
            &mut view.thumbnail_limit_mb,
            whole(0..=i64::MAX as u64),
        );
        fields.read("folder-previews", &mut view.folder_previews, flag);
        fields.read("format-markdown", &mut view.format_markdown, flag);
        fields.read("git-status", &mut view.git_status, flag);
        let mut counts = true;
        fields.read("folder-counts", &mut counts, flag);
        if !counts {
            view.folder_sizes = FolderSizes::Off;
        }
        fields.read("folder-sizes", &mut view.folder_sizes, choice);
        fields.read("date-style", &mut view.date_style, date_style);
        fields.read("units", &mut view.units, choice);
        fields.read("show-extensions", &mut view.show_extensions, flag);
    }
}

fn interface(interface: &mut Interface) -> impl FnOnce(&mut Fields) {
    move |fields| {
        fields.read("sidebar", &mut interface.sidebar, flag);
        fields.read(
            "sidebar-width",
            &mut interface.sidebar_width,
            number(SIDEBAR_WIDTH),
        );
        fields.read(
            "sidebar-icon-size",
            &mut interface.sidebar_icon_size,
            whole(ICON_SIZE),
        );
        fields.read("sections", &mut interface.sections, choices);
        fields.read("hidden-places", &mut interface.hidden_places, texts);
        fields.read("hidden-devices", &mut interface.hidden_devices, texts);
        fields.read("toolbar", &mut interface.toolbar, choices);
        fields.read("toolbar-labels", &mut interface.toolbar_labels, flag);
        fields.read("tree", &mut interface.tree, flag);
        fields.read("preview", &mut interface.preview, flag);
        fields.read(
            "preview-width",
            &mut interface.preview_width,
            number(PREVIEW_WIDTH),
        );
        fields.read("status-bar", &mut interface.status_bar, flag);
        fields.read("always-show-tabs", &mut interface.always_show_tabs, flag);
    }
}

pub fn config(table: Table) -> (Config, Vec<String>) {
    let mut config = Config::default();
    let mut warnings = Vec::new();
    let mut fields = Fields::new(
        table,
        Notes {
            path: String::new(),
            warnings: &mut warnings,
        },
    );
    fields.group("appearance", appearance(&mut config.appearance));
    fields.group("behaviour", behaviour(&mut config.behaviour));
    fields.group("view", view(&mut config.view));
    fields.group("interface", interface(&mut config.interface));
    fields.read("keys", &mut config.keys, keys);
    fields.read(
        "servers",
        &mut config.servers,
        list(|values, notes| items(values, notes, server)),
    );
    fields.read(
        "actions",
        &mut config.actions,
        list(|values, notes| items(values, notes, action)),
    );
    fields.read("tags", &mut config.tags, |value, notes| {
        list(tag_items)(value, notes).map(Tags)
    });
    fields.finish();
    config.normalise();
    (config, warnings)
}
