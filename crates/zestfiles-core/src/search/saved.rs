use super::{Form, Query, Scope, TypeFilter};
use crate::places::Bookmark;
use crate::{Error, IoContext, Result, config};
use rustix::fs::FlockOperation;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct SavedSearch {
    pub name: String,
    pub scope: Scope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub text: String,
    pub file_name: String,
    pub contents: bool,
    pub regular_expression: bool,
    pub match_case: bool,
    pub hidden_files: bool,
    pub subfolders: bool,
    pub read_disks: bool,
    pub kind: TypeFilter,
    pub filters: Form,
}

impl Default for SavedSearch {
    fn default() -> Self {
        Self {
            name: String::new(),
            scope: Scope::default(),
            folder: None,
            text: String::new(),
            file_name: String::new(),
            contents: false,
            regular_expression: false,
            match_case: false,
            hidden_files: false,
            subfolders: true,
            read_disks: false,
            kind: TypeFilter::default(),
            filters: Form::default(),
        }
    }
}

impl SavedSearch {
    pub fn new(
        name: &str,
        scope: Scope,
        folder: Option<&Path>,
        query: &Query,
        form: &Form,
    ) -> Self {
        Self {
            name: name.trim().to_string(),
            scope,
            folder: folder
                .filter(|_| scope == Scope::Folder)
                .map(|folder| Bookmark::for_path(folder).uri),
            text: query.text.clone(),
            file_name: query.name.clone(),
            contents: query.contents,
            regular_expression: query.regex,
            match_case: query.case_sensitive,
            hidden_files: query.hidden,
            subfolders: query.recursive,
            read_disks: false,
            kind: query.kind,
            filters: Form {
                open: false,
                ..form.clone()
            },
        }
    }

    pub fn folder(&self) -> Option<PathBuf> {
        Bookmark {
            uri: self.folder.clone()?,
            label: None,
        }
        .path()
    }

    pub fn query(&self, now: SystemTime) -> Query {
        let mut query = Query {
            text: self.text.clone(),
            name: self.file_name.clone(),
            contents: self.contents,
            regex: self.regular_expression,
            case_sensitive: self.match_case,
            hidden: self.hidden_files,
            recursive: self.subfolders,
            kind: self.kind,
            ..Query::default()
        };
        self.filters.apply(&mut query, now);
        query
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Save(Box<SavedSearch>),
    Rename { from: String, to: String },
    Remove(String),
}

#[derive(Default, Serialize, Deserialize)]
struct Searches {
    #[serde(default)]
    search: Vec<SavedSearch>,
}

pub fn read_searches(file: &Path) -> Result<Vec<SavedSearch>> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => return Err(source).at(file),
    };
    toml::from_str::<Searches>(&text)
        .map(|searches| searches.search)
        .map_err(|source| {
            Error::Invalid(format!(
                "The saved searches in {} cannot be read: {}",
                file.display(),
                source.message()
            ))
        })
}

fn apply(searches: &mut Vec<SavedSearch>, change: &Change) -> Result<()> {
    match change {
        Change::Save(search) => match searches.iter_mut().find(|known| known.name == search.name) {
            Some(known) => *known = (**search).clone(),
            None => searches.push((**search).clone()),
        },
        Change::Rename { from, to } => {
            if from != to && searches.iter().any(|search| search.name == *to) {
                return Err(Error::Invalid(format!("There is already a search {to}")));
            }
            if let Some(search) = searches.iter_mut().find(|search| search.name == *from) {
                search.name.clone_from(to);
            }
        }
        Change::Remove(name) => {
            if let Some(at) = searches.iter().position(|search| search.name == *name) {
                searches.remove(at);
            }
        }
    }
    Ok(())
}

