use super::{Engine, explain};
use crate::{Progress, Result};
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

const GLANCE: Duration = Duration::from_millis(40);

impl Engine<'_> {
    fn wait_for_drive(&self, disk: File) -> io::Result<bool> {
        let (sender, finished) = channel();
        let drives = self.drives.clone();
        thread::Builder::new()
            .name("zestfiles-sync".into())
            .spawn(move || {
                let _ = sender.send(drives.sync(&disk));
            })?;
        loop {
            match finished.recv_timeout(GLANCE) {
                Ok(result) => return result.map(|()| true),
                Err(RecvTimeoutError::Disconnected) => return Ok(true),
                Err(RecvTimeoutError::Timeout) if self.control.is_cancelled() => return Ok(false),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    pub(super) fn settle(&self, folder: &Path) -> Result<()> {
        let Ok(folder_file) = File::open(folder) else {
            return Ok(());
        };
        self.drives
            .settle(&folder_file)
            .map_err(|error| explain(folder, error))
    }

    pub(in crate::ops) fn write_out(&mut self, folder: &Path, shown: Progress) -> Result<bool> {
        let slow = self
            .drives
            .place(folder)
            .is_some_and(|place| place.is_slow());
        let Some(disk) = slow.then(|| File::open(folder).ok()).flatten() else {
            return Ok(true);
        };
        self.progress = shown;
        self.flush(disk, folder)
    }

    pub(super) fn flush(&mut self, disk: File, path: &Path) -> Result<bool> {
        self.progress.writing = true;
        self.send(true);
        let result = self.wait_for_drive(disk);
        self.progress.writing = false;
        self.send(true);
        result.map_err(|error| explain(path, error))
    }

    pub(super) fn finish_writing(&mut self, folder: &Path) {
        if self.outcome.changes.is_empty() || !self.checks.is_slow() {
            return;
        }
        if self.outcome.cancelled {
            self.outcome.unwritten = true;
            return;
        }
        let Ok(disk) = File::open(folder) else {
            return;
        };
        match self.flush(disk, folder) {
            Ok(finished) => self.outcome.unwritten = !finished,
            Err(error) => self.outcome.failed.push((folder.to_path_buf(), error)),
        }
    }
}
