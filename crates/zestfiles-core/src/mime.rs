use crate::Kind;
use std::path::Path;
use std::sync::Arc;

pub fn for_name(name: &str, kind: Kind) -> Arc<str> {
    let _ = (name, kind);
    "application/octet-stream".into()
}

pub fn for_path(path: &Path) -> Arc<str> {
    let _ = path;
    todo!()
}

pub fn description(mime: &str) -> String {
    let _ = mime;
    todo!()
}

pub fn icon_names(mime: &str) -> Vec<String> {
    let _ = mime;
    todo!()
}

pub fn ancestors(mime: &str) -> Vec<String> {
    let _ = mime;
    todo!()
}

pub fn matches(mime: &str, pattern: &str) -> bool {
    let _ = (mime, pattern);
    todo!()
}
