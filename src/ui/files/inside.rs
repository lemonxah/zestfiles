use crate::app::message::Message;
use crate::app::pane::Pane;
use crate::app::{App, ids};
use crate::ui::kit::{Element, fade, nothing};
use iced::advanced::image::{FilterMethod, Handle, Image, Renderer as _};
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::Tree;
use iced::advanced::{Renderer as _, Widget, mouse, renderer};
use iced::border::{Border, Radius};
use iced::widget::{Column, Row, container};
use iced::{Alignment, Color, ContentFit, Length, Padding, Point, Radians, Rectangle, Size, Theme};
use zestfiles_core::Entry;

const TOP: f32 = 0.32;
const WIDE: f32 = 0.74;
const HIGH: f32 = 0.5;
const EDGE: f32 = 1.0;
const GAP: f32 = 2.0;

pub fn inside<'a>(app: &App, pane: &Pane, entry: &Entry, size: f32, strength: f32) -> Element<'a> {
    let pictures = app.previews_inside(pane, entry);
    if pictures.is_empty() {
        return nothing();
    }
    let columns = if pictures.len() == 1 { 1 } else { 2 };
    let rows = pictures.len().div_ceil(columns);
    let share = |room: f32, count: usize| {
        ((room - GAP * (count - 1) as f32) / count as f32)
            .floor()
            .max(1.0)
    };
    let room = Size::new(share(size * WIDE, columns), share(size * HIGH, rows));
    let lines = pictures.chunks(columns).map(|line| {
        Row::with_children(line.iter().map(|handle| {
            Element::new(Print {
                handle: handle.clone(),
                room,
                strength,
            })
        }))
        .spacing(GAP)
        .into()
    });
    container(
        container(
            Column::with_children(lines)
                .spacing(GAP)
                .align_x(Alignment::Center),
        )
        .id(ids::inside(&entry.path))
        .center_x(Length::Fill)
        .center_y(size * HIGH),
    )
    .padding(Padding::default().top((size * TOP).round()))
    .width(size)
    .into()
}

struct Print {
    handle: Handle,
    room: Size,
    strength: f32,
}

fn fitted(picture: Size<u32>, room: Rectangle) -> Option<Rectangle> {
    if picture.width == 0 || picture.height == 0 {
        return None;
    }
    let picture = Size::new(picture.width as f32, picture.height as f32);
    let size = ContentFit::ScaleDown.fit(picture, room.shrink(EDGE).size());
    let size = Size::new(size.width.round().max(1.0), size.height.round().max(1.0));
    Some(Rectangle::new(
        Point::new(
            (room.center_x() - size.width / 2.0).round(),
            (room.center_y() - size.height / 2.0).round(),
        ),
        size,
    ))
}

impl Widget<Message, Theme, iced::Renderer> for Print {
    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.room.width),
            Length::Fixed(self.room.height),
        )
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, self.room.width, self.room.height)
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let Some(bounds) = renderer
            .measure_image(&self.handle)
            .and_then(|size| fitted(size, layout.bounds()))
        else {
            return;
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: bounds.expand(EDGE),
                border: Border {
                    radius: Radius::from(1.0),
                    ..Border::default()
                },
                ..renderer::Quad::default()
            },
            fade(Color::WHITE, 0.9 * self.strength),
        );
        renderer.draw_image(
            Image {
                handle: self.handle.clone(),
                filter_method: FilterMethod::default(),
                rotation: Radians(0.0),
                border_radius: Radius::default(),
                opacity: self.strength,
                snap: true,
            },
            bounds,
            *viewport,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_keeps_its_shape_and_stays_in_its_place() {
        let room = Rectangle::new(Point::new(10.0, 20.0), Size::new(40.0, 30.0));
        for (width, height) in [(400, 100), (100, 400), (1, 900), (900, 1), (8, 6)] {
            let place = fitted(Size::new(width, height), room).unwrap();
            assert!(place.expand(EDGE).is_within(&room), "{place:?}");
        }
        let wide = fitted(Size::new(380, 95), room).unwrap();
        assert_eq!(wide.size(), Size::new(38.0, 10.0));
        let small = fitted(Size::new(8, 6), room).unwrap();
        assert_eq!(small.size(), Size::new(8.0, 6.0));
        assert_eq!(fitted(Size::new(0, 5), room), None);
    }
}
