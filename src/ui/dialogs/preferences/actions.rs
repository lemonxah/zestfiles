use super::page::Page;
use crate::app::dialog::DialogMessage;
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::dialogs::sheet::{small_button, tool};
use crate::ui::dialogs::shorten::shortened;
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row, space};
use iced::{Alignment, Length};
use zestfiles_core::actions::Action;
use zestfiles_core::keymap::Shortcut;

const CODES: [(&str, &str); 9] = [
    ("%f", "Path of the first file"),
    ("%F", "Paths of all files"),
    ("%u", "Address of the first file, such as file:///home"),
    ("%U", "Addresses of all files"),
    ("%n", "Name of the first file"),
    ("%N", "Names of all files"),
    ("%d", "The folder that is shown"),
    ("%D", "Folders of all files"),
    ("%%", "A percent sign"),
];

fn say(message: DialogMessage) -> Message {
    Message::Dialog(message)
}

pub fn view<'a>(page: Page<'a>) -> Element<'a> {
    let content = match &page.state.action {
        Some((index, action)) => form(page, index.is_some(), action),
        None => list(page),
    };
    container(content).id(ids::setting("actions")).into()
}

fn list<'a>(page: Page<'a>) -> Element<'a> {
    let style = page.style();
    let app = page.app;
    let actions = &page.config().actions;
    let size = style.size * 1.4;
    let rows = actions.iter().enumerate().map(|(index, action)| {
        let part = |part: &str, content: Element<'a>| {
            container(content).id(ids::setting(&format!("actions:{index}:{part}")))
        };
        let swap = |to: Option<usize>| {
            to.filter(|to| *to < actions.len())
                .map(|to| page.change(|config| config.actions.swap(index, to)))
        };
        let names = row![
            container(if action.icon.is_empty() {
                kit::symbol("system-run", style.size, style.muted)
            } else {
                kit::themed(app, &[&action.icon], "system-run", size)
            })
            .center_x(size),
            column![
                shortened(style, &action.name, style.size, style.text, Length::Fill),
                shortened(
                    style,
                    &action.command,
                    style.size * kit::SMALL,
                    style.muted,
                    Length::Fill
                ),
            ]
            .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let tools = row![
            part(
                "up",
                tool(app, "go-up", "Move up", swap(index.checked_sub(1)))
            ),
            part(
                "down",
                tool(app, "go-down", "Move down", swap(Some(index + 1)))
            ),
            part(
                "edit",
                tool(
                    app,
                    "document-edit",
                    "Edit",
                    Some(say(DialogMessage::EditAction(Some(index)))),
                )
            ),
            part(
                "remove",
                tool(
                    app,
                    "edit-delete",
                    "Remove",
                    Some(say(DialogMessage::ActionRemoved(index))),
                )
            ),
        ];
        container(page.tooled(names.into(), tools.into()))
            .padding([4, 0])
            .into()
    });
    column![
        kit::small(
            style,
            "Commands in the context menu for the files they fit."
        )
        .wrapping(Wrapping::Word),
        if actions.is_empty() {
            container(kit::label(style, "No actions").color(style.muted))
                .padding([GAP, 0.0])
                .into()
        } else {
            nothing()
        },
        column(rows),
        row![
            container(small_button(
                app,
                "plus",
                "Add an action",
                Some(say(DialogMessage::EditAction(None))),
            ))
            .id(ids::setting("actions:add")),
            container(small_button(
                app,
                "document-open",
                "Import from Thunar",
                Some(say(DialogMessage::ImportThunar)),
            ))
            .id(ids::setting("actions:import")),
        ]
        .spacing(GAP)
        .wrap()
        .vertical_spacing(GAP),
    ]
    .spacing(GAP)
    .into()
}

