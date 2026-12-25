use crate::service::{IDLE, TOKEN};
use iced::futures::channel::oneshot;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;
use zbus::ObjectServer;
use zbus::blocking::connection::Builder;
use zbus::zvariant::{OwnedObjectPath, Value};
use zestfiles_core::chooser::{Answer, Choice, Filter, Mode, Request, Rule};
use zestfiles_core::{Error, Result};

pub const NAME: &str = "org.freedesktop.impl.portal.desktop.zestfiles";
pub const PATH: &str = "/org/freedesktop/portal/desktop";
pub const INTERFACE: &str = "org.freedesktop.impl.portal.FileChooser";
pub const CHOSEN: u32 = 0;
pub const CANCELLED: u32 = 1;
pub const ENDED: u32 = 2;

const FAREWELL: Duration = Duration::from_millis(250);
const PATIENCE: Duration = Duration::from_secs(5);

type Options<'a> = HashMap<String, Value<'a>>;
type Results = HashMap<&'static str, Value<'static>>;
type RawFilter = (String, Vec<(u32, String)>);
type RawChoice = (String, String, Vec<(String, String)>, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Open,
    Save,
    SaveFiles,
}

fn read<'a, T: TryFrom<Value<'a>>>(options: &Options<'a>, name: &str) -> Option<T> {
    options.get(name)?.try_clone().ok()?.try_into().ok()
}

fn bytes(value: &[u8]) -> &OsStr {
    let end = value.iter().position(|byte| *byte == 0);
    OsStr::from_bytes(&value[..end.unwrap_or(value.len())])
}

fn path(options: &Options<'_>, name: &str) -> Option<PathBuf> {
    let value: Vec<u8> = read(options, name)?;
    Some(PathBuf::from(bytes(&value))).filter(|path| path.is_absolute())
}

pub fn without_mnemonic(label: &str) -> String {
    let mut text = String::with_capacity(label.len());
    let mut letters = label.chars();
    while let Some(letter) = letters.next() {
        if letter == '_' {
            text.extend(letters.next());
        } else {
            text.push(letter);
        }
    }
    text
}

fn filter((name, rules): &RawFilter) -> Filter {
    Filter {
        name: name.clone(),
        rules: rules
            .iter()
            .filter_map(|(kind, text)| match kind {
                0 => Some(Rule::Glob(text.clone())),
                1 => Some(Rule::Mime(text.clone())),
                _ => None,
            })
            .collect(),
    }
}

fn filters(options: &Options<'_>) -> (Vec<RawFilter>, usize) {
    let mut all: Vec<RawFilter> = read(options, "filters").unwrap_or_default();
    let current: Option<RawFilter> = read(options, "current_filter");
    if all.is_empty() {
        all.extend(current);
        return (all, 0);
    }
    let at = all.iter().position(|known| Some(known) == current.as_ref());
    (all, at.unwrap_or_default())
}

pub fn request(method: Method, title: &str, options: &Options<'_>) -> Option<Request> {
    let is = |name: &str| read(options, name).unwrap_or(false);
    let mode = match method {
        Method::Open if is("directory") => Mode::Folder,
        Method::Open => Mode::Open,
        Method::Save => Mode::Save,
        Method::SaveFiles => Mode::SaveFiles,
    };
    let (filters, current) = match method {
        Method::SaveFiles => (Vec::new(), 0),
        _ => filters(options),
    };
    let choices: Vec<RawChoice> = read(options, "choices").unwrap_or_default();
    let mut request = Request {
        mode,
        title: title.into(),
        accept: without_mnemonic(&read::<String>(options, "accept_label").unwrap_or_default()),
        folder: path(options, "current_folder"),
        filters: filters.iter().map(filter).collect(),
        current,
        choices: choices
            .into_iter()
            .map(|(id, label, options, value)| Choice {
                id,
                label,
                options,
                value,
            })
            .collect(),
        attached: true,
        ..Request::default()
    };
    match method {
        Method::Open => request.multiple = is("multiple"),
        Method::Save => {
            request.file = path(options, "current_file");
            request.name = read::<String>(options, "current_name")
                .filter(|name| !name.is_empty())
                .map(|name| name.replace('/', "_").into());
        }
        Method::SaveFiles => {
            let names: Vec<Vec<u8>> = read(options, "files").unwrap_or_default();
            request.files = names
                .iter()
                .map(|name| bytes(name))
                .filter(|name| !name.is_empty())
                .map(|name| Path::new(name).file_name().map(OsString::from))
                .collect::<Option<_>>()?;
            if request.files.is_empty() {
                return None;
            }
        }
    }
    Some(request)
}

