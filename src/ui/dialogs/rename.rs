use super::frame::{frame, labelled, list_height, problem, unit};
use super::pieces::list;
use super::shorten::{plain, shortened};
use crate::app::App;
use crate::app::dialog::{BulkRename, DialogMessage, RenameForm, RenameMode};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, GAP, nothing};
use crate::ui::style::Style;
use iced::widget::{Column, Row, column, container, row};
use iced::{Alignment, Length, Padding};
use std::fmt;
use zestfiles_core::format::count;
use zestfiles_core::rename::media::{LARGEST_PHOTO, Trouble};
use zestfiles_core::rename::{Case, DateSource, Note, Part, Place, Preview, Problem};

const SHOWN: usize = 200;
const PROBLEMS_SHOWN: usize = 50;
const ROWS: usize = 9;

#[derive(Clone, Copy, PartialEq)]
struct Titled<T>(T, &'static str);

impl<T> fmt::Display for Titled<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.1)
    }
}

const PARTS: [Titled<Part>; 3] = [
    Titled(Part::Name, "Name"),
    Titled(Part::Extension, "Extension"),
    Titled(Part::Both, "Name and extension"),
];

const CASES: [Titled<Case>; 4] = [
    Titled(Case::Lower, "lower case"),
    Titled(Case::Upper, "UPPER CASE"),
    Titled(Case::Title, "Title Case"),
    Titled(Case::Sentence, "Sentence case"),
];

const DATES: [Titled<DateSource>; 4] = [
    Titled(DateSource::Modified, "Last change"),
    Titled(DateSource::Created, "Creation"),
    Titled(DateSource::Now, "Today"),
    Titled(DateSource::Taken, "Date taken"),
];

const PLACES: [Titled<Place>; 3] = [
    Titled(Place::Start, "Start"),
    Titled(Place::End, "End"),
    Titled(Place::At(0), "Position"),
];

fn publish(form: RenameForm) -> Message {
    Message::Dialog(DialogMessage::Rename(Box::new(form)))
}

fn digits(text: &str, signed: bool) -> String {
    text.chars()
        .enumerate()
        .filter(|(index, letter)| {
            letter.is_ascii_digit() || (signed && *index == 0 && *letter == '-')
        })
        .map(|(_, letter)| letter)
        .take(9)
        .collect()
}

struct Fields<'a> {
    style: Style,
    form: &'a RenameForm,
}

