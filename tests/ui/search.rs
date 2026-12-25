use crate::support::{Screen, plain, sample, write};
use iced::mouse::Button;
use iced::{Event, Point, window};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant, SystemTime};
use zestfiles::app::dialog::Dialog;
use zestfiles::app::effect::Effect;
use zestfiles::app::finder::FinderMessage;
use zestfiles::app::ids;
use zestfiles::app::message::{DropZone, Message, OpenIn, PaneMessage, SidebarMessage};
use zestfiles::app::pane::{Period, SearchForm};
use zestfiles_core::config::{Config, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::search::{Scope, TypeFilter, read_searches};

const PLOCATE: &str = r#"#!/bin/sh
here=$(dirname "$0")
[ -e "$here/broken" ] && { echo "plocate: cannot read the database" >&2; exit 1; }
[ "$1" = -0 ] && shift
[ "$1" = -b ] && shift
[ "$1" = -i ] && shift
shift
list=$(cat "$here/index")
for word; do
    list=$(printf '%s\n' "$list" | grep -i -F -e "$word")
done
[ -z "$list" ] && exit 1
printf '%s\n' "$list" | tr '\n' '\0'
"#;
const PDFTOTEXT: &str = "#!/bin/sh\nexec cat \"$4\"\n";

fn script(file: &Path, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut child = Process::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(file)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), text.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
}

fn root(home: &Path) -> PathBuf {
    home.parent().unwrap().to_path_buf()
}

pub fn machine(home: &Path) {
    sample(home);
    let root = root(home);
    write(root.join("disk/annual report.txt"), "report\n");
    write(root.join("disk/deep/report.new"), "report\n");
    write(root.join("cloud/report.cloud"), "report\n");
    write(home.join("Documents/report.md"), "report\n");
    let line = |at: usize, path: &Path, kind: &str, source: &str| {
        format!(
            "{at} 1 8:{at} / {} rw - {kind} {source} rw\n",
            path.display()
        )
    };
    let mounts = [
        line(1, &root, "ext4", "/dev/sda1"),
        line(2, &root.join("cloud"), "nfs4", "server:/files"),
    ];
    write(root.join("mountinfo"), mounts.concat());
}

fn indexed(home: &Path) {
    machine(home);
    let root = root(home);
    let index = |name: &str| root.join(name).display().to_string();
    let lines = [
        index("disk/annual report.txt"),
        index("cloud/report.cloud"),
        index("disk/gone report"),
        index("home/Documents/report.md"),
    ];
    script(&root.join("bin/plocate"), PLOCATE);
    write(root.join("bin/index"), lines.join("\n"));
}

fn details() -> Config {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    config
}

fn pick(screen: &mut Screen, id: iced::widget::Id, index: usize) {
    let list = screen.bounds(id.clone());
    screen.click_id(id);
    let row = screen.app.style.size * 1.3 + 12.0;
    screen.click_at(
        Point::new(
            list.center().x,
            list.y + list.height + (index as f32 + 0.5) * row,
        ),
        Button::Left,
    );
}

pub fn choose_scope(screen: &mut Screen, index: usize) {
    let id = screen.app.pane().id;
    pick(screen, ids::scope(id), index);
}

pub fn found(screen: &Screen) -> Vec<String> {
    let mut names = screen.names();
    names.sort();
    names
}

pub fn searched(files: impl FnOnce(&Path), text: &str) -> Screen {
    let mut screen = Screen::with(details(), files);
    screen.key("ctrl+f");
    screen.write(text);
    screen
}

