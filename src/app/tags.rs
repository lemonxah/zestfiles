use super::dialog::Dialog;
use super::effect::{Effect, JobSpec};
use super::menu::MenuEntry;
use super::menus::{check, item};
use super::message::{Loaded, Message, PaneId};
use super::pane::Pane;
use super::{App, ToastKind, ids};
use iced::widget::Id;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use zestfiles_core::Entry;
use zestfiles_core::format::count;
use zestfiles_core::nav::Location;
use zestfiles_core::tags::{self, Change, Colour, Tag, Tags};
use zestfiles_core::undo;

#[derive(Clone, Debug, PartialEq)]
pub struct TagForm {
    pub old: Option<String>,
    pub paths: Vec<PathBuf>,
    pub name: String,
    pub colour: String,
    pub on_files: bool,
}

impl TagForm {
    pub fn colour(&self) -> Option<Colour> {
        let text = self.colour.trim().to_lowercase();
        Colour::parse(&text).or_else(|| Colour::parse(&format!("#{text}")))
    }

    pub fn new_name(&self) -> String {
        let name = self.name.trim();
        match &self.old {
            Some(old) if tags::label(old) == name => old.clone(),
            _ => name.to_string(),
        }
    }

    pub fn renames(&self) -> bool {
        self.old
            .as_ref()
            .is_some_and(|old| *old != self.new_name() && !self.name.trim().is_empty())
    }

    pub fn name_problem(&self, known: &Tags) -> Option<String> {
        if self.name.trim().is_empty() {
            return None;
        }
        known
            .check_new(&self.new_name(), self.old.as_deref())
            .err()
            .map(|error| error.to_string())
    }

    pub fn colour_problem(&self) -> Option<String> {
        (self.colour().is_none() && !self.colour.trim().is_empty()).then(|| {
            format!(
                "“{}” is not a colour. Use a name such as blue or a value such as #3daee9",
                self.colour.trim()
            )
        })
    }

