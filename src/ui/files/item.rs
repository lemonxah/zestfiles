use crate::app::layout::Geometry;
use crate::app::message::DropZone;
use crate::app::pane::Pane;
use crate::app::{App, ids};
use crate::ui::files::columns::{self, Slot, git_status, value};
use crate::ui::files::fit::{Cut, fit};
use crate::ui::files::full::full;
use crate::ui::files::icon::icon;
use crate::ui::files::inside::inside;
use crate::ui::files::marks::{Marks, corners, small_link, trailing};
use crate::ui::files::names;
use crate::ui::files::place::{arrow_size, indent, lead};
use crate::ui::files::watch::Spinner;
use crate::ui::kit::{self, Element, SMALL, fade, mix, nothing};
use crate::ui::space;
use iced::alignment::Horizontal;
use iced::border::{Border, Radius};
use iced::widget::{Column as Rows, Space, container, row, stack};
use iced::{Alignment, Color, Length, Padding};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::time::SystemTime;
use zestfiles_core::config::{Column, ViewMode};
use zestfiles_core::{Entry, vcs};

pub const INSET: f32 = 3.0;
pub const MARGIN: f32 = 8.0;
pub const GAP: f32 = 8.0;

pub struct List<'a, 'g> {
    pub app: &'a App,
    pub pane: &'a Pane,
    pub geometry: &'g Geometry,
    pub slots: Vec<Slot>,
    pub cut: HashSet<&'a OsStr>,
    pub now: SystemTime,
    pub active: bool,
}

struct Look {
    back: Color,
    edge: Color,
    text: Color,
    muted: Color,
    strength: f32,
}

