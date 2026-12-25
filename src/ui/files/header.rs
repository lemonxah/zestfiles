use crate::app::layout::PADDING;
use crate::app::menus::column_title;
use crate::app::message::{Message, PaneId, PaneMessage};
use crate::app::pane::Pane;
use crate::app::{App, DETAILS_HEADER, ids};
use crate::ui::area;
use crate::ui::files::carry::Carry;
use crate::ui::files::columns::{Slot, align, least_name};
use crate::ui::files::fit::fit;
use crate::ui::files::item::MARGIN;
use crate::ui::keyed::{Reply, Stroke, press};
use crate::ui::kit::{self, Element, Look, SMALL, nothing};
use crate::ui::pointer::{self, Kind};
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, renderer};
use iced::alignment::Horizontal;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{Id, Row, button, column, container, row, space, stack};
use iced::{Alignment, Event, Length, Padding, Point, Rectangle, Size, Theme};
use zestfiles_core::config::Column;
use zestfiles_core::keymap::Command;

const GRIP: f32 = 9.0;
const STEP: f32 = 10.0;

pub fn view<'a>(app: &'a App, pane: &'a Pane, slots: &[Slot]) -> Element<'a> {
    let style = app.style;
    let id = pane.id;
    let cells = (0..slots.len()).map(|at| cell(app, pane, slots, at));
    let bar = stack![
        Element::from(Carry {
            style,
            pane: id,
            slots: slots.to_vec(),
            titles: slots
                .iter()
                .map(|slot| column_title(slot.column, pane.is_trash()))
                .collect(),
            cells: Row::with_children(cells).height(Length::Fill).into(),
        }),
        grips(app, pane, slots),
    ]
    .height(DETAILS_HEADER - 1.0);
    let header = pointer::area(
        column![
            container(bar)
                .padding(Padding::default().left(PADDING))
                .width(Length::Fill)
                .clip(true),
            kit::line(style),
        ]
        .height(DETAILS_HEADER),
        move |pointer| match pointer.kind {
            Kind::Press(mouse::Button::Right) => {
                Message::Pane(id, PaneMessage::ColumnMenu(pointer.window))
            }
            _ => Message::Nothing,
        },
    );
    area::columns(app, pane, header).into()
}

fn spare(app: &App, pane: &Pane, slots: &[Slot]) -> f32 {
    let name = slots
        .iter()
        .find(|slot| slot.column == Column::Name)
        .map_or(0.0, |slot| slot.width);
    (name - least_name(&app.config, pane.zoom as f32)).max(0.0)
}

fn answer(app: &App, pane: &Pane, slots: &[Slot], at: usize, stroke: &Stroke<'_>) -> Option<Reply> {
    let Slot { column, width } = slots[at];
    let to = |message| Some(Reply::Stay(Message::Pane(pane.id, message)));
    if app.bound(stroke.key, stroke.modified, stroke.modifiers) == Some(Command::Menu) {
        let Rectangle { x, y, height, .. } = stroke.bounds;
        return to(PaneMessage::ColumnMenu(Point::new(x, y + height)));
    }
    let right = match stroke.key {
        Key::Named(Named::ArrowRight) => true,
        Key::Named(Named::ArrowLeft) => false,
        _ => return None,
    };
    if stroke.modifiers == Modifiers::SHIFT {
        let after = if right {
            Some(slots.get(at + 1)?.column)
        } else {
            at.checked_sub(1)?.checked_sub(1).map(|at| slots[at].column)
        };
        return to(PaneMessage::CarryColumn { column, after });
    }
    if stroke.modifiers != Modifiers::CTRL {
        return None;
    }
    if column == Column::Name {
        return Some(Reply::Stay(Message::Nothing));
    }
    let wider = if right {
        (width + STEP).min(width + spare(app, pane, slots))
    } else {
        width - STEP
    };
    to(PaneMessage::WidenColumn(column, wider))
}

