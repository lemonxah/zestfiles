use crate::app::message::Message;
use crate::app::{App, STATUS_HEIGHT, Toast, ToastKind};
use crate::ui::kit::{self, Element, Look, nothing, panel};
use crate::ui::{jobs, shorten};
use iced::widget::{Id, container, keyed_column, opaque, row};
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
        STATUS_HEIGHT
    } else {
        0.0
    };
    let below = MARGIN + status + jobs::height(app);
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
    let label = toast.action.as_ref().map_or(0.0, |(label, _)| {
        label.chars().count() as f32 * style.size * 0.65 + 32.0
    });
    let beside = 2.0 * MARGIN + style.size * 2.2 + 48.0 + label;
    let widest = (style.size * 24.0)
        .min(app.window.width - beside)
        .max(style.size * 4.0);
    let action = match &toast.action {
        Some((label, _)) => container(
            kit::text_button(
                style,
                label.as_str(),
                Look::Outlined,
                Some(Message::ToastAction(toast.id)),
            )
            .padding([4, 10]),
        )
        .padding(Padding::ZERO.left(12))
        .into(),
        None => nothing(),
    };
    opaque(
        container(
            row![
                kit::symbol(symbol, style.size * 1.2, colour),
                container(shorten::name(style, toast.text.as_str()).lines(lines))
                    .max_width(widest)
                    .padding(Padding::ZERO.left(10)),
                action,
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