pub fn results(method: Method, options: &Options<'_>, answer: Answer) -> Results {
    let mut results = Results::from([("uris", Value::from(answer.uris))]);
    if !answer.choices.is_empty() {
        results.insert("choices", Value::from(answer.choices));
    }
    if method == Method::Open {
        results.insert("writable", Value::from(true));
    }
    let chosen = answer
        .filter
        .filter(|_| method != Method::SaveFiles)
        .and_then(|number| filters(options).0.into_iter().nth(number.checked_sub(1)?));
    if let Some(filter) = chosen {
        results.insert("current_filter", Value::from(filter));
    }
    results
}

enum Event {
    Closed,
    Printed(Vec<u8>),
}

struct Handle(Sender<Event>);

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Handle {
    fn close(&self) {
        let _ = self.0.send(Event::Closed);
    }
}

fn answered(status: ExitStatus, output: &[u8]) -> std::result::Result<Answer, u32> {
    match status.code() {
        Some(0) => {
            let text = String::from_utf8_lossy(output);
            Answer::from_line(text.trim())
                .ok()
                .filter(|answer| !answer.uris.is_empty())
                .ok_or(ENDED)
        }
        Some(1) => Err(CANCELLED),
        _ => Err(ENDED),
    }
}

fn watch(
    mut child: Child,
    said: &Sender<Event>,
    events: &Receiver<Event>,
    patience: Duration,
) -> std::result::Result<Answer, u32> {
    let input = child.stdin.take();
    if let Some(mut output) = child.stdout.take() {
        let said = said.clone();
        std::thread::spawn(move || {
            let mut all = Vec::new();
            let _ = output.read_to_end(&mut all);
            let _ = said.send(Event::Printed(all));
        });
    }
    if let Ok(Event::Printed(output)) = events.recv() {
        drop(input);
        return child
            .wait()
            .map_or(Err(ENDED), |status| answered(status, &output));
    }
    drop(input);
    while let Ok(event) = events.recv_timeout(patience) {
        if matches!(event, Event::Printed(_)) {
            let _ = child.wait();
            return Err(ENDED);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(ENDED)
}

pub fn command(program: &Path, request: &Request) -> Command {
    let mut command = Command::new(program);
    command
        .arg("--choose")
        .args(request.arguments())
        .env_remove(TOKEN)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    command
}

struct Running(Sender<bool>);

impl Running {
    fn new(calls: &Sender<bool>) -> Self {
        let _ = calls.send(true);
        Self(calls.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.send(false);
    }
}

struct FileChooser {
    program: PathBuf,
    patience: Duration,
    calls: Sender<bool>,
}

impl FileChooser {
    async fn ask(
        &self,
        server: &ObjectServer,
        handle: OwnedObjectPath,
        method: Method,
        title: &str,
        options: &Options<'_>,
    ) -> (u32, Results) {
        let _running = Running::new(&self.calls);
        let Some(request) = request(method, title, options) else {
            return (ENDED, Results::new());
        };
        let (said, events) = channel();
        let _ = server.at(&handle, Handle(said.clone())).await;
        let (done, answer) = oneshot::channel();
        let (program, patience) = (self.program.clone(), self.patience);
        std::thread::spawn(move || {
            let result = match command(&program, &request).spawn() {
                Ok(child) => watch(child, &said, &events, patience),
                Err(error) => {
                    eprintln!("zestfiles: {} cannot start: {error}", program.display());
                    Err(ENDED)
                }
            };
            let _ = done.send(result);
        });
        let result = answer.await.unwrap_or(Err(ENDED));
        let _ = server.remove::<Handle, _>(&handle).await;
        match result {
            Ok(answer) => (CHOSEN, results(method, options, answer)),
            Err(response) => (response, Results::new()),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    #[zbus(out_args("response", "results"))]
    async fn open_file(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (u32, Results) {
        let _ = (app_id, parent_window);
        self.ask(server, handle, Method::Open, &title, &options)
            .await
    }

    #[zbus(out_args("response", "results"))]
    async fn save_file(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (u32, Results) {
        let _ = (app_id, parent_window);
        self.ask(server, handle, Method::Save, &title, &options)
            .await
    }

    #[zbus(out_args("response", "results"))]
    async fn save_files(
        &self,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (u32, Results) {
        let _ = (app_id, parent_window);
        self.ask(server, handle, Method::SaveFiles, &title, &options)
            .await
    }
}

fn wait(calls: &Receiver<bool>, idle: Duration, active: &mut usize) {
    loop {
        let call = if *active == 0 {
            calls.recv_timeout(idle).ok()
        } else {
            calls.recv().ok()
        };
        match call {
            Some(true) => *active += 1,
            Some(false) => *active = active.saturating_sub(1),
            None => return,
        }
    }
}

pub fn serve(idle: Duration, patience: Duration, program: PathBuf) -> Result<()> {
    let (calls, called) = channel();
    let chooser = FileChooser {
        program,
        patience,
        calls,
    };
    let connection = Builder::session()
        .and_then(|bus| bus.serve_at(PATH, chooser))
        .and_then(|bus| bus.name(NAME))
        .and_then(|bus| bus.replace_existing_names(false).build())
        .map_err(|error| {
            Error::Invalid(match error {
                zbus::Error::NameTaken => format!("Another program already answers {NAME}"),
                error => format!("The session bus cannot be used: {error}"),
            })
        })?;
    let mut active = 0;
    wait(&called, idle, &mut active);
    let _ = connection.release_name(NAME);
    wait(&called, FAREWELL, &mut active);
    connection.graceful_shutdown();
    Ok(())
}

pub fn run() -> Result<()> {
    let program = std::env::current_exe()
        .map_err(|error| Error::Invalid(format!("The program cannot be found: {error}")))?;
    serve(IDLE, PATIENCE, program)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zestfiles_core::places::path_to_uri;

    fn options<'a>(pairs: Vec<(&str, Value<'a>)>) -> Options<'a> {
        pairs
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect()
    }

    fn pictures() -> RawFilter {
        let rules = vec![(0, "*.ico".into()), (1, "image/*".into()), (7, "x".into())];
        ("Pictures".into(), rules)
    }

    fn text() -> RawFilter {
        ("Text".into(), vec![(0, "*.txt".into())])
    }

    fn array(bytes: &[u8]) -> Value<'static> {
        Value::from(bytes.to_vec())
    }

    #[test]
    fn nothing_opens_one_file() {
        let found = request(Method::Open, "", &Options::new()).unwrap();
        assert_eq!(
            found,
            Request {
                attached: true,
                ..Request::default()
            }
        );
    }

    #[test]
    fn opening_takes_every_option() {
        let choices: Vec<RawChoice> = vec![
            (
                "encoding".into(),
                "Encoding".into(),
                vec![("u8".into(), "Unicode".into())],
                "u8".into(),
            ),
            ("again".into(), "Again".into(), Vec::new(), "true".into()),
        ];
        let options = options(vec![
            ("accept_label", "_Attach __ it".into()),
            ("modal", false.into()),
            ("multiple", true.into()),
            ("filters", vec![text(), pictures()].into()),
            ("current_filter", pictures().into()),
            ("choices", choices.into()),
            ("current_folder", array(b"/a \xff\0")),
        ]);
        let found = request(Method::Open, "Attach", &options).unwrap();
        assert_eq!(found.mode, Mode::Open);
        assert_eq!(found.title, "Attach");
        assert_eq!(found.accept, "Attach _ it");
        assert!(found.multiple && found.attached);
        assert_eq!(
            found.folder,
            Some(Path::new(OsStr::from_bytes(b"/a \xff")).into())
        );
        assert_eq!(found.current, 1);
        assert_eq!(found.filters[0].rules, [Rule::Glob("*.txt".into())]);
        assert_eq!(
            found.filters[1],
            Filter {
                name: "Pictures".into(),
                rules: vec![Rule::Glob("*.ico".into()), Rule::Mime("image/*".into())],
            }
        );
        assert_eq!(found.choices[0].options, [("u8".into(), "Unicode".into())]);
        assert_eq!(found.choices[0].value, "u8");
        assert_eq!(found.choices[1].start(), "true");
    }

    #[test]
    fn folders_can_be_asked_for() {
        let options = options(vec![("directory", true.into())]);
        let found = request(Method::Open, "", &options).unwrap();
        assert_eq!(found.mode, Mode::Folder);
        assert!(!found.multiple);
    }

    #[test]
    fn saving_takes_a_name_or_a_file() {
        let options = options(vec![
            ("current_name", "a/b.txt".into()),
            ("current_folder", array(b"/tmp")),
            ("current_file", array(b"/old/c.txt\0")),
            ("multiple", true.into()),
        ]);
        let found = request(Method::Save, "", &options).unwrap();
        assert_eq!(found.mode, Mode::Save);
        assert_eq!(found.name, Some("a_b.txt".into()));
        assert_eq!(found.folder, Some("/tmp".into()));
        assert_eq!(found.file, Some("/old/c.txt".into()));
        assert!(!found.multiple);
    }

    #[test]
    fn several_files_keep_only_their_names() {
        let files = |names: &[&[u8]]| -> Option<Vec<OsString>> {
            let names: Vec<Vec<u8>> = names.iter().map(|name| name.to_vec()).collect();
            let options = options(vec![("files", names.into())]);
            Some(request(Method::SaveFiles, "", &options)?.files)
        };
        assert_eq!(
            files(&[b"a\0", b"/etc/b\0", b"\xff", b"\0"]).unwrap(),
            [OsStr::new("a"), OsStr::new("b"), OsStr::from_bytes(b"\xff")]
        );
        assert_eq!(files(&[]), None);
        assert_eq!(files(&[b"a", b".."]), None);
        assert_eq!(request(Method::SaveFiles, "", &Options::new()), None);
    }

    #[test]
    fn options_of_a_wrong_kind_are_left_out() {
        let options = options(vec![
            ("multiple", "yes".into()),
            ("filters", 3u32.into()),
            ("current_folder", "text".into()),
            ("accept_label", true.into()),
            ("current_filter", vec!["a"].into()),
        ]);
        let found = request(Method::Open, "", &options).unwrap();
        assert_eq!(found, request(Method::Open, "", &Options::new()).unwrap());
        let relative = Options::from([("current_folder".into(), array(b"tmp\0"))]);
        assert_eq!(request(Method::Open, "", &relative).unwrap().folder, None);
    }

    #[test]
    fn a_lone_current_filter_is_the_only_filter() {
        let options = options(vec![("current_filter", text().into())]);
        let found = request(Method::Save, "", &options).unwrap();
        assert_eq!(found.filters.len(), 1);
        assert_eq!(found.current, 0);
        let answer = Answer {
            uris: vec!["file:///a".into()],
            filter: Some(1),
            ..Answer::default()
        };
        let results = results(Method::Save, &options, answer);
        assert_eq!(results["current_filter"], Value::from(text()));
    }

    #[test]
    fn the_window_gets_the_request_that_was_made() {
        let options = options(vec![
            ("current_name", "--save\n.txt".into()),
            ("filters", vec![pictures()].into()),
        ]);
        let made = request(Method::Save, "--title=x", &options).unwrap();
        let command = command(Path::new("/bin/zestfiles"), &made);
        let arguments: Vec<String> = command
            .get_args()
            .map(|argument| argument.to_str().unwrap().to_string())
            .collect();
        let crate::cli::Run::Choose(found) = crate::cli::parse(arguments, Path::new("/")) else {
            panic!("no chooser");
        };
        assert_eq!(*found, made);
    }

    #[test]
    fn results_hold_what_the_portal_wants() {
        let options = options(vec![("filters", vec![text(), pictures()].into())]);
        let answer = Answer {
            uris: vec![path_to_uri(Path::new("/a b"))],
            choices: vec![("again".into(), "true".into())],
            filter: Some(2),
        };
        let opened = results(Method::Open, &options, answer.clone());
        assert_eq!(opened["uris"], Value::from(vec!["file:///a%20b"]));
        assert_eq!(opened["writable"], Value::from(true));
        assert_eq!(opened["current_filter"], Value::from(pictures()));
        assert_eq!(opened["choices"].value_signature(), "a(ss)");
        assert_eq!(opened["current_filter"].value_signature(), "(sa(us))");
        let saved = results(Method::Save, &options, answer.clone());
        assert!(!saved.contains_key("writable"));
        let several = results(Method::SaveFiles, &options, answer);
        assert!(!several.contains_key("current_filter"));
        for filter in [Some(0), Some(3), None] {
            let answer = Answer {
                filter,
                ..Answer::default()
            };
            assert!(!results(Method::Open, &options, answer).contains_key("current_filter"));
        }
    }
}
