use crate::app::dialog::Preferences;
use crate::app::message::Message;
use crate::app::{App, ids};
use crate::ui::dialogs::sheet::{shorten, tool};
use crate::ui::kit::{self, Element, nothing};
use crate::ui::style::Style;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Alignment, Length};
use std::ops::RangeInclusive;
use zestfiles_core::config::Config;

const CONTROL: f32 = 16.0;
const NARROW: f32 = 26.0;
const TIGHT: f32 = 18.0;

#[derive(Clone, Debug)]
pub struct Named<T> {
    pub value: T,
    pub label: String,
}

impl<T: PartialEq> PartialEq for Named<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T> std::fmt::Display for Named<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.label)
    }
}

pub fn named<T>(value: T, label: impl AsRef<str>) -> Named<T> {
    Named {
        value,
        label: shorten(label.as_ref(), 28),
    }
}

pub struct Item<'a, T> {
    pub value: T,
    pub key: String,
    pub title: String,
    pub symbol: &'static str,
    pub fixed: bool,
    pub extra: Element<'a>,
}

#[derive(Clone, Copy)]
pub struct Text {
    pub name: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
}

pub fn text(name: &'static str, title: &'static str, hint: &'static str) -> Text {
    Text { name, title, hint }
}

#[derive(Clone, Copy)]
pub struct Page<'a> {
    pub app: &'a App,
    pub state: &'a Preferences,
    pub width: f32,
    pub stacked: bool,
}

impl<'a> Page<'a> {
    pub fn style(self) -> Style {
        self.app.style
    }

