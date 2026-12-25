use crate::app::chooser::ChooserMessage;
use crate::app::effect::{Effect, Emit, Env, Runtime};
use crate::app::message::{DragMessage, DropZone, Message};
use crate::app::{App, Start, ids};
use crate::drag_icon;
use crate::native_drag::NativeDrag;
use crate::ui;
use iced::advanced::widget::{self, operation::scrollable::AbsoluteOffset};
use iced::futures::channel::mpsc::{UnboundedReceiver, unbounded};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key};
use iced::widget::{Id, operation, selector};
use iced::{Event, Rectangle, Size, Subscription, Task, event, window};
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;
use zestfiles_core::chooser::{Answer, Request};
use zestfiles_core::config::Config;
use zestfiles_core::session::Session;

pub struct Shell {
    pub app: App,
    runtime: Runtime,
    drag: NativeDrag,
    answer: Arc<Mutex<Option<Answer>>>,
    window: Option<window::Id>,
}

pub fn translate(event: &Event, status: event::Status, id: window::Id) -> Option<Message> {
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Enter | Named::Space | Named::Delete),
            repeat: true,
            ..
        }) => None,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            text,
            ..
        }) if status == event::Status::Ignored || *key == Key::Named(Named::Escape) => {
            Some(Message::Key {
                key: key.clone(),
                modified: modified_key.clone(),
                modifiers: *modifiers,
                text: text.as_ref().map(ToString::to_string),
            })
        }
        Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
            Some(Message::Modifiers(*modifiers))
        }
        Event::Window(window::Event::Opened { .. }) => Some(Message::Opened(id)),
        Event::Window(window::Event::Resized(size)) => Some(Message::Resized(*size)),
        Event::Window(window::Event::Focused) => Some(Message::Focused(true)),
        Event::Window(window::Event::Unfocused) => Some(Message::Focused(false)),
        Event::Window(window::Event::CloseRequested) => Some(Message::CloseRequested),
        _ => None,
    }
}

pub fn located(
    found: &[(Id, Rectangle)],
    zones: Vec<(Id, DropZone)>,
) -> Vec<(DropZone, Rectangle)> {
    zones
        .into_iter()
        .flat_map(|(id, zone)| {
            found
                .iter()
                .filter(move |(known, _)| *known == id)
                .map(move |(_, bounds)| (zone.clone(), *bounds))
        })
        .collect()
}

pub fn zone_bounds(candidate: selector::Candidate<'_>) -> Option<(Id, Rectangle)> {
    Some((candidate.id()?.clone(), candidate.visible_bounds()?))
}

impl Shell {
    pub fn new(
        env: Env,
        config: Config,
        session: Session,
        start: Start,
    ) -> (Self, UnboundedReceiver<Message>) {
        let (sender, receiver) = unbounded();
        let sender = Mutex::new(sender);
        let emit: Emit = Arc::new(move |message| {
            let _ = sender
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .unbounded_send(message);
        });
        let env = Arc::new(env);
        let runtime = Runtime::new(env.clone(), emit);
        let app = App::new(env, config, session, start);
        let drag = NativeDrag::default();
        drag.set_scale(app.config.appearance.scale);
        let answer = Arc::default();
        let window = None;
        (
            Self {
                app,
                runtime,
                drag,
                answer,
                window,
            },
            receiver,
        )
    }

    pub fn answer(&self) -> Option<Answer> {
        lock(&self.answer).clone()
    }

    pub fn begin(&mut self, receiver: UnboundedReceiver<Message>) -> Task<Message> {
        Task::batch([Task::stream(receiver), self.perform()])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let message = match message {
            Message::Opened(id) => {
                let opened = self.opened(id);
                self.app.handle(message);
                return Task::batch([opened, self.perform()]);
            }
            Message::From(id, _) if self.window.is_some_and(|window| window != id) => {
                return Task::none();
            }
            Message::From(_, message) => *message,
            message => message,
        };
        self.app.now = Instant::now();
        self.app.handle(message);
        self.drag.set_scale(self.app.config.appearance.scale);
        self.perform()
    }

    fn opened(&mut self, id: window::Id) -> Task<Message> {
        let old = self.window.replace(id).filter(|old| *old != id);
        let connect = if self.app.leaving.small {
            Task::none()
        } else {
            self.drag.connect(id, self.runtime.emit.clone())
        };
        match old {
            Some(old) => Task::batch([window::close(old), connect]),
            None => connect,
        }
    }

    fn perform(&mut self) -> Task<Message> {
        let tasks: Vec<Task<Message>> = self
            .app
            .take_effects()
            .into_iter()
            .map(|effect| self.perform_one(effect))
            .collect();
        Task::batch(tasks)
    }

