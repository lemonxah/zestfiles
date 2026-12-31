use std::fs;
use std::path::{Component, Path, PathBuf};
use zestfiles::app::administrator;
use zestfiles::app::dialog::ModeChange;
use zestfiles::app::effect::{Effect, Env, JobSpec};
use zestfiles::app::errands::Errand;
use zestfiles::app::folder_icon::Task;
use zestfiles::app::message::DropAction;
use zestfiles_core::archive::Destination;
use zestfiles_core::folder_icons::Edit;
use zestfiles_core::nav::Location;
use zestfiles_core::trash::TrashItem;
use zestfiles_core::undo::{Change, Record};

#[derive(Debug, Default)]
struct Writes {
    files: Vec<PathBuf>,
    folders: Vec<PathBuf>,
}

impl Writes {
    fn files<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> Self {
        Self::both(paths, [])
    }

    fn both<'a>(
        files: impl IntoIterator<Item = &'a PathBuf>,
        folders: impl IntoIterator<Item = &'a PathBuf>,
    ) -> Self {
        Self {
            files: files.into_iter().cloned().collect(),
            folders: folders.into_iter().cloned().collect(),
        }
    }
}

enum Rule {
    Reads,
    Writes(Writes),
    Never,
}

fn trashed(items: &[TrashItem]) -> impl Iterator<Item = &PathBuf> {
    items
        .iter()
        .flat_map(|item| [&item.original, &item.file, &item.info])
}

fn modes(changes: &[ModeChange]) -> impl Iterator<Item = &PathBuf> {
    changes.iter().flat_map(|change| &change.paths)
}

fn recorded(record: &Record) -> Writes {
    let files = record.changes.iter().flat_map(|change| match change {
        Change::Created(path)
        | Change::Mode { path, .. }
        | Change::Group { path, .. }
        | Change::Tagged { path, .. }
        | Change::Made { path, .. }
        | Change::Removed { path, .. } => vec![path],
        Change::Copied { from, to } | Change::Moved { from, to } => vec![from, to],
        Change::Linked { link, .. } => vec![link],
        Change::Trashed(item) | Change::Restored(item) => {
            vec![&item.original, &item.file, &item.info]
        }
    });
    Writes::files(files)
}

fn unpacked(archive: &Path, destination: &Destination) -> Writes {
    let folder = match destination {
        Destination::Folder(folder) => folder.clone(),
        Destination::Here | Destination::OwnFolder => archive.parent().unwrap().to_path_buf(),
    };
    Writes::both([], [&folder])
}

fn administrator(task: &administrator::Task) -> Rule {
    match task {
        administrator::Task::Usual(spec) => job(spec),
        administrator::Task::Folder { parent, .. } | administrator::Task::File { parent, .. } => {
            Rule::Writes(Writes::both(&task.touched(), [parent]))
        }
        administrator::Task::Rename(_) | administrator::Task::Access(_) => {
            Rule::Writes(Writes::files(&task.touched()))
        }
    }
}

fn job(spec: &JobSpec) -> Rule {
    Rule::Writes(match spec {
        JobSpec::Transfer {
            action,
            sources,
            folder,
        } => match action {
            DropAction::Move => Writes::both(sources, [folder]),
            _ => Writes::both([], [folder]),
        },
        JobSpec::GoOn { items, folder, .. } => Writes::both(
            items
                .iter()
                .flat_map(|item| [&item.source].into_iter().chain(&item.target)),
            [folder],
        ),
        JobSpec::FillIn { folder, .. } => Writes::both([], [folder]),
        JobSpec::Retag { known: paths, .. }
        | JobSpec::Leftovers(paths)
        | JobSpec::Duplicate(paths)
        | JobSpec::Trash(paths)
        | JobSpec::Delete(paths) => Writes::files(paths),
        JobSpec::Restore(items) | JobSpec::Erase(items) => Writes::files(trashed(items)),
        JobSpec::Extract {
            archive,
            destination,
            ..
        } => unpacked(archive, destination),
        JobSpec::Compress { target, .. } => Writes::files([target]),
        JobSpec::Gather {
            parent, sources, ..
        } => Writes::both(sources, [parent]),
        JobSpec::Mode(changes) => Writes::files(modes(changes)),
        JobSpec::Group(change, changes) => Writes::files(change.paths.iter().chain(modes(changes))),
        JobSpec::Undo(record) | JobSpec::Redo(record) => recorded(record),
        JobSpec::Administrator(task) => return administrator(task),
        JobSpec::EmptyTrash | JobSpec::Unpack { .. } => return Rule::Reads,
        JobSpec::Download { .. } => return Rule::Never,
    })
}

fn errand(errand: &Errand) -> Rule {
    match errand {
        Errand::RenameFolder(path, name) => {
            Rule::Writes(Writes::files([path, &path.with_file_name(name)]))
        }
        Errand::ShowFile(path) => Rule::Writes(Writes::files([path])),
        Errand::RunLauncher(..) | Errand::OpenAddress(..) => Rule::Never,
        Errand::CheckMenu { .. }
        | Errand::Paste { .. }
        | Errand::CheckParents { .. }
        | Errand::ShowLaunchers(..)
        | Errand::ReadLauncher(_)
        | Errand::RemoveRecent(_)
        | Errand::MoveRecent(_)
        | Errand::ClearRecent => Rule::Reads,
    }
}

