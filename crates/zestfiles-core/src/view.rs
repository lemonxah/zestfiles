use crate::Entry;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
    Created,
    Accessed,
    Type,
    Extension,
    Owner,
    Group,
    Permissions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
    pub folders_first: bool,
    pub natural: bool,
    pub case_sensitive: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            descending: false,
            folders_first: true,
            natural: true,
            case_sensitive: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GroupKey {
    #[default]
    None,
    Name,
    Type,
    Modified,
    Size,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub show_hidden: bool,
    pub pattern: String,
}

impl Filter {
    pub fn matches(&self, entry: &Entry) -> bool {
        let _ = entry;
        todo!()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub label: String,
    pub range: Range<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrangement {
    pub order: Vec<usize>,
    pub groups: Vec<Group>,
}

pub fn natural_cmp(a: &str, b: &str, case_sensitive: bool) -> std::cmp::Ordering {
    let _ = (a, b, case_sensitive);
    todo!()
}

pub fn arrange(
    entries: &[Entry],
    filter: &Filter,
    sort: &Sort,
    group: GroupKey,
    now: SystemTime,
) -> Arrangement {
    let _ = (entries, filter, sort, group, now);
    todo!()
}