fn cell<'a>(app: &'a App, pane: &'a Pane, slots: &[Slot], at: usize) -> Element<'a> {
    let style = app.style;
    let slot = slots[at];
    let slots = slots.to_vec();
    let label = column_title(slot.column, pane.is_trash());
    let key = slot.column.sort_key();
    let sorted = key == Some(pane.sort.key);
    let sort = key.map(|key| Message::Pane(pane.id, PaneMessage::SortBy(key)));
    let title = fit(style, label)
        .size(style.size * SMALL)
        .colour(if sorted { style.text } else { style.muted });
    let arrow = || {
        if sorted {
            let symbol = if pane.sort.descending {
                "chevron-down"
            } else {
                "chevron-up"
            };
            container(kit::symbol(symbol, style.size * SMALL, style.accent))
                .padding([0, 4])
                .id(ids::sort_arrow(pane.id))
                .into()
        } else {
            nothing()
        }
    };
    let content = if align(slot.column) == Horizontal::Right {
        row![arrow(), title, nothing()]
    } else {
        row![nothing(), title, arrow()]
    };
    let side = match align(slot.column) {
        Horizontal::Right => Alignment::End,
        _ => Alignment::Start,
    };
    container(
        press(
            style,
            container(content.align_y(Alignment::Center))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(side)
                .align_y(Alignment::Center)
                .clip(true),
            sort.clone(),
        )
        .by_key(sort.unwrap_or(Message::Nothing))
        .id(ids::column_button(pane.id, slot.column))
        .on_key(move |stroke| answer(app, pane, &slots, at, stroke))
        .ring_inside()
        .padding([0.0, MARGIN])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_, status| {
            let status = match status {
                button::Status::Disabled => button::Status::Active,
                other => other,
            };
            kit::button_style(style, Look::Flat, status)
        }),
    )
    .id(ids::column(pane.id, slot.column))
    .padding(Padding::default().vertical(2))
    .width(slot.width)
    .height(Length::Fill)
    .into()
}

fn grips<'a>(app: &'a App, pane: &'a Pane, slots: &[Slot]) -> Element<'a> {
    let at = slots
        .iter()
        .position(|slot| slot.column == Column::Name)
        .unwrap_or(0);
    let spare = spare(app, pane, slots);
    let mut parts: Vec<Element<'a>> = Vec::with_capacity(slots.len() * 2);
    for (index, pair) in slots.windows(2).enumerate() {
        let (slot, sign) = if index < at {
            (pair[0], 1.0)
        } else {
            (pair[1], -1.0)
        };
        let before = if index == 0 { GRIP / 2.0 } else { GRIP };
        parts.push(space().width((pair[0].width - before).max(0.0)).into());
        parts.push(iced::Element::new(Grip {
            style: app.style,
            pane: pane.id,
            column: slot.column,
            width: slot.width,
            most: slot.width + spare,
            sign,
        }));
    }
    Row::with_children(parts).height(Length::Fill).into()
}

struct Grip {
    style: Style,
    pane: PaneId,
    column: Column,
    width: f32,
    most: f32,
    sign: f32,
}

#[derive(Clone, Copy)]
struct Held {
    x: f32,
    width: f32,
    most: f32,
}

#[derive(Default)]
struct State {
    held: Option<Held>,
}

impl Widget<Message, Theme, iced::Renderer> for Grip {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(GRIP), Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, GRIP, Length::Fill)
    }

    fn operate(
        &mut self,
        _tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let id: Id = ids::grip(self.pane, self.column);
        operation.container(Some(&id), layout.bounds());
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let Event::Mouse(event) = event else {
            return;
        };
        match event {
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                if let Some(position) = cursor.position_over(layout.bounds()) {
                    state.held = Some(Held {
                        x: position.x,
                        width: self.width,
                        most: self.most,
                    });
                    shell.capture_event();
                }
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) | mouse::Event::CursorLeft
                if state.held.is_some() =>
            {
                state.held = None;
                shell.publish(Message::Pane(self.pane, PaneMessage::ResizeColumnDone));
                shell.capture_event();
            }
            mouse::Event::CursorMoved { .. } => {
                if let (Some(held), Some(position)) = (state.held, cursor.land().position()) {
                    let width = held.width + (position.x - held.x) * self.sign;
                    shell.publish(Message::Pane(
                        self.pane,
                        PaneMessage::ResizeColumn(self.column, width.min(held.most)),
                    ));
                    shell.capture_event();
                }
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().held.is_some() || cursor.is_over(layout.bounds()) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let active = tree.state.downcast_ref::<State>().held.is_some() || cursor.is_over(bounds);
        let (width, height, colour) = if active {
            (3.0, bounds.height, self.style.accent)
        } else {
            (1.0, (bounds.height * 0.5).round(), self.style.border)
        };
        renderer::Renderer::fill_quad(
            renderer,
            renderer::Quad {
                bounds: Rectangle {
                    x: (bounds.center_x() - width / 2.0).round(),
                    y: bounds.y + ((bounds.height - height) / 2.0).round(),
                    width,
                    height,
                },
                ..renderer::Quad::default()
            },
            colour,
        );
    }
}