#[test]
fn a_search_reaches_as_far_as_the_chosen_place() {
    let mut screen = Screen::with(details(), machine);
    screen.go(screen.path("Documents"));
    let id = screen.app.pane().id;
    screen.key("ctrl+f");
    screen.write("a");
    assert!(screen.shows("This folder"));
    assert_eq!(found(&screen), Vec::<String>::new());
    choose_scope(&mut screen, 1);
    assert_eq!(
        found(&screen),
        ["alpha.txt", "beta.txt", "gamma.md"],
        "the home folder"
    );
    assert!(screen.has_focus(&ids::search(id)), "typing goes on");
    screen.write("l");
    assert_eq!(found(&screen), ["alpha.txt"]);
    screen.key("ctrl+a");
    screen.write("report");
    assert_eq!(found(&screen), ["report.md"]);
    choose_scope(&mut screen, 2);
    assert_eq!(
        found(&screen),
        ["annual report.txt", "report.md", "report.new"]
    );
    assert!(!screen.shows("Subfolders"));
    choose_scope(&mut screen, 0);
    assert_eq!(found(&screen), ["report.md"]);
    assert_eq!(
        screen.app.pane().folder(),
        Some(screen.path("Documents").as_path())
    );
}

#[test]
fn results_show_their_folder_from_where_the_search_starts() {
    let mut screen = searched(machine, "report");
    assert!(screen.shows("Documents"));
    choose_scope(&mut screen, 2);
    let disk = root(&screen.home()).join("disk");
    assert!(screen.shows("~/Documents"));
    assert!(screen.shows(&disk.display().to_string()));
    assert!(screen.shows(&disk.join("deep").display().to_string()));
}

#[test]
fn a_result_leads_to_its_folder_with_the_file_selected() {
    let mut screen = searched(machine, "report");
    choose_scope(&mut screen, 2);
    screen.menu_on("report.new");
    screen.choose("Show in folder");
    let folder = root(&screen.home()).join("disk/deep");
    assert_eq!(screen.app.pane().folder(), Some(folder.as_path()));
    assert_eq!(screen.selected(), ["report.new"]);
    assert!(screen.app.pane().search.is_none());
}

#[test]
fn places_without_a_folder_search_the_home_folder_and_come_back() {
    for place in [
        Location::Recent,
        Location::Trash,
        Location::Network,
        Location::Tag("red".into()),
    ] {
        let mut screen = Screen::with(plain(), machine);
        screen.go(screen.path("Music"));
        screen.send(Message::Go(OpenIn::Here, place.clone()));
        let id = screen.app.pane().id;
        screen.click_id(ids::tool(Command::Search));
        assert!(screen.has_focus(&ids::search(id)), "{place:?}");
        screen.write("let");
        assert_eq!(screen.names(), ["letter.txt"], "{place:?}");
        assert_eq!(
            screen.app.pane().search.as_ref().unwrap().scope,
            Scope::Home
        );
        screen.key("escape");
        let pane = screen.app.pane();
        assert_eq!(*pane.location(), place);
        assert!(pane.search.is_none());
        assert!(pane.history.future().is_empty());
        assert_eq!(pane.history.past().len(), 2, "{place:?}");
    }
}

#[test]
fn everywhere_uses_the_index_and_says_so() {
    let mut screen = searched(indexed, "report");
    choose_scope(&mut screen, 2);
    assert_eq!(found(&screen), ["annual report.txt", "report.md"]);
    assert!(screen.shows_part(
        "Names come from the plocate index, so newer files are missing. Last update: "
    ));
    screen.click("Read the disks");
    assert_eq!(
        found(&screen),
        ["annual report.txt", "report.md", "report.new"]
    );
    assert!(screen.shows("The disks are read."));
    screen.click("Use the plocate index");
    assert_eq!(found(&screen), ["annual report.txt", "report.md"]);
    screen.click("Contents");
    assert!(found(&screen).contains(&"report.new".to_string()));
    assert!(!screen.shows_part("plocate"));
}

#[test]
fn everywhere_reads_the_disks_when_the_index_does_not_work() {
    let everything = ["annual report.txt", "report.md", "report.new"];
    let mut screen = searched(machine, "report");
    choose_scope(&mut screen, 2);
    assert_eq!(found(&screen), everything);
    assert!(screen.shows_part("faster with plocate installed"));
    let mut screen = searched(
        |home| {
            indexed(home);
            write(root(home).join("bin/broken"), "");
        },
        "report",
    );
    choose_scope(&mut screen, 2);
    assert_eq!(found(&screen), everything);
    assert!(screen.shows_part("plocate does not work: cannot read the database"));
}