pub fn change_searches(file: &Path, change: &Change) -> Result<Vec<SavedSearch>> {
    let folder = file.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(folder).at(folder)?;
    let lock = File::open(folder).at(folder)?;
    rustix::fs::flock(&lock, FlockOperation::LockExclusive).at(folder)?;
    let mut searches = read_searches(file)?;
    apply(&mut searches, change)?;
    let text = toml::to_string(&Searches {
        search: searches.clone(),
    })
    .map_err(|source| Error::Invalid(source.to_string()))?;
    config::write_atomic(file, text.as_bytes())?;
    Ok(searches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Period;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    fn sample(name: &str) -> SavedSearch {
        SavedSearch {
            name: name.into(),
            text: "text".into(),
            ..SavedSearch::default()
        }
    }

    fn names(searches: &[SavedSearch]) -> Vec<&str> {
        searches.iter().map(|search| search.name.as_str()).collect()
    }

    #[test]
    fn a_search_comes_back_as_it_was_saved() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("new/searches.toml");
        assert!(read_searches(&file).unwrap().is_empty());
        let folder = PathBuf::from(OsString::from_vec(b"/a b\n\xff".to_vec()));
        let query = Query {
            text: "\"quoted\"\n".into(),
            name: "*.rs".into(),
            contents: true,
            regex: true,
            case_sensitive: true,
            hidden: true,
            recursive: false,
            kind: TypeFilter::Endings,
            endings: vec![".rs".into()],
            ..Query::default()
        };
        let form = Form {
            open: true,
            least: "1 KB".into(),
            period: Period::Between,
            from: "2024".into(),
            endings: "rs".into(),
            ..Form::default()
        };
        let search = SavedSearch::new(" My search ", Scope::Folder, Some(&folder), &query, &form);
        assert_eq!(search.name, "My search");
        let written = change_searches(&file, &Change::Save(Box::new(search.clone()))).unwrap();
        assert_eq!(written, std::slice::from_ref(&search));
        let read = read_searches(&file).unwrap();
        assert_eq!(read, [search]);
        assert_eq!(read[0].folder(), Some(folder.clone()));
        let again = read[0].query(SystemTime::now());
        assert!(again.min_size.is_some() && again.modified_after.is_some());
        assert_eq!(
            again,
            Query {
                min_size: again.min_size,
                modified_after: again.modified_after,
                ..query.clone()
            }
        );
        let home = SavedSearch::new("x", Scope::Home, Some(&folder), &query, &form);
        assert_eq!(home.folder(), None);
    }

    #[test]
    fn periods_are_counted_from_the_day_a_search_is_opened() {
        let search = SavedSearch {
            filters: Form {
                period: Period::Day,
                ..Form::default()
            },
            ..sample("a")
        };
        let early = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(10_000_000);
        let late = early + std::time::Duration::from_secs(500);
        assert_eq!(
            search
                .query(late)
                .modified_after
                .unwrap()
                .duration_since(search.query(early).modified_after.unwrap())
                .unwrap()
                .as_secs(),
            500
        );
    }

    #[test]
    fn searches_are_replaced_renamed_and_removed_by_name() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("searches.toml");
        for name in ["a", "b", "c"] {
            change_searches(&file, &Change::Save(Box::new(sample(name)))).unwrap();
        }
        let other = SavedSearch {
            text: "other".into(),
            ..sample("b")
        };
        let searches = change_searches(&file, &Change::Save(Box::new(other.clone()))).unwrap();
        assert_eq!(names(&searches), ["a", "b", "c"]);
        assert_eq!(searches[1], other);
        let rename = |from: &str, to: &str| {
            change_searches(
                &file,
                &Change::Rename {
                    from: from.into(),
                    to: to.into(),
                },
            )
        };
        assert_eq!(names(&rename("b", "z").unwrap()), ["a", "z", "c"]);
        assert!(rename("a", "c").is_err());
        assert_eq!(names(&rename("a", "a").unwrap()), ["a", "z", "c"]);
        change_searches(&file, &Change::Remove("a".into())).unwrap();
        assert_eq!(names(&read_searches(&file).unwrap()), ["z", "c"]);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_as_it_is() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("searches.toml");
        let text = "[[search]]\nname = \"a\"\nkind = \"unknown\"\n";
        fs::write(&file, text).unwrap();
        assert!(read_searches(&file).is_err());
        assert!(change_searches(&file, &Change::Save(Box::new(sample("b")))).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        fs::write(&file, "[[search]]\nname = \"a\"\n").unwrap();
        let read = read_searches(&file).unwrap();
        assert!(read[0].subfolders);
        assert_eq!(names(&read), ["a"]);
    }

    #[test]
    fn two_windows_do_not_lose_each_others_searches() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("searches.toml");
        std::thread::scope(|scope| {
            for at in 0..12 {
                let file = &file;
                scope.spawn(move || {
                    let search = sample(&format!("search {at}"));
                    change_searches(file, &Change::Save(Box::new(search))).unwrap();
                });
            }
        });
        assert_eq!(read_searches(&file).unwrap().len(), 12);
    }
}
