use crate::app::App;
use crate::app::message::Message;
use crate::ui::choice::Choice;
use crate::ui::icons::Icon;
use crate::ui::keyed::{self, Press, Reply, keyed, press};
use crate::ui::style::Style;
use crate::ui::symbols;
use iced::border::{Border, Radius};
use iced::widget::text::Wrapping;
use iced::widget::{
    Container, Id, Scrollable, Text, TextInput, Tooltip, button, checkbox, container, image,
    pick_list, progress_bar, rule, scrollable, slider, space, svg, text, text_input, toggler,
    tooltip,
};
use iced::{Alignment, Background, Color, ContentFit, Font, Length, Padding, Shadow, Vector};
use std::rc::Rc;

pub type Element<'a> = iced::Element<'a, Message>;

pub const GAP: f32 = 8.0;
pub const SMALL: f32 = 0.86;
pub const CONTROL_HEIGHT: f32 = 32.0;

pub fn nothing<'a>() -> Element<'a> {
    space().into()
}

pub fn fade(colour: Color, amount: f32) -> Color {
    Color {
        a: colour.a * amount,
        ..colour
    }
}

pub fn mix(first: Color, second: Color, amount: f32) -> Color {
    let blend = |first: f32, second: f32| first + (second - first) * amount;
    Color {
        r: blend(first.r, second.r),
        g: blend(first.g, second.g),
        b: blend(first.b, second.b),
        a: blend(first.a, second.a),
    }
}

pub fn tag_colour(style: Style, tag: &str) -> Color {
    let hue = match tag.to_lowercase().as_str() {
        "red" => 0.0,
        "orange" => 28.0,
        "yellow" => 50.0,
        "green" => 125.0,
        "blue" => 215.0,
        "purple" => 280.0,
        "grey" | "gray" => return style.muted,
        _ => return style.accent,
    };
    let Color { r, g, b, a } = style.danger;
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let part = |offset: f32| {
        let turn = (hue / 60.0_f32 + offset).rem_euclid(6.0);
        let share = (2.0 - (turn - 3.0).abs()).clamp(0.0, 1.0);
        least + (most - least) * share
    };
    Color {
        r: part(3.0),
        g: part(1.0),
        b: part(5.0),
        a,
    }
}

pub fn label<'a>(style: Style, content: impl text::IntoFragment<'a>) -> Text<'a> {
    text(content)
        .size(style.size)
        .font(style.font)
        .color(style.text)
        .wrapping(Wrapping::None)
}

pub fn wrapped<'a>(style: Style, content: impl text::IntoFragment<'a>) -> Text<'a> {
    label(style, content).wrapping(Wrapping::WordOrGlyph)
}

pub fn muted<'a>(style: Style, content: impl text::IntoFragment<'a>) -> Text<'a> {
    label(style, content).color(style.muted)
}

pub fn small<'a>(style: Style, content: impl text::IntoFragment<'a>) -> Text<'a> {
    muted(style, content).size(style.size * SMALL)
}

pub fn strong(style: Style) -> Font {
    Font {
        weight: iced::font::Weight::Semibold,
        ..style.font
    }
}

pub fn heading<'a>(style: Style, content: impl text::IntoFragment<'a>) -> Text<'a> {
    label(style, content)
        .size(style.size * 1.2)
        .font(strong(style))
}

pub fn symbol<'a>(name: &str, size: f32, colour: Color) -> Element<'a> {
    match symbols::find(name) {
        Some(handle) => svg(handle)
            .width(size)
            .height(size)
            .opacity(colour.a)
            .style(move |_, _| svg::Style {
                color: Some(colour),
            })
            .into(),
        None => space().width(size).height(size).into(),
    }
}

pub fn picture<'a>(icon: &Icon, size: f32) -> Element<'a> {
    match icon {
        Icon::Svg(handle) => svg(handle.clone()).width(size).height(size).into(),
        Icon::Image(handle) => image(handle.clone())
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .into(),
    }
}

pub fn themed<'a>(app: &App, names: &[&str], fallback: &str, size: f32) -> Element<'a> {
    match app.icons.find(names, size.ceil() as u32) {
        Some(icon) => picture(&icon, size),
        None => symbol(fallback, size, app.style.accent),
    }
}

