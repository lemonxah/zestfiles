use super::effect::{Effect, Env};
use super::message::{Message, PaneId};
use super::{App, ToastKind, archives, ids, keys};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::image::Handle;
use iced::{Point, Rectangle, Size, Vector};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zestfiles_core::keymap::Command;
use zestfiles_core::preview::{self, Content, Preview};
use zestfiles_core::thumbs::Thumbnailer;
use zestfiles_core::thumbs::large::{Large, largest};
use zestfiles_core::{Control, Entry, Kind};

pub const STEP: f32 = 1.25;
const MOST: f32 = 32.0;
const GROWN: f32 = 1.1;
const PATIENCE: Duration = Duration::from_millis(300);
const END: f32 = 1e9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub level: Option<f32>,
    pub centre: Point,
}

impl Default for View {
    fn default() -> Self {
        Self {
            level: None,
            centre: Point::new(0.5, 0.5),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheet {
    pub size: Size,
    pub grows: bool,
}

impl Sheet {
    pub fn fit(self, area: Size) -> f32 {
        let fit = (area.width / self.size.width.max(1.0))
            .min(area.height / self.size.height.max(1.0))
            .max(f32::MIN_POSITIVE);
        if self.grows { fit } else { fit.min(1.0) }
    }

    pub fn level(self, view: View, area: Size) -> f32 {
        view.level.unwrap_or_else(|| self.fit(area))
    }

    pub fn place(self, view: View, area: Size) -> Rectangle {
        let level = self.level(view, area);
        let size = Size::new(self.size.width * level, self.size.height * level);
        let start = |size: f32, area: f32, centre: f32| {
            if size <= area {
                (area - size) / 2.0
            } else {
                (area / 2.0 - centre * size).clamp(area - size, 0.0)
            }
        };
        Rectangle::new(
            Point::new(
                start(size.width, area.width, view.centre.x),
                start(size.height, area.height, view.centre.y),
            ),
            size,
        )
    }

    fn view_of(level: f32, place: Rectangle, area: Size) -> View {
        let centre = |start: f32, size: f32, area: f32| {
            if size <= area {
                0.5
            } else {
                (area / 2.0 - start.clamp(area - size, 0.0)) / size
            }
        };
        View {
            level: Some(level),
            centre: Point::new(
                centre(place.x, place.width, area.width),
                centre(place.y, place.height, area.height),
            ),
        }
    }

    pub fn zoom(self, view: View, area: Size, by: f32, at: Point) -> View {
        let before = self.place(view, area);
        let old = self.level(view, area);
        let fit = self.fit(area);
        let level = (old * by).min(MOST.max(fit));
        if level <= fit * 1.001 {
            return View::default();
        }
        let ratio = level / old;
        let place = Rectangle::new(
            Point::new(
                at.x - (at.x - before.x) * ratio,
                at.y - (at.y - before.y) * ratio,
            ),
            Size::new(before.width * ratio, before.height * ratio),
        );
        Self::view_of(level, place, area)
    }

    pub fn shift(self, view: View, area: Size, by: Vector) -> View {
        match view.level {
            Some(level) => Self::view_of(level, self.place(view, area) + by, area),
            None => view,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Shown {
    pub handle: Handle,
    pub width: u32,
    pub height: u32,
    pub opaque: bool,
    original: Option<(u32, u32)>,
}

impl From<Large> for Shown {
    fn from(large: Large) -> Self {
        Self {
            handle: Handle::from_rgba(large.width, large.height, large.pixels),
            width: large.width,
            height: large.height,
            opaque: large.opaque,
            original: large.original,
        }
    }
}

#[derive(Clone, Debug)]
pub enum QuickLookMessage {
    Close,
    Open,
    Step(isize),
    Zoom(f32, Point),
    Shift(Vector),
    ToggleSize(Point),
    Read(u64, Result<Preview, String>),
    Drawn {
        ticket: u64,
        whole: bool,
        picture: Result<Shown, String>,
    },
}

#[derive(Clone, Debug)]
pub enum Part {
    Preview,
    Picture { bounds: (u32, u32), whole: bool },
}

#[derive(Clone, Debug)]
pub struct Task {
    ticket: u64,
    entry: Entry,
    part: Part,
    control: Control,
}

pub fn work(task: Task, env: &Env, emit: &dyn Fn(Message)) {
    let Task {
        ticket,
        entry,
        part,
        control,
    } = task;
    let problem = |error: zestfiles_core::Error| {
        let text = error.to_string();
        let place = format!("{}: ", entry.path.display());
        text.strip_prefix(&place).unwrap_or(&text).to_string()
    };
    env.outside.visit(&entry.path);
    let item = archives::item_of(&entry, &control, env);
    let own: &Thumbnailer = &env.thumbnailer;
    let (real, thumbnailer) = match &item {
        Some(Ok(item)) => (Ok(&item.entry), &item.thumbnailer),
        Some(Err(preview)) => (Err(preview), own),
        None => (Ok(&entry), own),
    };
    let message = match (part, real) {
        (Part::Preview, Ok(real)) => {
            QuickLookMessage::Read(ticket, preview::load(real, &control).map_err(problem))
        }
        (Part::Preview, Err(preview)) => QuickLookMessage::Read(
            ticket,
            match (&preview.content, preview.details.first()) {
                (Content::None, Some((_, reason))) => Err(reason.clone()),
                _ => Ok(preview.clone()),
            },
        ),
        (Part::Picture { bounds, whole }, real) => QuickLookMessage::Drawn {
            ticket,
            whole,
            picture: match real {
                Ok(real) => thumbnailer
                    .large(real, bounds, &control)
                    .map(Shown::from)
                    .map_err(problem),
                Err(_) => Err("No preview".into()),
            },
        },
    };
    if !control.is_cancelled() {
        emit(Message::QuickLook(message));
    }
}

#[derive(Debug)]
pub struct QuickLook {
    pub pane: PaneId,
    pub entry: Entry,
    among: Vec<PathBuf>,
    pub pictured: bool,
    pub preview: Option<Result<Preview, String>>,
    pub fitted: Option<Shown>,
    pub whole: Option<Shown>,
    pub problem: Option<String>,
    pub sheet: Option<Sheet>,
    pub view: View,
    since: Instant,
    ticket: u64,
    asked: Size,
    asked_whole: bool,
    control: Control,
}

impl Drop for QuickLook {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

impl QuickLook {
    pub fn is_waiting(&self) -> bool {
        self.preview.is_none() || (self.pictured && self.fitted.is_none())
    }

    pub fn is_late(&self, now: Instant) -> bool {
        self.is_waiting() && now.duration_since(self.since) > PATIENCE
    }

    pub fn picture(&self, area: Size) -> Option<&Shown> {
        let fitted = self.fitted.as_ref()?;
        let sheet = self.sheet?;
        let place = sheet.place(self.view, area);
        let enough = place.width <= fitted.width as f32 * GROWN;
        self.whole.as_ref().filter(|_| !enough).or(Some(fitted))
    }
}

fn bar(app: &App, lines: f32) -> f32 {
    (app.style.size * lines).round()
}

pub fn header(app: &App) -> f32 {
    bar(app, 3.4)
}

pub fn footer(app: &App) -> f32 {
    match &app.quick_look {
        Some(look) if look.pictured && !app.quick_look_facts().is_empty() => bar(app, 2.4),
        _ => 0.0,
    }
}

pub fn area(app: &App) -> Size {
    Size::new(
        app.window.width.max(1.0),
        (app.window.height - header(app) - footer(app)).max(1.0),
    )
}

impl App {
    pub(super) fn toggle_quick_look(&mut self) {
        if self.quick_look.take().is_some() {
            return;
        }
        let pane = self.pane();
        let selected = pane.selected();
        let cursor = pane.selection.cursor();
        let Some(entry) = selected
            .iter()
            .find(|entry| Some(entry.path.as_path()) == cursor)
            .or(selected.first())
            .map(|entry| (*entry).clone())
        else {
            self.toast(ToastKind::Info, "Select a file first");
            return;
        };
        let among = if selected.len() > 1 {
            pane.every_selected()
        } else {
            Vec::new()
        };
        let pane = pane.id;
        self.look_at(pane, entry, among);
        self.effects.push(Effect::Focus(ids::nothing()));
    }

    fn look_at(&mut self, pane: PaneId, entry: Entry, among: Vec<PathBuf>) {
        let control = Control::default();
        let ticket = self
            .quick_look
            .as_ref()
            .map_or(0, |look| look.ticket.wrapping_add(1));
        let same = self
            .quick_look
            .take()
            .filter(|look| look.entry.path == entry.path);
        self.quick_look = Some(QuickLook {
            pane,
            among,
            pictured: entry.kind == Kind::File && self.env.thumbnailer.supports(&entry.mime),
            preview: None,
            fitted: same.as_ref().and_then(|look| look.fitted.clone()),
            whole: None,
            problem: None,
            sheet: same.as_ref().and_then(|look| look.sheet),
            view: same.map(|look| look.view).unwrap_or_default(),
            since: self.now,
            ticket,
            asked: Size::ZERO,
            asked_whole: false,
            control: control.clone(),
            entry: entry.clone(),
        });
        self.effects.push(Effect::QuickLook(Box::new(Task {
            ticket,
            entry,
            part: Part::Preview,
            control,
        })));
    }

    fn looked_through(&self, look: &QuickLook) -> Vec<PathBuf> {
        let pane = self.pane();
        if look.among.is_empty() {
            pane.order().into_iter().map(Path::to_path_buf).collect()
        } else {
            look.among
                .iter()
                .filter(|path| pane.find(path).is_some())
                .cloned()
                .collect()
        }
    }

    pub fn quick_look_place(&self) -> Option<(usize, usize)> {
        let look = self.quick_look.as_ref()?;
        let order = self.looked_through(look);
        let at = order.iter().position(|path| *path == look.entry.path)?;
        Some((at, order.len()))
    }

    fn step_quick_look(&mut self, by: isize) {
        let Some(look) = &self.quick_look else {
            return;
        };
        let (pane, among) = (look.pane, look.among.clone());
        let order = self.looked_through(look);
        let next = order
            .iter()
            .position(|path| *path == look.entry.path)
            .and_then(|at| at.checked_add_signed(by))
            .and_then(|at| order.get(at));
        let Some(entry) = next.and_then(|path| self.pane().find(path)).cloned() else {
            return;
        };
        if among.is_empty() {
            self.pane_mut().selection.set_only(&entry.path);
            self.scroll_to_cursor(pane);
        }
        self.look_at(pane, entry, among);
    }

    fn open_looked_at(&mut self) {
        if let Some(look) = self.quick_look.take() {
            self.pane_mut().selection.set_only(&look.entry.path);
            self.command(Command::Open);
        }
    }

    pub(super) fn quick_look_message(&mut self, message: QuickLookMessage) {
        let area = area(self);
        let Some(look) = &mut self.quick_look else {
            return;
        };
        match message {
            QuickLookMessage::Close => self.quick_look = None,
            QuickLookMessage::Open => self.open_looked_at(),
            QuickLookMessage::Step(by) => self.step_quick_look(by),
            QuickLookMessage::Zoom(by, at) => {
                if let Some(sheet) = look.sheet {
                    look.view = sheet.zoom(look.view, area, by, at);
                }
            }
            QuickLookMessage::Shift(by) => {
                if let Some(sheet) = look.sheet {
                    look.view = sheet.shift(look.view, area, by);
                }
            }
            QuickLookMessage::ToggleSize(at) => {
                if let Some(sheet) = look.sheet {
                    look.view = if look.view.level.is_some() {
                        View::default()
                    } else {
                        sheet.zoom(look.view, area, 1.0 / sheet.fit(area), at)
                    };
                }
            }
            QuickLookMessage::Read(ticket, preview) => {
                if look.ticket == ticket {
                    look.preview = Some(preview);
                }
            }
            QuickLookMessage::Drawn {
                ticket,
                whole,
                picture,
            } => {
                if look.ticket != ticket {
                    return;
                }
                match picture {
                    Ok(picture) if whole => look.whole = Some(picture),
                    Ok(picture) => {
                        let scale = self.config.appearance.scale;
                        look.sheet = Some(match picture.original {
                            Some((width, height)) => Sheet {
                                size: Size::new(width as f32, height as f32),
                                grows: false,
                            },
                            None => Sheet {
                                size: Size::new(
                                    picture.width as f32 / scale,
                                    picture.height as f32 / scale,
                                ),
                                grows: true,
                            },
                        });
                        look.fitted = Some(picture);
                    }
                    Err(_) if whole => {}
                    Err(problem) => {
                        look.pictured = false;
                        look.fitted = None;
                        look.sheet = None;
                        look.problem = Some(problem);
                    }
                }
            }
        }
    }

    pub(super) fn settle_quick_look(&mut self) {
        let Some(look) = &self.quick_look else {
            return;
        };
        let pane = self.pane();
        let entry = pane
            .find(&look.entry.path)
            .filter(|_| pane.id == look.pane && self.drag.is_none());
        let Some(entry) = entry else {
            self.quick_look = None;
            return;
        };
        if (entry.modified, entry.size) != (look.entry.modified, look.entry.size) {
            let (pane, entry, among) = (look.pane, entry.clone(), look.among.clone());
            self.look_at(pane, entry, among);
        }
        self.draw_quick_look();
    }

    fn draw_quick_look(&mut self) {
        let area = area(self);
        let scale = self.config.appearance.scale;
        let Some(look) = self.quick_look.as_mut().filter(|look| look.pictured) else {
            return;
        };
        let wanted = Size::new(area.width * scale, area.height * scale);
        let grown =
            wanted.width > look.asked.width * GROWN || wanted.height > look.asked.height * GROWN;
        let mut ask = |bounds: (u32, u32), whole: bool| {
            self.effects.push(Effect::QuickLook(Box::new(Task {
                ticket: look.ticket,
                entry: look.entry.clone(),
                part: Part::Picture { bounds, whole },
                control: look.control.clone(),
            })));
        };
        if look.view.level.is_none() && grown {
            look.asked = wanted;
            ask(
                (wanted.width.ceil() as u32, wanted.height.ceil() as u32),
                false,
            );
        }
        if look.view.level.is_some()
            && !look.asked_whole
            && let Some(fitted) = &look.fitted
            && fitted.original != Some((fitted.width, fitted.height))
        {
            look.asked_whole = true;
            let most = largest(&look.entry.mime);
            ask((most, most), true);
        }
    }

    pub(super) fn quick_look_key(
        &mut self,
        key: &Key,
        modified: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) {
        let size = area(self);
        let middle = Point::new(size.width / 2.0, size.height / 2.0);
        let zoom = |by| QuickLookMessage::Zoom(by, middle);
        let shown = keys::shortcuts(key, modified, modifiers)
            .iter()
            .find_map(|shortcut| self.keymap.command(shortcut));
        let plain = !modifiers.control() && !modifiers.alt() && !modifiers.logo();
        let message = match (key, shown, text.filter(|_| plain)) {
            (_, Some(Command::QuickLook), _)
            | (Key::Named(Named::Escape | Named::Space), _, _)
            | (_, _, Some(" ")) => QuickLookMessage::Close,
            (Key::Named(Named::Enter), _, _) => QuickLookMessage::Open,
            (Key::Named(Named::ArrowLeft | Named::ArrowUp), _, _) if plain => {
                QuickLookMessage::Step(-1)
            }
            (Key::Named(Named::ArrowRight | Named::ArrowDown), _, _) if plain => {
                QuickLookMessage::Step(1)
            }
            (Key::Named(Named::PageUp), _, _) if plain => return self.scroll_look(-0.9),
            (Key::Named(Named::PageDown), _, _) if plain => return self.scroll_look(0.9),
            (Key::Named(Named::Home), _, _) if plain => return self.scroll_look(-END),
            (Key::Named(Named::End), _, _) if plain => return self.scroll_look(END),
            (_, Some(Command::ZoomIn), _) | (_, _, Some("+" | "=")) => zoom(STEP),
            (_, Some(Command::ZoomOut), _) | (_, _, Some("-")) => zoom(1.0 / STEP),
            (_, Some(Command::ZoomReset), _) | (_, _, Some("0")) => zoom(0.0),
            (_, _, Some("1")) => {
                self.quick_look_message(zoom(0.0));
                QuickLookMessage::ToggleSize(middle)
            }
            (_, Some(Command::CloseWindow), _) => return self.command(Command::CloseWindow),
            _ => return,
        };
        if self.key_held && matches!(message, QuickLookMessage::Close | QuickLookMessage::Open) {
            return;
        }
        self.quick_look_message(message);
    }

    fn scroll_look(&mut self, pages: f32) {
        self.effects.push(Effect::ScrollBy(
            ids::quick_look_content(),
            pages * area(self).height,
        ));
    }

    pub fn quick_look_details(&self) -> Vec<(String, String)> {
        match self
            .quick_look
            .as_ref()
            .and_then(|look| look.preview.as_ref())
        {
            Some(Ok(preview)) => preview.details.clone(),
            _ => Vec::new(),
        }
    }

    pub fn quick_look_facts(&self) -> Vec<String> {
        let in_header = self.quick_look_pixels().is_some();
        self.quick_look_details()
            .into_iter()
            .filter(|(label, _)| !in_header || label != "Dimensions")
            .map(|(label, value)| format!("{label}: {value}"))
            .collect()
    }

    pub fn quick_look_pixels(&self) -> Option<(u32, u32)> {
        let look = self.quick_look.as_ref()?;
        let read = match &look.preview {
            Some(Ok(preview)) => match preview.content {
                Content::Image { width, height } => Some((width, height)),
                _ => None,
            },
            _ => None,
        };
        look.fitted
            .as_ref()
            .and_then(|picture| picture.original)
            .or(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Size = Size::new(800.0, 600.0);
    const PHOTO: Sheet = Sheet {
        size: Size::new(4000.0, 3000.0),
        grows: false,
    };

    fn close(one: f32, other: f32) {
        assert!((one - other).abs() < 0.01, "{one} is not {other}");
    }

    #[test]
    fn pictures_fit_and_only_pages_grow() {
        assert_eq!(
            PHOTO.place(View::default(), AREA),
            Rectangle::new(Point::ORIGIN, AREA)
        );
        let icon = Sheet {
            size: Size::new(16.0, 32.0),
            grows: false,
        };
        assert_eq!(
            icon.place(View::default(), AREA),
            Rectangle::new(Point::new(392.0, 284.0), Size::new(16.0, 32.0))
        );
        let page = Sheet {
            size: Size::new(100.0, 200.0),
            grows: true,
        };
        assert_eq!(
            page.place(View::default(), AREA),
            Rectangle::new(Point::new(250.0, 0.0), Size::new(300.0, 600.0))
        );
    }

    #[test]
    fn zooming_keeps_the_place_under_the_pointer() {
        let at = Point::new(600.0, 150.0);
        let part = |view: View| {
            let place = PHOTO.place(view, AREA);
            (
                (at.x - place.x) / place.width,
                (at.y - place.y) / place.height,
            )
        };
        let mut view = View::default();
        for _ in 0..8 {
            view = PHOTO.zoom(view, AREA, STEP, at);
            close(part(view).0, 0.75);
            close(part(view).1, 0.25);
        }
        close(PHOTO.level(view, AREA), 0.2 * STEP.powi(8));
        for _ in 0..7 {
            view = PHOTO.zoom(view, AREA, 1.0 / STEP, at);
        }
        assert!(view.level.is_some());
        assert_eq!(PHOTO.zoom(view, AREA, 1.0 / STEP, at), View::default());
    }

    #[test]
    fn zooming_has_limits() {
        let mut view = View::default();
        for _ in 0..100 {
            view = PHOTO.zoom(view, AREA, STEP, Point::ORIGIN);
        }
        assert_eq!(view.level, Some(MOST));
        assert!(PHOTO.place(view, AREA).position().distance(Point::ORIGIN) < 0.1);
        assert_eq!(PHOTO.zoom(view, AREA, 0.0, Point::ORIGIN), View::default());
        let empty = Sheet {
            size: Size::ZERO,
            grows: true,
        };
        let place = empty.place(View::default(), AREA);
        assert!(place.x.is_finite() && place.width.is_finite());
    }

    #[test]
    fn a_picture_cannot_be_pushed_out_of_the_window() {
        let view = PHOTO.zoom(View::default(), AREA, 2.0, Point::ORIGIN);
        let moved = PHOTO.shift(view, AREA, Vector::new(-100.0, -50.0));
        assert_eq!(
            PHOTO.place(moved, AREA).position(),
            Point::new(-100.0, -50.0)
        );
        let far = PHOTO.shift(moved, AREA, Vector::new(-9999.0, 9999.0));
        assert_eq!(PHOTO.place(far, AREA).position(), Point::new(-800.0, 0.0));
        let back = PHOTO.shift(far, AREA, Vector::new(10.0, 0.0));
        assert_eq!(PHOTO.place(back, AREA).position(), Point::new(-790.0, 0.0));
        let fitted = View::default();
        assert_eq!(PHOTO.shift(fitted, AREA, Vector::new(5.0, 5.0)), fitted);
    }
}