fn form<'a>(page: Page<'a>, known: bool, action: &'a Action) -> Element<'a> {
    let style = page.style();
    let edited = move |change: fn(&mut Action, String)| {
        move |text: String| {
            let mut action = action.clone();
            change(&mut action, text);
            say(DialogMessage::ActionEdited(Box::new(action)))
        }
    };
    let flagged = move |change: fn(&mut Action, bool)| {
        move |on: bool| {
            let mut action = action.clone();
            change(&mut action, on);
            say(DialogMessage::ActionEdited(Box::new(action)))
        }
    };
    let field = |title: &'static str, hint: &'static str, control: Element<'a>| -> Element<'a> {
        let words = column![
            kit::wrapped(style, title),
            if hint.is_empty() {
                nothing()
            } else {
                kit::small(style, hint).wrapping(Wrapping::Word).into()
            },
        ]
        .spacing(2);
        if page.stacked {
            column![words, control].spacing(4).into()
        } else {
            row![
                words.width(style.size * 13.0),
                container(control).width(Length::Fill),
            ]
            .spacing(16)
            .align_y(if matches!(title, "Placeholders" | "Show for") {
                Alignment::Start
            } else {
                Alignment::Center
            })
            .into()
        }
    };
    let input = |id: iced::widget::Id,
                 placeholder: &'static str,
                 value: &str,
                 change: fn(&mut Action, String)|
     -> Element<'a> {
        kit::input(style, id, placeholder, value, edited(change)).into()
    };
    let number = |name: &str, shown: String, less: Option<Action>, more: Option<Action>| {
        let send = |action: Option<Action>| {
            action.map(|action| say(DialogMessage::ActionEdited(Box::new(action))))
        };
        page.stepper(name, shown, send(less), send(more))
    };
    let with = |change: &dyn Fn(&mut Action)| {
        let mut action = action.clone();
        change(&mut action);
        action
    };
    let ready = !action.name.trim().is_empty() && !action.command.trim().is_empty();
    let codes = column(CODES.iter().map(|(code, text)| {
        row![
            kit::small(style, *code)
                .color(style.text)
                .width(style.size * 2.2),
            kit::small(style, *text)
                .wrapping(Wrapping::Word)
                .width(Length::Fill),
        ]
        .into()
    }));
    column![
        field(
            "Name",
            "",
            input(
                ids::dialog(),
                "Name in the menu",
                &action.name,
                |action, text| {
                    action.name = text;
                }
            )
        ),
        field(
            "Command",
            "",
            input(
                ids::setting("action:command"),
                "Such as convert %f %f.png",
                &action.command,
                |action, text| action.command = text,
            )
        ),
        field(
            "Placeholders",
            "Without a selection, the folder that is shown is used",
            codes.into()
        ),
        field(
            "Icon",
            "A name from the icon theme",
            input(
                ids::setting("action:icon"),
                "None",
                &action.icon,
                |action, text| action.icon = text,
            )
        ),
        field(
            "Names",
            "Separated by ;",
            input(
                ids::setting("action:patterns"),
                "All, or such as *.png;*.jpg",
                &action.patterns.join(";"),
                |action, text| action.patterns = parts(&text),
            )
        ),
        field(
            "Types",
            "Separated by ;",
            input(
                ids::setting("action:mimes"),
                "All, or such as image/*;text/plain",
                &action.mimes.join(";"),
                |action, text| action.mimes = parts(&text),
            )
        ),
        field(
            "Show for",
            "",
            column![
                kit::check(
                    style,
                    "Files",
                    action.files,
                    flagged(|action, on| {
                        action.files = on;
                    })
                ),
                kit::check(
                    style,
                    "Folders",
                    action.folders,
                    flagged(|action, on| {
                        action.folders = on;
                    })
                ),
                kit::check(
                    style,
                    "The folder itself, without a selection",
                    action.background,
                    flagged(|action, on| action.background = on),
                ),
            ]
            .spacing(6)
            .into()
        ),
        field(
            "Fewest items",
            "",
            number(
                "action:min",
                action.min.to_string(),
                (action.min > 1).then(|| with(&|action| action.min -= 1)),
                Some(with(&|action| {
                    action.min += 1;
                    action.max = action.max.map(|max| max.max(action.min));
                })),
            )
        ),
        field(
            "Most items",
            "",
            number(
                "action:max",
                action
                    .max
                    .map_or_else(|| "No limit".to_string(), |max| max.to_string()),
                action.max.map(|max| {
                    with(&|action| action.max = (max > action.min).then(|| max - 1))
                }),
                Some(with(&|action| {
                    action.max = Some(
                        action
                            .max
                            .map_or_else(|| action.min.max(1), |max| max.saturating_add(1)),
                    );
                })),
            )
        ),
        field(
            "Submenu",
            "",
            input(
                ids::setting("action:submenu"),
                "None",
                &action.submenu,
                |action, text| action.submenu = text,
            )
        ),
        field(
            "Shortcut",
            "",
            column![
                input(
                    ids::setting("action:shortcut"),
                    "None, or such as Ctrl+Alt+W",
                    &action.shortcut,
                    |action, text| action.shortcut = text,
                ),
                shortcut_problem(page, action).map_or_else(nothing, |problem| {
                    kit::small(style, problem)
                        .color(style.warning)
                        .wrapping(Wrapping::Word)
                        .into()
                }),
            ]
            .spacing(4)
            .into()
        ),
        field(
            "Terminal",
            "",
            kit::check(
                style,
                "Run in a terminal",
                action.terminal,
                flagged(|action, on| {
                    action.terminal = on;
                })
            )
        ),
        row![
            space().width(Length::Fill),
            kit::text_button(
                style,
                "Cancel",
                Look::Flat,
                Some(say(DialogMessage::ActionClosed)),
            ),
            kit::text_button(
                style,
                if known { "Save" } else { "Add action" },
                Look::Primary,
                ready.then(|| say(DialogMessage::ActionSaved)),
            ),
        ]
        .spacing(GAP),
    ]
    .spacing(12)
    .into()
}

fn parts(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(';').map(str::to_string).collect()
    }
}

fn shortcut_problem(page: Page<'_>, action: &Action) -> Option<String> {
    if action.shortcut.trim().is_empty() {
        return None;
    }
    let Some(shortcut) = Shortcut::parse(&action.shortcut) else {
        return Some("This is not a shortcut".into());
    };
    page.app
        .keymap
        .command(&shortcut)
        .map(|command| format!("Already used by “{}”", command.title()))
}
