use crate::drives::server::Network;
use iced::advanced::widget::operation;
use iced::keyboard::key::{NativeCode, Physical};
use iced::keyboard::{Key, Location as KeyLocation, Modifiers, key::Named};
use iced::mouse::{self, Button};
use iced::{Event, Point, Rectangle, Size, event, keyboard};
use iced_test::core::renderer::Headless;
use iced_test::core::widget::Operation;
use iced_test::core::{Font, Pixels, clipboard, renderer as drawing, window};
use iced_test::runtime::user_interface::{self, Cache, UserInterface};
use iced_test::selector::{Candidate, Selector};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use zestfiles::app::effect::{Effect, Emit, Env, Runtime};
use zestfiles::app::menu::MenuMessage;
use zestfiles::app::message::{DragMessage, DropZone, Message};
use zestfiles::app::{App, Start, ids};
use zestfiles::bus::Buses;
use zestfiles::shell;
use zestfiles::ui;
use zestfiles_core::administrator::Caller;
use zestfiles_core::apps::browser::Sources;
use zestfiles_core::archive::Visits;
use zestfiles_core::arrivals::Arrivals;
use zestfiles_core::config::Config;
use zestfiles_core::drives::Drives;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::search::Tools;
use zestfiles_core::session::Session;
use zestfiles_core::thumbs::Thumbnailer;
use zestfiles_core::trash::Trash;

pub const PATIENCE: Duration = Duration::from_secs(20);

pub struct Screen {
    pub app: App,
    pub folder: TempDir,
    pub performed: Vec<Effect>,
    pub cursor: Point,
    pub exited: bool,
    pub network: Arc<Network>,
    pub impatient: bool,
    pub by_hand: bool,
    pub holds: Option<fn(&Effect) -> bool>,
    pub held: Vec<Effect>,
    pub hasty: bool,
    pub runtime: Runtime,
    pub receiver: Receiver<Message>,
    renderer: iced::Renderer,
    cache: Option<Cache>,
    size: Size,
    modifiers: Modifiers,
}

pub fn plain() -> Config {
    let mut config = Config::default();
    config.appearance.theme = "dark".into();
    config.view.git_status = false;
    config
}

pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, contents).unwrap();
}

pub fn sample(home: &Path) {
    for folder in ["Documents", "Music", "Pictures"] {
        std::fs::create_dir_all(home.join(folder)).unwrap();
    }
    write(home.join("Documents/letter.txt"), "Dear reader\n");
    write(home.join("Documents/notes.md"), "# Notes\n");
    write(home.join("alpha.txt"), "alpha\n");
    write(home.join("beta.txt"), "beta beta\n");
    write(home.join("gamma.md"), "gamma\n");
    write(home.join(".hidden"), "hidden\n");
}

pub fn test_env(root: &Path) -> Env {
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    Env {
        config_file: root.join("config/zestfiles/config.toml"),
        themes: root.join("config/zestfiles/themes"),
        session_file: root.join("state/session.toml"),
        bookmarks_file: root.join("config/bookmarks"),
        recent_file: root.join("data/recently-used.xbel"),
        mimeapps_file: root.join("config/mimeapps.list"),
        programs: Sources {
            data: vec![root.join("data"), root.join("usr")],
            mimeapps: vec![
                root.join("config/test-mimeapps.list"),
                root.join("config/mimeapps.list"),
            ],
            desktops: vec!["test".into()],
            runtime: Some(root.join("run")),
            config: vec![root.join("config"), root.join("etc")],
            program: root.join("bin/zestfiles"),
        },
        thunar_file: root.join("config/uca.xml"),
        templates: home.join("Templates"),
        trash: Trash::with(root.join("trash"), Vec::new()),
        drives: Drives::none(),
        thumbnailer: Arc::new(Thumbnailer {
            cache: root.join("cache/thumbnails"),
            programs: Vec::new(),
        }),
        archives: Arc::new(Visits::new(root.join("cache/archives"))),
        search: Tools {
            mountinfo: root.join("mountinfo"),
            plocate: Some(root.join("bin/plocate")),
            database: root.join("bin/index"),
            pdftotext: Some(root.join("bin/pdftotext")),
            ..Tools::bare()
        },
        arrivals: Arrivals::within(&root.join("devices")),
        outside: Arc::new(Network::default()),
        folder_icons: zestfiles_core::folder_icons::Store::new(root.join("data/zestfiles")),
        curl: root.join("bin/curl"),
        system: false,
        buses: Buses::default(),
        clipboard: Arc::new(Mutex::new(None)),
        administrator: Some(Caller::with(["/nowhere/pkexec".into()])),
        staging: root.join("cache/administrator"),
        disk_queue: None,
        home,
    }
}

