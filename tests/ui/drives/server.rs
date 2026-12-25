use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use zestfiles::app::outside::Outside;
use zestfiles_core::network;

#[derive(Debug, Default)]
struct State {
    remote: Vec<String>,
    silent: Vec<String>,
    held: usize,
    visits: Vec<PathBuf>,
}

#[derive(Debug, Default)]
pub struct Network {
    state: Mutex<State>,
    changed: Condvar,
}

fn inside(path: &Path, names: &[String]) -> bool {
    path.iter()
        .any(|part| names.iter().any(|name| OsStr::new(name) == part))
}

impl Network {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn remote(&self, name: &str) {
        self.state().remote.push(name.into());
    }

    pub fn silence(&self, name: &str) {
        self.state().silent.push(name.into());
    }

    pub fn answer(&self) {
        let mut state = self.state();
        state.silent.clear();
        self.changed.notify_all();
        while state.held > 0 {
            state = self.changed.wait(state).unwrap();
        }
    }

    pub fn held(&self) -> usize {
        self.state().held
    }

    pub fn visits(&self, name: &str) -> Vec<PathBuf> {
        let names = [name.to_string()];
        let state = self.state();
        let paths = state.visits.iter().filter(|path| inside(path, &names));
        paths.cloned().collect()
    }

    pub fn forget_visits(&self) {
        self.state().visits.clear();
    }
}

impl Outside for Network {
    fn is_remote(&self, path: &Path) -> bool {
        inside(path, &self.state().remote) || network::is_remote(path)
    }

    fn server(&self, path: &Path) -> Option<PathBuf> {
        let state = self.state();
        let far = |part: &OsStr| state.remote.iter().any(|name| OsStr::new(name) == part);
        let depth = path.iter().position(far)?;
        Some(path.iter().take(depth + 1).collect())
    }

    fn visit(&self, path: &Path) {
        let mut state = self.state();
        state.visits.push(path.to_path_buf());
        if inside(path, &state.silent) {
            state.held += 1;
            while inside(path, &state.silent) {
                state = self.changed.wait(state).unwrap();
            }
            state.held -= 1;
            self.changed.notify_all();
        }
    }
}