impl<'a> List<'a, '_> {
    fn look(&self, index: usize, entry: &Entry, git: Option<vcs::Status>) -> Look {
        let style = self.app.style;
        let pane = self.pane;
        let selected = pane.selection.contains(&entry.path);
        let target = self.app.drag.as_ref().is_some_and(|drag| {
            drag.action.is_some()
                && drag.over.as_ref().is_some_and(|over| {
                    over.zone == DropZone::Pane(pane.id) && over.item == Some(index)
                })
        });
        let hovered = pane.hovered == Some(index) && self.app.drag.is_none();
        let cursor = self.active
            && (!selected || pane.selection.len() > 1)
            && pane.selection.cursor() == Some(&entry.path);
        let back = if target {
            fade(style.accent, 0.2)
        } else if selected && self.active {
            if hovered {
                mix(style.selection, style.selection_text, 0.08)
            } else {
                style.selection
            }
        } else if selected {
            fade(style.selection, 0.6)
        } else if hovered {
            style.hover
        } else {
            Color::TRANSPARENT
        };
        let strength = if self.cut.contains(entry.path.as_os_str()) {
            0.45
        } else if entry.hidden || git == Some(vcs::Status::Ignored) {
            0.65
        } else {
            1.0
        };
        let (text, muted) = if selected && self.active {
            (style.selection_text, fade(style.selection_text, 0.8))
        } else {
            (style.text, style.muted)
        };
        Look {
            back,
            edge: if target || cursor {
                style.accent
            } else {
                Color::TRANSPARENT
            },
            text: fade(text, strength),
            muted: fade(muted, strength),
            strength,
        }
    }

    pub fn item(&self, index: usize) -> Element<'a> {
        let Some(entry) = self.pane.entry(index) else {
            return nothing();
        };
        let git = git_status(self.app, self.pane, entry);
        let look = self.look(index, entry, git);
        let marks = Marks::of(self.app, self.pane, entry, git);
        let content = match self.geometry.mode {
            ViewMode::Icons => self.tile(entry, &look, &marks),
            ViewMode::Compact => self.short_row(entry, &look, &marks),
            ViewMode::Details => self.long_row(index, entry, &look, &marks),
        };
        let inset = inset(self.geometry);
        let radius = self.app.style.radius;
        container(
            container(content)
                .width(Length::Fill)
                .height(Length::Fill)
                .clip(true)
                .style(move |_| container::Style {
                    border: Border {
                        color: look.edge,
                        width: if look.edge == Color::TRANSPARENT {
                            0.0
                        } else {
                            1.0
                        },
                        radius: Radius::from(radius),
                    },
                    ..kit::filled(look.back)
                }),
        )
        .padding(inset)
        .width(self.geometry.cell.width)
        .height(self.geometry.cell.height)
        .into()
    }

    fn renamed(&self, entry: &Entry) -> bool {
        self.pane
            .rename
            .as_ref()
            .is_some_and(|rename| rename.path == entry.path)
    }

    fn details(&self, entry: &Entry) -> (Option<String>, Option<String>) {
        if self.pane.shows_folders() {
            (
                Some(names::folder(self.app, self.pane, entry)),
                names::matching_line(self.pane, entry),
            )
        } else {
            (None, None)
        }
    }

    fn tile(&self, entry: &'a Entry, look: &Look, marks: &Marks) -> Element<'a> {
        let style = self.app.style;
        let size = self.pane.zoom as f32;
        let (folder, line) = self.details(entry);
        let small = |text: String, cut: Cut| {
            fit(style, text)
                .size(style.size * SMALL)
                .colour(look.muted)
                .cut(cut)
                .align(Horizontal::Center)
                .width(Length::Fill)
                .into()
        };
        let name = if self.renamed(entry) {
            nothing()
        } else {
            let name = fit(style, names::shown(self.app, entry))
                .colour(look.text)
                .lines(2)
                .cut(Cut::Middle)
                .align(Horizontal::Center)
                .width(Length::Fill);
            full(self.app, self.pane, name).centred().into()
        };
        Rows::with_children([
            stack![
                container(icon(self.app, entry, size, look.strength)).center_x(Length::Fill),
                container(inside(self.app, self.pane, entry, size, look.strength))
                    .center_x(Length::Fill),
                container(corners(style, marks, &entry.path, size)).center_x(Length::Fill),
            ]
            .width(Length::Fill)
            .height(size)
            .into(),
            Space::new().height(6).into(),
            name,
            folder.map_or_else(nothing, |text| small(text, Cut::Start)),
            line.map_or_else(nothing, |text| small(text, Cut::End)),
        ])
        .padding(Padding::default().top(6).left(4).right(4))
        .width(Length::Fill)
        .into()
    }

    fn name(
        &self,
        entry: &'a Entry,
        look: &Look,
        marks: &Marks,
        room: f32,
        git: bool,
    ) -> Element<'a> {
        let style = self.app.style;
        let size = self.pane.zoom as f32;
        let (folder, line) = self.details(entry);
        let small = |text: String, cut: Cut| {
            fit(style, text)
                .size(style.size * SMALL)
                .colour(look.muted)
                .cut(cut)
        };
        let name = if self.renamed(entry) {
            nothing()
        } else {
            let name = fit(style, names::shown(self.app, entry))
                .colour(look.text)
                .cut(Cut::Middle)
                .width(Length::Fill);
            full(self.app, self.pane, name).into()
        };
        let below = match (folder, line) {
            (None, _) => nothing(),
            (Some(folder), None) => small(folder, Cut::Start).width(Length::Fill).into(),
            (Some(folder), Some(line)) => row![
                container(small(folder, Cut::Start)).max_width(room * 0.3),
                small(line, Cut::End).width(Length::Fill),
            ]
            .spacing(GAP)
            .into(),
        };
        row![
            stack![
                container(icon(self.app, entry, size, look.strength)).center(size + 2.0),
                small_link(style, marks, &entry.path, size),
            ]
            .width(size + 2.0)
            .height(size + 2.0),
            Rows::with_children([name, below])
                .padding(Padding::default().left(GAP - 2.0))
                .width(Length::Fill),
            trailing(style, marks, &entry.path, look.muted, git),
        ]
        .align_y(Alignment::Center)
        .height(Length::Fill)
        .into()
    }

    fn short_row(&self, entry: &'a Entry, look: &Look, marks: &Marks) -> Element<'a> {
        container(self.name(entry, look, marks, self.geometry.cell.width, true))
            .padding([0.0, MARGIN - 1.0])
            .into()
    }

    fn arrow(&self, index: usize, entry: &Entry, look: &Look, room: f32) -> Element<'a> {
        if !self.pane.expands() {
            return nothing();
        }
        let style = self.app.style;
        let size = arrow_size(style);
        let symbol: Element<'a> = if !entry.is_dir() {
            nothing()
        } else if self.pane.is_slow(&entry.path, self.app.now) {
            Spinner {
                size: style.size,
                colour: look.muted,
            }
            .into()
        } else {
            let open = self.pane.is_open(&entry.path);
            container(kit::symbol(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                style.size,
                look.muted,
            ))
            .id(ids::arrow(self.pane.id, &entry.path))
            .into()
        };
        container(symbol)
            .padding(Padding::default().left(indent(self.app, self.pane, index, room)))
            .width(size + indent(self.app, self.pane, index, room))
            .into()
    }

    fn long_row(&self, index: usize, entry: &'a Entry, look: &Look, marks: &Marks) -> Element<'a> {
        let style = self.app.style;
        let status = self
            .slots
            .iter()
            .any(|slot| slot.column == Column::GitStatus);
        let cells = self.slots.iter().map(|slot| {
            let content: Element<'a> = match slot.column {
                Column::Name => {
                    let room = slot.width - lead(self.app, self.pane, index, slot.width);
                    row![
                        self.arrow(index, entry, look, slot.width),
                        self.name(entry, look, marks, room, !status),
                    ]
                    .align_y(Alignment::Center)
                    .into()
                }
                column => {
                    let text = value(self.app, self.pane, entry, column, self.now);
                    let cell = fit(style, text)
                        .colour(look.muted)
                        .cut(match column {
                            Column::Location | Column::LinkTarget => Cut::Start,
                            _ => Cut::End,
                        })
                        .align(columns::align(column))
                        .width(Length::Fill);
                    let cell = full(self.app, self.pane, cell).into();
                    if column == Column::Size && self.pane.shows_map() {
                        space::size_cell(self.app, self.pane, entry, cell)
                    } else {
                        cell
                    }
                }
            };
            container(content)
                .padding([0.0, MARGIN])
                .center_y(Length::Fill)
                .width(slot.width)
                .into()
        });
        row(cells).height(Length::Fill).into()
    }
}

pub fn inset(geometry: &Geometry) -> Padding {
    match geometry.mode {
        ViewMode::Icons => Padding::new(INSET),
        ViewMode::Compact => Padding::default().horizontal(INSET).vertical(1),
        ViewMode::Details => Padding::default().vertical(1),
    }
}