#[test]
fn a_search_elsewhere_says_nothing_about_the_folder_behind_it() {
    let mut screen = searched(machine, "report");
    choose_scope(&mut screen, 2);
    let pane = screen.app.pane();
    let (id, generation) = (pane.id, pane.generation);
    let place = FinderMessage::Place(generation, false);
    screen.send(Message::Pane(id, PaneMessage::Finder(place)));
    assert!(screen.app.pane().writable);
}

#[test]
fn a_search_waits_for_the_next_letter_and_stops_the_one_before() {
    let mut screen = searched(sample, "alph");
    let last = |screen: &Screen| {
        let mut effects = screen.performed.iter().rev();
        effects.find_map(|effect| match effect {
            Effect::Search { delay, control, .. } => Some((*delay, control.clone())),
            _ => None,
        })
    };
    let (delay, before) = last(&screen).expect("a search");
    assert!(delay >= Duration::from_millis(100));
    assert!(!before.is_cancelled());
    screen.write("a");
    assert!(before.is_cancelled());
    assert!(!last(&screen).expect("a search").1.is_cancelled());
    assert_eq!(found(&screen), ["alpha.txt"]);
}

#[test]
fn closing_a_search_cancels_it() {
    let mut screen = searched(machine, "report");
    choose_scope(&mut screen, 2);
    let control = screen.app.pane().control.clone();
    assert!(!control.is_cancelled());
    screen.key("escape");
    assert!(control.is_cancelled());
    assert_eq!(screen.names().len(), 6);
}

#[test]
fn files_found_elsewhere_can_be_changed() {
    let mut screen = searched(machine, "report");
    screen.app.pane_mut().writable = false;
    choose_scope(&mut screen, 2);
    screen.menu_on("report.new");
    screen.choose("Move to trash");
    assert!(!root(&screen.home()).join("disk/deep/report.new").exists());
    assert_eq!(found(&screen), ["annual report.txt", "report.md"]);
}

#[test]
fn a_name_and_a_text_are_searched_together() {
    let mut screen = searched(sample, "a");
    let id = screen.app.pane().id;
    assert!(!screen.is_shown(&ids::file_name(id)));
    screen.click("Contents");
    assert_eq!(
        found(&screen),
        ["alpha.txt", "beta.txt", "gamma.md", "letter.txt"]
    );
    screen.click_id(ids::file_name(id));
    screen.write("*.txt");
    assert!(screen.has_focus(&ids::file_name(id)));
    assert_eq!(found(&screen), ["alpha.txt", "beta.txt", "letter.txt"]);
    screen.click_id(ids::search(id));
    screen.key("ctrl+a");
    screen.write("beta");
    assert_eq!(found(&screen), ["beta.txt"]);
    screen.key("ctrl+a");
    screen.key("backspace");
    assert_eq!(found(&screen), ["alpha.txt", "beta.txt", "letter.txt"]);
    screen.click("Contents");
    assert_eq!(screen.names().len(), 6, "only the text for names counts");
}

#[test]
fn own_dates_limit_the_search_and_mistakes_are_explained() {
    let day = SearchForm {
        period: Period::Between,
        from: "2024-03-09".into(),
        ..SearchForm::default()
    };
    let noon = day.times(SystemTime::now()).0.unwrap() + Duration::from_secs(12 * 3600);
    let mut screen = searched(
        |home| {
            sample(home);
            for (name, days) in [("one.log", 0), ("two.log", 1), ("three.log", 400)] {
                write(home.join(name), "");
                std::fs::File::options()
                    .write(true)
                    .open(home.join(name))
                    .unwrap()
                    .set_modified(noon + Duration::from_secs(days * 86_400))
                    .unwrap();
            }
        },
        "log",
    );
    let id = screen.app.pane().id;
    screen.click("Filters");
    assert!(!screen.is_shown(&ids::first_date(id)));
    pick(&mut screen, ids::changed(id), 8);
    let form = &screen.app.pane().search.as_ref().unwrap().form;
    assert_eq!(form.period, Period::Between);
    assert_eq!(found(&screen).len(), 3);
    screen.click_id(ids::first_date(id));
    screen.write("2024-03-10");
    assert_eq!(found(&screen), ["three.log", "two.log"]);
    screen.click_id(ids::last_date(id));
    screen.write("2024-3");
    assert_eq!(found(&screen), ["two.log"]);
    screen.write("x");
    assert!(screen.shows_part("Dates are written like"));
    screen.key("ctrl+a");
    screen.write("2023");
    assert!(screen.shows("The first date is after the last date"));
    screen.click("Reset filters");
    assert!(!screen.is_shown(&ids::first_date(id)));
    assert_eq!(found(&screen).len(), 3);
}