pub fn border(style: Style) -> Border {
    Border {
        color: style.border,
        width: 1.0,
        radius: Radius::from(style.radius),
    }
}

pub fn panel(style: Style) -> container::Style {
    container::Style {
        text_color: Some(style.text),
        background: Some(Background::Color(style.raised)),
        border: border(style),
        shadow: Shadow {
            color: style.shadow,
            offset: Vector::new(0.0, 6.0),
            blur_radius: 24.0,
        },
        snap: true,
    }
}

pub fn filled(colour: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(colour)),
        ..container::Style::default()
    }
}

pub fn rounded(colour: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(Background::Color(colour)),
        border: Border {
            radius: Radius::from(radius),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Flat,
    Selected,
    Outlined,
    Primary,
    Danger,
}

pub fn button_style(style: Style, look: Look, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let (background, text, edge) = match look {
        Look::Flat => (
            if hovered {
                style.hover
            } else {
                Color::TRANSPARENT
            },
            style.text,
            Color::TRANSPARENT,
        ),
        Look::Selected => (style.selection, style.selection_text, Color::TRANSPARENT),
        Look::Outlined => (
            if hovered {
                mix(style.surface, style.text, 0.1)
            } else {
                style.surface
            },
            style.text,
            style.border,
        ),
        Look::Primary => (
            if hovered {
                mix(style.accent, style.text, 0.15)
            } else {
                style.accent
            },
            style.accent_text,
            Color::TRANSPARENT,
        ),
        Look::Danger => (
            if hovered {
                mix(style.danger, style.text, 0.15)
            } else {
                style.danger
            },
            style.background,
            Color::TRANSPARENT,
        ),
    };
    let amount = if status == button::Status::Disabled {
        0.4
    } else {
        1.0
    };
    button::Style {
        background: Some(Background::Color(fade(background, amount))),
        text_color: fade(text, amount),
        border: Border {
            color: fade(edge, amount),
            width: if edge == Color::TRANSPARENT { 0.0 } else { 1.0 },
            radius: Radius::from(style.radius),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

pub fn push<'a>(
    style: Style,
    content: impl Into<Element<'a>>,
    look: Look,
    message: Option<Message>,
) -> Press<'a> {
    press(style, content, message).padding([6, 12]).look(look)
}

pub fn text_button<'a>(
    style: Style,
    content: impl text::IntoFragment<'a>,
    look: Look,
    message: Option<Message>,
) -> Press<'a> {
    push(
        style,
        text(content)
            .size(style.size)
            .font(style.font)
            .wrapping(Wrapping::None),
        look,
        message,
    )
}

pub fn symbol_button<'a>(
    style: Style,
    name: &str,
    size: f32,
    on: bool,
    message: Option<Message>,
) -> Press<'a> {
    let colour = match (message.is_some(), on) {
        (false, _) => fade(style.text, 0.35),
        (true, true) => style.accent,
        (true, false) => style.text,
    };
    press(
        style,
        container(symbol(name, size, colour))
            .center_x(size + 12.0)
            .center_y(size + 12.0),
        message,
    )
    .padding(0)
    .style(move |_, status| {
        let mut look = button_style(style, Look::Flat, status);
        if on {
            look.background = Some(Background::Color(fade(style.accent, 0.16)));
        }
        if status == button::Status::Disabled {
            look.background = None;
        }
        look
    })
}

pub fn hint<'a>(
    style: Style,
    content: impl Into<Element<'a>>,
    text: impl text::IntoFragment<'a>,
    position: tooltip::Position,
) -> Tooltip<'a, Message> {
    tooltip(
        content,
        container(
            small(style, text)
                .color(style.text)
                .wrapping(Wrapping::WordOrGlyph),
        )
        .padding([4, 8])
        .max_width(480)
        .style(move |_| panel(style)),
        position,
    )
    .gap(4)
    .delay(std::time::Duration::from_millis(500))
}

