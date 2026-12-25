use crate::app::{App, Thumb};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, Element, fade, mix, solid};
use iced::ContentFit;
use iced::widget::{image, svg};
use zestfiles_core::search::TypeFilter;
use zestfiles_core::{Entry, Kind, mime};

fn names(app: &App, entry: &Entry) -> Vec<String> {
    match entry.kind {
        Kind::Directory => app.folder_names(&entry.path),
        Kind::BrokenLink => mime::icon_names(&mime::for_name(&entry.name, Kind::File)),
        _ => mime::icon_names(&entry.mime),
    }
}

fn stand_in(entry: &Entry) -> &'static str {
    match entry.kind {
        Kind::Directory => return "folder",
        Kind::BrokenLink => return "file",
        Kind::Fifo | Kind::Socket => return "network-connect",
        Kind::CharDevice | Kind::BlockDevice => return "drive",
        Kind::File => {}
    }
    [
        (TypeFilter::Images, "image"),
        (TypeFilter::Audio, "music"),
        (TypeFilter::Video, "video"),
        (TypeFilter::Archives, "package-x-generic"),
        (TypeFilter::Code, "code"),
        (TypeFilter::Documents, "text-x-generic"),
    ]
    .into_iter()
    .find(|(filter, _)| filter.accepts(entry))
    .map_or("file", |(_, symbol)| symbol)
}

pub fn icon<'a>(app: &App, entry: &Entry, size: f32, strength: f32) -> Element<'a> {
    let style = app.style;
    if app.config.view.thumbnails
        && let Some(Thumb::Ready(_, handle)) = app.thumbs.get(&entry.path)
    {
        return image(handle.clone())
            .width(size)
            .height(size)
            .content_fit(ContentFit::ScaleDown)
            .border_radius((style.radius / 2.0).min(6.0))
            .opacity(strength)
            .into();
    }
    let own = names(app, entry);
    let names: Vec<&str> = app
        .launcher_icon(entry)
        .into_iter()
        .chain(own.iter().map(String::as_str))
        .collect();
    let pixels = (size * app.config.appearance.scale).ceil() as u32;
    match app.icons.find(&names, pixels) {
        Some(Icon::Svg(handle)) => svg(handle)
            .width(size)
            .height(size)
            .opacity(strength)
            .into(),
        Some(Icon::Image(handle)) => image(handle)
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .opacity(strength)
            .into(),
        None => {
            let colour = if entry.is_dir() {
                style.accent
            } else {
                mix(style.text, solid(style.background), 0.3)
            };
            kit::symbol(stand_in(entry), size, fade(colour, strength))
        }
    }
}
