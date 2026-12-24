use crate::app::message::{DropAction, Failure, JobId, PaneId};
use std::path::PathBuf;
use std::time::Instant;
use zestfiles_core::Entry;
use zestfiles_core::actions::Action;
use zestfiles_core::archive::{Destination, Format};
use zestfiles_core::devices::Device;
use zestfiles_core::keymap::Command;
use zestfiles_core::network::{Credentials, Host, Protocol};
use zestfiles_core::ops::{Conflict, OnFailure, Resolution};
use zestfiles_core::properties::{Checksums, Totals};
use zestfiles_core::rename::{Case, DateSource, Part, Place, Preview, Rule};

#[derive(Clone, Debug, PartialEq)]
pub enum Confirm {
    Trash(Vec<PathBuf>),
    Delete(Vec<PathBuf>),
    EmptyTrash,
    Close { jobs: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChooseFor {
    Transfer {
        action: DropAction,
        paths: Vec<PathBuf>,
    },
    Extract(Vec<PathBuf>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChooseFolder {
    pub purpose: ChooseFor,
    pub folder: PathBuf,
    pub folders: Vec<(PathBuf, String)>,
    pub address: Option<String>,
    pub listing: bool,
    pub writable: bool,
    pub problem: Option<String>,
}

impl ChooseFolder {
    pub fn new(purpose: ChooseFor, folder: PathBuf) -> Self {
        Self {
            purpose,
            folder,
            folders: Vec::new(),
            address: None,
            listing: true,
            writable: true,
            problem: None,
        }
    }

    pub fn ready(&self) -> bool {
        self.address.is_some() || (self.writable && !self.listing)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folders {
    pub list: Vec<(PathBuf, String)>,
    pub writable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewKind {
    Folder,
    File,
    FolderWithSelection,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewItem {
    pub pane: PaneId,
    pub kind: NewKind,
    pub parent: PathBuf,
    pub name: String,
    pub sources: Vec<PathBuf>,
    pub problem: Option<String>,
    pub busy: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenameMode {
    #[default]
    Replace,
    Number,
    Insert,
    Remove,
    Case,
    Date,
    Template,
}

impl RenameMode {
    pub const ALL: [Self; 7] = [
        Self::Replace,
        Self::Number,
        Self::Insert,
        Self::Remove,
        Self::Case,
        Self::Date,
        Self::Template,
    ];
}

impl std::fmt::Display for RenameMode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Replace => "Find and replace",
            Self::Number => "Number",
            Self::Insert => "Insert text",
            Self::Remove => "Remove characters",
            Self::Case => "Change case",
            Self::Date => "Insert date",
            Self::Template => "Template",
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenameForm {
    pub mode: RenameMode,
    pub part: Part,
    pub find: String,
    pub with: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub text: String,
    pub place: Place,
    pub at: String,
    pub count: String,
    pub start: String,
    pub step: String,
    pub width: String,
    pub separator: String,
    pub case: Case,
    pub source: DateSource,
    pub format: String,
    pub template: String,
}

impl Default for RenameForm {
    fn default() -> Self {
        Self {
            mode: RenameMode::default(),
            part: Part::default(),
            find: String::new(),
            with: String::new(),
            regex: false,
            case_sensitive: false,
            text: String::new(),
            place: Place::End,
            at: "0".into(),
            count: "1".into(),
            start: "1".into(),
            step: "1".into(),
            width: "2".into(),
            separator: " ".into(),
            case: Case::Lower,
            source: DateSource::Modified,
            format: "%Y-%m-%d".into(),
            template: "{name} {n:2}".into(),
        }
    }
}

impl RenameForm {
    fn placed(&self) -> Place {
        match self.place {
            Place::At(_) => Place::At(self.at.trim().parse().unwrap_or(0)),
            place => place,
        }
    }

    pub fn rule(&self) -> Rule {
        match self.mode {
            RenameMode::Replace => Rule::Replace {
                find: self.find.clone(),
                with: self.with.clone(),
                regex: self.regex,
                case_sensitive: self.case_sensitive,
            },
            RenameMode::Number => Rule::Number {
                start: self.start.trim().parse().unwrap_or(1),
                step: self.step.trim().parse().unwrap_or(1),
                width: self.width.trim().parse().unwrap_or(1).min(20),
                place: self.placed(),
                separator: self.separator.clone(),
            },
            RenameMode::Insert => Rule::Insert {
                text: self.text.clone(),
                place: self.placed(),
            },
            RenameMode::Remove => Rule::Remove {
                start: self.at.trim().parse().unwrap_or(0),
                count: self.count.trim().parse().unwrap_or(0),
            },
            RenameMode::Case => Rule::Case(self.case),
            RenameMode::Date => Rule::Date {
                source: self.source,
                format: self.format.clone(),
                place: self.placed(),
                separator: self.separator.clone(),
            },
            RenameMode::Template => Rule::Template(self.template.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BulkRename {
    pub entries: Vec<Entry>,
    pub form: RenameForm,
    pub previews: Vec<Preview>,
    pub problem: Option<String>,
}

impl BulkRename {
    pub fn changes(&self) -> usize {
        self.previews
            .iter()
            .filter(|preview| preview.changed())
            .count()
    }

    pub fn problems(&self) -> usize {
        self.previews
            .iter()
            .filter(|preview| preview.problem.is_some())
            .count()
    }

    pub fn ready(&self) -> bool {
        self.problem.is_none() && self.changes() > 0 && self.problems() == 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Compress {
    pub sources: Vec<PathBuf>,
    pub folder: PathBuf,
    pub name: String,
    pub format: Format,
    pub level: u32,
    pub password: String,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PasswordFor {
    Extract {
        archive: PathBuf,
        destination: Destination,
    },
    Unlock(Box<Device>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Password {
    pub purpose: PasswordFor,
    pub password: String,
    pub wrong: bool,
    pub busy: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connect {
    pub uri: String,
    pub name: String,
    pub credentials: Credentials,
    pub remember: bool,
    pub ask_credentials: bool,
    pub shares: Vec<Host>,
    pub question: Option<String>,
    pub busy: bool,
    pub problem: Option<String>,
}

pub const PROTOCOLS: [(Protocol, &str, &str); 8] = [
    (Protocol::Smb, "smb", "Windows share"),
    (Protocol::Sftp, "sftp", "SFTP"),
    (Protocol::Nfs, "nfs", "NFS"),
    (Protocol::Ftp, "ftp", "FTP"),
    (Protocol::Ftps, "ftps", "FTPS"),
    (Protocol::Dav, "dav", "WebDAV"),
    (Protocol::Davs, "davs", "WebDAV over HTTPS"),
    (Protocol::Afp, "afp", "Apple share"),
];

impl Connect {
    pub fn protocol(&self) -> Option<Protocol> {
        let normal = zestfiles_core::network::normalise_uri(&self.uri).ok();
        let address = normal.as_deref().unwrap_or(&self.uri);
        let (scheme, _) = address.split_once("://")?;
        PROTOCOLS
            .iter()
            .find(|(_, name, _)| name.eq_ignore_ascii_case(scheme.trim()))
            .map(|(protocol, _, _)| *protocol)
    }

    pub fn set_protocol(&mut self, protocol: Protocol) {
        let Some((_, scheme, _)) = PROTOCOLS.iter().find(|(known, _, _)| *known == protocol) else {
            return;
        };
        let address = self.uri.trim().replace('\\', "/");
        let rest = address
            .split_once("://")
            .map_or(address.as_str(), |(_, rest)| rest)
            .trim_start_matches('/');
        self.uri = format!("{scheme}://{rest}");
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenWithDialog {
    pub paths: Vec<PathBuf>,
    pub mime: String,
    pub filter: String,
    pub selected: Option<String>,
    pub make_default: bool,
    pub command: String,
    pub clicked: Option<(String, Instant)>,
}

pub fn list_row(font_size: f32) -> f32 {
    (font_size * 2.3).round()
}

pub fn conflict_name(conflict: &Conflict, name: &str) -> Result<Option<String>, String> {
    if name.is_empty() || name == conflict.suggested_name {
        return Ok(None);
    }
    if name == conflict.target.name {
        return Err("This name is already taken".into());
    }
    zestfiles_core::ops::check_name(name)
        .map(|()| Some(name.to_string()))
        .map_err(|error| error.to_string())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PropertiesPage {
    #[default]
    General,
    Permissions,
    Checksums,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Properties {
    pub entries: Vec<Entry>,
    pub page: PropertiesPage,
    pub totals: Totals,
    pub counting: bool,
    pub mode: u32,
    pub recursive: bool,
    pub checksums: Option<Checksums>,
    pub checksum_progress: Option<f32>,
    pub expected: String,
    pub details: Vec<(String, String)>,
    pub opens_with: Option<String>,
    pub problem: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreferencesPage {
    #[default]
    Appearance,
    View,
    Behaviour,
    Sidebar,
    Toolbar,
    Shortcuts,
    Actions,
}

impl PreferencesPage {
    pub const ALL: [Self; 7] = [
        Self::Appearance,
        Self::View,
        Self::Behaviour,
        Self::Sidebar,
        Self::Toolbar,
        Self::Shortcuts,
        Self::Actions,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::View => "View",
            Self::Behaviour => "Behaviour",
            Self::Sidebar => "Sidebar",
            Self::Toolbar => "Toolbar",
            Self::Shortcuts => "Shortcuts",
            Self::Actions => "Custom actions",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preferences {
    pub page: PreferencesPage,
    pub themes: Vec<String>,
    pub icon_themes: Vec<String>,
    pub filter: String,
    pub recording: Option<Command>,
    pub action: Option<(Option<usize>, Action)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Conflict {
        job: JobId,
        conflict: Box<Conflict>,
        name: String,
        for_all: bool,
    },
    Failure {
        job: JobId,
        path: PathBuf,
        text: String,
    },
    Confirm(Confirm),
    New(NewItem),
    BulkRename(Box<BulkRename>),
    Compress(Compress),
    Password(Password),
    Connect(Connect),
    OpenWith(OpenWithDialog),
    Executable(PathBuf),
    Choose(ChooseFolder),
    Pattern(String),
    BookmarkName {
        uri: String,
        name: String,
    },
    Properties(Box<Properties>),
    Preferences(Preferences),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunChoice {
    Run,
    RunInTerminal,
    Open,
}

#[derive(Clone, Debug)]
pub enum DialogMessage {
    Close,
    Submit,
    Text(String),
    Resolve(Resolution),
    ForAll(bool),
    Recover(OnFailure),
    Rename(Box<RenameForm>),
    CompressFormat(Format),
    CompressLevel(u32),
    CompressPassword(String),
    ConnectEdited(Box<Connect>),
    ConnectProtocol(Protocol),
    ConnectShare(Host),
    OpenWithFilter(String),
    OpenWithSelect(String),
    OpenWithDefault(bool),
    OpenWithCommand(String),
    Step(i32),
    Execute(RunChoice),
    ChooseFolder(PathBuf),
    ChooseListed(PathBuf, Result<Folders, Failure>),
    ChooseNewFolder,
    PropertiesPage(PropertiesPage),
    Totals(Totals, bool),
    Mode(u32),
    Recursive(bool),
    ComputeChecksums,
    ChecksumProgress(f32),
    Checksums(Result<Checksums, Failure>),
    Expected(String),
    Details(PathBuf, Vec<(String, String)>),
    PreferencesPage(PreferencesPage),
    PreferencesFilter(String),
    PreferencesLists {
        themes: Vec<String>,
        icon_themes: Vec<String>,
    },
    Record(Option<Command>),
    ResetShortcut(Command),
    Unbind(Command),
    EditAction(Option<usize>),
    ActionEdited(Box<Action>),
    ActionSaved,
    ActionRemoved(usize),
    ActionClosed,
    ImportThunar,
    ImportedActions(Result<Vec<Action>, Failure>),
}
