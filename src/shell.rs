use crate::app::effect::{Effect, Emit, Env, Runtime};
use crate::app::message::{DragMessage, DropZone, Message};
use crate::app::{App, Start, ids};
use crate::ui;
use iced::advanced::widget::{self, operation::scrollable::AbsoluteOffset};
use iced::futures::StreamExt;
use iced::futures::channel::mpsc::{UnboundedReceiver, unbounded};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key};
use iced::widget::{Id, operation, selector};
use iced::{Event, Rectangle, Size, Subscription, Task, event, window};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use zestfiles_core::config::Config;
use zestfiles_core::session::Session;

pub struct Shell {
    pub app: App,
    runtime: Runtime,
}

pub fn translate(event: &Event, status: event::Status) -> Option<Message> {
    match event {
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
        .filter_map(|(id, zone)| {
            let bounds = found.iter().find(|(known, _)| *known == id)?.1;
            Some((zone, bounds))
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
        (Self { app, runtime }, receiver)
    }

    pub fn begin(&mut self, receiver: UnboundedReceiver<Message>) -> Task<Message> {
        Task::batch([
            Task::stream(receiver.map(|message| message)),
            self.perform(),
        ])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        self.app.now = Instant::now();
        self.app.handle(message);
        self.perform()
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
            Effect::StartDrag(_) | Effect::AcceptDrop(_) => Task::none(),
            Effect::Exit => iced::exit(),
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
        let events = event::listen_with(|event, status, _| translate(&event, status));
        if self.app.needs_tick() {
            Subscription::batch([
                events,
                iced::time::every(Duration::from_millis(250)).map(|_| Message::Tick),
            ])
        } else {
            events
        }
    }
}

pub fn run(start: Start) -> iced::Result {
    let env = Env::system();
    let (config, warnings) = zestfiles_core::config::load(&env.config_file)
        .unwrap_or_else(|error| (Config::default(), vec![error.to_string()]));
    let session = zestfiles_core::session::load(&env.session_file);
    let size = Size::new(session.width, session.height);
    let transparent = config.appearance.opacity < 1.0;
    let first = Mutex::new(Some((env, config, session, start, warnings)));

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
    .window(window::Settings {
        size,
        min_size: Some(Size::new(420.0, 300.0)),
        transparent,
        exit_on_close_request: false,
        platform_specific: window::settings::PlatformSpecific {
            application_id: "zestfiles".into(),
            ..window::settings::PlatformSpecific::default()
        },
        ..window::Settings::default()
    })
    .run()
}
