use super::effect::{Emit, Env};
use super::finder::FinderMessage;
use super::message::{Failure, Generation, Loaded, Message, PaneId, PaneMessage};
use super::results::{Checked, Recheck};
use std::path::PathBuf;
use zestfiles_core::Error;
use zestfiles_core::common::is_writable;
use zestfiles_core::search::{self, Area, Hit, News, Query, SearchChange};

pub struct Seek {
    pub pane: PaneId,
    pub generation: Generation,
    pub area: Area,
    pub query: Box<Query>,
    pub control: zestfiles_core::Control,
}

pub fn seek(seek: Seek, env: &Env, emit: &Emit) {
    let Seek {
        pane,
        generation,
        area,
        query,
        control,
    } = seek;
    let tell = |message| {
        if !control.is_cancelled() {
            emit(Message::Pane(pane, message));
        }
    };
    if let Area::Folder(root) = &area {
        env.outside.visit(root);
        tell(PaneMessage::Finder(FinderMessage::Place(
            generation,
            is_writable(root),
        )));
    }
    let result = search::search(&area, &query, &env.search, &control, &|news| {
        tell(match news {
            News::Hits(hits) => PaneMessage::SearchHits(generation, hits),
            News::Source(source) => PaneMessage::Finder(FinderMessage::Source(generation, source)),
        });
    });
    tell(PaneMessage::SearchDone(
        generation,
        result.map_err(Failure::from),
    ));
}

fn check(recheck: &Recheck, env: &Env) -> Result<(Vec<PathBuf>, Vec<Hit>), Error> {
    let look = |paths: Vec<PathBuf>, folders: Vec<PathBuf>| {
        search::recheck(
            &recheck.area,
            &recheck.query,
            &env.search,
            paths,
            folders,
            recheck.contents,
            &recheck.control,
        )
    };
    if let Area::Folder(root) = &recheck.area {
        env.outside.visit(root);
    }
    let mut asked = recheck.shown.clone();
    let mut hits = look(asked.clone(), Vec::new())?;
    let missed = hits.len() < asked.len();
    if !recheck.fresh.is_empty() && !(recheck.renames_only && !missed) {
        let folders = if recheck.foreign && !missed {
            Vec::new()
        } else {
            recheck.folders.clone()
        };
        hits.extend(look(recheck.fresh.clone(), folders)?);
        asked.extend(recheck.fresh.iter().cloned());
    }
    Ok((asked, hits))
}

pub fn recheck(recheck: &Recheck, env: &Env, emit: &Emit) {
    let result = check(recheck, env);
    if recheck.control.is_cancelled() {
        return;
    }
    let (asked, hits) = result.unwrap_or_default();
    emit(Message::Pane(
        recheck.pane,
        PaneMessage::Finder(FinderMessage::Rechecked(Checked {
            generation: recheck.generation,
            asked,
            hits,
            changed: recheck.contents,
        })),
    ));
}

pub fn load_searches(env: &Env, emit: &Emit) {
    let searches = search::read_searches(&env.searches_file()).map_err(Failure::from);
    emit(Message::Loaded(Loaded::Searches(searches)));
}

pub fn change_searches(change: &SearchChange, env: &Env, emit: &Emit) {
    match search::change_searches(&env.searches_file(), change) {
        Ok(searches) => emit(Message::Loaded(Loaded::Searches(Ok(searches)))),
        Err(error) => {
            let failure = Failure::from(error);
            emit(Message::Loaded(Loaded::Saved(Err(failure))));
        }
    }
}

impl Env {
    pub fn searches_file(&self) -> PathBuf {
        self.config_file.with_file_name("searches.toml")
    }
}
