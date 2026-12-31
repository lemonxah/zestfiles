use crate::app::dialog::Dialog;
use crate::app::message::{Message, PaneMessage};
use crate::app::pane::Pane;
use crate::app::{App, pane_message};
use crate::ui::dialogs;
use crate::ui::focus::{self, Arrow, Part, Pick, Reveal, Survey};
use crate::ui::kit::Element;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Id, Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::{Event, Length, Rectangle, Size, Theme, Vector};

type Passes<'a> = Box<dyn Fn(&Key, &Key, Modifiers) -> bool + 'a>;

pub struct Area<'a> {
    content: Element<'a>,
    id: Id,
    awake: bool,
    leave: Option<Message>,
    passes: Option<Passes<'a>>,
}

pub fn group<'a>(content: impl Into<Element<'a>>) -> Area<'a> {
    area(focus::group(), content)
}

pub fn dialog<'a>(app: &'a App, dialog: &'a Dialog) -> Area<'a> {
    let recording = matches!(dialog, Dialog::Preferences(open) if open.recording.is_some());
    area(Id::new("dialog-keys"), dialogs::view(app, dialog)).awake(!recording)
}

pub fn part<'a>(app: &'a App, part: Part, content: impl Into<Element<'a>>) -> Area<'a> {
    let mut area = area(part.id(), content).awake(app.areas_take_keys());
    area.passes = Some(Box::new(|key, modified, modifiers| {
        app.passes_an_area(key, modified, modifiers)
    }));
    area
}

pub fn search<'a>(app: &'a App, pane: &'a Pane, content: impl Into<Element<'a>>) -> Area<'a> {
    let mut area = part(app, Part::Search, content);
    area.leave = Some(pane_message(pane.id, PaneMessage::FieldLeft));
    if app.pane().id != pane.id {
        area.id = Id::new("other-search");
    }
    area
}

pub fn space<'a>(app: &'a App, pane: &'a Pane, content: impl Into<Element<'a>>) -> Area<'a> {
    let mut area = part(app, Part::Space, content);
    if app.pane().id != pane.id {
        area.id = Id::new("other-space");
    }
    area
}

pub fn comparison<'a>(app: &'a App, content: impl Into<Element<'a>>) -> Area<'a> {
    part(app, Part::Comparison, content)
}

pub fn columns<'a>(app: &'a App, pane: &'a Pane, content: impl Into<Element<'a>>) -> Area<'a> {
    let mut area = part(app, Part::Columns, content);
    if app.pane().id != pane.id {
        area.id = Id::new("other-columns");
    }
    area
}

pub fn area<'a>(id: Id, content: impl Into<Element<'a>>) -> Area<'a> {
    Area {
        content: content.into(),
        id,
        awake: true,
        leave: None,
        passes: None,
    }
}

impl<'a> Area<'a> {
    pub fn awake(mut self, awake: bool) -> Self {
        self.awake = awake;
        self
    }

    fn pick(
        &mut self,
        target: Option<usize>,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
    ) {
        let content = self.content.as_widget_mut();
        let mut pick = Pick::new(target);
        content.operate(tree, layout, renderer, &mut pick);
        if let Some(found) = pick.found {
            content.operate(tree, layout, renderer, &mut Reveal(found));
        }
    }
}

fn arrow(key: &Key, modifiers: Modifiers) -> Option<Arrow> {
    let Key::Named(name) = key else {
        return None;
    };
    if !modifiers.is_empty() {
        return None;
    }
    Some(match name {
        Named::ArrowUp => Arrow::Up,
        Named::ArrowDown => Arrow::Down,
        Named::ArrowLeft => Arrow::Left,
        Named::ArrowRight => Arrow::Right,
        Named::Home => Arrow::First,
        Named::End => Arrow::Last,
        _ => return None,
    })
}

impl Widget<Message, Theme, iced::Renderer> for Area<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(Some(&self.id), layout.bounds());
        operation.traverse(&mut |operation| {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                operation,
            );
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let press = match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modified_key,
                modifiers,
                ..
            }) => Some((key, modified_key, *modifiers)),
            _ => None,
        };
        if press.is_some() && !self.awake {
            return;
        }
        let tree = &mut tree.children[0];
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
        let Some((key, modified, modifiers)) = press.filter(|_| !shell.is_event_captured()) else {
            return;
        };
        let mut survey = Survey::default();
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, &mut survey);
        let typing = survey.is_typing();
        if !survey.has_focus() || typing && self.leave.is_none() {
            return;
        }
        if typing
            && modifiers.is_empty()
            && matches!(key, Key::Named(Named::ArrowDown | Named::Enter))
            && let Some(leave) = self.leave.clone()
        {
            self.pick(None, tree, layout, renderer);
            shell.publish(leave);
            shell.capture_event();
            shell.request_redraw();
            return;
        }
        let step = self.passes.is_some()
            && *key == Key::Named(Named::Tab)
            && (modifiers - Modifiers::SHIFT).is_empty();
        let arrow = arrow(key, modifiers).filter(|_| !typing);
        if step || arrow.is_some() {
            let target = match arrow {
                Some(arrow) => survey.towards(arrow),
                None => survey.next(!modifiers.shift()),
            };
            if target.is_some() {
                self.pick(target, tree, layout, renderer);
                shell.invalidate_layout();
                shell.request_redraw();
            }
            shell.capture_event();
            return;
        }
        let Some(passes) = self.passes.as_ref().filter(|_| !typing) else {
            return;
        };
        if *key == Key::Named(Named::Escape) {
            self.pick(None, tree, layout, renderer);
            shell.publish(Message::ListClosed);
            shell.capture_event();
            shell.request_redraw();
        } else if !passes(key, modified, modifiers) {
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<Area<'a>> for Element<'a> {
    fn from(area: Area<'a>) -> Self {
        iced::Element::new(area)
    }
}
