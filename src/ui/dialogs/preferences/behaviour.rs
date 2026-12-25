use super::page::{Page, named, text};
use crate::app::ids;
use crate::ui::kit::{self, Element};
use iced::widget::column;
use zestfiles_core::config::{Executables, OpenFoldersIn, StartIn};
use zestfiles_core::format::count;

const DELAYS: [u64; 7] = [0, 5, 10, 30, 60, 300, 1800];

fn delay(seconds: u64) -> String {
    match seconds {
        0 => "Never".into(),
        seconds if seconds.is_multiple_of(60) => {
            format!(
                "After {}",
                count((seconds / 60) as usize, "minute", "minutes")
            )
        }
        seconds => format!("After {}", count(seconds as usize, "second", "seconds")),
    }
}

pub fn view<'a>(page: Page<'a>) -> Element<'a> {
    let behaviour = &page.config().behaviour;
    let mut delays = DELAYS.to_vec();
    if !delays.contains(&behaviour.notify_after_seconds) {
        delays.push(behaviour.notify_after_seconds);
        delays.sort_unstable();
    }
    column![
        page.group(
            "Opening",
            vec![
                page.pick(
                    text("behaviour.start-in", "New windows show", ""),
                    vec![
                        named(StartIn::Home, "The home folder"),
                        named(StartIn::LastSession, "The last tabs"),
                        named(StartIn::Folder, "The start folder"),
                    ],
                    behaviour.start_in,
                    |config, start| config.behaviour.start_in = start,
                ),
                start_folder(page),
                page.pick(
                    text(
                        "behaviour.open-folders-in",
                        "Folders from other programs open in",
                        "Also folders given on the command line"
                    ),
                    vec![
                        named(OpenFoldersIn::Window, "A new window"),
                        named(OpenFoldersIn::Tab, "A tab of the last window"),
                    ],
                    behaviour.open_folders_in,
                    |config, open| config.behaviour.open_folders_in = open,
                ),
                page.toggle(
                    text(
                        "behaviour.confirm-close-tabs",
                        "Ask before closing a window with several tabs",
                        ""
                    ),
                    behaviour.confirm_close_tabs,
                    |config, on| config.behaviour.confirm_close_tabs = on,
                ),
                page.toggle(
                    text("behaviour.single-click", "Open with a single click", ""),
                    behaviour.single_click,
                    |config, on| config.behaviour.single_click = on,
                ),
                page.toggle(
                    text(
                        "behaviour.middle-click-opens-tab",
                        "Middle click opens a folder in a new tab",
                        "Otherwise in a new window"
                    ),
                    behaviour.middle_click_opens_tab,
                    |config, on| config.behaviour.middle_click_opens_tab = on,
                ),
                page.toggle(
                    text(
                        "behaviour.remember-folders",
                        "Remember the view of each folder",
                        ""
                    ),
                    behaviour.remember_folders,
                    |config, on| config.behaviour.remember_folders = on,
                ),
                page.pick(
                    text("behaviour.executables", "Opening an executable file", ""),
                    vec![
                        named(Executables::Ask, "Asks what to do"),
                        named(Executables::Run, "Runs it"),
                        named(Executables::Open, "Opens it as a document"),
                    ],
                    behaviour.executables,
                    |config, action| config.behaviour.executables = action,
                ),
                terminal(page),
            ],
        ),
        page.group(
            "Files",
            vec![
                page.toggle(
                    text("behaviour.confirm-trash", "Ask before moving to trash", ""),
                    behaviour.confirm_trash,
                    |config, on| config.behaviour.confirm_trash = on,
                ),
                page.toggle(
                    text(
                        "behaviour.confirm-delete",
                        "Ask before deleting permanently",
                        ""
                    ),
                    behaviour.confirm_delete,
                    |config, on| config.behaviour.confirm_delete = on,
                ),
                page.toggle(
                    text(
                        "behaviour.ask-on-drop",
                        "Ask what to do with dropped files",
                        "Otherwise they are moved, or copied to another disk"
                    ),
                    behaviour.ask_on_drop,
                    |config, on| config.behaviour.ask_on_drop = on,
                ),
                page.toggle(
                    text(
                        "behaviour.open-extracted",
                        "Open the folder of an extracted archive",
                        ""
                    ),
                    behaviour.open_extracted,
                    |config, on| config.behaviour.open_extracted = on,
                ),
                page.pick(
                    text(
                        "behaviour.notify-after-seconds",
                        "Notify about finished work",
                        "Only while another window has the focus"
                    ),
                    delays
                        .into_iter()
                        .map(|seconds| named(seconds, delay(seconds)))
                        .collect(),
                    behaviour.notify_after_seconds,
                    |config, seconds| config.behaviour.notify_after_seconds = seconds,
                ),
                wallpaper(page),
            ],
        ),
    ]
    .into()
}

fn start_folder(page: Page<'_>) -> Element<'_> {
    page.setting(
        text(
            "behaviour.start-folder",
            "Start folder",
            "Used when new windows show the start folder",
        ),
        false,
        kit::input(
            page.style(),
            ids::setting("behaviour.start-folder:input"),
            "~/Work",
            &page.config().behaviour.start_folder,
            move |text| page.change(|config| config.behaviour.start_folder = text),
        )
        .into(),
    )
}

fn wallpaper(page: Page<'_>) -> Element<'_> {
    page.setting(
        text(
            "behaviour.wallpaper-command",
            "Set as wallpaper",
            "A command, such as feh --bg-fill {file}",
        ),
        false,
        kit::input(
            page.style(),
            ids::setting("behaviour.wallpaper-command:input"),
            "Automatic",
            &page.config().behaviour.wallpaper_command,
            move |text| page.change(|config| config.behaviour.wallpaper_command = text),
        )
        .into(),
    )
}

fn terminal(page: Page<'_>) -> Element<'_> {
    let saved = &page.config().behaviour.terminal;
    let shown = if saved == "auto" { "" } else { saved };
    page.setting(
        text(
            "behaviour.terminal",
            "Terminal",
            "A command, such as foot or kitty --single-instance",
        ),
        false,
        kit::input(
            page.style(),
            ids::setting("behaviour.terminal:input"),
            "Automatic",
            shown,
            move |text| {
                page.change(|config| {
                    config.behaviour.terminal = if text.trim().is_empty() {
                        "auto".into()
                    } else {
                        text
                    };
                })
            },
        )
        .into(),
    )
}