impl Screen {
    pub fn new() -> Self {
        Self::with(plain(), sample)
    }

    pub fn with(config: Config, files: impl FnOnce(&Path)) -> Self {
        Self::start(config, Session::default(), files, |_| Start::default())
    }

    pub fn with_env(
        config: Config,
        files: impl FnOnce(&Path),
        change: impl FnOnce(&mut Env),
    ) -> Self {
        Self::start_in(config, Session::default(), files, change, |_| {
            Start::default()
        })
    }

    pub fn start(
        config: Config,
        session: Session,
        files: impl FnOnce(&Path),
        start: impl FnOnce(&Path) -> Start,
    ) -> Self {
        Self::start_in(config, session, files, |_| {}, start)
    }

    pub fn start_in(
        config: Config,
        session: Session,
        files: impl FnOnce(&Path),
        change: impl FnOnce(&mut Env),
        start: impl FnOnce(&Path) -> Start,
    ) -> Self {
        Self::start_on(Arc::default(), config, |_| session, files, change, start)
    }

    pub fn start_on(
        network: Arc<Network>,
        config: Config,
        session: impl FnOnce(&Path) -> Session,
        files: impl FnOnce(&Path),
        change: impl FnOnce(&mut Env),
        start: impl FnOnce(&Path) -> Start,
    ) -> Self {
        let folder = TempDir::with_prefix("zestfiles-ui-").unwrap();
        let root = std::fs::canonicalize(folder.path()).unwrap();
        let mut env = test_env(&root);
        env.outside = network.clone();
        change(&mut env);
        files(&env.home);
        let start = start(&env.home);
        let env = Arc::new(start.env(env));
        if start.choose.is_none() && !env.config_file.exists() {
            zestfiles_core::config::save(&env.config_file, &config).unwrap();
        }
        let session = session(&env.home);
        let (sender, receiver) = channel();
        let sender = Mutex::new(sender);
        let emit: Emit = Arc::new(move |message| {
            let _ = sender.lock().unwrap().send(message);
        });
        let runtime = Runtime::new(env.clone(), emit);
        let mut app = App::new(env, config, session, start);
        let size = Size::new(1200.0, 800.0);
        app.window = size;
        let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
            Font::with_name("Fira Sans"),
            Pixels(14.0),
            Some("tiny-skia"),
        ))
        .expect("a software renderer");
        let mut screen = Self {
            app,
            folder,
            performed: Vec::new(),
            cursor: Point::new(-1.0, -1.0),
            exited: false,
            network,
            impatient: false,
            by_hand: false,
            holds: None,
            held: Vec::new(),
            hasty: false,
            runtime,
            receiver,
            renderer,
            cache: Some(Cache::new()),
            size,
            modifiers: Modifiers::empty(),
        };
        screen.perform();
        screen.settle();
        screen.interact(Event::Window(
            window::Event::RedrawRequested(Instant::now()),
        ));
        screen.settle();
        screen
    }

    pub fn home(&self) -> PathBuf {
        self.app.env.home.clone()
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.home().join(name)
    }

    pub fn send(&mut self, message: Message) {
        self.dispatch(message);
        self.settle();
    }

    pub fn command(&mut self, command: Command) {
        self.send(Message::Command(command));
    }

    pub fn dispatch(&mut self, message: Message) {
        self.app.now = Instant::now();
        if !self.hasty {
            self.app.asked_since = None;
        }
        self.app.handle(message);
        self.perform();
    }

    fn perform(&mut self) {
        let mut waiting: VecDeque<Effect> = self.app.take_effects().into();
        while let Some(effect) = waiting.pop_front() {
            self.performed.push(effect.clone());
            match effect {
                effect if self.holds.is_some_and(|holds| holds(&effect)) => {
                    self.held.push(effect);
                }
                Effect::Focus(id) => self.operate(operation::focusable::focus::<()>(id)),
                Effect::FocusNext(forward) => {
                    let mut first = ui::focus::step::<()>(forward);
                    self.operate_chain(first.as_mut());
                }
                Effect::FocusArea(forward) => {
                    let mut first = ui::focus::step_part::<()>(forward);
                    self.operate_chain(first.as_mut());
                }
                Effect::FocusBar(forward) => {
                    let mut first = ui::focus::step_bar::<()>(forward);
                    self.operate_chain(first.as_mut());
                }
                Effect::OfferFocus(id) => {
                    let mut first = ui::focus::offer::<()>(id);
                    self.operate_chain(first.as_mut());
                }
                Effect::UnlessTyping(command) => {
                    if self.find_all(ui::focus::typing()).is_empty() {
                        self.dispatch(Message::Command(command));
                    }
                }
                Effect::ScrollTo(id, offset) => {
                    self.operate(operation::scrollable::scroll_to::<()>(
                        id,
                        operation::scrollable::AbsoluteOffset {
                            x: None,
                            y: Some(offset),
                        },
                    ));
                }
                Effect::ScrollBy(id, by) => {
                    self.operate(operation::scrollable::scroll_by::<()>(
                        id,
                        operation::scrollable::AbsoluteOffset { x: 0.0, y: by },
                    ));
                }
                Effect::SelectText(id, length) => {
                    self.operate(operation::focusable::focus::<()>(id.clone()));
                    if length == usize::MAX {
                        self.operate(operation::text_input::select_all::<()>(id));
                    } else {
                        self.operate(operation::text_input::select_range::<()>(id, 0, length));
                    }
                }
                Effect::Scroll(pane, offset) => {
                    self.operate(operation::scrollable::scroll_to::<()>(
                        ids::files(pane),
                        operation::scrollable::AbsoluteOffset {
                            x: None,
                            y: Some(offset),
                        },
                    ));
                }
                Effect::Locate {
                    point,
                    zones,
                    dropped,
                } => {
                    let found = self.find_all(shell::zone_bounds);
                    self.dispatch(Message::Drag(DragMessage::Located {
                        point,
                        zones: shell::located(&found, zones),
                        dropped,
                    }));
                }
                Effect::StartDrag(_) | Effect::AcceptDrop(_) => {}
                Effect::Window { size, .. } => {
                    self.size = size;
                    self.cache = None;
                    self.dispatch(Message::Resized(size));
                }
                Effect::Exit => {
                    self.runtime.finish();
                    self.exited = true;
                }
                effect => self.runtime.run(effect),
            }
            waiting.extend(self.app.take_effects());
        }
    }

    fn interface<T>(
        &mut self,
        work: impl FnOnce(
            &mut UserInterface<'_, Message, iced::Theme, iced::Renderer>,
            &mut iced::Renderer,
        ) -> T,
    ) -> T {
        let cache = self.cache.take().unwrap_or_default();
        let mut interface =
            UserInterface::build(ui::view(&self.app), self.size, cache, &mut self.renderer);
        let result = work(&mut interface, &mut self.renderer);
        self.cache = Some(interface.into_cache());
        result
    }

    fn operate(&mut self, mut operation: impl Operation<()>) {
        self.operate_chain(&mut operation);
    }

    fn operate_chain(&mut self, operation: &mut dyn Operation<()>) {
        self.interface(|interface, renderer| {
            interface.operate(renderer, operation);
            let mut outcome = operation.finish();
            while let operation::Outcome::Chain(mut next) = outcome {
                interface.operate(renderer, next.as_mut());
                outcome = next.finish();
            }
        });
    }

    pub fn find_all<T: Clone + Send + 'static>(
        &mut self,
        select: impl FnMut(Candidate<'_>) -> Option<T> + Send + 'static,
    ) -> Vec<T> {
        let mut operation = Selector::find_all(select);
        self.interface(|interface, renderer| {
            interface.operate(renderer, &mut operation::black_box(&mut operation));
        });
        match operation.finish() {
            operation::Outcome::Some(found) => found,
            _ => Vec::new(),
        }
    }

    pub fn pointed(&mut self, area: Rectangle, step: usize) -> Vec<Point> {
        let points: Vec<Point> = (0..area.height as usize)
            .step_by(step)
            .flat_map(|y| {
                (0..area.width as usize)
                    .step_by(step)
                    .map(move |x| Point::new(area.x + x as f32 + 0.5, area.y + y as f32 + 0.5))
            })
            .collect();
        self.interface(|interface, renderer| {
            points
                .into_iter()
                .filter(|point| {
                    let (state, _) = interface.update(
                        &[],
                        mouse::Cursor::Available(*point),
                        renderer,
                        &mut clipboard::Null,
                        &mut Vec::new(),
                    );
                    matches!(
                        state,
                        user_interface::State::Updated {
                            mouse_interaction: mouse::Interaction::Pointer,
                            ..
                        }
                    )
                })
                .collect()
        })
    }

    pub fn settle(&mut self) {
        if self.by_hand {
            self.perform();
            return;
        }
        if self.impatient {
            self.pump();
            return;
        }
        let started = Instant::now();
        loop {
            let waiting = self
                .app
                .jobs
                .iter()
                .filter(|job| job.waiting || job.paused || job.queued)
                .count()
                + self.network.held();
            let busy = self.runtime.pending() > waiting;
            let mut quiet = true;
            while let Ok(message) = self.receiver.try_recv() {
                quiet = false;
                self.dispatch(message);
            }
            if quiet && !busy {
                return;
            }
            assert!(
                started.elapsed() < PATIENCE,
                "background work did not finish: {} running",
                self.runtime.pending()
            );
            if quiet {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    pub fn hold_back(&mut self, holds: fn(&Effect) -> bool) {
        self.holds = Some(holds);
    }

    pub fn let_go(&mut self) {
        self.holds = None;
        for effect in std::mem::take(&mut self.held) {
            self.runtime.run(effect);
        }
        self.settle();
    }

    pub fn let_go_of_the_last(&mut self) {
        let effect = self.held.pop().expect("a held effect");
        self.runtime.run(effect);
        self.settle();
    }

    pub fn window(&self) -> Size {
        self.size
    }

    pub fn pump(&mut self) {
        self.app.now = Instant::now();
        self.perform();
        while let Ok(message) = self.receiver.try_recv() {
            self.dispatch(message);
        }
    }

    pub fn stop_watching(&mut self) {
        self.runtime.run(Effect::Watch(Vec::new()));
        self.settle();
    }

    pub fn later(&mut self, by: Duration) {
        self.app.now = Instant::now() + by;
        self.app.handle(Message::Tick);
        self.perform();
        self.settle();
    }

    pub fn wait(&mut self, what: &str, check: impl Fn(&App) -> bool) {
        let started = Instant::now();
        loop {
            self.settle();
            if check(&self.app) {
                return;
            }
            assert!(started.elapsed() < PATIENCE, "waited for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn interact(&mut self, event: Event) {
        let cursor = if self.cursor.x < 0.0 {
            mouse::Cursor::Unavailable
        } else {
            mouse::Cursor::Available(self.cursor)
        };
        let mut messages = Vec::new();
        let statuses = self.interface(|interface, renderer| {
            interface
                .update(
                    std::slice::from_ref(&event),
                    cursor,
                    renderer,
                    &mut clipboard::Null,
                    &mut messages,
                )
                .1
        });
        let status = statuses.first().copied().unwrap_or(event::Status::Ignored);
        messages.extend(shell::translate(&event, status, window::Id::unique()));
        for message in messages {
            self.send(message);
        }
    }

    pub fn resize(&mut self, width: f32, height: f32) {
        self.size = Size::new(width, height);
        self.interact(Event::Window(window::Event::Resized(self.size)));
        self.interact(Event::Window(
            window::Event::RedrawRequested(Instant::now()),
        ));
    }

    pub fn move_to(&mut self, point: Point) {
        self.cursor = point;
        self.interact(Event::Mouse(mouse::Event::CursorMoved { position: point }));
    }

    pub fn press(&mut self, button: Button) {
        self.interact(Event::Mouse(mouse::Event::ButtonPressed(button)));
    }

    pub fn release(&mut self, button: Button) {
        self.interact(Event::Mouse(mouse::Event::ButtonReleased(button)));
    }

    pub fn click_at(&mut self, point: Point, button: Button) {
        self.move_to(point);
        self.press(button);
        self.release(button);
    }

    pub fn wheel(&mut self, lines: f32) {
        self.interact(Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: lines },
        }));
    }

    pub fn hold(&mut self, modifiers: Modifiers) {
        self.modifiers = modifiers;
        self.interact(Event::Keyboard(keyboard::Event::ModifiersChanged(
            modifiers,
        )));
    }

    fn key_event(&mut self, key: Key, modified: Key, text: Option<&str>) {
        let press = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: modified.clone(),
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: KeyLocation::Standard,
            modifiers: self.modifiers,
            text: text.map(Into::into),
            repeat: false,
        });
        self.interact(press);
        self.interact(Event::Keyboard(keyboard::Event::KeyReleased {
            key,
            modified_key: modified,
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: KeyLocation::Standard,
            modifiers: self.modifiers,
        }));
    }

    pub fn key(&mut self, shortcut: &str) {
        let mut modifiers = Modifiers::empty();
        let mut name = shortcut;
        while let Some((modifier, rest)) = name.split_once('+') {
            if rest.is_empty() {
                break;
            }
            modifiers |= match modifier {
                "ctrl" => Modifiers::CTRL,
                "shift" => Modifiers::SHIFT,
                "alt" => Modifiers::ALT,
                other => panic!("unknown modifier {other}"),
            };
            name = rest;
        }
        let named = match name {
            "enter" => Some(Named::Enter),
            "escape" => Some(Named::Escape),
            "delete" => Some(Named::Delete),
            "backspace" => Some(Named::Backspace),
            "tab" => Some(Named::Tab),
            "space" => Some(Named::Space),
            "home" => Some(Named::Home),
            "end" => Some(Named::End),
            "pageup" => Some(Named::PageUp),
            "pagedown" => Some(Named::PageDown),
            "left" => Some(Named::ArrowLeft),
            "right" => Some(Named::ArrowRight),
            "up" => Some(Named::ArrowUp),
            "down" => Some(Named::ArrowDown),
            "menu" => Some(Named::ContextMenu),
            "f1" => Some(Named::F1),
            "f2" => Some(Named::F2),
            "f3" => Some(Named::F3),
            "f4" => Some(Named::F4),
            "f5" => Some(Named::F5),
            "f6" => Some(Named::F6),
            "f8" => Some(Named::F8),
            "f9" => Some(Named::F9),
            "f10" => Some(Named::F10),
            _ => None,
        };
        let before = self.modifiers;
        if modifiers != before {
            self.hold(modifiers);
        }
        match named {
            Some(named) => {
                let text = (named == Named::Space).then_some(" ");
                self.key_event(Key::Named(named), Key::Named(named), text);
            }
            None => {
                let shown = if modifiers.shift() {
                    name.to_uppercase()
                } else {
                    name.to_string()
                };
                let text = (!modifiers.control() && !modifiers.alt()).then_some(shown.as_str());
                self.key_event(
                    Key::Character(name.into()),
                    Key::Character(shown.as_str().into()),
                    text,
                );
            }
        }
        if modifiers != before {
            self.hold(before);
        }
    }

    pub fn write(&mut self, text: &str) {
        for letter in text.chars() {
            let letter = letter.to_string();
            self.key_event(
                Key::Character(letter.as_str().into()),
                Key::Character(letter.as_str().into()),
                Some(&letter),
            );
        }
    }

    pub fn texts(&mut self) -> Vec<(String, Rectangle)> {
        self.find_all(|candidate| match candidate {
            Candidate::Text {
                content,
                visible_bounds: Some(bounds),
                ..
            } => Some((content.to_string(), bounds)),
            Candidate::TextInput {
                state,
                visible_bounds: Some(bounds),
                ..
            } => Some((state.text().to_string(), bounds)),
            _ => None,
        })
    }

    pub fn shows(&mut self, text: &str) -> bool {
        self.texts().iter().any(|(shown, _)| shown == text)
    }

    pub fn shows_part(&mut self, text: &str) -> bool {
        self.texts().iter().any(|(shown, _)| shown.contains(text))
    }

    pub fn bounds(&mut self, id: iced::widget::Id) -> Rectangle {
        self.find_all(shell::zone_bounds)
            .into_iter()
            .find(|(known, _)| *known == id)
            .unwrap_or_else(|| panic!("{id:?} is not on the screen"))
            .1
    }

    pub fn is_shown(&mut self, id: &iced::widget::Id) -> bool {
        self.find_all(shell::zone_bounds)
            .iter()
            .any(|(known, _)| known == id)
    }

    pub fn text_at(&mut self, text: &str) -> Rectangle {
        let shown = self.texts();
        shown
            .iter()
            .rev()
            .find(|(known, _)| known == text)
            .unwrap_or_else(|| {
                panic!(
                    "“{text}” is not on the screen, only {:?}",
                    shown.iter().map(|(text, _)| text).collect::<Vec<_>>()
                )
            })
            .1
    }

    pub fn click(&mut self, text: &str) {
        let point = self.text_at(text).center();
        self.click_at(point, Button::Left);
    }

    pub fn click_id(&mut self, id: iced::widget::Id) {
        let point = self.bounds(id).center();
        self.click_at(point, Button::Left);
    }

    pub fn right_click(&mut self, text: &str) {
        let point = self.text_at(text).center();
        self.click_at(point, Button::Right);
    }

    pub fn file_point(&mut self, name: &str) -> Point {
        let pane = self.app.pane();
        let id = pane.id;
        let index = (0..pane.len())
            .find(|index| pane.entry(*index).is_some_and(|entry| entry.name == name))
            .unwrap_or_else(|| panic!("{name} is not listed"));
        let rect = pane
            .geometry(&self.app.config)
            .rect(index)
            .expect("a place for every file");
        let offset = pane.offset;
        let bounds = self.bounds(ids::files(id));
        Point::new(
            bounds.x + rect.x + rect.width.min(120.0) / 2.0,
            bounds.y + rect.center_y() - offset,
        )
    }

    pub fn click_file(&mut self, name: &str) {
        let point = self.file_point(name);
        self.click_at(point, Button::Left);
    }

    pub fn open_file(&mut self, name: &str) {
        let point = self.file_point(name);
        self.move_to(point);
        for _ in 0..2 {
            self.press(Button::Left);
            self.release(Button::Left);
        }
    }

    pub fn menu_on(&mut self, name: &str) {
        let point = self.file_point(name);
        self.click_at(point, Button::Right);
    }

    pub fn empty_point(&mut self) -> Point {
        let id = self.app.pane().id;
        let bounds = self.bounds(ids::files(id));
        Point::new(
            bounds.x + bounds.width - 40.0,
            bounds.y + bounds.height - 20.0,
        )
    }

    pub fn menu_on_background(&mut self) {
        let point = self.empty_point();
        self.click_at(point, Button::Right);
    }

    pub fn choose(&mut self, label: &str) {
        let path = self
            .app
            .menu
            .as_ref()
            .expect("an open menu")
            .find(label)
            .unwrap_or_else(|| panic!("the menu has no “{label}”"));
        self.send(Message::Menu(MenuMessage::Choose(path)));
    }

    pub fn names(&self) -> Vec<String> {
        let pane = self.app.pane();
        (0..pane.len())
            .filter_map(|index| pane.entry(index))
            .map(|entry| entry.name.clone())
            .collect()
    }

    pub fn selected(&self) -> Vec<String> {
        self.app
            .pane()
            .selected()
            .into_iter()
            .map(|entry| entry.name.clone())
            .collect()
    }

    pub fn select(&mut self, names: &[&str]) {
        let paths: Vec<PathBuf> = {
            let pane = self.app.pane();
            names
                .iter()
                .map(|name| {
                    (0..pane.len())
                        .filter_map(|index| pane.entry(index))
                        .find(|entry| entry.name == *name)
                        .unwrap_or_else(|| panic!("{name} is not listed"))
                        .path
                        .clone()
                })
                .collect()
        };
        let selection = &mut self.app.pane_mut().selection;
        selection.clear();
        for path in paths {
            selection.toggle(&path);
        }
    }

    pub fn go(&mut self, path: impl Into<PathBuf>) {
        let id = self.app.pane().id;
        self.app.navigate(id, Location::Path(path.into()));
        self.perform();
        self.settle();
    }

    pub fn toasts(&self) -> Vec<String> {
        self.app
            .toasts
            .iter()
            .map(|toast| toast.text.clone())
            .collect()
    }

    pub fn did(&self, check: impl Fn(&Effect) -> bool) -> bool {
        self.performed.iter().any(check)
    }

    pub fn zone(&mut self, zone: &DropZone) -> Rectangle {
        self.bounds(ids::zone(zone))
    }

    pub fn picture(&mut self, path: impl AsRef<Path>) {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        self.pixels().save(path).unwrap();
    }

    pub fn pixels(&mut self) -> image::RgbaImage {
        let size = self.size;
        let theme = self.app.style.theme();
        let text_color = self.app.style.text;
        let background = self.app.style.background;
        let cursor = if self.cursor.x < 0.0 {
            mouse::Cursor::Unavailable
        } else {
            mouse::Cursor::Available(self.cursor)
        };
        let pixels = self.interface(|interface, renderer| {
            let _ = interface.update(
                &[Event::Window(
                    window::Event::RedrawRequested(Instant::now()),
                )],
                cursor,
                renderer,
                &mut clipboard::Null,
                &mut Vec::new(),
            );
            interface.draw(renderer, &theme, &drawing::Style { text_color }, cursor);
            renderer.screenshot(
                Size::new(size.width as u32, size.height as u32),
                1.0,
                background,
            )
        });
        image::RgbaImage::from_raw(size.width as u32, size.height as u32, pixels.to_vec()).unwrap()
    }

    pub fn system_icons(&mut self) {
        let name = zestfiles_core::icons::system_theme_name();
        self.app.icons = zestfiles::ui::icons::Icons::new(Arc::new(
            zestfiles_core::icons::IconTheme::load(&name),
        ));
    }
}

impl Screen {
    pub fn has_focus(&mut self, id: &iced::widget::Id) -> bool {
        let id = id.clone();
        self.find_all(move |candidate| match candidate {
            Candidate::Focusable {
                id: Some(known),
                state,
                ..
            } => Some(*known == id && state.is_focused()),
            _ => None,
        })
        .contains(&true)
    }

    pub fn colours(&mut self, area: Rectangle) -> Vec<iced::Color> {
        let picture = self.pixels();
        let (left, top) = (area.x.max(0.0) as u32, area.y.max(0.0) as u32);
        let right = ((area.x + area.width).ceil() as u32).min(picture.width());
        let bottom = ((area.y + area.height).ceil() as u32).min(picture.height());
        (top..bottom)
            .flat_map(|y| (left..right).map(move |x| (x, y)))
            .map(|(x, y)| {
                let [red, green, blue, _] = picture.get_pixel(x, y).0;
                iced::Color::from_rgb8(red, green, blue)
            })
            .collect()
    }
}
