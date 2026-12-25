use super::App;
use super::message::PaneId;
use super::pane::Pane;
use zestfiles_core::config::{COLUMN_WIDTH, Column, ColumnWidth, Config};
use zestfiles_core::nav::Location;

fn list(config: &mut Config, trash: bool) -> &mut Vec<ColumnWidth> {
    if trash {
        &mut config.view.trash_columns
    } else {
        &mut config.view.columns
    }
}

impl Pane {
    pub fn is_trash(&self) -> bool {
        *self.location() == Location::Trash
    }

    pub fn columns<'c>(&self, config: &'c Config) -> &'c [ColumnWidth] {
        if self.is_trash() {
            &config.view.trash_columns
        } else {
            &config.view.columns
        }
    }
}

impl App {
    fn change_columns(&mut self, id: PaneId, change: impl FnOnce(&mut Vec<ColumnWidth>)) {
        self.menu = None;
        if let Some(trash) = self.find_pane(id).map(Pane::is_trash) {
            self.change_config(|config| change(list(config, trash)));
        }
    }

    pub(super) fn resize_column(&mut self, id: PaneId, column: Column, width: f32) {
        let Some(trash) = self.find_pane(id).map(Pane::is_trash) else {
            return;
        };
        if let Some(entry) = list(&mut self.config, trash)
            .iter_mut()
            .find(|entry| entry.column == column)
        {
            entry.width = width.clamp(*COLUMN_WIDTH.start(), *COLUMN_WIDTH.end());
        }
    }

    pub(super) fn toggle_column(&mut self, id: PaneId, column: Column) {
        self.change_columns(id, |columns| {
            match columns.iter().position(|entry| entry.column == column) {
                Some(at) if column != Column::Name => {
                    columns.remove(at);
                }
                Some(_) => {}
                None => columns.push(ColumnWidth::from(column)),
            }
        });
    }

    pub(super) fn move_column(&mut self, id: PaneId, column: Column, by: i32) {
        self.change_columns(id, |columns| {
            if let Some(at) = columns.iter().position(|entry| entry.column == column) {
                let to = (at as i32 + by).clamp(0, columns.len() as i32 - 1) as usize;
                let entry = columns.remove(at);
                columns.insert(to, entry);
            }
        });
    }
}
