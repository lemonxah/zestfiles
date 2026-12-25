use super::sheet::shorten;
use crate::app::dialog::{DialogMessage, Properties};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, GAP, nothing};
use crate::ui::style::Style;
use iced::widget::{column, container, row};
use iced::{Alignment, Length};
use std::fmt;

#[derive(Clone, PartialEq)]
struct Choice {
    id: Option<u32>,
    name: String,
}

impl fmt::Display for Choice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&shorten(&self.name, 28))
    }
}

pub fn group(style: Style, state: &Properties) -> Element<'_> {
    let Some(facts) = state.facts.as_ref().filter(|_| state.locked.is_none()) else {
        return nothing();
    };
    let current = state.group();
    let mut choices: Vec<Choice> = facts
        .groups
        .iter()
        .map(|group| Choice {
            id: Some(group.id),
            name: group.name.clone(),
        })
        .collect();
    if choices.iter().all(|choice| choice.id == current) {
        return nothing();
    }
    if choices.iter().all(|choice| choice.id != current) {
        let name = facts.group.clone();
        choices.insert(
            0,
            Choice {
                id: current,
                name: name.unwrap_or_else(|| "Several groups".into()),
            },
        );
    }
    let wanted = state.new_group.or(current);
    let chosen = choices.iter().find(|choice| choice.id == wanted).cloned();
    let pick = kit::wide_choice(style, choices, chosen, |choice| {
        Message::Dialog(DialogMessage::Group(choice.id))
    });
    let inside = if state.entries.iter().any(|entry| entry.is_dir()) {
        kit::check(
            style,
            "Change the group of everything inside",
            state.group_inside,
            |on| Message::Dialog(DialogMessage::GroupInside(on)),
        )
    } else {
        nothing()
    };
    column![
        kit::line(style),
        row![
            container(kit::wrapped(style, "Belongs to")).width(Length::Fill),
            container(pick)
                .id(ids::setting("group"))
                .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
        inside,
    ]
    .spacing(GAP)
    .padding(iced::Padding::ZERO.top(GAP))
    .into()
}
