use crate::app::finder::{FinderMessage, searched};
use crate::app::message::Message;
use crate::app::pane::{Pane, SearchState};
use crate::app::{App, pane_message};
use crate::ui::kit::{Element, Look, SMALL, text_button, wrapped};
use crate::ui::searchbar::kind_name;
use iced::widget::{column, row};
use iced::{Alignment, Length};
use std::time::SystemTime;
use zestfiles_core::format::{count, date};
use zestfiles_core::nav::Location;
use zestfiles_core::search::{NoIndex, SavedSearch, Scope, Source, TypeFilter};

struct Note {
    text: String,
    action: Option<(&'static str, bool)>,
}

impl From<String> for Note {
    fn from(text: String) -> Self {
        Self { text, action: None }
    }
}

fn source(app: &App, source: &Source) -> Option<Note> {
    let (text, action) = match source {
        Source::Index(written) => {
            let written = written.map_or_else(String::new, |time| {
                let time = date(time, &app.config.view.date_style, SystemTime::now());
                format!(" Last update: {time}.")
            });
            (
                format!("Names come from the plocate index, so newer files are missing.{written}"),
                Some(("Read the disks", true)),
            )
        }
        Source::Disks(NoIndex::Declined) => (
            "The disks are read.".into(),
            Some(("Use the plocate index", false)),
        ),
        Source::Disks(NoIndex::NotInstalled) => (
            "The disks are read. Searches for names are faster with plocate installed.".into(),
            None,
        ),
        Source::Disks(NoIndex::Failed(problem)) => (
            format!("The disks are read, because plocate does not work: {problem}"),
            None,
        ),
        Source::Disks(NoIndex::NoPlainText) => return None,
    };
    Some(Note { text, action })
}

fn notes(app: &App, search: &SearchState) -> Vec<Note> {
    let mut notes: Vec<Note> = Vec::new();
    notes.extend(search.source.as_ref().and_then(|known| source(app, known)));
    let outcome = search.outcome;
    if outcome.limited {
        notes.push(
            format!(
                "Only the first {} are shown. Add a word or a filter to see the rest.",
                count(outcome.found, "result", "results")
            )
            .into(),
        );
    }
    if outcome.skipped_pdfs > 0 {
        let were = if outcome.skipped_pdfs == 1 {
            "was"
        } else {
            "were"
        };
        notes.push(
            format!(
                "{} {were} not searched, because pdftotext is not installed.",
                count(outcome.skipped_pdfs, "PDF file", "PDF files")
            )
            .into(),
        );
    }
    if outcome.silent > 0 {
        let (does, was) = if outcome.silent == 1 {
            ("does", "was")
        } else {
            ("do", "were")
        };
        notes.push(
            format!(
                "{} {does} not answer and {was} left out.",
                count(outcome.silent, "network folder", "network folders")
            )
            .into(),
        );
    }
    if outcome.unread > 0 {
        notes.push(
            format!(
                "{} could not be read.",
                count(outcome.unread, "document", "documents")
            )
            .into(),
        );
    }
    notes
}

pub fn view<'a>(app: &App, pane: &Pane, search: &SearchState) -> Option<Element<'a>> {
    let style = app.style;
    let notes = notes(app, search);
    if notes.is_empty() {
        return None;
    }
    let rows = notes.into_iter().map(|note| {
        let text = wrapped(style, note.text)
            .size(style.size * SMALL)
            .color(style.muted);
        let mut line: Vec<Element<'a>> = vec![text.into()];
        if let Some((label, read)) = note.action {
            let message = pane_message(pane.id, searched(FinderMessage::ReadDisks(read)));
            line.push(text_button(style, label, Look::Flat, Some(message)).into());
        }
        row(line)
            .spacing(8)
            .align_y(Alignment::Center)
            .wrap()
            .into()
    });
    Some(column(rows).spacing(2).width(Length::Fill).into())
}

pub fn describe(app: &App, search: &SavedSearch) -> String {
    let place = match (search.scope, search.folder()) {
        (Scope::Folder, Some(folder)) => {
            format!("in {}", Location::Path(folder).title(&app.env.home))
        }
        (Scope::Everywhere, _) => "everywhere".into(),
        _ => "in Home".into(),
    };
    let mut parts = Vec::new();
    if !search.text.is_empty() {
        let what = if search.contents { "Text" } else { "Name" };
        parts.push(format!("{what} “{}”", search.text));
    }
    if search.contents && !search.file_name.is_empty() {
        parts.push(format!("Name “{}”", search.file_name));
    }
    match search.kind {
        TypeFilter::Any => {}
        TypeFilter::Endings => {
            parts.push(format!("Name endings “{}”", search.filters.endings.trim()));
        }
        kind => parts.push(kind_name(kind).into()),
    }
    parts.push(place);
    parts.join(", ")
}

pub fn switch(pane: &Pane, scope: Scope) -> Message {
    pane_message(pane.id, searched(FinderMessage::Scope(scope)))
}
