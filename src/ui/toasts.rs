use crate::app::message::Message;
use crate::app::{App, Toast, ToastKind, status_height};
use crate::ui::kit::{self, Element, Look, nothing, panel};
use crate::ui::{jobs, shorten, small};
use iced::widget::{Id, column, container, keyed_column, opaque, row};
use iced::{Alignment, Length, Padding};

const MARGIN: f32 = 12.0;
const SPACE: f32 = 8.0;
const LINES: f32 = 6.0;
const FEW_LINES: f32 = 3.0;

pub fn toast_id(toast: u64) -> Id {
    Id::from(format!("toast:{toast}"))
}

pub fn close_id(toast: u64) -> Id {
    Id::from(format!("toast:close:{toast}"))
}

pub fn view(app: &App) -> Element<'_> {
    if app.toasts.is_empty() {
        return nothing();
    }
    let status = if app.config.interface.status_bar {
        status_height(app.style.size)
    } else {
        0.0
    };
    let below = if app.leaving.small {
        MARGIN + small::foot(app)
    } else {
        MARGIN + status + jobs::height(app)
    };
    let above = MARGIN + app.top_height();
    let mut room = app.window.height - below - MARGIN;
    let mut shown = Vec::new();
    for toast in app.toasts.iter().rev() {
        let shape = Shape::new(app, toast);
        let taken = shape.around + shape.text;
        if taken > room && !shown.is_empty() {
            break;
        }
        let most = (room - shape.around).max(app.style.size * 1.3);
        shown.push((toast.id, card(app, toast, &shape, most)));
        room -= taken + SPACE;
    }
    shown.reverse();
    let list = container(
        keyed_column(shown)
            .spacing(SPACE)
            .align_items(Alignment::End),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_right(Length::Fill);
    if app.chooser.is_some() {
        list.padding(Padding::from(MARGIN).top(above)).into()
    } else {
        list.align_bottom(Length::Fill)
            .padding(Padding::from(MARGIN).bottom(below))
            .into()
    }
}

struct Shape {
    under: bool,
    whole: bool,
    widest: f32,
    text: f32,
    around: f32,
}

impl Shape {
    fn new(app: &App, toast: &Toast) -> Self {
        let style = app.style;
        let labels: f32 = [&toast.action, &toast.other]
            .into_iter()
            .flatten()
            .map(|(label, _)| label.chars().count() as f32 * style.size * 0.65 + 32.0)
            .sum();
        let around = 2.0 * MARGIN + style.size * 2.2 + 48.0;
        let under = labels > 0.0 && app.window.width - around - labels < style.size * 12.0;
        let beside = if under { around } else { around + labels };
        let widest = (style.size * 24.0)
            .min(app.window.width - beside)
            .max(style.size * 4.0);
        let line = style.size * 1.3;
        let lines = if app.window.height < line * 24.0 {
            FEW_LINES
        } else {
            LINES
        };
        let text = shorten::height(style, &toast.text, widest);
        let whole = shorten::is_sentence(&toast.text);
        Self {
            under,
            widest,
            whole,
            text: if whole { text } else { text.min(line * lines) },
            around: if under { line + 30.0 } else { 16.0 },
        }
    }
}

fn card<'a>(app: &'a App, toast: &'a Toast, shape: &Shape, most: f32) -> Element<'a> {
    let style = app.style;
    let (symbol, colour) = match toast.kind {
        ToastKind::Info => ("information", style.accent),
        ToastKind::Success => ("success", style.success),
        ToastKind::Error => ("error", style.danger),
    };
    let buttons: Vec<(&str, Message)> = [
        (&toast.action, Message::ToastAction(toast.id)),
        (&toast.other, Message::ToastOther(toast.id)),
    ]
    .into_iter()
    .filter_map(|(action, message)| Some((action.as_ref()?.0.as_str(), message)))
    .collect();
    let actions = |space: Padding| -> Element<'a> {
        if buttons.is_empty() {
            return nothing();
        }
        container(
            row(buttons.iter().map(|(label, message)| {
                kit::text_button(style, *label, Look::Outlined, Some(message.clone()))
                    .padding([4, 10])
                    .into()
            }))
            .spacing(8),
        )
        .padding(space)
        .into()
    };
    let text = toast.text.as_str();
    let text: Element<'a> = if !shape.whole {
        let lines = (shape.text.min(most) / (style.size * 1.3)).round() as usize;
        shorten::name(style, text).lines(lines).into()
    } else if shape.text > most + 0.5 {
        let text = kit::wrapped(style, shorten::tidy(text.into()));
        kit::scroll(style, container(text).padding(Padding::ZERO.right(12))).into()
    } else {
        kit::wrapped(style, shorten::tidy(text.into())).into()
    };
    let text = container(text)
        .max_width(shape.widest)
        .max_height(most)
        .padding(Padding::ZERO.left(10));
    let content: Element<'a> = if shape.under {
        column![text, actions(Padding::ZERO.left(10).top(6))].into()
    } else {
        row![text, actions(Padding::ZERO.left(12))]
            .align_y(Alignment::Center)
            .into()
    };
    opaque(
        container(
            row![
                kit::symbol(symbol, style.size * 1.2, colour),
                content,
                container(kit::symbol_button(
                    style,
                    "window-close",
                    style.size,
                    false,
                    Some(Message::CloseToast(toast.id)),
                ))
                .id(close_id(toast.id))
                .padding(Padding::ZERO.left(8)),
            ]
            .align_y(Alignment::Center),
        )
        .id(toast_id(toast.id))
        .padding([8, 8])
        .style(move |_| panel(style)),
    )
}