#[test]
fn own_name_endings_limit_the_search() {
    let mut screen = searched(sample, "a");
    let id = screen.app.pane().id;
    screen.click("Filters");
    assert!(!screen.is_shown(&ids::endings(id)));
    pick(&mut screen, ids::kind(id), 9);
    let kind = screen.app.pane().search.as_ref().unwrap().query.kind;
    assert_eq!(kind, TypeFilter::Endings);
    screen.click_id(ids::endings(id));
    screen.write("*.md, log");
    assert_eq!(found(&screen), ["gamma.md"]);
    screen.click_id(ids::search(id));
    screen.key("ctrl+a");
    screen.key("backspace");
    assert_eq!(found(&screen), ["gamma.md", "notes.md"]);
    screen.click("Reset filters");
    assert!(!screen.is_shown(&ids::endings(id)));
    assert_eq!(screen.names().len(), 6);
}

#[test]
fn text_in_pdf_files_is_found_with_its_page() {
    let files = |home: &Path| {
        sample(home);
        write(home.join("paper.pdf"), "first\x0csecond needle here\n");
    };
    let mut screen = searched(
        |home| {
            files(home);
            script(&root(home).join("bin/pdftotext"), PDFTOTEXT);
        },
        "needle",
    );
    screen.click("Contents");
    assert_eq!(screen.names(), ["paper.pdf"]);
    assert!(screen.shows_part("Page 2: second needle here"));
    assert!(!screen.shows_part("0: "));
    let mut screen = searched(files, "needle");
    screen.click("Contents");
    assert!(screen.names().is_empty());
    assert!(screen.shows_part("1 PDF file was not searched, because pdftotext is not installed"));
}

fn saved_names(screen: &Screen) -> Vec<String> {
    read_searches(&screen.app.env.searches_file())
        .unwrap()
        .into_iter()
        .map(|search| search.name)
        .collect()
}

pub fn save_as(screen: &mut Screen, name: &str) {
    let id = screen.app.pane().id;
    screen.click_id(ids::save_search(id));
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::SaveSearch(_))
    ));
    screen.key("ctrl+a");
    screen.write(name);
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn a_saved_search_is_opened_again_with_fresh_results() {
    let mut screen = Screen::with(plain(), machine);
    screen.go(screen.path("Documents"));
    screen.key("ctrl+f");
    screen.write("e");
    screen.click("Filters");
    let id = screen.app.pane().id;
    pick(&mut screen, ids::kind(id), 9);
    screen.click_id(ids::endings(id));
    screen.write("md");
    assert_eq!(found(&screen), ["notes.md", "report.md"]);
    save_as(&mut screen, "Texts");
    assert_eq!(saved_names(&screen), ["Texts"]);
    screen.key("escape");
    screen.go(screen.home());
    write(screen.path("Documents/new.md"), "");
    screen.click("Texts");
    assert_eq!(
        screen.app.pane().folder(),
        Some(screen.path("Documents").as_path())
    );
    assert_eq!(found(&screen), ["new.md", "notes.md", "report.md"]);
    assert!(screen.app.pane().writable);
    assert!(screen.shows("3 found"));
    let id = screen.app.pane().id;
    screen.click_id(ids::search(id));
    screen.key("end");
    screen.write("p");
    assert!(screen.names().is_empty() || found(&screen) == ["report.md"]);
    let item = screen.app.sidebar.searches[0].clone();
    let item = zestfiles::app::message::SidebarItem::Search(Box::new(item));
    assert!(
        !screen.app.is_current_place(&item),
        "an edited search is another one"
    );
}

