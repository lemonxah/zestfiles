use crate::support::{Screen, plain, sample, write};
use iced::widget::selector::Candidate;
use std::fs;
use zestfiles_core::keymap::Command;

const TURNED: [&str; 4] = [
    "bill\u{202e}fdp.sh",
    "folder\u{202e}pmt",
    "pic\u{2066}gnp\u{2069}.txt",
    "a\u{202e}b.desktop",
];

fn turns(letter: char) -> bool {
    matches!(letter, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn check(screen: &mut Screen, step: &str, found: &mut Vec<String>) {
    let texts = screen.find_all(|candidate| match candidate {
        Candidate::Text {
            content,
            visible_bounds: Some(_),
            ..
        } => Some(content.to_string()),
        _ => None,
    });
    assert!(texts.len() > 5, "{step}");
    for text in texts {
        if text.contains(turns) {
            found.push(format!("{step}: {text:?}"));
        }
    }
}

#[test]
fn letters_that_turn_the_text_are_never_shown() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        for name in TURNED {
            if name.starts_with("folder") {
                fs::create_dir(home.join(name)).unwrap();
                write(home.join(name).join(TURNED[0]), "x");
            } else {
                write(home.join(name), "x");
            }
        }
        write(
            home.join(TURNED[3]),
            "[Desktop Entry]\nType=Application\nName=Tool\nExec=a\u{202e}b\n",
        );
    });
    let mut found = Vec::new();
    check(&mut screen, "list", &mut found);
    for name in TURNED {
        screen.select(&[name]);
        check(&mut screen, "selected", &mut found);
        for command in [
            Command::Properties,
            Command::Delete,
            Command::Rename,
            Command::Compress,
            Command::Copy,
            Command::Paste,
            Command::QuickLook,
        ] {
            if command == Command::QuickLook && name == TURNED[3] {
                continue;
            }
            screen.select(&[name]);
            screen.command(command);
            let asks = matches!(
                command,
                Command::Properties | Command::Delete | Command::Compress
            );
            assert!(!asks || !screen.app.dialogs.is_empty(), "{command:?}");
            check(&mut screen, &format!("{command:?}"), &mut found);
            screen.key("escape");
            screen.key("escape");
        }
        screen.menu_on(name);
        check(&mut screen, "menu", &mut found);
        screen.key("escape");
    }
    screen.select(&TURNED[..3]);
    screen.command(Command::Delete);
    check(&mut screen, "delete three", &mut found);
    screen.key("escape");
    screen.open_file(TURNED[3]);
    assert_eq!(screen.app.dialogs.len(), 1, "a launcher asks");
    check(&mut screen, "launcher", &mut found);
    screen.key("escape");
    screen.open_file(TURNED[1]);
    check(&mut screen, "inside", &mut found);
    screen.select(&[TURNED[0]]);
    screen.key("ctrl+c");
    screen.key("alt+up");
    screen.key("ctrl+v");
    screen.wait("the question", |app| !app.dialogs.is_empty());
    check(&mut screen, "conflict", &mut found);
    screen.key("escape");
    screen.wait("the end", |app| app.jobs.is_empty());
    check(&mut screen, "done", &mut found);
    screen.select(&[TURNED[2]]);
    screen.key("delete");
    screen.wait("the trash", |app| app.jobs.is_empty());
    check(&mut screen, "toast", &mut found);
    screen.open_file(TURNED[1]);
    screen.menu_on_background();
    check(&mut screen, "background", &mut found);
    screen.key("escape");
    screen.command(Command::NewTab);
    check(&mut screen, "tabs", &mut found);
    found.sort();
    found.dedup();
    assert!(found.is_empty(), "{found:#?}");
}