pub fn input<'a>(
    style: Style,
    id: Id,
    placeholder: &str,
    value: &str,
    change: impl Fn(String) -> Message + 'a,
) -> TextInput<'a, Message> {
    text_input(placeholder, value)
        .id(id)
        .on_input(change)
        .size(style.size)
        .font(style.font)
        .padding([6, 10])
        .style(move |_, status| input_style(style, status))
}

pub fn input_style(style: Style, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: Background::Color(style.surface),
        border: Border {
            color: if focused { style.accent } else { style.border },
            width: 1.0,
            radius: Radius::from(style.radius),
        },
        icon: style.muted,
        placeholder: fade(style.muted, 0.7),
        value: if status == text_input::Status::Disabled {
            style.muted
        } else {
            style.text
        },
        selection: fade(style.accent, 0.4),
    }
}

pub fn scroll<'a>(style: Style, content: impl Into<Element<'a>>) -> Scrollable<'a, Message> {
    scrollable(content)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(8)
                .scroller_width(6)
                .margin(2),
        ))
        .style(move |_, status| scroll_style(style, status))
}

pub fn scroll_style(style: Style, status: scrollable::Status) -> scrollable::Style {
    let strength = match status {
        scrollable::Status::Active { .. } => 0.25,
        scrollable::Status::Hovered {
            is_vertical_scrollbar_hovered,
            is_horizontal_scrollbar_hovered,
            ..
        } => {
            if is_vertical_scrollbar_hovered || is_horizontal_scrollbar_hovered {
                0.6
            } else {
                0.35
            }
        }
        scrollable::Status::Dragged { .. } => 0.75,
    };
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: Background::Color(fade(style.text, strength)),
            border: Border {
                radius: Radius::from(4.0),
                ..Border::default()
            },
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(style.raised),
            border: border(style),
            shadow: Shadow::default(),
            icon: style.text,
        },
    }
}

pub fn check<'a>(
    style: Style,
    title: impl text::IntoFragment<'a>,
    on: bool,
    change: impl Fn(bool) -> Message + 'a,
) -> Element<'a> {
    let change = Rc::new(change);
    let toggle = change.clone();
    let check = checkbox(on)
        .label(title)
        .on_toggle(move |on| toggle(on))
        .size(style.size * 1.2)
        .spacing(GAP)
        .text_size(style.size)
        .font(style.font)
        .style(move |_, status| {
            let (on, hovered) = match status {
                checkbox::Status::Active { is_checked }
                | checkbox::Status::Disabled { is_checked } => (is_checked, false),
                checkbox::Status::Hovered { is_checked } => (is_checked, true),
            };
            checkbox::Style {
                background: Background::Color(if on { style.accent } else { style.surface }),
                icon_color: style.accent_text,
                border: Border {
                    color: if on || hovered {
                        style.accent
                    } else {
                        fade(style.text, 0.3)
                    },
                    width: 1.0,
                    radius: Radius::from(style.radius.min(5.0)),
                },
                text_color: Some(style.text),
            }
        });
    keyed(style, container(check).padding(Padding::ZERO.right(4)))
        .on_press(move || change(!on))
        .into()
}

pub fn switch<'a>(style: Style, on: bool, change: impl Fn(bool) -> Message + 'a) -> Element<'a> {
    let change = Rc::new(change);
    let toggle = change.clone();
    let switch = toggler(on)
        .on_toggle(move |on| toggle(on))
        .size(style.size * 1.4)
        .style(move |_, status| {
            let on = match status {
                toggler::Status::Active { is_toggled }
                | toggler::Status::Hovered { is_toggled }
                | toggler::Status::Disabled { is_toggled } => is_toggled,
            };
            toggler::Style {
                background: Background::Color(if on {
                    style.accent
                } else {
                    fade(style.text, 0.2)
                }),
                background_border_width: 0.0,
                background_border_color: Color::TRANSPARENT,
                foreground: Background::Color(if on { style.accent_text } else { style.muted }),
                foreground_border_width: 0.0,
                foreground_border_color: Color::TRANSPARENT,
                text_color: Some(style.text),
                border_radius: None,
                padding_ratio: 0.15,
            }
        });
    keyed(style, switch).on_press(move || change(!on)).into()
}

