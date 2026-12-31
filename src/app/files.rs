use super::dialog::{
    BulkRename, ChooseFolder, ChooseFor, Compress, Confirm, Dialog, NewItem, NewKind,
    OpenWithDialog, RenameForm, list_row,
};
use super::effect::{Effect, JobSpec};
use super::lookups::{Lookup, Next, Origin, Purpose};
use super::message::{DropAction, OpenIn, PaneId};
use super::opening::offered;
use super::pane::InlineRename;
use super::{App, Drag, Thumb, ToastKind, ids};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use zestfiles_core::actions::Action;
use zestfiles_core::apps::App as Program;
use zestfiles_core::archive::{self, Destination, Format};
use zestfiles_core::clipboard::{Contents, Files};
use zestfiles_core::config::Executables;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::{Entry, rename, thumbs};

const THUMB_LIMIT: usize = 4000;

pub fn runnable(entry: &Entry) -> bool {
    entry.is_executable()
        && (matches!(
            entry.mime.as_ref(),
            "application/x-executable"
                | "application/x-sharedlib"
                | "application/x-pie-executable"
                | "application/x-shellscript"
                | "text/x-shellscript"
                | "text/x-csh"
                | "application/vnd.appimage"
                | "application/x-iso9660-appimage"
                | "text/x-python"
                | "text/x-python3"
                | "application/x-perl"
                | "application/x-ruby"
                | "application/octet-stream"
        ) || entry.extension().is_none())
}

impl App {
    pub fn open_paths(&mut self, paths: &[PathBuf]) {
        let from = Origin::pane(self.pane());
        self.read_entries(
            paths,
            if self.chooser.is_some() {
                Purpose::Choose(from)
            } else {
                Purpose::Open {
                    from,
                    agreed: false,
                }
            },
        );
    }

    pub(super) fn open_entries(&mut self, entries: Vec<Entry>, from: Origin) {
        if self.open_inside(&entries, &from) {
            return;
        }
        let (folders, files): (Vec<Entry>, Vec<Entry>) =
            entries.into_iter().partition(Entry::is_dir);
        if files.len() == 1 && folders.is_empty() && runnable(&files[0]) {
            match self.config.behaviour.executables {
                Executables::Ask => {
                    self.dialogs.push(Dialog::Executable(files[0].path.clone()));
                    return;
                }
                Executables::Run => {
                    self.effects
                        .push(Effect::Execute(files[0].path.clone(), None));
                    return;
                }
                Executables::Open => {}
            }
        }
        let folders = folders.into_iter().map(|entry| entry.path).collect();
        self.sort_archives(files, Next::Open { from, folders });
    }

    pub(super) fn open_files(&mut self, files: Vec<Entry>) {
        if !files.is_empty() {
            self.effects.push(Effect::Open(
                files
                    .into_iter()
                    .map(|entry| (entry.path, entry.mime.to_string()))
                    .collect(),
                self.apps.clone(),
                self.config.behaviour.terminal.clone(),
            ));
        }
    }

    pub fn open_selected(&mut self, open: OpenIn) {
        let selected: Vec<(PathBuf, bool)> = self
            .pane()
            .selected()
            .into_iter()
            .map(|entry| (entry.path.clone(), entry.is_dir()))
            .collect();
        if open == OpenIn::Here {
            let paths: Vec<PathBuf> = selected.into_iter().map(|(path, _)| path).collect();
            self.open_paths(&paths);
            return;
        }
        let folders: Vec<PathBuf> = selected
            .iter()
            .filter(|(_, folder)| *folder)
            .map(|(path, _)| path.clone())
            .collect();
        if self.asks_places(open, &folders) {
            return;
        }
        for (path, folder) in selected {
            if folder {
                self.open_behind(open, Location::Path(path));
            }
        }
    }

