use crate::support::{Screen, sample, write};
use iced::{Event, window};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};
use zestfiles::app::message::{Loaded, Message};
use zestfiles_core::config::{self, Config};

const SETTINGS: &[(&str, &str, &str)] = &[
    ("icons", "appearance", "theme = \"light\""),
    ("icons", "appearance", "font = \"DejaVu Sans\""),
    ("icons", "appearance", "font-size = 19"),
    ("icons", "appearance", "radius = 0"),
    ("icons", "appearance", "opacity = 0.5"),
    ("icons", "view", "show-hidden = true"),
    ("icons", "view", "group = \"type\""),
    ("icons", "view", "icon-size = 120"),
    ("icons", "view", "thumbnails = false"),
    ("icons", "view", "folder-previews = false"),
    ("icons", "view", "thumbnail-limit-mb = 0"),
    ("icons", "view", "show-extensions = false"),
    ("icons", "view", "sort = { folders-first = false }"),
    ("icons", "view", "sort = { natural = false }"),
    ("icons", "view", "sort = { case-sensitive = true }"),
    ("icons", "interface", "sidebar = false"),
    ("icons", "interface", "sidebar-width = 300"),
    ("icons", "interface", "sidebar-icon-size = 40"),
    ("icons", "interface", "sections = [\"tags\", \"places\"]"),
    ("icons", "interface", "hidden-places = [\"trash\"]"),
    (
        "icons",
        "interface",
        "toolbar = [\"home\", \"location\", \"terminal\"]",
    ),
    ("icons", "interface", "toolbar-labels = true"),
    ("icons", "interface", "tree = true"),
    ("icons", "interface", "preview = true"),
    ("icons", "interface", "preview-width = 400"),
    ("icons", "interface", "status-bar = false"),
    ("icons", "interface", "always-show-tabs = true"),
    ("details", "appearance", "compact-rows = true"),
    ("details", "view", "details-icon-size = 40"),
    (
        "details",
        "view",
        "columns = [\"name\", \"extension\", \"dimensions\"]",
    ),
    (
        "details",
        "view",
        "columns = [\"name\", { column = \"size\", width = 200 }]",
    ),
    ("details", "view", "folder-sizes = \"size\""),
    ("details", "view", "folder-sizes = \"off\""),
    ("details", "view", "date-style = \"iso\""),
    ("details", "view", "date-style = { custom = \"%Y\" }"),
    ("details", "view", "units = \"bytes\""),
    (
        "details",
        "view",
        "sort = { key = \"size\", descending = true }",
    ),
    ("details", "view", "mode = \"compact\""),
    ("compact", "view", "compact-icon-size = 40"),
    ("compact", "view", "mode = \"icons\""),
];

fn files(home: &Path) {
    sample(home);
    for (name, side) in [
        ("Pictures/one.png", 40),
        ("red.png", 60),
        ("file 2.txt", 0),
        ("file 10.txt", 0),
        ("Beta.txt", 0),
    ] {
        if side == 0 {
            write(home.join(name), name.repeat(3));
        } else {
            image::RgbImage::from_pixel(side, side, image::Rgb([200, 30, 30]))
                .save(home.join(name))
                .unwrap();
        }
    }
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    let mut folders = vec![home.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            }
        }
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            std::fs::File::open(entry.path())
                .unwrap()
                .set_modified(time)
                .unwrap();
        }
    }
}

fn parsed(mode: &str, setting: Option<(&str, &str)>) -> Config {
    let mut lines = vec![
        ("appearance", "theme = \"dark\"".to_string()),
        ("view", "git-status = false".to_string()),
        ("view", format!("mode = \"{mode}\"")),
    ];
    if let Some((table, line)) = setting {
        let key = line.split(" = ").next().unwrap();
        lines.retain(|(_, known)| known.split(" = ").next() != Some(key));
        lines.push((table, line.to_string()));
    }
    let text: String = ["appearance", "view", "interface"]
        .iter()
        .map(|table| {
            let inside = lines.iter().filter(|(known, _)| known == table);
            let inside: Vec<&str> = inside.map(|(_, line)| line.as_str()).collect();
            format!("[{table}]\n{}\n", inside.join("\n"))
        })
        .collect();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("config.toml");
    std::fs::write(&file, text).unwrap();
    let (config, warnings) = config::load(&file).unwrap();
    assert!(warnings.is_empty(), "{setting:?}: {warnings:?}");
    config
}

fn look(screen: &mut Screen) -> image::RgbaImage {
    for _ in 0..3 {
        screen.later(Duration::from_millis(500));
        screen.interact(Event::Window(
            window::Event::RedrawRequested(Instant::now()),
        ));
    }
    let free = screen.texts().into_iter().find_map(|(text, bounds)| {
        let known = text.ends_with(" free");
        known.then_some(bounds.y as u32)
    });
    let mut picture = screen.pixels();
    for y in free.unwrap_or(picture.height())..picture.height() {
        for x in 0..picture.width() {
            picture.put_pixel(x, y, image::Rgba([0; 4]));
        }
    }
    picture
}

fn difference(one: &image::RgbaImage, other: &image::RgbaImage) -> Vec<(u32, u32)> {
    let different = one
        .enumerate_pixels()
        .filter(|(x, y, pixel)| other.get_pixel_checked(*x, *y) != Some(pixel))
        .map(|(x, y, _)| (x, y));
    let (columns, rows): (Vec<u32>, Vec<u32>) = different.unzip();
    let start = columns.iter().min().zip(rows.iter().min());
    let end = columns.iter().max().zip(rows.iter().max());
    start
        .into_iter()
        .chain(end)
        .map(|(x, y)| (*x, *y))
        .collect()
}

#[test]
fn every_setting_changes_an_open_window_like_a_new_one() {
    for mode in ["icons", "details", "compact"] {
        let mut open = Screen::with(parsed(mode, None), files);
        open.select(&["red.png"]);
        for (_, table, line) in SETTINGS.iter().filter(|(known, ..)| *known == mode) {
            let before = look(&mut open);
            let config = parsed(mode, Some((table, line)));
            let loaded = Loaded::Config(Ok((Box::new(config.clone()), Vec::new())));
            open.send(Message::Loaded(loaded));
            let changed = look(&mut open);
            assert!(changed != before, "{line} changes nothing");
            let mut fresh = Screen::with(config, files);
            fresh.select(&["red.png"]);
            let expected = look(&mut fresh);
            assert!(
                changed == expected,
                "{line} looks different at {:?}\nopen: {:?}\nnew: {:?}",
                difference(&changed, &expected),
                open.texts(),
                fresh.texts()
            );
        }
    }
}