pub fn choice<'a, T>(
    style: Style,
    options: Vec<T>,
    selected: Option<T>,
    change: impl Fn(T) -> Message + 'a,
) -> Element<'a>
where
    T: ToString + PartialEq + Clone + 'a,
{
    picker(style, options, selected, change, Length::Shrink)
}

pub fn wide_choice<'a, T>(
    style: Style,
    options: Vec<T>,
    selected: Option<T>,
    change: impl Fn(T) -> Message + 'a,
) -> Element<'a>
where
    T: ToString + PartialEq + Clone + 'a,
{
    picker(style, options, selected, change, Length::Fill)
}

fn picker<'a, T>(
    style: Style,
    options: Vec<T>,
    selected: Option<T>,
    change: impl Fn(T) -> Message + 'a,
    width: Length,
) -> Element<'a>
where
    T: ToString + PartialEq + Clone + 'a,
{
    let labels = options.iter().map(ToString::to_string).collect();
    let current = options
        .iter()
        .position(|option| Some(option) == selected.as_ref());
    let label = selected.as_ref().map(ToString::to_string);
    let change = Rc::new(change);
    let pick = {
        let options = options.clone();
        let change = change.clone();
        move |index: usize| options.get(index).cloned().map(|option| change(option))
    };
    let list = pick_list(options, selected, move |option| change(option))
        .width(width)
        .text_size(style.size)
        .font(style.font)
        .padding([6, 10])
        .style(move |_, status| pick_list::Style {
            text_color: style.text,
            placeholder_color: style.muted,
            handle_color: style.muted,
            background: Background::Color(style.surface),
            border: Border {
                color: if status == pick_list::Status::Active {
                    style.border
                } else {
                    style.accent
                },
                width: 1.0,
                radius: Radius::from(style.radius),
            },
        });
    Element::new(Choice::new(style, list, label, labels, current, pick))
}

pub fn range<'a>(
    style: Style,
    limits: std::ops::RangeInclusive<f32>,
    value: f32,
    step: f32,
    change: impl Fn(f32) -> Message + 'a,
) -> Element<'a> {
    let change = Rc::new(change);
    let slide = change.clone();
    let range = limits.clone();
    let slider = slider(limits, value, move |value| slide(value))
        .step(step)
        .style(move |_, status| slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    Background::Color(style.accent),
                    Background::Color(fade(style.text, 0.18)),
                ),
                width: 4.0,
                border: Border {
                    radius: Radius::from(2.0),
                    ..Border::default()
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle {
                    radius: if status == slider::Status::Active {
                        7.0
                    } else {
                        8.0
                    },
                },
                background: Background::Color(style.accent),
                border_width: 0.0,
                border_color: Color::TRANSPARENT,
            },
        });
    keyed(style, slider)
        .on_key(move |stroke| {
            let moved = keyed::slide(stroke.key, &range, value, step)?;
            Some(Reply::Stay(if (moved - value).abs() > f32::EPSILON {
                change(moved)
            } else {
                Message::Nothing
            }))
        })
        .sealed()
        .into()
}

pub fn bar<'a>(style: Style, fraction: f32, colour: Color, thickness: f32) -> Element<'a> {
    progress_bar(0.0..=1.0, fraction.clamp(0.0, 1.0))
        .girth(thickness)
        .style(move |_| progress_bar::Style {
            background: Background::Color(fade(style.text, 0.14)),
            bar: Background::Color(colour),
            border: Border {
                radius: Radius::from(thickness / 2.0),
                ..Border::default()
            },
        })
        .into()
}

pub fn line<'a>(style: Style) -> Element<'a> {
    rule::horizontal(1).style(move |_| rule_style(style)).into()
}

pub fn upright<'a>(style: Style) -> Element<'a> {
    rule::vertical(1).style(move |_| rule_style(style)).into()
}

fn rule_style(style: Style) -> rule::Style {
    rule::Style {
        color: style.border,
        radius: Radius::default(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

pub fn clipped<'a>(content: impl Into<Element<'a>>) -> Container<'a, Message> {
    container(content)
        .clip(true)
        .width(Length::Fill)
        .align_y(Alignment::Center)
}