    pub fn start_rename(&mut self) {
        let entries: Vec<Entry> = self.pane().selected().into_iter().cloned().collect();
        if !self.pane().trashed.is_empty() {
            return;
        }
        match entries.as_slice() {
            [] => {}
            [entry] => {
                let length = match entry.extension() {
                    Some(extension) if !entry.is_dir() => {
                        entry.name.chars().count() - extension.chars().count() - 1
                    }
                    _ => entry.name.chars().count(),
                };
                let id = self.pane().id;
                self.pane_mut().rename = Some(InlineRename {
                    path: entry.path.clone(),
                    text: entry.name.clone(),
                });
                self.scroll_to_cursor(id);
                self.effects
                    .push(Effect::SelectText(ids::rename(id), length));
            }
            _ => {
                let pane = self.pane();
                let paths = entries.iter().map(|entry| entry.path.clone()).collect();
                if self.env.outside.near(paths).len() == entries.len() {
                    self.rename_several(entries, None);
                } else if pane.lists_everything() {
                    let known = pane.entries.iter().map(|entry| entry.path.clone());
                    let known = known.collect();
                    self.rename_several(entries, Some(known));
                } else {
                    self.look_up(Lookup::Siblings(entries));
                }
            }
        }
    }

    pub(super) fn rename_several(&mut self, entries: Vec<Entry>, known: Option<HashSet<PathBuf>>) {
        let mut dialog = BulkRename {
            known,
            entries,
            form: RenameForm::default(),
            previews: Vec::new(),
            problem: None,
            found: Default::default(),
            asked: Default::default(),
        };
        self.dialog_control = Default::default();
        refresh_rename(&mut dialog);
        self.dialogs.push(Dialog::BulkRename(Box::new(dialog)));
        self.effects.push(Effect::Focus(ids::dialog()));
    }

    pub fn finish_rename(&mut self, id: PaneId) {
        let Some(rename) = self.find_pane_mut(id).and_then(|pane| pane.rename.take()) else {
            return;
        };
        let unchanged = zestfiles_core::entry::display_name(&rename.path) == rename.text;
        if unchanged || rename.text.is_empty() {
            return;
        }
        let hold = self.find_pane(id).and_then(|pane| pane.hold.as_ref());
        let path = match hold {
            Some(hold) => hold.before_renaming(&rename.path),
            None => rename.path,
        };
        if self.renamed_as_administrator(vec![(path.clone(), rename.text.clone())]) {
            return;
        }
        self.renaming += 1;
        self.effects.push(Effect::Rename {
            pane: id,
            path,
            name: rename.text,
        });
    }

    pub(super) fn commit_rename(&mut self, id: PaneId) {
        if self.find_pane(id).is_some_and(|pane| pane.rename.is_some()) {
            self.finish_rename(id);
        }
    }

    pub fn writable_folder(&mut self) -> Option<PathBuf> {
        let pane = self.pane();
        let folder = pane
            .folder()
            .filter(|_| !pane.searches_elsewhere())
            .map(Path::to_path_buf);
        let Some(folder) = folder else {
            self.toast(ToastKind::Error, "Files cannot be added here");
            return None;
        };
        if !pane.can_change() {
            self.toast_read_only(super::access::read_only(&folder));
            return None;
        }
        Some(folder)
    }

    pub fn new_item(&mut self, kind: NewKind) {
        let parent = match kind {
            NewKind::FolderWithSelection => self.receiving_folder(Command::NewFolderWithSelection),
            _ => self.writable_folder(),
        };
        let Some(parent) = parent else {
            return;
        };
        let sources = match kind {
            NewKind::FolderWithSelection => self.pane().selected_paths(),
            _ => Vec::new(),
        };
        if kind == NewKind::FolderWithSelection && sources.is_empty() {
            return;
        }
        self.new_item_in(parent, kind, sources);
    }

    pub(super) fn new_item_in(&mut self, parent: PathBuf, kind: NewKind, sources: Vec<PathBuf>) {
        let pane = self.pane();
        if pane.folder() == Some(&parent) && pane.lists_everything() {
            let name = zestfiles_core::ops::free_name_among(kind.suggestion(), pane.roots());
            self.name_new_item(parent, kind, sources, name);
        } else {
            self.look_up(Lookup::Name {
                parent,
                kind,
                sources,
            });
        }
    }

