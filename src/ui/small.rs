use crate::app::App;
use crate::app::message::Message;
use crate::ui::jobs;
use crate::ui::kit::{self, Element, GAP, Look, filled};
use iced::widget::{column, container, row};
use iced::{Alignment, Length};
use zestfiles_core::format::count;

pub fn foot(app: &App) -> f32 {
    (app.style.size * 1.3 + 30.0).round()
}

pub fn view(app: &App) -> Element<'_> {
    let style = app.style;
    let running = app.jobs.len();
    let list: Element<'_> = if running == 0 {
        container(kit::muted(style, "All tasks are finished"))
            .center(Length::Fill)
            .into()
    } else {
        container(jobs::list(app))
            .padding([GAP, 0.0])
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };
    column![
        list,
        kit::line(style),
        container(
            row![
                kit::small(style, count(running, "task", "tasks")).width(Length::Fill),
                kit::text_button(
                    style,
                    "Show files",
                    Look::Outlined,
                    Some(Message::ShowFiles)
                )
                .padding([4, 10]),
            ]
            .align_y(Alignment::Center)
        )
        .height(foot(app))
        .padding([0, 12])
        .align_y(Alignment::Center)
        .style(move |_| filled(style.toolbar)),
    ]
    .into()
}