    pub fn ready(&self, known: &Tags) -> bool {
        !self.name.trim().is_empty()
            && self.name_problem(known).is_none()
            && self.colour().is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TagDialog {
    Edit(TagForm),
    Remove { name: String, from_files: bool },
}

#[derive(Clone, Debug)]
pub enum TagMessage {
    New { for_selection: bool },
    Edit(String),
    Edited(Box<TagForm>),
    Remove(String),
    FromFiles(bool),
}

pub fn colour_id() -> Id {
    ids::dialog_part("tag-colour")
}

pub fn swatch_id(colour: Colour) -> Id {
    Id::from(format!("dialog:tag:{colour}"))
}

fn say(message: TagMessage) -> Message {
    Message::Dialog(super::dialog::DialogMessage::Tag(message))
}

pub fn change(paths: Vec<PathBuf>, change: &Change) -> Loaded {
    let mut changes = Vec::new();
    let mut problems = Vec::new();
    for path in &paths {
        match tags::change(path, change) {
            Ok(done) => changes.extend(done),
            Err(error) => problems.push(error.to_string()),
        }
    }
    let files = paths
        .into_iter()
        .map(|path| {
            let tags = tags::read(&path);
            (path, tags)
        })
        .collect();
    Loaded::Tagged {
        title: title(change),
        changes,
        files,
        problems,
    }
}

impl App {
    fn all_have(&self, selected: &[&Entry], tag: &str) -> bool {
        let known = &self.pane().tags;
        !selected.is_empty()
            && selected.iter().all(|entry| {
                known
                    .get(&entry.path)
                    .is_some_and(|tags| tags.iter().any(|known| known == tag))
            })
    }

    pub(super) fn tag_menu(&self, selected: &[&Entry]) -> MenuEntry {
        let known = &self.pane().tags;
        let mut others: Vec<&String> = Vec::new();
        for tag in selected
            .iter()
            .filter_map(|entry| known.get(&entry.path))
            .flatten()
        {
            if self.config.tags.get(tag).is_none() && !others.contains(&tag) {
                others.push(tag);
            }
        }
        let entry = |name: &str| {
            check(
                tags::label(name),
                self.all_have(selected, name),
                Message::ToggleTag(name.to_string()),
            )
        };
        let own = self
            .config
            .tags
            .iter()
            .map(|tag| entry(&tag.name))
            .collect();
        let others = others.into_iter().map(|name| entry(name)).collect();
        let mut entries: Vec<MenuEntry> = Vec::new();
        for group in [own, others] {
            let group: Vec<MenuEntry> = group;
            if !group.is_empty() {
                entries.extend(group);
                entries.push(MenuEntry::Separator);
            }
        }
        entries.push(item(
            "New tag…",
            "plus",
            say(TagMessage::New {
                for_selection: true,
            }),
        ));
        MenuEntry::Submenu {
            label: "Tags".into(),
            icon: "tag",
            entries,
        }
    }

    pub(super) fn sidebar_tag_menu(&self, name: &str) -> Vec<MenuEntry> {
        let known = self.config.tags.get(name).is_some();
        vec![
            item(
                "Edit tag…",
                "document-edit",
                say(TagMessage::Edit(name.to_string())),
            )
            .when(known),
            item(
                "New tag…",
                "plus",
                say(TagMessage::New {
                    for_selection: false,
                }),
            ),
            MenuEntry::Separator,
            item(
                "Remove tag…",
                "edit-delete",
                say(TagMessage::Remove(name.to_string())),
            )
            .when(known)
            .dangerous(),
        ]
    }

    pub(super) fn toggle_tag(&mut self, name: String) {
        self.menu = None;
        let on = self.all_have(&self.pane().selected(), &name);
        let paths = self.pane().every_selected();
        if paths.is_empty() {
            return;
        }
        let change = if on {
            Change::Remove(name)
        } else {
            Change::Add(name)
        };
        self.effects.push(Effect::Tag(paths, change));
    }

    pub(super) fn load_tags(&mut self, id: PaneId) {
        let paths = self
            .find_pane(id)
            .into_iter()
            .flat_map(Pane::roots)
            .map(|entry| entry.path.clone())
            .collect();
        self.read_tags(id, paths);
    }

    pub(super) fn read_tags(&mut self, id: PaneId, paths: Vec<PathBuf>) {
        let Some(pane) = self.find_pane(id).filter(|_| !paths.is_empty()) else {
            return;
        };
        let effect = Effect::Tags {
            pane: id,
            generation: pane.generation,
            paths,
            remote: self.config.view.remote_thumbnails,
            control: pane.control.clone(),
        };
        self.effects.push(effect);
    }

    pub(super) fn show_tags(&mut self, changes: &[undo::Change], undone: bool) {
        let files: Vec<(PathBuf, Vec<String>)> = changes
            .iter()
            .filter_map(|change| match change {
                undo::Change::Tagged { path, old, new } => {
                    Some((path.clone(), tags::split(if undone { old } else { new })))
                }
                _ => None,
            })
            .collect();
        if !files.is_empty() {
            self.tagged(files, &[]);
        }
    }

    pub(super) fn tagged(&mut self, files: Vec<(PathBuf, Vec<String>)>, problems: &[String]) {
        match problems {
            [] => {}
            [one] => self.toast(ToastKind::Error, one.clone()),
            [first, ..] => self.toast(
                ToastKind::Error,
                format!(
                    "{} failed. First: {first}",
                    count(problems.len(), "item", "items")
                ),
            ),
        }
        let files: HashMap<PathBuf, Vec<String>> = files.into_iter().collect();
        let config = self.config.clone();
        let mut stale = Vec::new();
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            for entry in &pane.entries {
                match files.get(&entry.path) {
                    Some(tags) if tags.is_empty() => {
                        pane.tags.remove(&entry.path);
                    }
                    Some(tags) => {
                        pane.tags.insert(entry.path.clone(), tags.clone());
                    }
                    None => {}
                }
            }
            let Location::Tag(name) = pane.location().clone() else {
                continue;
            };
            let present: HashSet<&Path> = pane
                .entries
                .iter()
                .map(|entry| entry.path.as_path())
                .collect();
            if files
                .iter()
                .any(|(path, tags)| tags.contains(&name) && !present.contains(path.as_path()))
            {
                stale.push(pane.id);
            }
            let before = pane.entries.len();
            pane.entries.retain(|entry| {
                files
                    .get(&entry.path)
                    .is_none_or(|tags| tags.contains(&name))
            });
            if pane.entries.len() < before {
                pane.arrange(&config);
                self.thumbs_stale = true;
            }
        }
        for id in stale {
            self.load(id);
        }
    }

    pub(super) fn tag_message(&mut self, message: TagMessage) {
        match message {
            TagMessage::New { for_selection } => {
                let paths = if for_selection {
                    self.pane().every_selected()
                } else {
                    Vec::new()
                };
                let form = TagForm {
                    old: None,
                    paths,
                    name: String::new(),
                    colour: self.config.tags.next_colour().to_string(),
                    on_files: false,
                };
                self.open_tag_form(form);
            }
            TagMessage::Edit(name) => {
                let Some(tag) = self.config.tags.get(&name) else {
                    return;
                };
                let form = TagForm {
                    name: tags::label(&tag.name),
                    colour: tag.colour.to_string(),
                    old: Some(name),
                    paths: Vec::new(),
                    on_files: true,
                };
                self.open_tag_form(form);
            }
            TagMessage::Edited(form) => {
                if let Some(Dialog::Tag(TagDialog::Edit(open))) = self.dialogs.last_mut() {
                    *open = *form;
                }
            }
            TagMessage::Remove(name) => {
                self.menu = None;
                self.dialogs.push(Dialog::Tag(TagDialog::Remove {
                    name,
                    from_files: false,
                }));
            }
            TagMessage::FromFiles(from) => {
                if let Some(Dialog::Tag(TagDialog::Remove { from_files, .. })) =
                    self.dialogs.last_mut()
                {
                    *from_files = from;
                }
            }
        }
    }

    fn open_tag_form(&mut self, form: TagForm) {
        self.menu = None;
        self.dialogs.push(Dialog::Tag(TagDialog::Edit(form)));
        self.effects
            .push(Effect::SelectText(ids::dialog(), usize::MAX));
    }

    pub(super) fn submit_tag(&mut self, dialog: TagDialog) {
        match dialog {
            TagDialog::Edit(form) => {
                let Some(colour) = form.colour().filter(|_| form.ready(&self.config.tags)) else {
                    return;
                };
                self.dialogs.pop();
                let tag = Tag {
                    name: form.new_name(),
                    colour,
                };
                let name = tag.name.clone();
                let old = form.old.clone();
                self.change_config(|config| {
                    let known = old
                        .as_ref()
                        .and_then(|old| config.tags.iter_mut().find(|known| known.name == *old));
                    match known {
                        Some(known) => *known = tag,
                        None => config.tags.push(tag),
                    }
                });
                if !form.paths.is_empty() {
                    self.effects
                        .push(Effect::Tag(form.paths, Change::Add(name.clone())));
                }
                if let Some(old) = form.old
                    && old != name
                    && form.on_files
                {
                    self.retag(Change::Rename {
                        from: old,
                        to: name,
                    });
                }
            }
            TagDialog::Remove { name, from_files } => {
                self.dialogs.pop();
                self.change_config(|config| config.tags.retain(|tag| tag.name != name));
                if from_files {
                    self.retag(Change::Remove(name));
                }
            }
        }
    }

    fn retag(&mut self, change: Change) {
        let (Change::Add(name) | Change::Remove(name) | Change::Rename { from: name, .. }) =
            &change;
        let mut known: Vec<PathBuf> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .flat_map(|pane| &pane.tags)
            .filter(|(_, tags)| tags.contains(name))
            .map(|(path, _)| path.clone())
            .collect();
        known.sort();
        known.dedup();
        self.start_job(JobSpec::Retag { change, known });
    }

    pub(super) fn follow_tag(&mut self, change: &Change) {
        let Change::Rename { from, to } = change else {
            return;
        };
        let old = Location::Tag(from.clone());
        let panes: Vec<PaneId> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| *pane.location() == old)
            .map(|pane| pane.id)
            .collect();
        for id in panes {
            self.navigate(id, Location::Tag(to.clone()));
        }
    }
}

pub fn title(change: &Change) -> String {
    match change {
        Change::Add(name) => format!("Add the tag “{}”", tags::label(name)),
        Change::Remove(name) => format!("Remove the tag “{}” from files", tags::label(name)),
        Change::Rename { from, to } => format!(
            "Rename the tag “{}” to “{}” on files",
            tags::label(from),
            tags::label(to)
        ),
    }
}

pub fn result(change: &Change, files: usize) -> String {
    let (Change::Add(name) | Change::Remove(name) | Change::Rename { from: name, .. }) = change;
    let name = tags::label(name);
    if files == 0 {
        return format!("No files with the tag “{name}” were found");
    }
    let items = count(files, "item", "items");
    match change {
        Change::Add(_) => format!("“{name}” was added to {items}"),
        Change::Remove(_) => format!("“{name}” was removed from {items}"),
        Change::Rename { to, .. } => {
            format!("“{name}” was renamed to “{}” on {items}", tags::label(to))
        }
    }
}
