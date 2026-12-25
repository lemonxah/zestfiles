use super::page::Page;
use crate::app::dialog::DialogMessage;
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::dialogs::sheet::{shorten, small_button};
use crate::ui::files::names::short_path;
use crate::ui::kit::{self, Element, nothing};
use iced::Length;
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row};
use zestfiles_core::apps::browser::{FileBrowser, INSTALL, OWN, Program, UNINSTALL};

const NAME: usize = 40;
const FILE: usize = 60;

fn name(program: &Program) -> String {
    shorten(&program.name, NAME)
}

fn opens(browser: &FileBrowser) -> String {
    match &browser.opens {
        Some(program) if browser.chosen => format!("Folders are opened by {}", name(program)),
        Some(program) => format!("Folders are opened by {}, no default is set", name(program)),
        None => "No program is set for folders".into(),
    }
}

fn shows(browser: &FileBrowser) -> String {
    let starts: Vec<String> = browser.starts.iter().map(name).collect();
    let mut text = match starts.as_slice() {
        [] => "No program is started for it".to_string(),
        [program] => format!("{program} is started for it"),
        programs => format!(
            "One of these is started for it, the bus chooses: {}",
            programs.join(", ")
        ),
    };
    if let Some(program) = &browser.running {
        text += &format!(". {} answers now", name(program));
    }
    text
}

fn part<'a>(
    page: Page<'a>,
    title: &'a str,
    lines: Vec<String>,
    button: Element<'a>,
) -> Element<'a> {
    let style = page.style();
    let words = column![kit::wrapped(style, title)]
        .extend(lines.into_iter().map(|line| {
            kit::small(style, line)
                .wrapping(Wrapping::WordOrGlyph)
                .into()
        }))
        .width(Length::Fill)
        .spacing(2);
    if page.stacked {
        column![words, button].spacing(6).padding([5, 0]).into()
    } else {
        row![words, button]
            .spacing(16)
            .padding([5, 0])
            .align_y(iced::Alignment::Center)
            .into()
    }
}

pub fn view(page: Page<'_>) -> Element<'_> {
    let Some(browser) = &page.app.file_browser else {
        return page.group("Desktop", vec![nothing(), nothing()]);
    };
    let mut lines = vec![opens(browser)];
    if let Some(file) = &browser.overruled {
        let file = shorten(&short_path(file, &page.app.env.home), FILE);
        lines.push(format!("This is set in {file}, which is read first"));
    }
    if !browser.installed {
        lines.push(format!("{OWN} is not installed, run \"just install\""));
    }
    let usable = browser.installed && !browser.is_default() && browser.overruled.is_none();
    let set = container(small_button(
        page.app,
        "folder",
        "Use zestfiles",
        usable.then_some(Message::Dialog(DialogMessage::UseAsDefault)),
    ))
    .id(ids::setting("defaults.browser"));
    let (does, command) = if browser.answers() {
        ("give it to another program", UNINSTALL)
    } else {
        ("give it to zestfiles", INSTALL)
    };
    let copy = container(small_button(
        page.app,
        "edit-copy",
        "Copy command",
        Some(Message::CopyText(command.into())),
    ))
    .id(ids::setting("defaults.show"));
    page.group(
        "Desktop",
        vec![
            part(page, "Default file browser", lines, set.into()),
            part(
                page,
                "\"Show in folder\" of other programs",
                vec![
                    shows(browser),
                    format!("To {does}, run \"{command}\" and log in again"),
                ],
                copy.into(),
            ),
        ],
    )
}
