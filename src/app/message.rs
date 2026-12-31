use crate::app::again::GoOn;
use crate::app::bookmarks::Place;
use crate::app::chooser::ChooserMessage;
use crate::app::compare::CompareMessage;
use crate::app::dialog::DialogMessage;
use crate::app::drives::DriveMessage;
use crate::app::duplicates::DuplicatesMessage;
use crate::app::errands::Report;
use crate::app::finder::FinderMessage;
use crate::app::folder_icon::FolderIconMessage;
use crate::app::folders::FolderMessage;
use crate::app::hidden::HiddenMessage;
use crate::app::leftovers::LeftoverMessage;
use crate::app::lookups::LookupMessage;
use crate::app::menu::MenuMessage;
use crate::app::pane::SearchForm;
use crate::app::quick_look::QuickLookMessage;
use crate::app::relook::Relooked;
use crate::app::signin::SecretMessage;
use crate::app::space::SpaceMessage;
use crate::app::views::ViewsMessage;
use crate::app::web_drop::WebDropMessage;
use crate::app::windows::WindowMessage;
use crate::ui::pointer::Pointer;
use iced::keyboard::{Key, Modifiers};
use iced::{Point, Rectangle, Size};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestfiles_core::actions::Action;
use zestfiles_core::apps::Apps;
use zestfiles_core::clipboard::Contents;
use zestfiles_core::config::{Column, Config, Section, ViewMode};
use zestfiles_core::devices::{Device, Usage};
use zestfiles_core::icons::IconTheme;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::network::{Host, Share, Support};
use zestfiles_core::ops::{Again, Conflict, Decision, OnFailure, Question};
use zestfiles_core::places::Bookmark;
use zestfiles_core::preview::Preview;
use zestfiles_core::search::{Hit, Outcome, Query, SavedSearch};
use zestfiles_core::theme::Theme;
use zestfiles_core::trash::TrashItem;
use zestfiles_core::undo::{Change, Record};
use zestfiles_core::vcs::Repository;
use zestfiles_core::view::{GroupKey, SortKey};
use zestfiles_core::web::SentPicture;
use zestfiles_core::{Entry, Error, Progress};

pub type PaneId = u64;
pub type JobId = u64;
pub type Generation = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    PasswordNeeded,
    WrongPassword,
    Cancelled,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub text: String,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self {
            kind: match &error {
                Error::PasswordNeeded => FailureKind::PasswordNeeded,
                Error::WrongPassword => FailureKind::WrongPassword,
                Error::Cancelled => FailureKind::Cancelled,
                _ => FailureKind::Other,
            },
            text: error.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenIn {
    Here,
    Pane(PaneId),
    NewTab,
    OtherPane,
    NewWindow,
}

#[derive(Clone, Debug)]
pub enum Message {
    Nothing,
    Command(Command),
    Here(Command),
    Key {
        key: Key,
        modified: Key,
        modifiers: Modifiers,
        text: Option<String>,
        held: bool,
    },
    Modifiers(Modifiers),
    Resized(Size),
    Focused(bool),
    CloseRequested,
    ListClosed,
    Opened(iced::window::Id),
    From(iced::window::Id, Box<Message>),
    CloseNow,
    KeepRunning,
    ShowFiles,
    Tick,
    Go(OpenIn, Location),
    MountImage(PathBuf),
    GoInput(PaneId, String),
    OpenPaths(Vec<PathBuf>),
    OpenWith {
        app: String,
        paths: Vec<PathBuf>,
    },
    RunAction(Box<Action>),
    NewFromTemplate(PathBuf),
    SetViewDefault,
    KeepOldTrash,
    ToggleTag(String),
    Restore(Vec<TrashItem>),
    Erase(Vec<TrashItem>),
    ShowContaining(PathBuf),
    CopyText(String),
    Folder(FolderMessage),
    Pane(PaneId, PaneMessage),
    Tab(TabMessage),
    Window(WindowMessage),
    QuickLook(QuickLookMessage),
    FolderIcon(FolderIconMessage),
    WebDrop(WebDropMessage),
    Views(ViewsMessage),
    Space(PaneId, SpaceMessage),
    Duplicates(PaneId, DuplicatesMessage),
    Compare(u64, CompareMessage),
    MapFolder(PathBuf),
    Sidebar(SidebarMessage),
    Dialog(DialogMessage),
    Menu(MenuMessage),
    Job(JobId, JobMessage),
    Drag(DragMessage),
    CloseToast(u64),
    ToastAction(u64),
    ToastOther(u64),
    Drives(DriveMessage),
    Secrets(SecretMessage),
    Lookup(LookupMessage),
    GoOn(Box<GoOn>),
    Leftovers(LeftoverMessage),
    Configure(Box<Config>),
    Loaded(Loaded),
    Chooser(ChooserMessage),
}

#[derive(Clone, Debug)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub trashed: Vec<TrashItem>,
    pub usage: Option<Usage>,
    pub writable: bool,
    pub snapshots: bool,
}

