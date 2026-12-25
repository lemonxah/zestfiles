use crate::app::message::{DropAction, DropZone, Message};
use crate::app::{App, Drag};
use crate::ui::kit::{self, Element, SMALL, nothing, panel};
use crate::ui::shorten;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{mouse, renderer};
use iced::widget::{Id, column, container, row};
use iced::{Alignment, Length, Padding, Point, Rectangle, Size};
use zestfiles_core::entry::display_name;
use zestfiles_core::format::count;
use zestfiles_core::nav::Location;

const AWAY: f32 = 16.0;
const PICTURE: f32 = 40.0;
const MARGIN: f32 = 4.0;

pub fn label_id() -> Id {
    Id::new("drag")
}

pub fn view<'a>(app: &'a App, drag: &'a Drag) -> Element<'a> {
    let style = app.style;
    let outcome = outcome(app, drag);
    if (drag.native && drag.over.is_none()) || (drag.paths.is_empty() && outcome.is_none()) {
        return nothing();
    }
    let small = style.size * SMALL;
    let files = match drag.paths.as_slice() {
        [] => nothing(),
        [one] => row![
            kit::symbol(
                if is_folder(app, drag) {
                    "folder"
                } else {
                    "file"
                },
                style.size * 1.1,
                style.muted,
            ),
            container(shorten::name(style, display_name(one))).padding(Padding::ZERO.left(8)),
        ]
        .align_y(Alignment::Center)
        .into(),
        many => row![
            kit::symbol("documents", style.size * 1.1, style.muted),
            container(shorten::line(style, count(many.len(), "item", "items")))
                .padding(Padding::ZERO.left(8)),
        ]
        .align_y(Alignment::Center)
        .into(),
    };
    let result = match outcome {
        Some((symbol, text)) => row![
            kit::symbol(symbol, style.size * 1.1, style.accent),
            container(shorten::name(style, text).size(small).colour(style.muted))
                .padding(Padding::ZERO.left(8)),
        ]
        .align_y(Alignment::Center)
        .into(),
        None => nothing(),
    };
    Element::new(Near {
        point: drag.point,
        picture: if drag.native && drag.own {
            PICTURE
        } else {
            0.0
        },
        width: style.size * 22.0,
        content: container(column![files, result].spacing(if drag.paths.is_empty() {
            0
        } else {
            2
        }))
        .id(label_id())
        .padding([6, 10])
        .style(move |_| panel(style))
        .into(),
    })
}

fn is_folder(app: &App, drag: &Drag) -> bool {
    drag.paths.first().is_some_and(|path| {
        app.tab()
            .panes
            .iter()
            .find_map(|pane| pane.find(path))
            .is_some_and(|entry| entry.is_dir())
    })
}

fn outcome(app: &App, drag: &Drag) -> Option<(&'static str, String)> {
    let action = drag.action?;
    let target = drag.over.as_ref()?;
    match target.zone {
        DropZone::Trash => return Some(("user-trash", "Move to trash".into())),
        DropZone::Bookmarks => return Some(("bookmark-new", "Add to bookmarks".into())),
        _ => {}
    }
    let folder = Location::Path(target.folder.clone()?).title(&app.env.home);
    if app.config.behaviour.ask_on_drop && app.modifiers.is_empty() {
        return Some(("go-next", format!("Drop into {folder}")));
    }
    Some(match action {
        DropAction::Copy => ("edit-copy", format!("Copy to {folder}")),
        DropAction::Move => ("go-next", format!("Move to {folder}")),
        DropAction::Link => ("insert-link", format!("Link in {folder}")),
    })
}

struct Near<'a> {
    point: Point,
    picture: f32,
    width: f32,
    content: Element<'a>,
}

fn place(point: Point, picture: f32, size: Size, window: Size) -> Point {
    let x = point.x + AWAY + picture;
    let y = point.y + AWAY;
    let right = window.width - size.width - MARGIN;
    let bottom = window.height - size.height - MARGIN;
    let y = if y > bottom {
        point.y - AWAY / 2.0 - size.height
    } else {
        y
    };
    Point::new(
        x.min(right).max(MARGIN.min(right.max(0.0))),
        y.min(bottom).max(MARGIN.min(bottom.max(0.0))),
    )
}

impl Widget<Message, iced::Theme, iced::Renderer> for Near<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let window = limits.max();
        let most = Size::new(
            self.width.min(window.width - 2.0 * MARGIN).max(0.0),
            (window.height - 2.0 * MARGIN).max(0.0),
        );
        let node = self.content.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, most),
        );
        let at = place(self.point, self.picture, node.size(), window);
        layout::Node::with_children(window, vec![node.move_to(at)])
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        for (tree, layout) in tree.children.iter().zip(layout.children()) {
            self.content
                .as_widget()
                .draw(tree, renderer, theme, defaults, layout, cursor, viewport);
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        for (tree, layout) in tree.children.iter_mut().zip(layout.children()) {
            self.content
                .as_widget_mut()
                .operate(tree, layout, renderer, operation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_stays_inside_the_window_and_off_the_pointer() {
        let window = Size::new(420.0, 300.0);
        let label = Size::new(120.0, 40.0);
        for picture in [0.0, PICTURE] {
            for x in 0..=42 {
                for y in 0..=30 {
                    let point = Point::new(x as f32 * 10.0, y as f32 * 10.0);
                    let at = Rectangle::new(place(point, picture, label, window), label);
                    assert!(at.is_within(&Rectangle::with_size(window)), "{at:?}");
                    assert!(!at.contains(point), "{at:?} covers {point:?}");
                }
            }
        }
        let point = Point::new(50.0, 50.0);
        let beside = place(point, PICTURE, label, window);
        assert_eq!(beside.x, place(point, 0.0, label, window).x + PICTURE);
    }

    #[test]
    fn a_label_larger_than_the_window_starts_at_its_corner() {
        let at = place(
            Point::new(50.0, 50.0),
            0.0,
            Size::new(500.0, 400.0),
            Size::new(420.0, 300.0),
        );
        assert_eq!(at, Point::ORIGIN);
    }
}