impl<'a> Fields<'a> {
    fn text(
        &self,
        id: iced::widget::Id,
        label: &'static str,
        hint: &str,
        value: &'a str,
        width: Length,
        change: impl Fn(&mut RenameForm, String) + 'a,
    ) -> Element<'a> {
        let form = self.form.clone();
        let input = kit::input(self.style, id, hint, value, move |text| {
            let mut form = form.clone();
            change(&mut form, text);
            publish(form)
        });
        container(labelled(self.style, label, input))
            .width(width)
            .into()
    }

    fn number(
        &self,
        label: &'static str,
        value: &'a str,
        signed: bool,
        change: impl Fn(&mut RenameForm, String) + 'a,
    ) -> Element<'a> {
        self.text(
            ids::dialog_part(label),
            label,
            "",
            value,
            Length::Fixed(self.style.size * 5.0),
            move |form, text| change(form, digits(&text, signed)),
        )
    }

    fn separator(&self) -> Element<'a> {
        self.text(
            ids::dialog_part("Separator"),
            "Separator",
            "None",
            &self.form.separator,
            Length::Fixed(self.style.size * 5.0),
            |form, text| form.separator = text,
        )
    }

    fn pick<T: Copy + PartialEq + 'static>(
        &self,
        label: &'static str,
        options: &[Titled<T>],
        chosen: impl Fn(&T) -> bool,
        change: impl Fn(&mut RenameForm, T) + 'a,
    ) -> Element<'a> {
        let form = self.form.clone();
        let current = options.iter().find(|option| chosen(&option.0)).copied();
        let choice = kit::choice(self.style, options.to_vec(), current, move |option| {
            let mut form = form.clone();
            change(&mut form, option.0);
            publish(form)
        });
        labelled(self.style, label, choice)
    }

    fn place(&self) -> Element<'a> {
        let current = self.form.place;
        self.pick(
            "Insert at",
            &PLACES,
            move |place| std::mem::discriminant(place) == std::mem::discriminant(&current),
            |form, place| form.place = place,
        )
    }

    fn position(&self) -> Option<Element<'a>> {
        matches!(self.form.place, Place::At(_)).then(|| {
            self.number("Position", &self.form.at, false, |form, text| {
                form.at = text;
            })
        })
    }

    fn check(
        &self,
        label: &'static str,
        on: bool,
        change: impl Fn(&mut RenameForm, bool) + 'a,
    ) -> Element<'a> {
        let form = self.form.clone();
        kit::check(self.style, label, on, move |on| {
            let mut form = form.clone();
            change(&mut form, on);
            publish(form)
        })
    }

    fn view(&self) -> Element<'a> {
        let form = self.form;
        let first = ids::dialog();
        match form.mode {
            RenameMode::Replace => column![
                row![
                    self.text(
                        first,
                        "Find",
                        "Text",
                        &form.find,
                        Length::Fill,
                        |form, text| form.find = text
                    ),
                    self.text(
                        ids::dialog_part("with"),
                        "Replace with",
                        "Nothing",
                        &form.with,
                        Length::Fill,
                        |form, text| form.with = text
                    ),
                ]
                .spacing(GAP),
                flow(vec![
                    Some(self.check("Match case", form.case_sensitive, |form, on| {
                        form.case_sensitive = on;
                    })),
                    Some(self.check("Regular expression", form.regex, |form, on| {
                        form.regex = on;
                    })),
                ]),
            ]
            .spacing(GAP)
            .into(),
            RenameMode::Number => flow(vec![
                Some(self.place()),
                self.position(),
                Some(self.text(
                    first,
                    "Start",
                    "1",
                    &form.start,
                    Length::Fixed(self.style.size * 5.0),
                    |form, text| form.start = digits(&text, true),
                )),
                Some(self.number("Step", &form.step, true, |form, text| form.step = text)),
                Some(self.number("Digits", &form.width, false, |form, text| form.width = text)),
                Some(self.separator()),
            ]),
            RenameMode::Insert => row![
                self.text(
                    first,
                    "Text",
                    "Text",
                    &form.text,
                    Length::Fill,
                    |form, text| form.text = text
                ),
                container(self.place()).padding(Padding::ZERO.left(GAP)),
                self.position().map_or_else(nothing, |position| {
                    container(position).padding(Padding::ZERO.left(GAP)).into()
                }),
            ]
            .into(),
            RenameMode::Remove => flow(vec![
                Some(self.text(
                    first,
                    "From position",
                    "0",
                    &form.at,
                    Length::Fixed(self.style.size * 7.0),
                    |form, text| form.at = digits(&text, false),
                )),
                Some(self.number("Characters", &form.count, false, |form, text| {
                    form.count = text;
                })),
            ]),
            RenameMode::Case => flow(vec![Some(self.pick(
                "Change to",
                &CASES,
                |case| *case == form.case,
                |form, case| form.case = case,
            ))]),
            RenameMode::Date => flow(vec![
                Some(self.pick(
                    "Date",
                    &DATES,
                    |source| *source == form.source,
                    |form, source| form.source = source,
                )),
                Some(self.text(
                    first,
                    "Format",
                    "%Y-%m-%d",
                    &form.format,
                    Length::Fixed(self.style.size * 9.0),
                    |form, text| form.format = text,
                )),
                Some(self.place()),
                self.position(),
                Some(self.separator()),
            ]),
            RenameMode::Template => column![
                self.text(
                    first,
                    "Template",
                    "{name} {n:2}",
                    &form.template,
                    Length::Fill,
                    |form, text| form.template = text
                ),
                kit::small(
                    self.style,
                    "{name}, {ext}, {n} number, {n:3} number with 3 digits, {date}, {parent} folder"
                )
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                kit::small(
                    self.style,
                    "{taken} date of a photo, {title}, {artist}, {album}, {track:2} of music"
                )
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
            ]
            .spacing(4)
            .into(),
        }
    }
}

