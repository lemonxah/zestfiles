use crate::app::App;
use crate::app::access::may_change;
use crate::app::ids;
use crate::app::pane::Pane;
use crate::ui::compare;
use crate::ui::files::fit::fit;
use crate::ui::kit::{self, Element, SMALL, nothing};
use crate::ui::style::Style;
use crate::ui::tags::{colour, dot};
use iced::border::{Border, Radius};
use iced::widget::{Space, column, container, row, space};
use iced::{Alignment, Color, Length, Padding};
use std::path::Path;
use zestfiles_core::compare::Mark;
use zestfiles_core::nav::Location;
use zestfiles_core::{Entry, Kind, vcs};

const MOST_TAGS: usize = 4;

pub struct Marks {
    pub link: bool,
    pub broken: bool,
    pub locked: bool,
    pub git: Option<vcs::Status>,
    pub compared: Option<Mark>,
    pub tags: Vec<Color>,
}

impl Marks {
    pub fn of(app: &App, pane: &Pane, entry: &Entry, git: Option<vcs::Status>) -> Self {
        let elsewhere = pane.shows_folders()
            || !matches!(
                pane.location(),
                Location::Path(_) | Location::Archive { .. }
            );
        let locked = entry.kind != Kind::BrokenLink
            && pane.trashed.is_empty()
            && (pane.writable || elsewhere)
            && !may_change(entry)
            && !pane.granted.contains(&entry.path);
        Self {
            link: entry.is_symlink(),
            broken: entry.kind == Kind::BrokenLink,
            locked,
            git: git.filter(|status| *status != vcs::Status::Ignored && pane.compared.is_none()),
            compared: pane
                .compared
                .as_ref()
                .and_then(|compared| compared.mark(&entry.path)),
            tags: pane
                .tags
                .get(&entry.path)
                .into_iter()
                .flatten()
                .take(MOST_TAGS)
                .map(|tag| colour(app, tag))
                .collect(),
        }
    }
}

pub fn git_colour(style: Style, status: vcs::Status) -> Color {
    match status {
        vcs::Status::Ignored => style.muted,
        vcs::Status::Untracked | vcs::Status::Added => style.success,
        vcs::Status::Modified => style.warning,
        vcs::Status::Deleted | vcs::Status::Conflicted => style.danger,
    }
}

struct Sign {
    name: &'static str,
    text: &'static str,
    colour: Color,
}

impl Marks {
    fn sign(&self, style: Style, git_too: bool) -> Option<Sign> {
        if let Some(mark) = self.compared {
            return Some(Sign {
                name: "compared",
                text: compare::sign(mark),
                colour: compare::colour(style, mark),
            });
        }
        let status = self.git.filter(|_| git_too)?;
        Some(Sign {
            name: "git",
            text: git_letter(status),
            colour: git_colour(style, status),
        })
    }
}

fn git_letter(status: vcs::Status) -> &'static str {
    match status {
        vcs::Status::Ignored => "",
        vcs::Status::Untracked => "?",
        vcs::Status::Added => "A",
        vcs::Status::Modified => "M",
        vcs::Status::Deleted => "D",
        vcs::Status::Conflicted => "!",
    }
}

fn disc<'a>(
    style: Style,
    size: f32,
    content: Element<'a>,
) -> container::Container<'a, crate::app::message::Message> {
    container(content)
        .center(size)
        .style(move |_| container::Style {
            border: Border {
                color: style.border,
                width: 1.0,
                radius: Radius::from(size / 2.0),
            },
            ..kit::filled(style.raised)
        })
}

fn dots<'a>(tags: &[Color], size: f32) -> Vec<Element<'a>> {
    tags.iter().map(|colour| dot(*colour, size)).collect()
}

fn link<'a>(style: Style, marks: &Marks, path: &Path, size: f32) -> Element<'a> {
    let (name, symbol, colour) = if marks.broken {
        ("broken", "link-broken", style.danger)
    } else {
        ("link", "go-jump", style.text)
    };
    disc(style, size, kit::symbol(symbol, size * 0.7, colour))
        .id(ids::mark(name, path))
        .into()
}

fn lock<'a>(style: Style, path: &Path, size: f32) -> Element<'a> {
    disc(style, size, kit::symbol("lock", size * 0.62, style.muted))
        .id(ids::mark("lock", path))
        .into()
}

fn tag_dots<'a>(marks: &Marks, path: &Path, size: f32) -> Element<'a> {
    container(row(dots(&marks.tags, size)).spacing(2))
        .id(ids::mark("tags", path))
        .into()
}

pub fn corners<'a>(style: Style, marks: &Marks, path: &Path, icon: f32) -> Element<'a> {
    let sign = marks.sign(style, true);
    if !marks.link && !marks.locked && sign.is_none() && marks.tags.is_empty() {
        return nothing();
    }
    let size = (icon * 0.3).clamp(12.0, 24.0).round();
    let fill = || Space::new().width(Length::Fill);
    let tags = if marks.tags.is_empty() {
        nothing()
    } else {
        tag_dots(marks, path, (size * 0.5).round())
    };
    let sign = sign.map_or_else(nothing, |sign| {
        disc(
            style,
            size,
            fit(style, sign.text)
                .size(size * 0.66)
                .font(kit::strong(style))
                .colour(sign.colour)
                .into(),
        )
        .id(ids::mark(sign.name, path))
        .into()
    });
    let lock = if marks.locked {
        lock(style, path, size)
    } else {
        nothing()
    };
    let link = if marks.link {
        link(style, marks, path, size)
    } else {
        nothing()
    };
    column![
        row![tags, fill(), sign],
        space().height(Length::Fill),
        row![lock, fill(), link]
    ]
    .width(icon + size)
    .height(icon)
    .into()
}

pub fn small_link<'a>(style: Style, marks: &Marks, path: &Path, icon: f32) -> Element<'a> {
    if !marks.link {
        return nothing();
    }
    let size = (icon * 0.5).clamp(10.0, 20.0).round();
    container(link(style, marks, path, size))
        .align_right(icon + 2.0)
        .align_bottom(icon + 2.0)
        .into()
}

pub fn trailing<'a>(
    style: Style,
    marks: &Marks,
    path: &Path,
    muted: Color,
    git_too: bool,
) -> Element<'a> {
    let sign = marks.sign(style, git_too);
    if !marks.locked && sign.is_none() && marks.tags.is_empty() {
        return nothing();
    }
    let part = |shown: bool, name: &str, content: &dyn Fn() -> Element<'a>| {
        if shown {
            container(container(content()).id(ids::mark(name, path)))
                .padding(Padding::default().left(6))
                .into()
        } else {
            nothing()
        }
    };
    row![
        part(!marks.tags.is_empty(), "tags", &|| {
            row(dots(&marks.tags, (style.size * 0.55).round()))
                .spacing(2)
                .into()
        }),
        part(marks.locked, "lock", &|| {
            kit::symbol("lock", (style.size * 0.9).round(), muted)
        }),
        part(
            sign.is_some(),
            sign.as_ref().map_or("git", |sign| sign.name),
            &|| {
                sign.as_ref().map_or_else(nothing, |sign| {
                    fit(style, sign.text)
                        .size(style.size * SMALL)
                        .font(kit::strong(style))
                        .colour(sign.colour)
                        .into()
                })
            }
        ),
    ]
    .align_y(Alignment::Center)
    .into()
}