    pub(super) fn name_new_item(
        &mut self,
        parent: PathBuf,
        kind: NewKind,
        sources: Vec<PathBuf>,
        name: String,
    ) {
        let length = match kind {
            NewKind::File => name.chars().count() - 4,
            _ => usize::MAX,
        };
        self.dialogs.push(Dialog::New(NewItem {
            pane: self.pane().id,
            kind,
            parent,
            name,
            sources,
            problem: None,
            busy: false,
        }));
        self.effects.push(Effect::SelectText(ids::dialog(), length));
    }

    pub fn new_from_template(&mut self, template: PathBuf) {
        let Some(parent) = self.writable_folder() else {
            return;
        };
        let name = zestfiles_core::entry::display_name(&template);
        self.create(Effect::NewFile {
            pane: self.pane().id,
            parent,
            name,
            template: Some(template),
            contents: None,
        });
    }

    pub fn copy_selection(&mut self, cut: bool) {
        let paths = self.pane().selected_paths();
        if paths.is_empty() || (cut && !self.pane().trashed.is_empty()) {
            return;
        }
        let files = Files { paths, cut };
        self.clipboard = Some(files.clone());
        self.effects.push(Effect::CopyFiles(files));
    }

    pub fn paste(&mut self, link: bool) {
        if self.waits_for_copies() {
            return;
        }
        if let Some(folder) = self.writable_folder() {
            self.effects.push(Effect::ReadClipboard {
                pane: self.pane().id,
                folder,
                link,
            });
        }
    }

    pub(super) fn pasted_into(
        &mut self,
        id: PaneId,
        folder: PathBuf,
        link: bool,
        contents: Option<Contents>,
    ) {
        match contents {
            None => self.toast(ToastKind::Info, "The clipboard is empty"),
            Some(Contents::Files(files))
                if link && files.paths.iter().any(|path| self.is_copy(path)) =>
            {
                self.toast(
                    ToastKind::Error,
                    "Items copied from an archive cannot be linked. Paste them instead",
                );
            }
            Some(Contents::Files(files)) => {
                let action = match (link, files.cut) {
                    (true, _) => DropAction::Link,
                    (_, true) => DropAction::Move,
                    _ => DropAction::Copy,
                };
                let job = self.start_job(JobSpec::Transfer {
                    action,
                    sources: files.paths,
                    folder,
                });
                if action == DropAction::Move
                    && let Some(job) = self.jobs.iter_mut().find(|known| known.id == job)
                {
                    job.clears_clipboard = true;
                }
            }
            Some(_) if link => {
                self.toast(ToastKind::Info, "The clipboard holds no files");
            }
            Some(Contents::Image { extension, bytes }) => {
                self.create(Effect::NewFile {
                    pane: id,
                    parent: folder,
                    name: format!("Pasted image.{extension}"),
                    template: None,
                    contents: Some(bytes),
                });
            }
            Some(Contents::Text(text)) => {
                self.create(Effect::NewFile {
                    pane: id,
                    parent: folder,
                    name: "Pasted text.txt".into(),
                    template: None,
                    contents: Some(text.into_bytes()),
                });
            }
        }
    }

    pub fn trash_selection(&mut self) {
        let paths = self.pane().selected_paths();
        if paths.is_empty() {
            return;
        }
        if !self.pane().trashed.is_empty() {
            self.delete_selection();
        } else if self.config.behaviour.confirm_trash {
            self.dialogs.push(Dialog::Confirm(Confirm::Trash(paths)));
        } else {
            self.start_job(JobSpec::Trash(paths));
        }
    }

    pub fn delete_selection(&mut self) {
        let paths = self.pane().selected_paths();
        if paths.is_empty() {
            return;
        }
        let items: Vec<_> = paths
            .iter()
            .filter_map(|path| self.pane().trashed.get(path).cloned())
            .collect();
        match (self.config.behaviour.confirm_delete, items.is_empty()) {
            (true, true) => self.dialogs.push(Dialog::Confirm(Confirm::Delete(paths))),
            (true, false) => self.dialogs.push(Dialog::Confirm(Confirm::Erase(items))),
            (false, true) => {
                self.start_job(JobSpec::Delete(paths));
            }
            (false, false) => {
                self.start_job(JobSpec::Erase(items));
            }
        }
    }