fn rule(effect: &Effect) -> Rule {
    match effect {
        Effect::Job { spec, .. } => job(spec),
        Effect::Errand(wanted) => errand(wanted),
        Effect::NewFolder { parent, name, .. } | Effect::NewFile { parent, name, .. } => {
            Rule::Writes(Writes::both([&parent.join(name)], [parent]))
        }
        Effect::PutBack(paths) => Rule::Writes(Writes::files(paths)),
        Effect::Rename { path, name, .. } => {
            Rule::Writes(Writes::files([path, &path.with_file_name(name)]))
        }
        Effect::BulkRename(previews) => {
            let paths: Vec<PathBuf> = previews
                .iter()
                .flat_map(|item| [item.path.clone(), item.path.with_file_name(&item.new)])
                .collect();
            Rule::Writes(Writes::files(&paths))
        }
        Effect::Tag(paths, _) => Rule::Writes(Writes::files(paths)),
        Effect::FolderIcon(task) => match task.as_ref() {
            Task::Change(
                Edit::Icon(paths, _)
                | Edit::Picture(paths, _)
                | Edit::Reset(paths)
                | Edit::Deleted(paths),
            ) => Rule::Writes(Writes::files(paths)),
            Task::Change(Edit::Moved(_))
            | Task::Load
            | Task::Offer(_)
            | Task::List(..)
            | Task::Describe { .. } => Rule::Reads,
        },
        Effect::Shell { .. }
        | Effect::Terminal(..)
        | Effect::Execute(..)
        | Effect::RunAction { .. }
        | Effect::Open(..)
        | Effect::OpenWith(..)
        | Effect::NewWindow(_)
        | Effect::MoveTab(..)
        | Effect::Attention(_)
        | Effect::Wallpaper { .. }
        | Effect::Mount(..)
        | Effect::Unmount(_)
        | Effect::Eject(_)
        | Effect::Unlock(..)
        | Effect::Connect { .. }
        | Effect::MountImage(..)
        | Effect::MountShare(..)
        | Effect::Disconnect(_)
        | Effect::Discover
        | Effect::Defaults { .. }
        | Effect::Role { .. }
        | Effect::KeepAwake(_)
        | Effect::Notify { .. }
        | Effect::Drives(_)
        | Effect::Secrets(_) => Rule::Never,
        Effect::Focus(_)
        | Effect::SelectText(..)
        | Effect::FocusNext(_)
        | Effect::FocusArea(_)
        | Effect::FocusBar(_)
        | Effect::OfferFocus(_)
        | Effect::UnlessTyping(_)
        | Effect::Scroll(..)
        | Effect::ScrollTo(..)
        | Effect::ScrollBy(..)
        | Effect::Locate { .. }
        | Effect::StartDrag(_)
        | Effect::AcceptDrop(_)
        | Effect::Window { .. }
        | Effect::Exit
        | Effect::RefreshTurns
        | Effect::List { .. }
        | Effect::Branch { .. }
        | Effect::Watch(_)
        | Effect::Repository { .. }
        | Effect::Counts { .. }
        | Effect::Tags { .. }
        | Effect::Search { .. }
        | Effect::Recheck(_)
        | Effect::Relook(_)
        | Effect::Space(_)
        | Effect::Duplicates(_)
        | Effect::Compare(_)
        | Effect::Versions(..)
        | Effect::LoadSearches
        | Effect::ChangeSearches(_)
        | Effect::Complete { .. }
        | Effect::Read(_)
        | Effect::Thumbnails(_)
        | Effect::Preview(..)
        | Effect::ReadMedia { .. }
        | Effect::SetDefault(..)
        | Effect::QuickLook(_)
        | Effect::CopyFiles(_)
        | Effect::CopyText(_)
        | Effect::ReadClipboard { .. }
        | Effect::ClearClipboard
        | Effect::LoadConfig
        | Effect::SaveConfig(_)
        | Effect::LoadTheme(_)
        | Effect::LoadIcons(_)
        | Effect::LoadApps
        | Effect::LoadPlaces
        | Effect::LoadDevices
        | Effect::LoadShares
        | Effect::SaveBookmarks(..)
        | Effect::SaveSession(_)
        | Effect::CheckChoice(..)
        | Effect::SweepArchives
        | Effect::Tree(..)
        | Effect::CountTrash
        | Effect::OldTrash { .. }
        | Effect::LoadSupport
        | Effect::ListFolders(..)
        | Effect::Totals(..)
        | Effect::Details(..)
        | Effect::Facts(..)
        | Effect::Checksums(..)
        | Effect::PreferencesLists
        | Effect::ImportThunar
        | Effect::Lookup(..) => Rule::Reads,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Run,
    Skip,
    Outside,
}

#[derive(Clone, Debug)]
pub struct Fence {
    root: PathBuf,
    home: PathBuf,
}

impl Fence {
    pub fn new(env: &Env, folder: &Path) -> Self {
        let root = fs::canonicalize(folder).unwrap();
        let archives = env.archives.folder().to_path_buf();
        let icons = env.folder_icons.file();
        let mut own = vec![
            &env.home,
            &env.config_file,
            &env.themes,
            &env.session_file,
            &env.bookmarks_file,
            &env.recent_file,
            &env.mimeapps_file,
            &env.thunar_file,
            &env.templates,
            &env.curl,
            &env.thumbnailer.cache,
            &archives,
            &icons,
        ];
        let trash = env.trash.folders();
        own.extend(&trash);
        for path in own {
            assert!(
                path.starts_with(&root),
                "{} is outside of the test",
                path.display()
            );
        }
        assert!(!env.system, "a walk never uses the real system");
        Self {
            root,
            home: env.home.clone(),
        }
    }

    pub fn holds(&self, path: &Path) -> bool {
        let plain = path
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
        let above = path
            .ancestors()
            .find_map(|part| fs::canonicalize(part).ok());
        plain
            && path.starts_with(&self.root)
            && path != self.root
            && above.is_some_and(|above| above.starts_with(&self.root))
    }

    pub fn verdict(&self, effect: &Effect) -> Verdict {
        let read: Vec<&Path> = match effect {
            Effect::Totals(paths, _) => paths.iter().map(PathBuf::as_path).collect(),
            Effect::Tree(folder, _) | Effect::ListFolders(folder, _) => vec![folder],
            Effect::Complete { text, .. } if text.starts_with('/') => vec![Path::new(text)],
            _ => Vec::new(),
        };
        if !read.iter().all(|path| self.holds(path)) {
            return Verdict::Skip;
        }
        match rule(effect) {
            Rule::Reads => Verdict::Run,
            Rule::Never => Verdict::Skip,
            Rule::Writes(Writes { files, folders }) => {
                let files = files
                    .iter()
                    .all(|path| self.holds(path) && !self.home.starts_with(path));
                if files && folders.iter().all(|path| self.holds(path)) {
                    Verdict::Run
                } else {
                    Verdict::Outside
                }
            }
        }
    }

    pub fn may_show(&self, location: &Location) -> bool {
        match location {
            Location::Path(path) => path.starts_with(&self.home),
            Location::Archive { file, .. } => self.holds(file),
            _ => true,
        }
    }
}

#[test]
fn nothing_outside_of_the_test_is_changed_by_a_walk() {
    let mut screen = crate::support::Screen::new();
    let fence = Fence::new(&screen.app.env, screen.folder.path());
    let (home, root) = (screen.home(), screen.home().parent().unwrap().to_path_buf());
    let elsewhere = tempfile::TempDir::new().unwrap();
    let away = fs::canonicalize(elsewhere.path()).unwrap();
    std::os::unix::fs::symlink(&away, home.join("door")).unwrap();
    let inside = home.join("alpha.txt");
    let outside = [
        PathBuf::from("/"),
        away.clone(),
        away.join("file"),
        root.clone(),
        root.parent().unwrap().to_path_buf(),
        home.clone(),
        home.join("../../file"),
        home.join("door/file"),
        home.join("door"),
    ];
    let moved = |source: &Path, folder: &Path| JobSpec::Transfer {
        action: DropAction::Move,
        sources: vec![source.to_path_buf()],
        folder: folder.to_path_buf(),
    };
    let mut specs = Vec::new();
    for path in &outside {
        let paths = vec![inside.clone(), path.clone()];
        specs.extend([
            JobSpec::Trash(paths.clone()),
            JobSpec::Delete(paths.clone()),
            JobSpec::Duplicate(paths),
            moved(path, &home),
        ]);
    }
    specs.extend([moved(&inside, &away), moved(&inside, &home.join("door"))]);
    let allowed = [
        JobSpec::Trash(vec![inside.clone()]),
        JobSpec::Delete(vec![home.join("Documents/letter.txt")]),
        moved(&inside, &home),
    ];
    let mut verdict = |spec: JobSpec| {
        screen.app.start_job(spec.clone());
        let effects = screen.app.take_effects();
        let jobs = effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Job { .. }));
        let verdicts: Vec<Verdict> = jobs.map(|effect| fence.verdict(effect)).collect();
        assert_eq!(verdicts.len(), 1);
        verdicts[0]
    };
    for spec in specs {
        assert_eq!(verdict(spec.clone()), Verdict::Outside, "{spec:?}");
    }
    for spec in allowed {
        assert_eq!(verdict(spec.clone()), Verdict::Run, "{spec:?}");
    }
    let named = |name: &str| Effect::NewFolder {
        pane: screen.app.pane().id,
        parent: home.clone(),
        name: name.into(),
    };
    assert_eq!(fence.verdict(&named("new")), Verdict::Run);
    assert_eq!(fence.verdict(&named("/new")), Verdict::Outside);
    assert_eq!(fence.verdict(&named("../../new")), Verdict::Outside);
    assert!(inside.exists() && away.exists());
}