fn flow(parts: Vec<Option<Element<'_>>>) -> Element<'_> {
    Row::with_children(parts.into_iter().map(|part| match part {
        Some(part) => container(part).padding(Padding::ZERO.right(GAP)).into(),
        None => nothing(),
    }))
    .wrap()
    .vertical_spacing(GAP)
    .into()
}

fn problem_text(problem: &Problem) -> &str {
    match problem {
        Problem::Invalid(text) => text,
        Problem::Duplicate => "Several items get this name",
        Problem::Exists => "This name is already taken",
    }
}

fn note_text(note: Note) -> Option<String> {
    let reason = match note {
        Note::Unread => return None,
        Note::Digitised => return Some("No date taken, the date of digitising is used".into()),
        Note::Changed(None) => "No date taken".into(),
        Note::Changed(Some(Trouble::TooLarge)) => {
            format!("Larger than {} MiB", LARGEST_PHOTO >> 20)
        }
        Note::Changed(Some(Trouble::TooLong)) => "Reading took too long".into(),
        Note::Changed(Some(Trouble::NoProgram)) => "Not readable".into(),
    };
    Some(format!("{reason}, the last change is used"))
}

fn change<'a>(style: Style, preview: &Preview) -> Element<'a> {
    let row_height = crate::app::dialog::list_row(style.size);
    let new = match (&preview.problem, preview.changed()) {
        (Some(_), _) => style.danger,
        (None, true) => style.text,
        (None, false) => style.muted,
    };
    let note = match &preview.problem {
        Some(problem) => Some((plain(problem_text(problem)), style.danger)),
        None => preview
            .note
            .and_then(note_text)
            .map(|text| (text, style.warning)),
    };
    let note: Element<'a> = match note {
        Some((text, colour)) => kit::small(style, text)
            .color(colour)
            .width(Length::FillPortion(1))
            .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
            .into(),
        None => nothing(),
    };
    column![
        row![
            shortened(
                style,
                &preview.old,
                style.size,
                style.muted,
                Length::FillPortion(1)
            ),
            kit::symbol("go-next", style.size, style.muted),
            shortened(style, &preview.new, style.size, new, Length::FillPortion(1)),
        ]
        .spacing(GAP)
        .height(row_height)
        .align_y(Alignment::Center),
        row![container(nothing()).width(Length::FillPortion(1)), note]
            .spacing(GAP * 2.0 + style.size),
    ]
    .padding([0.0, GAP])
    .into()
}

fn changes<'a>(style: Style, previews: &[Preview]) -> Element<'a> {
    let (first, rest) = previews.split_at(previews.len().min(SHOWN));
    let noted = |preview: &&Preview| {
        preview.problem.is_none() && preview.note.is_some_and(|note| note != Note::Unread)
    };
    let broken: Vec<&Preview> = rest
        .iter()
        .filter(|preview| preview.problem.is_some())
        .chain(rest.iter().filter(noted))
        .take(PROBLEMS_SHOWN)
        .collect();
    let hidden = rest.len() - broken.len();
    let mut rows: Vec<Element<'a>> = first
        .iter()
        .chain(broken)
        .map(|preview| change(style, preview))
        .collect();
    if hidden > 0 {
        rows.push(
            container(kit::muted(
                style,
                format!("{} not shown", count(hidden, "item", "items")),
            ))
            .padding(GAP)
            .into(),
        );
    }
    Column::with_children(rows).width(Length::Fill).into()
}

pub fn view<'a>(app: &'a App, rename: &'a BulkRename) -> Element<'a> {
    let style = app.style;
    let form = &rename.form;
    let fields = Fields { style, form };
    let modes: Vec<RenameMode> = RenameMode::ALL.to_vec();
    let mode = {
        let form = form.clone();
        kit::choice(style, modes, Some(form.mode), move |mode| {
            publish(RenameForm {
                mode,
                ..form.clone()
            })
        })
    };
    let options = flow(vec![
        Some(labelled(style, "Change", mode)),
        Some(fields.pick(
            "Apply to",
            &PARTS,
            |part| *part == form.part,
            |form, part| form.part = part,
        )),
    ]);

    let total = rename.previews.len();
    let problems = rename.problems();
    let mut changing = format!(
        "{} of {} change",
        rename.changes(),
        count(total, "name", "names")
    );
    let others = rename.other_dates();
    if others > 0 {
        changing += &format!(", {} with another date", count(others, "name", "names"));
    }
    let unread = rename.unread();
    let summary: Element<'a> = match &rename.problem {
        Some(text) => problem(style, text.as_str()),
        None if unread > 0 => kit::muted(
            style,
            format!("Reading files, {} of {total} done", total - unread),
        )
        .into(),
        None if problems > 0 => problem(
            style,
            format!("{changing}, {}", count(problems, "problem", "problems")),
        ),
        None => kit::muted(style, changing).into(),
    };
    let fields_height = style.size * 8.6 + 40.0;
    let height = list_height(app, fields_height, (total + others).clamp(3, ROWS)) + GAP;
    frame(
        format!("Rename {}", count(rename.entries.len(), "item", "items")),
        640.0 * unit(style),
    )
    .part(options)
    .part(fields.view())
    .part(list(style, changes(style, &rename.previews), height))
    .part(summary)
    .cancel(app)
    .submit(app, "Rename", rename.ready())
    .view(app)
}
