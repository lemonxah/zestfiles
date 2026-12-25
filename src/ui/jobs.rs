use crate::app::App;
use crate::app::jobs::Job;
use crate::app::message::{JobId, JobMessage, Message};
use crate::ui::kit::{self, Element, Look, SMALL, filled, nothing};
use crate::ui::shorten;
use iced::widget::{Id, column, container, keyed_column, row, tooltip};
use iced::{Alignment, Length, Padding};
use zestfiles_core::format::{count, duration, size};

const SHOWN: usize = 3;

pub fn job_id(job: JobId) -> Id {
    Id::from(format!("job:{job}"))
}

pub fn pause_id(job: JobId) -> Id {
    Id::from(format!("job:pause:{job}"))
}

pub fn start_id(job: JobId) -> Id {
    Id::from(format!("job:start:{job}"))
}

pub fn cancel_id(job: JobId) -> Id {
    Id::from(format!("job:cancel:{job}"))
}

pub fn list_id() -> Id {
    Id::new("jobs")
}

fn job_height(app: &App) -> f32 {
    (app.style.size * 3.4 + 24.0).round()
}

pub fn height(app: &App) -> f32 {
    let jobs = app.jobs.iter().filter(|job| job.visible(app.now)).count();
    if jobs == 0 {
        return 0.0;
    }
    let one = job_height(app);
    let fitting = ((app.window.height * 0.4 / one) as usize).clamp(1, SHOWN);
    one * jobs.min(fitting) as f32 + 1.0
}

pub fn view(app: &App) -> Element<'_> {
    let style = app.style;
    let height = height(app);
    if height == 0.0 {
        return nothing();
    }
    container(column![kit::line(style), list(app)])
        .width(Length::Fill)
        .height(height)
        .clip(true)
        .style(move |_| filled(style.toolbar))
        .into()
}

pub fn list(app: &App) -> Element<'_> {
    let jobs = app
        .jobs
        .iter()
        .filter(|job| job.visible(app.now))
        .map(|job| (job.id, entry(app, job)));
    kit::scroll(app.style, keyed_column(jobs))
        .id(list_id())
        .into()
}

fn entry<'a>(app: &'a App, job: &'a Job) -> Element<'a> {
    let style = app.style;
    let small = style.size * SMALL;
    let room = app.window.width / style.size;
    let id = job.id;
    let stopping = job.control.is_cancelled();
    let (state, colour) = if stopping {
        ("Cancelling", style.muted)
    } else if job.waiting {
        ("Waiting for an answer", style.warning)
    } else if job.queued {
        let text = if room < 30.0 {
            "Waiting"
        } else {
            "Waiting for another task"
        };
        (text, style.muted)
    } else if job.paused {
        ("Paused", style.warning)
    } else if job.progress.writing {
        ("Writing to the drive", style.muted)
    } else {
        ("", style.muted)
    };
    let writing = job.progress.writing && !stopping;
    let steady = !stopping && !job.waiting && !job.paused && !job.queued && !writing;
    let bar = if steady || writing {
        style.accent
    } else {
        style.muted
    };
    let symbol = style.size * 1.1;
    let button = |name: &str, hint: &'static str, message: Option<JobMessage>, place: Id| {
        container(kit::hint(
            style,
            kit::symbol_button(
                style,
                name,
                symbol,
                false,
                message.map(|message| Message::Job(id, message)),
            ),
            hint,
            tooltip::Position::Top,
        ))
        .id(place)
    };
    let switch = if job.queued && !stopping {
        container(
            kit::text_button(
                style,
                "Start now",
                Look::Outlined,
                Some(Message::Job(id, JobMessage::StartNow)),
            )
            .padding([4, 10]),
        )
        .id(start_id(id))
    } else if job.paused {
        button(
            "media-play",
            "Resume",
            (!stopping).then_some(JobMessage::Resume),
            pause_id(id),
        )
    } else {
        button(
            "media-pause",
            "Pause",
            (steady).then_some(JobMessage::Pause),
            pause_id(id),
        )
    };
    let stop = button(
        "window-close",
        "Cancel",
        (!stopping).then_some(JobMessage::Cancel),
        cancel_id(id),
    );
    container(
        row![
            column![
                row![
                    shorten::name(style, job.title.as_str()).width(Length::Fill),
                    shorten::line(style, state).size(small).colour(colour),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                container(kit::bar(style, job.progress.fraction(), bar, 4.0))
                    .padding(Padding::ZERO.top(6).bottom(6)),
                row![
                    shorten::name(style, job.progress.current.as_str())
                        .size(small)
                        .colour(style.muted)
                        .width(Length::Fill),
                    shorten::line(style, amounts(app, job, steady, room))
                        .size(small)
                        .colour(style.muted),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            ]
            .width(Length::Fill),
            row![switch, stop].spacing(4),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .id(job_id(id))
    .width(Length::Fill)
    .height(job_height(app))
    .padding(Padding::from([0, 12]))
    .align_y(Alignment::Center)
    .clip(true)
    .into()
}

fn amounts(app: &App, job: &Job, moving: bool, room: f32) -> String {
    let units = app.config.view.units;
    let progress = &job.progress;
    let mut parts = Vec::new();
    if progress.total_bytes > 0 {
        parts.push(format!(
            "{} of {}",
            size(progress.done_bytes, units),
            size(progress.total_bytes, units)
        ));
    } else if progress.total_items > 0 {
        parts.push(format!(
            "{} {}",
            count(progress.done_items as usize, "of", "of"),
            count(progress.total_items as usize, "item", "items")
        ));
    } else if moving {
        parts.push("Working".into());
    }
    if moving {
        if let Some(speed) = job.speed(app.now).filter(|_| room >= 40.0) {
            parts.push(format!("{}/s", size(speed, units)));
        }
        if let Some(left) = job.remaining(app.now).filter(|_| room >= 28.0) {
            parts.push(format!("{} left", duration(left)));
        }
    }
    parts.join(", ")
}
