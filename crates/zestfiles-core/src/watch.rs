use crate::Result;
use std::path::PathBuf;

pub struct Watcher {}

impl Watcher {
    pub fn new(changed: impl Fn(Vec<PathBuf>) + Send + 'static) -> Result<Self> {
        let _ = changed;
        todo!()
    }

    pub fn set(&mut self, paths: &[PathBuf]) {
        let _ = paths;
        todo!()
    }
}
