use super::App;
use super::message::PaneId;
use super::pane::Pane;
use zestfiles_core::config::{COLUMN_WIDTH, Column, ColumnWidth, Config};
use zestfiles_core::nav::Location;

pub const USUAL_SIZE: f32 = 14.0;

pub const MAP_COLUMNS: [ColumnWidth; 2] = [
    ColumnWidth {
        column: Column::Name,
        width: 0.0,
    },
    ColumnWidth {
        column: Column::Size,
        width: 210.0,
    },
];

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
        if self.shows_map() {
            &MAP_COLUMNS
        } else if self.is_trash() {
            &config.view.trash_columns
        } else {
            &config.view.columns
        }
    }
}

impl App {
    fn change_columns(&mut self, id: PaneId, change: impl FnOnce(&mut Vec<ColumnWidth>)) {
        self.menu = None;
        let pane = self.find_pane(id).filter(|pane| !pane.shows_map());
        if let Some(trash) = pane.map(Pane::is_trash) {
            self.change_config(|config| change(list(config, trash)));
        }
    }

    pub(super) fn resize_column(&mut self, id: PaneId, column: Column, width: f32) {
        let pane = self.find_pane(id).filter(|pane| !pane.shows_map());
        let Some(trash) = pane.map(Pane::is_trash) else {
            return;
        };
        let larger = self.config.appearance.font_size > USUAL_SIZE;
        let mut width = width.clamp(*COLUMN_WIDTH.start(), *COLUMN_WIDTH.end());
        if larger && width == column.default_width() {
            width += 1.0;
        }
        if let Some(entry) = list(&mut self.config, trash)
            .iter_mut()
            .find(|entry| entry.column == column)
        {
            entry.width = width;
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

    pub(super) fn place_column(&mut self, id: PaneId, column: Column, after: Option<Column>) {
        if after == Some(column) {
            return;
        }
        self.change_columns(id, |columns| {
            let at = |columns: &[ColumnWidth], column| {
                columns.iter().position(|entry| entry.column == column)
            };
            if at(columns, Column::Name).is_none() {
                columns.insert(0, Column::Name.into());
            }
            let Some(from) = at(columns, column) else {
                return;
            };
            let entry = columns.remove(from);
            let to = after.map_or(Some(0), |after| at(columns, after).map(|at| at + 1));
            columns.insert(to.unwrap_or(from), entry);
        });
    }
}