#[derive(Clone, Debug)]
pub enum PaneMessage {
    Focus,
    Listed(Generation, Result<Box<Listing>, Failure>),
    Repository(Generation, Option<Box<Repository>>),
    Counts(Generation, Vec<(PathBuf, usize)>),
    Tags(Generation, Vec<(PathBuf, Vec<String>)>),
    Pointer(Pointer),
    Scrolled {
        offset: f32,
        viewport: Size,
    },
    Placed(Rectangle),
    Slow(Generation),
    Zoom(i32),
    SetZoom(u32),
    SetMode(ViewMode),
    SortBy(SortKey),
    SetSort {
        key: SortKey,
        descending: bool,
    },
    FoldersFirst(bool),
    GroupBy(GroupKey),
    ResizeColumn(Column, f32),
    ResizeColumnDone,
    ToggleColumn(Column),
    MoveColumn {
        column: Column,
        by: i32,
    },
    ToggleFolder(PathBuf),
    Granted {
        generation: Generation,
        folder: PathBuf,
        paths: HashSet<PathBuf>,
    },
    Branched {
        generation: Generation,
        folder: PathBuf,
        result: Result<Vec<Entry>, Option<Failure>>,
    },
    PlaceColumn {
        column: Column,
        after: Option<Column>,
    },
    CarryColumn {
        column: Column,
        after: Option<Column>,
    },
    WidenColumn(Column, f32),
    ColumnMenu(Point),
    Relooked(Generation, Box<Relooked>),
    FilterChanged(String),
    FilterClosed,
    FieldLeft,
    LocationEdit,
    LocationEdited(String),
    LocationSubmitted,
    LocationClosed,
    Completions(String, Vec<String>),
    CompletionStep(i32),
    CompletionPicked(String),
    RenameEdited(String),
    RenameSubmitted,
    RenameClosed,
    SearchEdited(Box<Query>),
    SearchForm(Box<SearchForm>),
    SearchReset,
    SearchClosed,
    SearchHits(Generation, Vec<Hit>),
    SearchDone(Generation, Result<Outcome, Failure>),
    Finder(FinderMessage),
    HistoryMenu {
        forward: bool,
        point: Point,
    },
    HistoryJump(isize),
}