#[test]
fn a_saved_search_for_everywhere_opens_from_any_place_and_goes_back() {
    let mut screen = searched(machine, "report");
    choose_scope(&mut screen, 2);
    screen.menu_on_background();
    screen.choose("Save this search");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::SaveSearch(_))
    ));
    screen.click("Save");
    assert_eq!(saved_names(&screen), ["report"]);
    screen.key("escape");
    screen.go(screen.path("Music"));
    screen.click("report");
    assert_eq!(found(&screen).len(), 3);
    screen.key("escape");
    assert_eq!(
        screen.app.pane().folder(),
        Some(screen.path("Music").as_path())
    );
    screen.right_click("report");
    screen.choose("Open in new tab");
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(found(&screen).len(), 3);
}

#[test]
fn a_saved_search_keeps_the_choice_between_the_index_and_the_disks() {
    for read in [false, true] {
        let mut screen = searched(indexed, "report");
        choose_scope(&mut screen, 2);
        if read {
            screen.click("Read the disks");
        }
        save_as(&mut screen, "Reports");
        screen.key("escape");
        screen.go(screen.path("Music"));
        screen.click("Reports");
        assert_eq!(found(&screen).len(), if read { 3 } else { 2 });
        assert_eq!(screen.shows("The disks are read."), read);
    }
}

#[test]
fn saved_searches_are_replaced_renamed_and_removed() {
    let mut screen = searched(sample, "alpha");
    save_as(&mut screen, "One");
    screen.key("ctrl+a");
    screen.write("beta");
    save_as(&mut screen, "Two");
    screen.key("ctrl+a");
    screen.write("gamma");
    let id = screen.app.pane().id;
    screen.click_id(ids::save_search(id));
    screen.key("ctrl+a");
    screen.write("One");
    assert!(screen.shows_part("It will be replaced"));
    screen.click("Replace");
    assert_eq!(saved_names(&screen), ["One", "Two"]);
    screen.click("One");
    assert_eq!(screen.names(), ["gamma.md"]);

    screen.right_click("Two");
    screen.choose("Rename…");
    screen.key("ctrl+a");
    screen.write("One");
    assert!(screen.shows("A search with this name is saved already"));
    screen.key("enter");
    assert!(!screen.app.dialogs.is_empty());
    screen.key("ctrl+a");
    screen.write("Three");
    screen.key("enter");
    assert_eq!(saved_names(&screen), ["One", "Three"]);
    assert!(screen.shows("Three") && !screen.shows("Two"));

    screen.right_click("One");
    screen.choose("Remove search");
    assert_eq!(saved_names(&screen), ["Three"]);
    assert!(!screen.shows("One"));
}

#[test]
fn the_warning_before_a_saved_search_is_replaced_is_never_cut() {
    for size in [11.0, 14.0, 24.0] {
        for width in [420.0, 1000.0] {
            let mut config = details();
            config.appearance.font_size = size;
            let mut screen = Screen::with(config, sample);
            screen.resize(width, 640.0);
            screen.key("ctrl+f");
            screen.write("alpha");
            for _ in 0..2 {
                screen.send(Message::Command(Command::SaveSearch));
                screen.key("ctrl+a");
                screen.write("One");
                if saved_names(&screen).is_empty() {
                    screen.key("enter");
                }
            }
            assert!(
                screen.shows("A search with this name is saved already. It will be replaced."),
                "{size} {width}"
            );
        }
    }
}

#[test]
fn searches_saved_in_another_window_appear() {
    let mut screen = Screen::new();
    write(
        screen.app.env.searches_file(),
        "[[search]]\nname = \"Letters\"\ntext = \"letter\"\nscope = \"home\"\n",
    );
    screen.wait("the search", |app| !app.sidebar.searches.is_empty());
    screen.click("Letters");
    assert_eq!(screen.names(), ["letter.txt"]);
}

#[test]
fn an_unreadable_list_of_searches_is_reported_and_kept() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(
            root(home).join("config/zestfiles/searches.toml"),
            "[[search]\nname = 3",
        );
    });
    assert!(screen.toasts()[0].contains("saved searches"));
    screen.key("ctrl+f");
    screen.write("alpha");
    save_as(&mut screen, "One");
    let text = std::fs::read_to_string(screen.app.env.searches_file()).unwrap();
    assert_eq!(text, "[[search]\nname = 3");
    assert!(!screen.toasts().is_empty());
}

