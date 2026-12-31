use super::dialog::{
    ChooseFor, Confirm, Connect, Dialog, DialogMessage, NewKind, Preferences, PreferencesPage,
    Properties, PropertiesPage,
};
use super::duplicates::Keep;
use super::effect::{Effect, JobSpec};
use super::lookups::{Lookup, Purpose};
use super::menu::{Menu, MenuKey, MenuMessage};
use super::message::{DropAction, Message, OpenIn, SidebarMessage};
use super::{App, ToastKind, ids, keys};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::{Point, Rectangle};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;
use zestfiles_core::archive::Destination;
use zestfiles_core::compare::Side;
use zestfiles_core::config::{Section, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::preview::{Content, Preview};
use zestfiles_core::properties::Totals;
use zestfiles_core::{Control, Entry, Kind, ownership, thumbs};

const SPLIT_STEP: f32 = 0.05;
const PANEL_STEP: f32 = 20.0;

fn locked(entries: &[Entry], administrator: bool) -> Option<String> {
    let user = std::fs::metadata("/proc/self").map_or(u32::MAX, |process| process.uid());
    if entries.iter().any(Entry::is_symlink) {
        Some("Links have no permissions of their own. These belong to the target.".into())
    } else if user != 0 && !administrator && entries.iter().any(|entry| entry.uid != user) {
        Some(
            "Only the owner can change the permissions. With “Act as administrator” in the menu \
             they can be changed anyway."
                .into(),
        )
    } else {
        None
    }
}

impl App {
    pub fn command(&mut self, command: Command) {
        if self.chooser_command(command) {
            return;
        }
        let id = self.pane().id;
        if self.archive_command(command) {
            return;
        }
        if let Some(problem) = self.refusal(command) {
            self.toast_read_only(problem);
            return;
        }
        match command {
            Command::Open => self.open_selected(OpenIn::Here),
            Command::OpenInNewTab => self.open_selected(OpenIn::NewTab),
            Command::OpenInNewWindow => self.open_selected(OpenIn::NewWindow),
            Command::OpenInOtherPane => self.open_selected(OpenIn::OtherPane),
            Command::OpenWith => {
                let paths = self.paths_to_open_with();
                self.open_with(paths);
            }
            Command::OpenTerminal => {
                let folder = self.terminal_folder();
                self.effects.push(Effect::Terminal(
                    folder,
                    self.config.behaviour.terminal.clone(),
                ));
            }
            Command::QuickLook => self.toggle_quick_look(),
            Command::ChangeIcon => self.change_icon(),
            Command::SetWallpaper => self.set_wallpaper(),
            Command::MoveTabToWindow => self.move_to_window(self.active),
            Command::Back => self.step_history(id, false),
            Command::Forward => self.step_history(id, true),
            Command::Up => self.go_up(id),
            Command::Home => {
                let home = self.env.home.clone();
                self.navigate(id, Location::Path(home));
            }
            Command::Reload => self.reload_all(),
            Command::EditLocation => self.edit_location(),
            Command::Search => self.open_search(),
            Command::SaveSearch => self.save_search(),
            Command::Filter => self.open_filter(),
            Command::NewTab => {
                let location = self.pane().location().clone();
                self.add_tab(location);
            }
            Command::CloseTab => {
                let index = self.active;
                self.close_tab(index);
            }
            Command::ReopenTab => self.reopen_tab(),
            Command::NextTab => self.step_tab(1),
            Command::PreviousTab => self.step_tab(-1),
            Command::NewWindow => {
                let location = self.lasting(self.pane().location()).to_text();
                self.effects.push(Effect::NewWindow(Some(location)));
            }
            Command::CloseWindow => self.handle(Message::CloseRequested),
            Command::SplitView => self.toggle_split(),
            Command::CompareSides => self.toggle_comparison(),
            Command::CopyMissingLeft => self.copy_missing(Side::Right),
            Command::CopyMissingRight => self.copy_missing(Side::Left),
            Command::OtherPane => {
                let tab = self.tab_mut();
                if tab.panes.len() > 1 {
                    tab.focused = 1 - tab.focused.min(1);
                    self.effects.push(Effect::Focus(super::ids::nothing()));
                }
            }
            Command::Cut => self.copy_selection(true),
            Command::Copy => self.copy_selection(false),
            Command::Paste => self.paste(false),
            Command::PasteLink => self.paste(true),
            Command::PasteInto => self.paste_into_selected(),
            Command::CopyPath => {
                let mut paths = self.pane().every_selected();
                if paths.is_empty() {
                    paths.extend(self.pane().folder().map(Path::to_path_buf));
                }
                let text: Vec<String> = paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                self.copy_text(text);
            }
            Command::CopyName => {
                let names = self
                    .pane()
                    .selected()
                    .into_iter()
                    .map(|entry| entry.name.clone())
                    .collect();
                self.copy_text(names);
            }
            Command::CopyToOtherPane => self.send_to_other(DropAction::Copy),
            Command::MoveToOtherPane => self.send_to_other(DropAction::Move),
            Command::CopyTo | Command::MoveTo => {
                let paths = self.pane().selected_paths();
                if !paths.is_empty() {
                    self.choose_folder(ChooseFor::Transfer {
                        action: if command == Command::CopyTo {
                            DropAction::Copy
                        } else {
                            DropAction::Move
                        },
                        paths,
                    });
                }
            }
            Command::Duplicate => {
                let paths = self.pane().selected_paths();
                if !paths.is_empty() {
                    self.start_job(JobSpec::Duplicate(paths));
                }
            }
            Command::CreateLink => {
                let sources = self.pane().selected_paths();
                if !sources.is_empty()
                    && let Some(folder) = self.receiving_folder(command)
                {
                    self.start_job(JobSpec::Transfer {
                        action: DropAction::Link,
                        sources,
                        folder,
                    });
                }
            }
            Command::Rename => self.start_rename(),
            Command::NewFolder => self.new_item(NewKind::Folder),
            Command::NewFolderWithSelection => self.new_item(NewKind::FolderWithSelection),
            Command::NewFile => self.new_item(NewKind::File),
            Command::Trash => self.trash_selection(),
            Command::Delete => self.delete_selection(),
            Command::Restore => {
                let pane = self.pane();
                let items: Vec<_> = pane
                    .selected()
                    .into_iter()
                    .filter_map(|entry| pane.trashed.get(&entry.path).cloned())
                    .collect();
                if !items.is_empty() {
                    self.start_job(JobSpec::Restore(items));
                }
            }
            Command::EmptyTrash => {
                self.sidebar.trash_items = None;
                self.effects.push(Effect::CountTrash);
                self.dialogs.push(Dialog::Confirm(Confirm::EmptyTrash));
            }
            Command::RemoveRecent => self.remove_recent(),
            Command::ClearRecent => self.ask_clear_recent(),
            Command::Undo => match self.journal.take_undo() {
                Some(record) => {
                    self.withdraw_undo();
                    self.start_job(JobSpec::Undo(Box::new(record)));
                }
                None => self.toast(ToastKind::Info, "Nothing to undo"),
            },
            Command::Redo => match self.journal.take_redo() {
                Some(record) => {
                    self.start_job(JobSpec::Redo(Box::new(record)));
                }
                None => self.toast(ToastKind::Info, "Nothing to redo"),
            },
            Command::SelectAll => self
                .pane_mut()
                .with_selection(|selection, order| selection.select_all(order)),
            Command::SelectNone => self.pane_mut().selection.clear(),
            Command::InvertSelection => self
                .pane_mut()
                .with_selection(|selection, order| selection.invert(order)),
            Command::SelectPattern => {
                self.dialogs.push(Dialog::Pattern(String::new()));
                self.effects.push(Effect::Focus(ids::dialog()));
            }
            Command::ExtractHere => {
                let archives = self.selected_archives();
                self.extract(archives, &Destination::Here);
            }
            Command::ExtractToFolder => {
                let archives = self.selected_archives();
                self.extract(archives, &Destination::OwnFolder);
            }
            Command::ExtractTo => {
                let archives = self.selected_archives();
                if !archives.is_empty() {
                    self.choose_folder(ChooseFor::Extract(archives));
                }
            }
            Command::ExtractAndTrash => {
                if *self.pane().location() != Location::Trash {
                    let archives = self.selected_archives();
                    self.extract_and_trash(archives);
                }
            }
            Command::Compress => self.open_compress(),
            Command::Properties => {
                let entries: Vec<Entry> = self.pane().selected().into_iter().cloned().collect();
                if entries.is_empty()
                    && let Some(folder) = self.pane().folder()
                {
                    self.look_up(Lookup::Read {
                        paths: vec![folder.to_path_buf()],
                        purpose: Purpose::Properties,
                    });
                }
                if !entries.is_empty() {
                    self.open_properties(entries);
                }
            }
            Command::IconView => self.set_mode(id, ViewMode::Icons),
            Command::CompactView => self.set_mode(id, ViewMode::Compact),
            Command::DetailsView => self.set_mode(id, ViewMode::Details),
            Command::DiskUsage => self.toggle_map(),
            Command::LargestFiles => self.show_largest(),
            Command::OlderVersions => self.show_versions(),
            Command::FindDuplicates => self.show_duplicates(),
            Command::SelectOlderCopies => self.select_copies(Keep::Newest),
            Command::SelectNewerCopies => self.select_copies(Keep::Oldest),
            Command::ZoomIn => self.zoom(id, 1),
            Command::ZoomOut => self.zoom(id, -1),
            Command::ZoomReset => self.reset_zoom(id),
            Command::Administrator => self.toggle_administrator(),
            Command::ToggleHidden => {
                self.change_config(|config| config.view.show_hidden = !config.view.show_hidden);
            }
            Command::ToggleSidebar => {
                self.change_config(|config| config.interface.sidebar = !config.interface.sidebar);
            }
            Command::ToggleTree => {
                self.change_config(|config| config.interface.tree = !config.interface.tree);
            }
            Command::TogglePreview => {
                self.change_config(|config| config.interface.preview = !config.interface.preview);
            }
            Command::ToggleStatusBar => {
                self.change_config(|config| {
                    config.interface.status_bar = !config.interface.status_bar;
                });
            }
            Command::ToggleThumbnails => {
                self.change_config(|config| config.view.thumbnails = !config.view.thumbnails);
            }
            Command::AddBookmark => {
                let selected: Vec<PathBuf> = self
                    .pane()
                    .selected()
                    .into_iter()
                    .filter(|entry| entry.is_dir())
                    .map(|entry| entry.path.clone())
                    .collect();
                let folders = if selected.is_empty() {
                    self.pane()
                        .folder()
                        .map(Path::to_path_buf)
                        .into_iter()
                        .collect()
                } else {
                    selected
                };
                for folder in folders {
                    self.sidebar_message(SidebarMessage::AddBookmark(folder));
                }
            }
            Command::ConnectServer => {
                self.dialogs.push(Dialog::Connect(Connect::default()));
                self.effects.push(Effect::LoadSupport);
                self.look_for_vault();
                self.effects.push(Effect::Focus(ids::dialog()));
            }
            Command::Preferences => self.open_preferences(PreferencesPage::Appearance),
            Command::Shortcuts => self.open_preferences(PreferencesPage::Shortcuts),
            Command::About => self.dialogs.push(Dialog::About),
            Command::Menu => {
                let point = self.menu_point();
                self.menu = Some(Menu::new(point, self.context_menu()));
            }
            Command::TabOne
            | Command::TabTwo
            | Command::TabThree
            | Command::TabFour
            | Command::TabFive
            | Command::TabSix
            | Command::TabSeven
            | Command::TabEight
            | Command::TabNine => self.go_to_tab(command),
            Command::MoveTabLeft => self.shift_tab(-1),
            Command::MoveTabRight => self.shift_tab(1),
            Command::MoveSplitLeft => self.move_split(-SPLIT_STEP),
            Command::MoveSplitRight => self.move_split(SPLIT_STEP),
            Command::NarrowSidebar => self.resize_panels(-PANEL_STEP, 0.0),
            Command::WidenSidebar => self.resize_panels(PANEL_STEP, 0.0),
            Command::WidenPreview => self.resize_panels(0.0, PANEL_STEP),
            Command::NarrowPreview => self.resize_panels(0.0, -PANEL_STEP),
            Command::NextArea => self.step_area(true),
            Command::PreviousArea => self.step_area(false),
            Command::Mount => self.release_shown_drive(),
            Command::Cancel => self.cancel(),
        }
    }

    fn copy_text(&mut self, lines: Vec<String>) {
        if !lines.is_empty() {
            self.effects.push(Effect::CopyText(lines.join("\n")));
        }
    }

    fn menu_point(&self) -> Point {
        let pane = self.pane();
        let origin = pane.origin;
        pane.selection
            .cursor()
            .filter(|path| pane.selection.contains(path))
            .and_then(|path| pane.index_of(path))
            .and_then(|index| pane.geometry(&self.config).rect(index))
            .map_or(origin, |rect: Rectangle| {
                Point::new(
                    origin.x + rect.center_x(),
                    origin.y + (rect.center_y() - pane.offset).clamp(0.0, pane.viewport.height),
                )
            })
    }

    fn send_to_other(&mut self, action: DropAction) {
        let sources = self.pane().selected_paths();
        let Some(other) = self.tab().other() else {
            self.toast(ToastKind::Info, "Split the view first");
            return;
        };
        let folder = other.folder().filter(|_| !other.searches_elsewhere());
        let Some(folder) = folder.map(Path::to_path_buf) else {
            self.toast(ToastKind::Error, "Files cannot be added to the other pane");
            return;
        };
        if !sources.is_empty() {
            self.start_job(JobSpec::Transfer {
                action,
                sources,
                folder,
            });
        }
    }

    pub fn open_preferences(&mut self, page: PreferencesPage) {
        self.dialogs
            .retain(|dialog| !matches!(dialog, Dialog::Preferences(_)));
        self.dialogs.push(Dialog::Preferences(Preferences {
            page,
            ..Preferences::default()
        }));
        self.effects.push(Effect::PreferencesLists);
        self.read_defaults();
    }

    pub fn open_properties(&mut self, entries: Vec<Entry>) {
        self.dialog_control.cancel();
        self.dialog_control = Control::default();
        let paths: Vec<PathBuf> = entries.iter().map(|entry| entry.path.clone()).collect();
        let paths = super::tree::outermost(paths);
        self.effects
            .push(Effect::Totals(paths, self.dialog_control.clone()));
        self.effects
            .push(Effect::Facts(entries.clone(), self.dialog_control.clone()));
        if let [entry] = entries.as_slice()
            && !entry.is_dir()
        {
            self.effects.push(Effect::Details(
                Box::new(entry.clone()),
                self.dialog_control.clone(),
            ));
        }
        let mime = entries
            .first()
            .map(|entry| entry.mime.to_string())
            .filter(|mime| entries.iter().all(|entry| *entry.mime == **mime));
        let administrator = entries.iter().all(|entry| {
            let folder = entry.path.parent();
            self.is_administered(&entry.path)
                || folder.is_some_and(|path| self.is_administered(path))
        });
        let mut properties = Properties {
            mode: entries.first().map_or(0, |entry| entry.mode),
            touched: 0,
            octal: String::new(),
            locked: self
                .sealed(&entries)
                .or_else(|| locked(&entries, administrator)),
            accounts: administrator.then(ownership::accounts),
            new_owner: None,
            entries,
            page: PropertiesPage::General,
            totals: Totals::default(),
            counting: true,
            recursive: false,
            new_group: None,
            group_inside: false,
            checksums: None,
            checksum_progress: None,
            expected: String::new(),
            details: Vec::new(),
            facts: None,
            mime,
            applications: Vec::new(),
            opens_with: None,
            problem: None,
        };
        properties.show_octal();
        self.dialogs.push(Dialog::Properties(Box::new(properties)));
        self.refresh_applications();
    }

    pub(super) fn refresh_applications(&mut self) {
        let apps = self.apps.clone();
        let Some(properties) = self.properties() else {
            return;
        };
        let opened = properties
            .entries
            .iter()
            .all(|entry| entry.kind == Kind::File);
        let Some(mime) = properties.mime.as_deref().filter(|_| opened) else {
            return;
        };
        let fitting = apps.for_mime(mime);
        properties.opens_with = apps.default_for(mime).map(|app| app.id.clone());
        properties.applications = fitting
            .iter()
            .copied()
            .chain(
                apps.visible()
                    .into_iter()
                    .filter(|app| fitting.iter().all(|known| known.id != app.id)),
            )
            .map(|app| (app.id.clone(), app.name.clone()))
            .collect();
    }

    fn cancel(&mut self) {
        let id = self.pane().id;
        if self.menu.take().is_some() || self.stop_drag() {
            return;
        }
        let pane = self.pane_mut();
        if pane.rename.take().is_some() || pane.location_edit.take().is_some() {
            self.stop_going(id);
            return;
        }
        if pane.filter.is_some() {
            self.handle(Message::Pane(id, super::message::PaneMessage::FilterClosed));
        } else if pane.search.is_some() {
            self.handle(Message::Pane(id, super::message::PaneMessage::SearchClosed));
        } else if !pane.selection.is_empty() {
            pane.selection.clear();
        } else if self.clipboard.as_ref().is_some_and(|files| files.cut) {
            self.clipboard = None;
            self.effects.push(Effect::ClearClipboard);
        }
    }

    pub(super) fn key(
        &mut self,
        key: &Key,
        modified: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) {
        let closed_list = std::mem::take(&mut self.list_closed);
        if closed_list && *key == Key::Named(Named::Escape) {
            return;
        }
        if let Some(Dialog::Preferences(Preferences {
            recording: Some(command),
            ..
        })) = self.dialogs.last()
        {
            let command = *command;
            self.record_shortcut(command, key, modified, modifiers);
            return;
        }
        if let Some(menu) = &mut self.menu {
            let key = match key {
                Key::Named(Named::ArrowUp) => MenuKey::Up,
                Key::Named(Named::ArrowDown) => MenuKey::Down,
                Key::Named(Named::ArrowLeft) => MenuKey::Left,
                Key::Named(Named::ArrowRight) => MenuKey::Right,
                Key::Named(Named::Enter) => MenuKey::Enter,
                Key::Named(Named::Escape) => {
                    self.menu = None;
                    return;
                }
                _ => return,
            };
            if let Some(chosen) = menu.key(key) {
                self.menu_message(MenuMessage::Choose(chosen));
            }
            return;
        }
        if !self.dialogs.is_empty() {
            match key {
                Key::Named(Named::Escape) => self.dialog_message(DialogMessage::Close),
                Key::Named(Named::Enter) if self.asks_by_itself() => {}
                Key::Named(Named::Enter) => self.dialog_message(DialogMessage::Submit),
                Key::Named(Named::Tab) => {
                    self.effects.push(Effect::FocusNext(!modifiers.shift()));
                }
                Key::Named(Named::ArrowUp) => self.dialog_message(DialogMessage::Step(-1)),
                Key::Named(Named::ArrowDown) => self.dialog_message(DialogMessage::Step(1)),
                _ if modifiers.control() || modifiers.alt() || modifiers.logo() => {
                    let closes = keys::shortcuts(key, modified, modifiers)
                        .iter()
                        .any(|shortcut| {
                            self.keymap.command(shortcut) == Some(Command::CloseWindow)
                        });
                    if closes && !self.key_held {
                        self.command(Command::CloseWindow);
                    }
                }
                _ => {}
            }
            return;
        }
        if self.quick_look.is_some() {
            self.quick_look_key(key, modified, modifiers, text);
            return;
        }
        if self.pane().location_edit.is_some()
            && matches!(key, Key::Named(Named::ArrowUp | Named::ArrowDown))
        {
            let id = self.pane().id;
            let by = if *key == Key::Named(Named::ArrowDown) {
                1
            } else {
                -1
            };
            self.handle(Message::Pane(
                id,
                super::message::PaneMessage::CompletionStep(by),
            ));
            return;
        }
        if let Some(edit) = &self.pane().location_edit
            && *key == Key::Named(Named::Tab)
            && !modifiers.control()
        {
            let picked = edit.completions.get(edit.highlighted.unwrap_or(0));
            if let Some(text) = picked.cloned() {
                let id = self.pane().id;
                self.handle(Message::Pane(
                    id,
                    super::message::PaneMessage::CompletionPicked(text),
                ));
            }
            return;
        }
        if self.pane().rename.is_some() {
            if *key == Key::Named(Named::Tab) && !modifiers.control() {
                self.rename_beside(!modifiers.shift());
                return;
            }
            if keys::motion(key).is_some() {
                return;
            }
        }
        if self.chooser_key(key, modifiers) {
            return;
        }
        let now = Instant::now();
        let typing = self.pane().is_typing(now)
            && !modifiers.control()
            && !modifiers.alt()
            && !modifiers.logo();
        let typed = text.filter(|text| {
            !modifiers.control()
                && !modifiers.alt()
                && !modifiers.logo()
                && text.chars().all(|letter| !letter.is_control())
        });
        if typing && let Some(text) = typed {
            self.type_ahead(text, now);
            return;
        }
        let shortcuts = keys::shortcuts(key, modified, modifiers);
        if let Some(command) = shortcuts
            .iter()
            .find_map(|shortcut| self.keymap.command(shortcut))
        {
            if self.key_held && !keys::repeats(command) {
                return;
            }
            if matches!(command, Command::Undo | Command::Redo) {
                self.effects.push(Effect::UnlessTyping(command));
            } else {
                self.command(command);
            }
            return;
        }
        let action = self.config.actions.iter().find(|action| {
            zestfiles_core::keymap::Shortcut::parse(&action.shortcut)
                .is_some_and(|shortcut| shortcuts.contains(&shortcut))
        });
        if let Some(action) = action.cloned() {
            if !self.key_held {
                self.run_action(Box::new(action));
            }
            return;
        }
        if let Some(motion) = keys::motion(key) {
            if modifiers.is_empty() && self.step_folder(motion) {
                return;
            }
            let config = self.config.clone();
            let id = self.pane().id;
            let pane = self.pane_mut();
            let layout = pane.layout(&config);
            pane.with_selection(|selection, order| {
                if modifiers.control() && !modifiers.shift() {
                    selection.move_cursor(order, motion, layout);
                } else {
                    selection.step(order, motion, layout, modifiers.shift());
                }
            });
            self.scroll_to_cursor(id);
            return;
        }
        if *key == Key::Named(Named::Space) || typed == Some(" ") {
            let pane = self.pane_mut();
            if modifiers.control() {
                if let Some(path) = pane.selection.cursor().map(Path::to_path_buf) {
                    pane.selection.toggle(&path);
                }
            } else {
                self.command(Command::TogglePreview);
            }
            return;
        }
        if let Some(text) = typed {
            self.type_ahead(text, now);
        }
    }

    fn type_ahead(&mut self, text: &str, now: Instant) {
        let id = self.pane().id;
        let pane = self.pane_mut();
        let typed = pane.typed(text, now);
        pane.with_selection(|selection, order| selection.type_ahead(order, &typed));
        self.scroll_to_cursor(id);
    }

    pub(super) fn refresh_preview(&mut self) {
        let entry = match self.pane().selected().as_slice() {
            [entry] if self.config.interface.preview => Some((*entry).clone()),
            _ => None,
        };
        let wanted = entry
            .as_ref()
            .map(|entry| (entry.path.clone(), entry.modified, entry.size));
        if wanted == self.preview_of {
            return;
        }
        self.preview_control.cancel();
        self.preview_control = Control::default();
        self.preview_picture = None;
        if !entry
            .as_ref()
            .is_some_and(|entry| self.previews(&entry.path))
        {
            self.preview = None;
            self.preview_since = self.now;
        }
        self.preview_of = wanted;
        if let Some(entry) = entry {
            let remote = self.config.view.remote_thumbnails;
            if entry.is_dir() && !remote && self.env.outside.is_remote(&entry.path) {
                self.preview = Some((
                    entry.path,
                    Preview {
                        content: Content::None,
                        details: vec![("Contents".into(), "Not read in network folders".into())],
                    },
                ));
                return;
            }
            let picture = self.preview_size(&entry);
            self.effects.push(Effect::Preview(
                Box::new(entry),
                picture,
                self.preview_control.clone(),
            ));
        }
    }

    pub(super) fn previews(&self, path: &Path) -> bool {
        self.preview_of
            .as_ref()
            .is_some_and(|(wanted, _, _)| wanted == path)
    }

    pub fn awaits_preview(&self) -> bool {
        self.preview_of.is_some() && self.preview.is_none()
    }

    fn preview_size(&self, entry: &Entry) -> Option<thumbs::Size> {
        let view = &self.config.view;
        let fits = entry.size > 0 && entry.size <= view.thumbnail_limit_mb.saturating_mul(1 << 20);
        let near = view.remote_thumbnails || !self.env.outside.is_remote(&entry.path);
        (fits && near && !entry.is_dir() && self.env.thumbnailer.supports(&entry.mime)).then(|| {
            let width = self.panels().preview * self.config.appearance.scale;
            thumbs::Size::for_pixels(width.ceil() as u32)
        })
    }

    pub fn toggle_section(&mut self, section: Section) {
        if !self.sidebar.collapsed.remove(&section) {
            self.sidebar.collapsed.insert(section);
        }
    }
}
