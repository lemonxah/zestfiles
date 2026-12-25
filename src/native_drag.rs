use crate::app::effect::Emit;
use crate::app::message::{DragMessage, DropAction, Dropped, Message};
use crate::drag_icon::Picture;
use iced::{Point, Task, window};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use zestfiles_core::web::SentPicture;
use zestfiles_dnd::{Action, DragAndDrop, Event, Icon};

#[derive(Clone, Default)]
pub struct NativeDrag {
    connection: Arc<Mutex<Option<DragAndDrop>>>,
    scale: Arc<AtomicU32>,
}

fn to_action(action: DropAction) -> Action {
    match action {
        DropAction::Copy => Action::Copy,
        DropAction::Move => Action::Move,
        DropAction::Link => Action::Link,
    }
}

fn from_action(action: Action) -> DropAction {
    match action {
        Action::Copy => DropAction::Copy,
        Action::Move => DropAction::Move,
        Action::Link => DropAction::Link,
    }
}

pub fn translate(event: Event, scale: f32) -> DragMessage {
    let point = |x: f64, y: f64| Point::new(x as f32 / scale, y as f32 / scale);
    match event {
        Event::Enter { x, y } | Event::Motion { x, y } => DragMessage::Motion(point(x, y)),
        Event::Files { paths, actions } => DragMessage::Files {
            paths,
            copy_only: !actions.contains(&Action::Move),
        },
        Event::Leave => DragMessage::Leave,
        Event::Drop {
            x,
            y,
            paths,
            action,
        } => DragMessage::Drop {
            point: point(x, y),
            paths,
            action: from_action(action),
        },
        Event::DropText { x, y, text } => DragMessage::DropText {
            point: point(x, y),
            text,
        },
        Event::DropLink { x, y, url, title } => DragMessage::DropOther {
            point: point(x, y),
            dropped: Dropped::Link { url, title },
        },
        Event::DropData {
            x,
            y,
            mime,
            name,
            address,
            data,
        } => DragMessage::DropOther {
            point: point(x, y),
            dropped: Dropped::Data {
                address,
                picture: SentPicture { mime, name, data },
            },
        },
        Event::SourceFinished { action } => DragMessage::Finished(action.map(from_action)),
    }
}

impl NativeDrag {
    pub fn set_scale(&self, scale: f32) {
        self.scale.store(scale.to_bits(), Ordering::Relaxed);
    }

    fn connection(&self) -> Option<DragAndDrop> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn connect(&self, id: window::Id, emit: Emit) -> Task<Message> {
        let place = self.connection.clone();
        let scale = self.scale.clone();
        window::run(id, move |window| {
            let connected = DragAndDrop::from_handles(window, move |event| {
                let scale = f32::from_bits(scale.load(Ordering::Relaxed)).max(0.1);
                emit(Message::Drag(translate(event, scale)));
            });
            match connected {
                Ok(drag) => {
                    *place.lock().unwrap_or_else(PoisonError::into_inner) = Some(drag);
                    Message::Drag(DragMessage::Ready)
                }
                Err(_) => Message::Nothing,
            }
        })
    }

    pub fn disconnect(&self) {
        let old = self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        drop(old);
    }

    pub fn start(&self, paths: &[PathBuf], picture: Option<Picture>) -> bool {
        let icon = picture.map(|picture| Icon {
            width: picture.width,
            height: picture.height,
            rgba: picture.rgba,
        });
        self.connection().is_some_and(|drag| {
            drag.start(paths, &[Action::Copy, Action::Move, Action::Link], icon)
                .is_ok()
        })
    }

    pub fn activate(&self, token: String) {
        if let Some(drag) = self.connection() {
            drag.activate(token);
        }
    }

    pub fn accept(&self, action: Option<DropAction>) {
        if let Some(drag) = self.connection() {
            drag.set_target(action.map(to_action));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_follow_the_scale_of_the_window() {
        match translate(Event::Motion { x: 30.0, y: 15.0 }, 1.5) {
            DragMessage::Motion(point) => assert_eq!(point, Point::new(20.0, 10.0)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_drop_keeps_its_files_and_action() {
        let event = Event::Drop {
            x: 1.0,
            y: 2.0,
            paths: vec!["/a".into()],
            action: Action::Link,
        };
        match translate(event, 1.0) {
            DragMessage::Drop {
                point,
                paths,
                action,
            } => {
                assert_eq!(point, Point::new(1.0, 2.0));
                assert_eq!(paths, [PathBuf::from("/a")]);
                assert_eq!(action, DropAction::Link);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn links_and_data_are_passed_on() {
        let link = Event::DropLink {
            x: 3.0,
            y: 6.0,
            url: "https://a.example".into(),
            title: Some("A".into()),
        };
        let data = Event::DropData {
            x: 3.0,
            y: 6.0,
            mime: "image/png".into(),
            name: None,
            address: Some("https://a.example/b".into()),
            data: vec![1, 2],
        };
        let expected = [
            Dropped::Link {
                url: "https://a.example".into(),
                title: Some("A".into()),
            },
            Dropped::Data {
                address: Some("https://a.example/b".into()),
                picture: SentPicture {
                    mime: "image/png".into(),
                    name: None,
                    data: vec![1, 2],
                },
            },
        ];
        for (event, expected) in [link, data].into_iter().zip(expected) {
            match translate(event, 1.5) {
                DragMessage::DropOther { point, dropped } => {
                    assert_eq!(point, Point::new(2.0, 4.0));
                    assert_eq!(dropped, expected);
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_source_that_only_copies_is_marked() {
        for (actions, expected) in [
            (vec![Action::Copy, Action::Move], false),
            (vec![Action::Copy], true),
        ] {
            let event = Event::Files {
                paths: vec!["/a".into()],
                actions,
            };
            match translate(event, 1.0) {
                DragMessage::Files { paths, copy_only } => {
                    assert_eq!(paths, [PathBuf::from("/a")]);
                    assert_eq!(copy_only, expected);
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn without_a_connection_nothing_starts() {
        let drag = NativeDrag::default();
        assert!(!drag.start(&["/a".into()], None));
        drag.accept(Some(DropAction::Copy));
    }
}