fn visited() -> Screen {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        for folder in ["Music/Best", "Pictures/Best"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
    });
    for folder in ["Documents", "Music", "Music/Best", "Pictures/Best"] {
        screen.go(screen.path(folder));
    }
    screen
}

fn menu_labels(screen: &Screen) -> Vec<String> {
    let menu = screen.app.menu.as_ref().expect("an open menu");
    menu.entries
        .iter()
        .map(zestfiles::app::menu::MenuEntry::label)
        .map(str::to_string)
        .collect()
}

#[test]
fn the_back_button_lists_the_visited_places() {
    let mut screen = visited();
    let back = screen.bounds(ids::tool(Command::Back));
    screen.click_at(back.center(), Button::Right);
    assert_eq!(menu_labels(&screen), ["Best", "Music", "Documents", "Home"]);
    let place = screen.app.menu.as_ref().unwrap().position;
    assert!(place.y >= back.y + back.height && place.y < back.y + back.height + 12.0);
    screen.click("Documents");
    assert_eq!(
        screen.app.pane().folder(),
        Some(screen.path("Documents").as_path())
    );
    assert_eq!(screen.names().len(), 2);
    let forward = screen.bounds(ids::tool(Command::Forward));
    screen.click_at(forward.center(), Button::Right);
    assert_eq!(
        menu_labels(&screen),
        ["Music", "Best in Music", "Best in Pictures"]
    );
    screen.click("Best in Pictures");
    assert_eq!(
        screen.app.pane().folder(),
        Some(screen.path("Pictures/Best").as_path())
    );
    assert_eq!(screen.app.pane().history.past().len(), 4);
    assert!(screen.app.pane().history.future().is_empty());
}

fn redraw(screen: &mut Screen, now: Instant) {
    screen.interact(Event::Window(window::Event::RedrawRequested(now)));
}

#[test]
fn a_long_press_opens_the_list_and_a_short_one_goes_back() {
    let mut screen = visited();
    let back = screen.bounds(ids::tool(Command::Back)).center();
    let now = Instant::now();
    screen.move_to(back);
    screen.press(Button::Left);
    redraw(&mut screen, now);
    redraw(&mut screen, now + Duration::from_millis(300));
    assert!(screen.app.menu.is_none());
    redraw(&mut screen, now + Duration::from_millis(600));
    assert_eq!(menu_labels(&screen).len(), 4);
    screen.release(Button::Left);
    assert!(screen.app.menu.is_some(), "the list stays open");
    assert_eq!(screen.app.pane().history.past().len(), 4);
    screen.key("escape");

    screen.press(Button::Left);
    redraw(&mut screen, now + Duration::from_millis(1000));
    screen.release(Button::Left);
    assert!(screen.app.menu.is_none());
    assert_eq!(screen.app.pane().history.past().len(), 3);

    screen.press(Button::Left);
    redraw(&mut screen, now + Duration::from_millis(2000));
    screen.move_to(Point::new(600.0, 400.0));
    redraw(&mut screen, now + Duration::from_millis(3000));
    screen.release(Button::Left);
    assert!(screen.app.menu.is_none(), "leaving the button gives up");
    assert_eq!(screen.app.pane().history.past().len(), 3);
}

#[test]
fn a_button_without_places_opens_no_list() {
    let mut screen = Screen::new();
    for command in [Command::Back, Command::Forward] {
        let place = screen.bounds(ids::tool(command)).center();
        screen.click_at(place, Button::Right);
        assert!(screen.app.menu.is_none());
    }
}

