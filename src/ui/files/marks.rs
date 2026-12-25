use crate::app::ids;
use crate::app::pane::Pane;
use crate::ui::files::fit::fit;
use crate::ui::kit::{self, Element, SMALL, nothing};
use crate::ui::style::Style;
use iced::border::{Border, Radius};
use iced::widget::{Space, column, container, row, space};
use iced::{Alignment, Color, Length, Padding};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::LazyLock;
use zestfiles_core::nav::Location;
use zestfiles_core::tags::COLOURS;
use zestfiles_core::{Entry, Kind, vcs};

const MOST_TAGS: usize = 4;

struct Identity {
    user: u32,
    groups: Vec<u32>,
}

static IDENTITY: LazyLock<Identity> = LazyLock::new(|| {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let ids = |name: &str| -> Vec<u32> {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .map(|line| {
                line.split_whitespace()
                    .filter_map(|id| id.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    };
    let own = fs::metadata("/proc/self").ok();
    let mut groups = ids("Groups:");
    groups.extend(own.as_ref().map(MetadataExt::gid));
    Identity {
        user: own.map_or(0, |own| own.uid()),
        groups,
    }
});

fn may_change(entry: &Entry) -> bool {
    let who = &*IDENTITY;
    let needed = if who.user == 0 {
        return true;
    } else if entry.uid == who.user {
        0o200
    } else if who.groups.contains(&entry.gid) {
        0o020
    } else {
        0o002
    };
    entry.mode & needed != 0
}

pub struct Marks<'a> {
    pub link: bool,
    pub broken: bool,
    pub locked: bool,
    pub git: Option<vcs::Status>,
    pub tags: &'a [String],
}

impl<'a> Marks<'a> {
    pub fn of(pane: &'a Pane, entry: &Entry, git: Option<vcs::Status>) -> Self {
        let elsewhere = pane.shows_folders()
            || !matches!(
                pane.location(),
                Location::Path(_) | Location::Archive { .. }
            );
        let locked = entry.kind != Kind::BrokenLink
            && pane.trashed.is_empty()
            && (pane.writable || elsewhere)
            && !may_change(entry);
        Self {
            link: entry.is_symlink(),
            broken: entry.kind == Kind::BrokenLink,
            locked,
            git: git.filter(|status| *status != vcs::Status::Ignored),
            tags: pane
                .tags
                .get(&entry.path)
                .map(Vec::as_slice)
                .unwrap_or_default(),
        }
    }
}

fn hue_colour(hue: f32, saturation: f32, lightness: f32) -> Color {
    let reach = saturation * lightness.min(1.0 - lightness);
    let channel = |offset: f32| {
        let step = (offset + hue / 30.0) % 12.0;
        lightness - reach * (step - 3.0).min(9.0 - step).clamp(-1.0, 1.0)
    };
    Color::from_rgb(channel(0.0), channel(8.0), channel(4.0))
}

pub fn tag_colour(style: Style, tag: &str) -> Color {
    let hue = match COLOURS.iter().position(|known| *known == tag) {
        Some(0) => 0.0,
        Some(1) => 26.0,
        Some(2) => 48.0,
        Some(3) => 125.0,
        Some(4) => 212.0,
        Some(5) => 280.0,
        _ => return style.muted,
    };
    let base = style.danger;
    let most = base.r.max(base.g).max(base.b);
    let least = base.r.min(base.g).min(base.b);
    let lightness = f32::midpoint(most, least);
    let reach = lightness.min(1.0 - lightness).max(0.001);
    let saturation = ((most - least) / 2.0 / reach).clamp(0.6, 1.0);
    hue_colour(hue, saturation, lightness.clamp(0.35, 0.7))
}

pub fn git_colour(style: Style, status: vcs::Status) -> Color {
    match status {
        vcs::Status::Ignored => style.muted,
        vcs::Status::Untracked | vcs::Status::Added => style.success,
        vcs::Status::Modified => style.warning,
        vcs::Status::Deleted | vcs::Status::Conflicted => style.danger,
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

fn dots<'a>(style: Style, tags: &[String], size: f32) -> Vec<Element<'a>> {
    tags.iter()
        .take(MOST_TAGS)
        .map(|tag| {
            let colour = tag_colour(style, tag);
            container(nothing())
                .width(size)
                .height(size)
                .style(move |_| kit::rounded(colour, size / 2.0))
                .into()
        })
        .collect()
}

fn link<'a>(style: Style, marks: &Marks<'_>, path: &Path, size: f32) -> Element<'a> {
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

fn tag_dots<'a>(style: Style, marks: &Marks<'_>, path: &Path, size: f32) -> Element<'a> {
    container(row(dots(style, marks.tags, size)).spacing(2))
        .id(ids::mark("tags", path))
        .into()
}

pub fn corners<'a>(style: Style, marks: &Marks<'_>, path: &Path, icon: f32) -> Element<'a> {
    if !marks.link && !marks.locked && marks.git.is_none() && marks.tags.is_empty() {
        return nothing();
    }
    let size = (icon * 0.3).clamp(12.0, 24.0).round();
    let fill = || Space::new().width(Length::Fill);
    let tags = if marks.tags.is_empty() {
        nothing()
    } else {
        tag_dots(style, marks, path, (size * 0.5).round())
    };
    let git = marks.git.map_or_else(nothing, |status| {
        disc(
            style,
            size,
            fit(style, git_letter(status))
                .size(size * 0.66)
                .font(kit::strong(style))
                .colour(git_colour(style, status))
                .into(),
        )
        .id(ids::mark("git", path))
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
        row![tags, fill(), git],
        space().height(Length::Fill),
        row![lock, fill(), link]
    ]
    .width(icon + size)
    .height(icon)
    .into()
}

pub fn small_link<'a>(style: Style, marks: &Marks<'_>, path: &Path, icon: f32) -> Element<'a> {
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
    marks: &Marks<'_>,
    path: &Path,
    muted: Color,
    git_too: bool,
) -> Element<'a> {
    let git = marks.git.filter(|_| git_too);
    if !marks.locked && git.is_none() && marks.tags.is_empty() {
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
            row(dots(style, marks.tags, (style.size * 0.55).round()))
                .spacing(2)
                .into()
        }),
        part(marks.locked, "lock", &|| {
            kit::symbol("lock", (style.size * 0.9).round(), muted)
        }),
        part(git.is_some(), "git", &|| {
            git.map_or_else(nothing, |status| {
                fit(style, git_letter(status))
                    .size(style.size * SMALL)
                    .font(kit::strong(style))
                    .colour(git_colour(style, status))
                    .into()
            })
        }),
    ]
    .align_y(Alignment::Center)
    .into()
}
