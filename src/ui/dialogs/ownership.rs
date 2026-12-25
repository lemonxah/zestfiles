use super::sheet::shorten;
use crate::app::dialog::{DialogMessage, Properties};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, GAP, nothing};
use crate::ui::style::Style;
use iced::widget::{column, container, row};
use iced::{Alignment, Length};
use std::fmt;
use zestfiles_core::ownership::Group;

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

struct Row<'a> {
    title: &'a str,
    id: &'a str,
    known: &'a [Group],
    current: Option<u32>,
    current_name: Option<String>,
    several: &'a str,
    wanted: Option<u32>,
    say: fn(Option<u32>) -> DialogMessage,
}

fn choice<'a>(style: Style, about: Row<'_>) -> Option<Element<'a>> {
    let current = about.current;
    let mut choices: Vec<Choice> = about
        .known
        .iter()
        .map(|group| Choice {
            id: Some(group.id),
            name: group.name.clone(),
        })
        .collect();
    if choices.iter().all(|choice| choice.id == current) {
        return None;
    }
    if choices.iter().all(|choice| choice.id != current) {
        choices.insert(
            0,
            Choice {
                id: current,
                name: about.current_name.unwrap_or_else(|| about.several.into()),
            },
        );
    }
    let wanted = about.wanted.or(current);
    let chosen = choices.iter().find(|choice| choice.id == wanted).cloned();
    let say = about.say;
    let pick = kit::wide_choice(style, choices, chosen, move |choice| {
        Message::Dialog(say(choice.id))
    });
    let title = about.title.to_string();
    Some(
        row![
            container(kit::wrapped(style, title)).width(Length::Fill),
            container(pick)
                .id(ids::setting(about.id))
                .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .into(),
    )
}

pub fn owners(style: Style, state: &Properties) -> Element<'_> {
    let Some(facts) = state.facts.as_ref().filter(|_| state.locked.is_none()) else {
        return nothing();
    };
    let accounts = state.accounts.as_ref();
    let owner = accounts.and_then(|accounts| {
        choice(
            style,
            Row {
                title: "Owned by",
                id: "owner",
                known: &accounts.users,
                current: state.owner(),
                current_name: facts.owner.clone(),
                several: "Several users",
                wanted: state.new_owner,
                say: DialogMessage::Owner,
            },
        )
    });
    let group = choice(
        style,
        Row {
            title: "Belongs to",
            id: "group",
            known: accounts.map_or(&facts.groups, |accounts| &accounts.groups),
            current: state.group(),
            current_name: facts.group.clone(),
            several: "Several groups",
            wanted: state.new_group,
            say: DialogMessage::Group,
        },
    );
    if owner.is_none() && group.is_none() {
        return nothing();
    }
    let label = if accounts.is_some() {
        "Change the owner and group of everything inside"
    } else {
        "Change the group of everything inside"
    };
    let inside = if state.entries.iter().any(|entry| entry.is_dir()) {
        kit::check(style, label, state.group_inside, |on| {
            Message::Dialog(DialogMessage::GroupInside(on))
        })
    } else {
        nothing()
    };
    column![
        kit::line(style),
        owner.unwrap_or_else(nothing),
        group.unwrap_or_else(nothing),
        inside,
    ]
    .spacing(GAP)
    .padding(iced::Padding::ZERO.top(GAP))
    .into()
}