#[test]
fn a_renamed_result_stays_in_the_list_and_selected() {
    let mut screen = searched(sample, "letter");
    screen.click_file("letter.txt");
    screen.key("f2");
    screen.key("ctrl+a");
    screen.write("letter two.txt");
    screen.key("enter");
    assert_eq!(screen.names(), ["letter two.txt"]);
    assert_eq!(screen.selected(), ["letter two.txt"]);
    assert!(screen.shows("1 found"));
    screen.key("f2");
    screen.key("ctrl+a");
    screen.write("note.txt");
    screen.key("enter");
    assert!(screen.names().is_empty(), "it does not match any more");
    assert!(screen.shows("Nothing found"));
    screen.command(Command::Undo);
    assert_eq!(screen.names(), ["letter two.txt"]);
    let searches = |effect: &&Effect| matches!(effect, Effect::Search { .. });
    let before = screen.performed.iter().filter(searches).count();
    screen.command(Command::Undo);
    assert_eq!(screen.names(), ["letter.txt"]);
    let after = screen.performed.iter().filter(searches).count();
    assert_eq!(before, after, "the disks are not searched again");
}

#[test]
fn results_renamed_together_stay_selected() {
    let mut screen = searched(sample, ".txt");
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("f2");
    for (field, text) in [(ids::dialog(), "a"), (ids::dialog_part("with"), "o")] {
        screen.click_id(field);
        screen.write(text);
    }
    screen.click("Rename");
    assert_eq!(found(&screen), ["beto.txt", "letter.txt", "olpho.txt"]);
    let mut selected = screen.selected();
    selected.sort();
    assert_eq!(selected, ["beto.txt", "olpho.txt"]);
}

#[test]
fn results_follow_a_deleted_and_a_moved_folder() {
    let mut screen = searched(
        |home| {
            sample(home);
            write(home.join("Documents/deep/letter.two"), "x");
        },
        "letter",
    );
    screen.key("f3");
    let left = screen.app.tab().panes[0].id;
    let listed = |screen: &Screen| {
        let pane = screen.app.find_pane(left).unwrap();
        let mut paths: Vec<_> = pane
            .order()
            .into_iter()
            .map(|path| {
                path.strip_prefix(screen.home())
                    .unwrap()
                    .display()
                    .to_string()
            })
            .collect();
        paths.sort();
        paths
    };
    assert_eq!(
        listed(&screen),
        ["Documents/deep/letter.two", "Documents/letter.txt"]
    );
    screen.select(&["Documents"]);
    screen.key("f2");
    screen.key("ctrl+a");
    screen.write("Papers");
    screen.key("enter");
    assert_eq!(
        listed(&screen),
        ["Papers/deep/letter.two", "Papers/letter.txt"]
    );
    screen.select(&["Papers"]);
    screen.key("delete");
    assert!(listed(&screen).is_empty());
    screen.command(Command::Undo);
    assert_eq!(
        listed(&screen),
        ["Papers/deep/letter.two", "Papers/letter.txt"]
    );
}

#[test]
fn results_follow_changes_made_by_other_programs() {
    let mut screen = searched(sample, "letter");
    assert_eq!(screen.names(), ["letter.txt"]);
    let at = |screen: &Screen, name: &str| screen.path("Documents").join(name);
    std::fs::rename(at(&screen, "letter.txt"), at(&screen, "letter.new")).unwrap();
    screen.wait("the new name", |app| {
        app.pane()
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .eq(["letter.new"])
    });
    assert!(screen.shows("1 found"));
    std::fs::rename(screen.path("Documents"), screen.path("Papers")).unwrap();
    let moved = screen.path("Papers/letter.new");
    screen.wait("the new folder", |app| {
        app.pane().order() == [moved.as_path()]
    });
    std::fs::rename(screen.path("Papers"), screen.path("Documents")).unwrap();
    let back = at(&screen, "letter.new");
    screen.wait("the old folder", |app| {
        app.pane().order() == [back.as_path()]
    });
    std::fs::remove_file(at(&screen, "letter.new")).unwrap();
    screen.wait("the file to go", |app| app.pane().entries.is_empty());
    assert!(screen.shows("Nothing found"));
}

#[test]
fn a_result_whose_text_changed_leaves_a_search_for_contents() {
    let mut screen = searched(sample, "reader");
    screen.click("Contents");
    assert_eq!(screen.names(), ["letter.txt"]);
    write(screen.path("Documents/letter.txt"), "x\nlast reader\n");
    screen.wait("the new line", |app| {
        app.pane().lines.values().any(|(number, _)| *number == 2)
    });
    write(screen.path("Documents/letter.txt"), "nobody\n");
    screen.wait("the file to go", |app| app.pane().entries.is_empty());
}