    pub fn selected_archives(&self) -> Vec<PathBuf> {
        self.archives_among(&self.pane().selected())
    }

    pub(super) fn archives_among(&self, selected: &[&Entry]) -> Vec<PathBuf> {
        let files: Vec<PathBuf> = selected
            .iter()
            .filter(|entry| !entry.is_dir())
            .map(|entry| entry.path.clone())
            .collect();
        let near: HashSet<PathBuf> = self.env.outside.near(files.clone()).into_iter().collect();
        files
            .into_iter()
            .filter(|path| {
                if near.contains(path) {
                    archive::detect(path).is_some()
                } else {
                    archive::is_named(path)
                }
            })
            .collect()
    }

    pub(super) fn first_part(&self, archive: PathBuf) -> PathBuf {
        let volume = archive::first_volume(&archive);
        if self.is_file(&volume) {
            volume
        } else {
            archive
        }
    }

    fn is_file(&self, path: &Path) -> bool {
        match self.pane().find(path) {
            Some(entry) => !entry.is_dir(),
            None => !self.env.outside.is_remote(path) && path.is_file(),
        }
    }

    pub fn extract(&mut self, archives: Vec<PathBuf>, destination: &Destination) {
        self.start_extracting(archives, destination, false);
    }

    pub(super) fn extract_and_trash(&mut self, archives: Vec<PathBuf>) {
        self.start_extracting(archives, &Destination::Here, true);
    }

    fn start_extracting(&mut self, archives: Vec<PathBuf>, destination: &Destination, trash: bool) {
        let mut first: Vec<PathBuf> = Vec::new();
        for archive in archives {
            let archive = self.first_part(archive);
            if !first.contains(&archive) {
                first.push(archive);
            }
        }
        for archive in first {
            self.start_job(JobSpec::Extract {
                password: self.env.archives.password(&archive),
                archive,
                destination: destination.clone(),
                trash,
            });
        }
    }

    pub fn open_compress(&mut self) {
        let sources = self.pane().selected_paths();
        let Some(folder) = self.receiving_folder(Command::Compress) else {
            return;
        };
        let name = match sources.as_slice() {
            [] => return,
            [one] => {
                if self.pane().find(one).is_some_and(Entry::is_dir) {
                    zestfiles_core::entry::display_name(one)
                } else {
                    one.file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_default()
                }
            }
            _ => zestfiles_core::entry::display_name(&folder),
        };
        self.dialogs.push(Dialog::Compress(Compress {
            sources,
            folder,
            name: if name == "/" { "Archive".into() } else { name },
            format: Format::Zip,
            level: 6,
            password: String::new(),
            repeated: String::new(),
            shown: false,
            problem: None,
        }));
        self.effects
            .push(Effect::SelectText(ids::dialog(), usize::MAX));
    }

    pub fn choose_folder(&mut self, purpose: ChooseFor) {
        let folder = self
            .beside(self.pane())
            .unwrap_or_else(|| self.env.home.clone());
        self.effects.push(Effect::ListFolders(
            folder.clone(),
            self.config.view.show_hidden,
        ));
        self.dialogs
            .push(Dialog::Choose(ChooseFolder::new(purpose, folder)));
    }

    pub fn open_with(&mut self, paths: Vec<PathBuf>) {
        if self.choose_program_inside(&paths) {
            return;
        }
        let Some(first) = paths.first() else {
            return;
        };
        let mime = if self.env.outside.is_remote(first) {
            let name = zestfiles_core::entry::display_name(first);
            let kind = zestfiles_core::entry::Kind::File;
            let entry = self.pane().find(first).map(|entry| entry.mime.clone());
            entry.unwrap_or_else(|| zestfiles_core::mime::for_name(&name, kind))
        } else {
            zestfiles_core::mime::for_path(first)
        }
        .to_string();
        self.dialogs.push(Dialog::OpenWith(OpenWithDialog {
            selected: self.first_choice(&mime),
            paths,
            mime,
            filter: String::new(),
            make_default: false,
            command: String::new(),
            clicked: None,
        }));
        self.effects.push(Effect::Focus(ids::dialog()));
    }