    fn perform_one(&mut self, effect: Effect) -> Task<Message> {
        match effect {
            Effect::Focus(id) => operation::focus(id),
            Effect::FocusNext(forward) => widget::operate(ui::focus::step(forward)),
            Effect::FocusArea(forward) => widget::operate(ui::focus::step_part(forward)),
            Effect::FocusBar(forward) => widget::operate(ui::focus::step_bar(forward)),
            Effect::OfferFocus(id) => widget::operate(ui::focus::offer(id)),
            Effect::UnlessTyping(command) => {
                selector::find_all(ui::focus::typing()).map(move |fields| {
                    if fields.is_empty() {
                        Message::Command(command)
                    } else {
                        Message::Nothing
                    }
                })
            }
            Effect::SelectText(id, usize::MAX) => {
                operation::focus(id.clone()).chain(operation::select_all(id))
            }
            Effect::SelectText(id, length) => {
                operation::focus(id.clone()).chain(operation::select_range(id, 0, length))
            }
            Effect::Scroll(pane, offset) => operation::scroll_to(
                ids::files(pane),
                AbsoluteOffset {
                    x: None,
                    y: Some(offset),
                },
            ),
            Effect::ScrollTo(id, offset) => operation::scroll_to(
                id,
                AbsoluteOffset {
                    x: None,
                    y: Some(offset),
                },
            ),
            Effect::Locate {
                point,
                zones,
                dropped,
            } => selector::find_all(zone_bounds).map(move |found| {
                Message::Drag(DragMessage::Located {
                    point,
                    zones: located(&found, zones.clone()),
                    dropped: dropped.clone(),
                })
            }),
            Effect::StartDrag(paths) => {
                let picture = drag_icon::picture(&self.app, &paths);
                if self.drag.start(&paths, picture) {
                    Task::none()
                } else {
                    Task::done(Message::Drag(DragMessage::Refused))
                }
            }
            Effect::AcceptDrop(action) => {
                self.drag.accept(action);
                Task::none()
            }
            Effect::Window { size, small } => {
                self.drag.disconnect();
                let scale = self.app.config.appearance.scale;
                window::open(settings(size, small, scale)).1.discard()
            }
            Effect::Exit => {
                if let Some(chooser) = &mut self.app.chooser {
                    *lock(&self.answer) = chooser.outcome.take();
                }
                self.runtime.finish();
                self.drag.disconnect();
                iced::exit()
            }
            effect => {
                self.runtime.run(effect);
                Task::none()
            }
        }
    }

    pub fn view(&self) -> ui::kit::Element<'_> {
        ui::view(&self.app)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let events = event::listen_with(|event, status, id| {
            translate(&event, status, id).map(|message| match message {
                Message::Opened(_) => message,
                message => Message::From(id, Box::new(message)),
            })
        });
        match self.app.tick_every() {
            Some(every) => {
                Subscription::batch([events, iced::time::every(every).map(|_| Message::Tick)])
            }
            None => events,
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn wait_for_end(input: impl Read + Send + 'static, emit: Emit) {
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut { input }, &mut std::io::sink());
        emit(Message::Chooser(ChooserMessage::Abandoned));
    });
}

pub fn choose(request: Box<Request>) -> Result<Option<Answer>, iced::Error> {
    let answer = Arc::default();
    let start = Start {
        choose: Some(request),
        ..Start::default()
    };
    open(start, Arc::clone(&answer))?;
    Ok(lock(&answer).take())
}

pub fn settings(size: Size, small: bool, scale: f32) -> window::Settings {
    let fixed = small.then(|| Size::new(size.width * scale, size.height * scale));
    window::Settings {
        size,
        min_size: Some(fixed.unwrap_or(Size::new(420.0, 300.0))),
        max_size: fixed,
        resizable: !small,
        transparent: true,
        exit_on_close_request: false,
        platform_specific: window::settings::PlatformSpecific {
            application_id: "zestfiles".into(),
            ..window::settings::PlatformSpecific::default()
        },
        ..window::Settings::default()
    }
}

pub fn run(start: Start) -> iced::Result {
    open(start, Arc::default())
}

fn open(start: Start, answer: Arc<Mutex<Option<Answer>>>) -> iced::Result {
    let choosing = start.choose.is_some();
    let attached = start
        .choose
        .as_ref()
        .is_some_and(|request| request.attached);
    let env = start.env(Env::system());
    let (config, warnings) = zestfiles_core::config::load(&env.config_file)
        .unwrap_or_else(|error| (Config::default(), vec![error.to_string()]));
    let session = start.session(&env);
    let size = Size::new(session.width, session.height);
    let first = Mutex::new(Some((env, config, session, start, warnings)));

    let mut settings = settings(size, false, 1.0);
    if choosing {
        settings.platform_specific.application_id = "zestfiles-chooser".into();
    }

    iced::application(
        move || {
            let (env, config, session, start, warnings) = first
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
                .unwrap_or_else(|| {
                    (
                        Env::system(),
                        Config::default(),
                        Session::default(),
                        Start::default(),
                        Vec::new(),
                    )
                });
            let (mut shell, receiver) = Shell::new(env, config, session, start);
            shell.answer = Arc::clone(&answer);
            if attached {
                wait_for_end(std::io::stdin(), shell.runtime.emit.clone());
            }
            for warning in warnings {
                shell.app.toast(crate::app::ToastKind::Error, warning);
            }
            let task = shell.begin(receiver);
            (shell, task)
        },
        Shell::update,
        Shell::view,
    )
    .title(|shell: &Shell| shell.app.title())
    .subscription(Shell::subscription)
    .theme(|shell: &Shell| shell.app.style.theme())
    .style(|shell: &Shell, _| iced::theme::Style {
        background_color: iced::Color::TRANSPARENT,
        text_color: shell.app.style.text,
    })
    .scale_factor(|shell: &Shell| shell.app.config.appearance.scale)
    .antialiasing(true)
    .window(settings)
    .run()
}