#[test]
fn results_are_checked_when_the_window_is_focused_again() {
    let mut screen = searched(machine, "report");
    choose_scope(&mut screen, 2);
    screen.click("Contents");
    assert_eq!(screen.names().len(), 3);
    let lines = screen.app.pane().lines.clone();
    assert_eq!(lines.len(), 3);
    screen.send(Message::Focused(false));
    screen.send(Message::Focused(true));
    assert_eq!(screen.names().len(), 3);
    assert_eq!(screen.app.pane().lines, lines);
    screen.stop_watching();
    let deep = root(&screen.home()).join("disk/deep");
    std::fs::rename(&deep, deep.with_file_name("other")).unwrap();
    screen.send(Message::Focused(true));
    assert_eq!(found(&screen), ["annual report.txt", "report.md"]);
}

#[test]
fn an_open_search_without_text_follows_the_folder() {
    let mut screen = Screen::new();
    screen.key("ctrl+f");
    write(screen.path("delta.txt"), "");
    screen.wait("the new file", |app| app.pane().len() == 7);
}

#[test]
fn the_whole_search_bar_fits_everywhere() {
    for size in [11.0, 14.0, 24.0] {
        for (width, height) in [(1500.0, 900.0), (1000.0, 700.0), (460.0, 420.0)] {
            let look = format!("{size} {width}");
            let mut config = details();
            config.appearance.font_size = size;
            let mut screen = Screen::with(config, indexed);
            screen.resize(width, height);
            screen.key("ctrl+f");
            screen.write("r");
            let id = screen.app.pane().id;
            screen.send(zestfiles::app::pane_message(
                id,
                zestfiles::app::finder::searched(zestfiles::app::finder::FinderMessage::Scope(
                    Scope::Everywhere,
                )),
            ));
            screen.click("Contents");
            let field = screen.bounds(ids::search(id));
            let name = screen.bounds(ids::file_name(id));
            let close = screen.bounds(ids::close_search(id));
            assert!(field.width > size * 4.0, "{look} {field:?}");
            assert!(name.width > size * 4.0, "{look} {name:?}");
            assert!(field.x + field.width <= close.x, "{look}");
            if screen.is_shown(&ids::save_search(id)) {
                let save = screen.bounds(ids::save_search(id));
                assert!(field.x + field.width <= save.x, "{look}");
                assert!(save.x + save.width <= close.x, "{look}");
            } else {
                assert!(width < 500.0, "{look}");
            }
            assert!(close.x + close.width <= width, "{look}");
            for (text, bounds) in screen.texts() {
                assert!(bounds.x + bounds.width <= width + 0.51, "{look} {text}");
            }
            let pane = screen.zone(&DropZone::Pane(id));
            assert!(pane.y < height, "{look}");
        }
    }
}

#[test]
fn the_dialogs_of_searches_fit_into_small_windows() {
    for (size, width, height) in [
        (11.0, 420.0, 300.0),
        (24.0, 420.0, 300.0),
        (24.0, 900.0, 600.0),
    ] {
        let mut config = plain();
        config.appearance.font_size = size;
        let mut screen = Screen::with(config, sample);
        screen.resize(width, height);
        screen.key("ctrl+f");
        screen.write("a");
        screen.command(Command::SaveSearch);
        let fits = |screen: &mut Screen, button: &str| {
            for (text, bounds) in screen.texts() {
                assert!(bounds.x + bounds.width <= width, "{size} {width} {text}");
            }
            let button = screen.text_at(button);
            assert!(button.y + button.height <= height, "{size} {width}");
        };
        fits(&mut screen, "Save");
        screen.click("Save");
        assert_eq!(saved_names(&screen), ["a"]);
        screen.send(Message::Sidebar(SidebarMessage::RenameSearch("a".into())));
        fits(&mut screen, "Rename");
        screen.write("b");
        screen.click("Rename");
        assert_eq!(saved_names(&screen), ["b"]);
    }
}