    pub fn offered_apps(&self, dialog: &OpenWithDialog) -> (Vec<&Program>, Vec<&Program>) {
        let filter = dialog.filter.to_lowercase();
        let words: Vec<&str> = filter.split_whitespace().collect();
        let wanted = |app: &&Program| {
            let text = format!("{}\n{}\n{}", app.name, app.comment, app.exec).to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        let known: Vec<&Program> = self
            .apps
            .for_mime(&dialog.mime)
            .into_iter()
            .enumerate()
            .filter(|(index, app)| *index == 0 || !app.no_display)
            .map(|(_, app)| app)
            .filter(|app| offered(&dialog.mime, app))
            .collect();
        let others = self
            .apps
            .visible()
            .into_iter()
            .filter(|app| known.iter().all(|other| other.id != app.id))
            .filter(|app| offered(&dialog.mime, app))
            .filter(wanted)
            .collect();
        (known.into_iter().filter(wanted).collect(), others)
    }

    fn offered_rows(&self, dialog: &OpenWithDialog) -> Vec<Option<String>> {
        let (known, others) = self.offered_apps(dialog);
        let mut rows = Vec::new();
        for apps in [known, others] {
            if !apps.is_empty() {
                rows.push(None);
                rows.extend(apps.iter().map(|app| Some(app.id.clone())));
            }
        }
        rows
    }

    pub(super) fn step_app(&mut self, by: i32) {
        let Some(Dialog::OpenWith(open)) = self.dialogs.last() else {
            return;
        };
        let rows = self.offered_rows(open);
        let places: Vec<usize> = (0..rows.len())
            .filter(|index| rows[*index].is_some())
            .collect();
        let current = places
            .iter()
            .position(|index| rows[*index].is_some() && rows[*index] == open.selected);
        let last = places.len().saturating_sub(1) as i32;
        let next = current.map_or(0, |current| (current as i32 + by).clamp(0, last)) as usize;
        let Some(row) = places.get(next).copied() else {
            return;
        };
        let above = row.saturating_sub(2) as f32;
        self.effects.push(Effect::ScrollTo(
            ids::dialog_list(),
            above * list_row(self.style.size),
        ));
        if let Some(Dialog::OpenWith(open)) = self.dialogs.last_mut() {
            open.selected.clone_from(&rows[row]);
            open.command.clear();
        }
    }

    pub(super) fn filter_apps(&mut self, filter: String) {
        let Some(Dialog::OpenWith(open)) = self.dialogs.last_mut() else {
            return;
        };
        open.filter = filter;
        let open = open.clone();
        let mut rows = self.offered_rows(&open);
        if !rows.contains(&open.selected) || open.selected.is_none() {
            let first = rows.iter_mut().find_map(Option::take);
            if let Some(Dialog::OpenWith(open)) = self.dialogs.last_mut() {
                open.selected = first;
            }
        }
        self.effects.push(Effect::ScrollTo(ids::dialog_list(), 0.0));
    }

    pub fn run_action(&mut self, action: Box<Action>) {
        let selection: Vec<Entry> = self.pane().selected().into_iter().cloned().collect();
        let references: Vec<&Entry> = selection.iter().collect();
        if !action.applies(&references) || self.refuses_action() {
            return;
        }
        let folder = self
            .pane()
            .folder()
            .map_or_else(|| self.env.home.clone(), Path::to_path_buf);
        self.effects.push(Effect::RunAction {
            action,
            folder,
            selection,
            terminal: self.config.behaviour.terminal.clone(),
        });
    }

    pub fn terminal_folder(&self) -> PathBuf {
        let pane = self.pane();
        match pane.selected().as_slice() {
            [entry] if entry.is_dir() => entry.path.clone(),
            [entry] if pane.is_asking() => entry
                .path
                .parent()
                .map_or_else(|| self.env.home.clone(), Path::to_path_buf),
            _ => pane
                .folder()
                .map_or_else(|| self.env.home.clone(), Path::to_path_buf),
        }
    }

    pub(super) fn thumbs_changed(&mut self, id: PaneId, entries: &[Entry]) {
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        let known = pane.by_path();
        let changed: Vec<PathBuf> = entries
            .iter()
            .filter(|entry| self.thumbs.contains_key(&entry.path))
            .filter(|entry| {
                known
                    .get(entry.path.as_path())
                    .is_none_or(|old| old.modified != entry.modified || old.size != entry.size)
            })
            .map(|entry| entry.path.clone())
            .collect();
        for path in changed {
            self.thumbs.remove(&path);
        }
    }

    pub(super) fn request_thumbnails(&mut self) {
        if !self.config.view.thumbnails {
            return;
        }
        if self.thumbs.len() > THUMB_LIMIT {
            self.thumbs.clear();
        }
        let limit = self.config.view.thumbnail_limit_mb.saturating_mul(1 << 20);
        let mut wanted = Vec::new();
        for pane in &self.tab().panes {
            if matches!(pane.location(), Location::Archive { .. }) {
                continue;
            }
            if !self.config.view.remote_thumbnails
                && pane
                    .folder()
                    .is_some_and(|folder| self.env.outside.is_remote(folder))
            {
                continue;
            }
            let geometry = pane.geometry(&self.config);
            let size = thumbs::Size::for_pixels(
                (pane.zoom as f32 * self.config.appearance.scale).ceil() as u32,
            );
            let shown = geometry.visible(pane.offset, pane.viewport.height);
            let inside = shown
                .iter()
                .filter_map(|index| pane.entry(*index))
                .flat_map(|entry| self.pictures_inside(pane, entry));
            for entry in shown
                .iter()
                .filter_map(|index| pane.entry(*index))
                .chain(inside)
            {
                if entry.is_dir()
                    || entry.size == 0
                    || entry.size > limit
                    || matches!(
                        self.thumbs.get(&entry.path),
                        Some(Thumb::Ready(..) | Thumb::Missing)
                    )
                    || !self.env.thumbnailer.supports(&entry.mime)
                {
                    continue;
                }
                wanted.push((entry.clone(), size));
            }
        }
        if let Some(Dialog::Conflict { conflict, .. }) = self.dialogs.last() {
            for entry in [&conflict.source, &conflict.target] {
                let known = matches!(
                    self.thumbs.get(&entry.path),
                    Some(Thumb::Ready(..) | Thumb::Missing)
                );
                if !known
                    && !entry.is_dir()
                    && (1..=limit).contains(&entry.size)
                    && self.env.thumbnailer.supports(&entry.mime)
                {
                    wanted.push((entry.clone(), thumbs::Size::Normal));
                }
            }
        }
        if !self.config.view.remote_thumbnails {
            let paths = wanted.iter().map(|(entry, _)| entry.path.clone()).collect();
            let near: HashSet<PathBuf> = self.env.outside.near(paths).into_iter().collect();
            wanted.retain(|(entry, _)| near.contains(&entry.path));
        }
        for (entry, _) in &wanted {
            self.thumbs.insert(entry.path.clone(), Thumb::Waiting);
        }
        self.effects.push(Effect::Thumbnails(wanted));
    }

    pub fn dragging(&self) -> Option<&Drag> {
        self.drag.as_ref().filter(|drag| drag.own)
    }

    pub fn is_cut(&self, path: &Path) -> bool {
        self.clipboard
            .as_ref()
            .is_some_and(|files| files.cut && files.paths.iter().any(|cut| cut == path))
    }
}

pub(super) fn refresh_rename(dialog: &mut BulkRename) {
    let (entries, rules) = (&dialog.entries, [dialog.form.rule()]);
    let (part, found) = (dialog.form.part, &dialog.found);
    let previews = match &dialog.known {
        Some(known) => rename::preview_among(known, entries, &rules, part, found),
        None => rename::preview_with(entries, &rules, part, found),
    };
    match previews {
        Ok(previews) => {
            dialog.previews = previews;
            dialog.problem = None;
        }
        Err(error) => dialog.problem = Some(error.to_string()),
    }
}