#[derive(Clone, Debug)]
pub enum TabMessage {
    Select(usize),
    Close(usize),
    CloseOthers(usize),
    Duplicate(usize),
    New,
    Move { from: usize, to: usize },
    Menu(usize, Point),
    SplitResized(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SidebarItem {
    Place(Location),
    Bookmark(Bookmark),
    Device(Box<Device>),
    Share(Share),
    Host(Host),
    Tag(String),
    Folder(PathBuf),
    Search(Box<SavedSearch>),
}

#[derive(Clone, Debug)]
pub enum SidebarMessage {
    Open(OpenIn, SidebarItem),
    OpenBehind(SidebarItem),
    Menu(SidebarItem, Point),
    ToggleSection(Section),
    Hidden(HiddenMessage),
    Preferences,
    AddBookmark(PathBuf),
    RemoveBookmark(String),
    RenameBookmark(String),
    MoveBookmark { uri: String, by: i32 },
    RenameSearch(String),
    RemoveSearch(String),
    PlaceBookmark(String, Place),
    Mount(Box<Device>),
    Unmount(Box<Device>),
    Eject(Box<Device>),
    Disconnect(Share),
    RemoveServer(String),
    Discover,
    Refresh,
    Resized(f32),
    ResizeDone,
    PreviewResized(f32),
    TreeToggle(PathBuf),
}

#[derive(Clone, Debug)]
pub struct JobDone {
    pub targets: Vec<PathBuf>,
    pub changes: Vec<Change>,
    pub skipped: usize,
    pub failed: Vec<(PathBuf, String)>,
    pub cancelled: bool,
    pub error: Option<Failure>,
    pub reverted: Option<Box<Record>>,
    pub remaining: Option<Box<Record>>,
    pub touched: Vec<PathBuf>,
    pub unwritten: bool,
    pub again: Vec<Again>,
    pub denied: bool,
    pub note: Option<String>,
}

#[derive(Clone, Debug)]
pub enum JobMessage {
    Progress(Progress),
    Conflict(Box<Conflict>),
    Failed { path: PathBuf, text: String },
    Question(Box<Question>),
    Queued(bool),
    StartNow,
    Decide(Decision),
    Recover(OnFailure),
    Done(Box<JobDone>),
    Pause,
    Resume,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropAction {
    Copy,
    Move,
    Link,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DropZone {
    Pane(PaneId),
    Folder(PathBuf),
    Trash,
    Tab(usize),
    Bookmarks,
    BookmarkRow(usize),
    BookmarkGap(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dropped {
    Files(Vec<PathBuf>, DropAction),
    Text(String),
    Link {
        url: String,
        title: Option<String>,
    },
    Data {
        address: Option<String>,
        picture: SentPicture,
    },
}

#[derive(Clone, Debug)]
pub enum DragMessage {
    Ready,
    Refused,
    Motion(Point),
    Files {
        paths: Vec<PathBuf>,
        copy_only: bool,
    },
    Leave,
    Drop {
        point: Point,
        paths: Vec<PathBuf>,
        action: DropAction,
    },
    DropText {
        point: Point,
        text: String,
    },
    DropOther {
        point: Point,
        dropped: Dropped,
    },
    Finished(Option<DropAction>),
    Located {
        point: Point,
        zones: Vec<(DropZone, Rectangle)>,
        dropped: Option<Dropped>,
    },
    Perform {
        action: DropAction,
        paths: Vec<PathBuf>,
        folder: PathBuf,
    },
}

#[derive(Clone, Debug)]
pub enum Loaded {
    Read(Vec<crate::app::effect::reads::Reading>),
    OldTrash(u64, crate::app::cleaning::OldTrash),
    Changed(Vec<PathBuf>),
    Config(Result<(Box<Config>, Vec<String>), Failure>),
    ConfigSaved(Box<Config>, Result<(), Failure>),
    Theme(Box<Theme>, Option<String>),
    Icons(Arc<IconTheme>),
    Apps(Arc<Apps>),
    Places {
        bookmarks: Result<Vec<Bookmark>, Failure>,
        saves: usize,
        trash_empty: bool,
    },
    MissingPlaces(HashSet<PathBuf>),
    TrashFolders(Vec<PathBuf>),
    Searches(Result<Vec<SavedSearch>, Failure>),
    Devices(Vec<(Device, Option<Usage>)>),
    Templates(Vec<PathBuf>),
    Shares(Vec<Share>),
    Settled(PathBuf),
    Hosts(Vec<Host>),
    Tree(PathBuf, bool, Vec<(PathBuf, String)>),
    Thumbnail {
        path: PathBuf,
        thumbnail: Option<PathBuf>,
    },
    Preview(PathBuf, Box<Preview>),
    PreviewPicture(PathBuf, iced::widget::image::Handle),
    Clipboard {
        pane: PaneId,
        folder: Box<Path>,
        link: bool,
        contents: Result<Option<Contents>, Failure>,
    },
    ClipboardChanged,
    Errand(Report),
    TrashCounted(usize),
    Arrived(OpenIn, Result<Location, Failure>),
    Connected {
        uri: String,
        open: OpenIn,
        path: PathBuf,
    },
    ConnectFailed {
        uri: String,
        open: OpenIn,
        failure: Failure,
    },
    ServerShares {
        uri: String,
        open: OpenIn,
        shares: Vec<Host>,
    },
    UnknownHost {
        uri: String,
        open: OpenIn,
        question: String,
    },
    Support(Vec<Support>),
    Unlocked {
        node: PathBuf,
        open: OpenIn,
        result: Result<PathBuf, Failure>,
    },
    Created {
        pane: PaneId,
        asked: bool,
        result: Result<(PathBuf, Change), Failure>,
    },
    Renamed(PaneId, PathBuf, Result<(PathBuf, Change), Failure>),
    BulkRenamed(Result<Vec<Change>, Failure>),
    NoApplication(Vec<PathBuf>),
    Launched(Result<(), Failure>),
    Saved(Result<(), Failure>),
    Notice(String),
    NoDevices(String),
    Tagged {
        title: String,
        changes: Vec<Change>,
        files: Vec<(PathBuf, Vec<String>)>,
        problems: Vec<String>,
    },
}