    pub fn config(self) -> &'a Config {
        &self.app.config
    }

    pub fn tooled(self, content: Element<'a>, tools: Element<'a>) -> Element<'a> {
        if self.width < self.app.style.size * TIGHT {
            column![content, container(tools).align_right(Length::Fill)].into()
        } else {
            row![container(content).width(Length::Fill), tools]
                .spacing(12)
                .align_y(Alignment::Center)
                .into()
        }
    }

    pub fn change(self, set: impl FnOnce(&mut Config)) -> Message {
        let mut config = self.app.config.clone();
        set(&mut config);
        Message::Configure(Box::new(config))
    }

    pub fn group(self, title: &'a str, rows: Vec<Element<'a>>) -> Element<'a> {
        let style = self.style();
        column![
            kit::label(style, title)
                .font(kit::strong(style))
                .wrapping(Wrapping::Word),
            space().height(4),
            column(rows),
            space().height(20),
        ]
        .into()
    }

    pub fn setting(self, text: Text, small: bool, control: Element<'a>) -> Element<'a> {
        let style = self.style();
        let words = column![
            kit::wrapped(style, text.title),
            if text.hint.is_empty() {
                nothing()
            } else {
                kit::small(style, text.hint).wrapping(Wrapping::Word).into()
            },
        ]
        .width(Length::Fill)
        .spacing(2);
        let control = container(control).id(ids::setting(text.name));
        if small {
            row![words, control]
                .spacing(16)
                .padding([5, 0])
                .align_y(Alignment::Center)
                .into()
        } else if self.stacked {
            column![words, control.width(Length::Fill)]
                .spacing(6)
                .padding([5, 0])
                .into()
        } else {
            row![words, control.width(style.size * CONTROL)]
                .spacing(16)
                .padding([5, 0])
                .align_y(Alignment::Center)
                .into()
        }
    }

    pub fn toggle(self, text: Text, on: bool, set: impl Fn(&mut Config, bool) + 'a) -> Element<'a> {
        let control = kit::switch(self.style(), on, move |on| {
            self.change(|config| set(config, on))
        });
        self.setting(text, true, control)
    }

    pub fn pick<T: Clone + PartialEq + 'a>(
        self,
        text: Text,
        options: Vec<Named<T>>,
        value: T,
        set: impl Fn(&mut Config, T) + 'a,
    ) -> Element<'a> {
        let current = options.iter().find(|option| option.value == value).cloned();
        let control = kit::wide_choice(self.style(), options, current, move |option: Named<T>| {
            self.change(|config| set(config, option.value))
        });
        self.setting(text, false, control)
    }

    pub fn slide(
        self,
        text: Text,
        range: RangeInclusive<f32>,
        step: f32,
        value: f32,
        shown: String,
        set: impl Fn(&mut Config, f32) + 'a,
    ) -> Element<'a> {
        let style = self.style();
        let value = value.clamp(*range.start(), *range.end());
        let control = row![
            container(kit::range(style, range, value, step, move |value| {
                self.change(|config| set(config, value))
            }))
            .id(ids::setting(&format!("{}:slider", text.name)))
            .width(Length::Fill),
            container(kit::muted(style, shown)).align_right(style.size * 3.6),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        self.setting(text, false, control.into())
    }

    pub fn step(
        self,
        text: Text,
        range: RangeInclusive<f32>,
        step: f32,
        value: f32,
        shown: String,
        set: impl Fn(&mut Config, f32) + 'a,
    ) -> Element<'a> {
        let to = |value: f32| {
            let steps = 1.0 / step;
            ((value * steps).round() / steps).clamp(*range.start(), *range.end())
        };
        let less =
            (value > *range.start()).then(|| self.change(|config| set(config, to(value - step))));
        let more =
            (value < *range.end()).then(|| self.change(|config| set(config, to(value + step))));
        let control = self.stepper(text.name, shown, less, more);
        self.setting(text, true, control)
    }

    pub fn stepper(
        self,
        name: &str,
        shown: String,
        less: Option<Message>,
        more: Option<Message>,
    ) -> Element<'a> {
        let style = self.style();
        row![
            container(kit::symbol_button(style, "minus", style.size, false, less))
                .id(ids::setting(&format!("{name}:less"))),
            container(kit::label(style, shown)).center_x(style.size * 4.5),
            container(kit::symbol_button(style, "plus", style.size, false, more))
                .id(ids::setting(&format!("{name}:more"))),
        ]
        .align_y(Alignment::Center)
        .into()
    }

    pub fn ordered<T: Copy + PartialEq + 'a>(
        self,
        name: &'static str,
        items: Vec<Item<'a, T>>,
        current: Vec<T>,
        set: impl Fn(&mut Config, Vec<T>) + Copy + 'a,
    ) -> Element<'a> {
        let style = self.style();
        let mut items = items;
        items.sort_by_key(|item| {
            current
                .iter()
                .position(|value| *value == item.value)
                .unwrap_or(usize::MAX)
        });
        let narrow = self.width < style.size * NARROW;
        let rows = items.into_iter().map(|item| {
            let at = current.iter().position(|value| *value == item.value);
            let moved = |by: i32| {
                let from = at?;
                let to = usize::try_from(i32::try_from(from).ok()? + by).ok()?;
                (to < current.len()).then(|| {
                    let mut list = current.clone();
                    list.swap(from, to);
                    self.change(|config| set(config, list))
                })
            };
            let value = item.value;
            let list = current.clone();
            let toggle = move |on: bool| {
                let mut list = list.clone();
                list.retain(|known| *known != value);
                if on {
                    list.push(value);
                }
                self.change(|config| set(config, list))
            };
            let key = format!("{name}:{}", item.key);
            let title = kit::wrapped(style, item.title)
                .color(if at.is_some() {
                    style.text
                } else {
                    style.muted
                })
                .width(Length::Fill);
            let part = |part: &str, content: Element<'a>| {
                container(content).id(ids::setting(&format!("{key}:{part}")))
            };
            let tools = row![
                part("up", tool(self.app, "go-up", "Move up", moved(-1))),
                part("down", tool(self.app, "go-down", "Move down", moved(1))),
            ];
            let tight = self.width < style.size * TIGHT;
            let (beside, tools): (Element<'a>, Element<'a>) = if tight {
                let line = row![item.extra, tools].align_y(Alignment::Center);
                (nothing(), container(line).align_right(Length::Fill).into())
            } else {
                (item.extra, tools.into())
            };
            let line = row![
                part(
                    "on",
                    if item.fixed {
                        fixed(style)
                    } else {
                        kit::switch(style, at.is_some(), toggle)
                    }
                ),
                if item.symbol.is_empty() {
                    nothing()
                } else {
                    kit::symbol(
                        item.symbol,
                        style.size,
                        if at.is_some() {
                            style.text
                        } else {
                            style.muted
                        },
                    )
                },
                if narrow {
                    column![title, beside].width(Length::Fill).into()
                } else {
                    Element::from(row![title, beside].spacing(12).align_y(Alignment::Center))
                },
            ]
            .spacing(12)
            .align_y(Alignment::Center);
            let line: Element<'a> = if tight {
                column![line, tools].into()
            } else {
                row![line, tools]
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .into()
            };
            container(line).id(ids::setting(&key)).into()
        });
        container(column(rows).spacing(2))
            .id(ids::setting(name))
            .into()
    }
}

fn fixed<'a>(style: Style) -> Element<'a> {
    container(kit::symbol("lock", style.size, style.muted))
        .center_x(style.size * 2.8)
        .into()
}
