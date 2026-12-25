use crate::app::message::Message;
use crate::app::{App, Toast, ToastKind, status_height};
use crate::ui::kit::{self, Element, Look, nothing, panel};
use crate::ui::{jobs, shorten, small};
use iced::widget::{Id, column, container, keyed_column, opaque, row};
use iced::{Alignment, Length, Padding};

const MARGIN: f32 = 12.0;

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
    let line = app.style.size * 1.3;
    let fitting = ((app.window.height - below - MARGIN) / (line * 2.0 + 32.0)).max(1.0) as usize;
    let first = app.toasts.len().saturating_sub(fitting);
    let lines = if app.window.height < line * 24.0 {
        3
    } else {
        6
    };
    let above = MARGIN + app.top_height();
    let list = container(
        keyed_column(
            app.toasts[first..]
                .iter()
                .map(|toast| (toast.id, card(app, toast, lines))),
        )
        .spacing(8)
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

fn card<'a>(app: &'a App, toast: &'a Toast, lines: usize) -> Element<'a> {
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
    let labels: f32 = buttons
        .iter()
        .map(|(label, _)| label.chars().count() as f32 * style.size * 0.65 + 32.0)
        .sum();
    let around = 2.0 * MARGIN + style.size * 2.2 + 48.0;
    let under = buttons.len() > 1 && app.window.width - around - labels < style.size * 12.0;
    let beside = if under { around } else { around + labels };
    let widest = (style.size * 24.0)
        .min(app.window.width - beside)
        .max(style.size * 4.0);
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
    let text = container(shorten::name(style, toast.text.as_str()).lines(lines))
        .max_width(widest)
        .padding(Padding::ZERO.left(10));
    let content: Element<'a> = if under {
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
