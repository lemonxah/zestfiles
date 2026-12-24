use crate::ui::kit::SMALL;
use iced::{Point, Rectangle, Size};
use std::ops::Range;
use zestfiles_core::config::ViewMode;
use zestfiles_core::view::Group;

pub const PADDING: f32 = 10.0;
pub const GROUP_HEADER: f32 = 34.0;
pub const SCROLLBAR: f32 = 12.0;

#[derive(Clone, Debug, PartialEq)]
struct Section {
    header: Option<f32>,
    top: f32,
    items: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub mode: ViewMode,
    pub columns: usize,
    pub cell: Size,
    pub height: f32,
    pub left: f32,
    pub count: usize,
    sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Header { group: usize, y: f32 },
    Items { range: Range<usize>, y: f32 },
}

impl Row {
    pub fn y(&self) -> f32 {
        match self {
            Self::Header { y, .. } | Self::Items { y, .. } => *y,
        }
    }
}

pub fn cell_size(mode: ViewMode, icon: f32, font: f32, compact_rows: bool) -> Size {
    match mode {
        ViewMode::Icons => Size::new(
            (icon + 36.0).max(font * 7.4),
            icon + 14.0 + (font * 1.3).ceil() * 2.0 + 10.0,
        ),
        ViewMode::Compact => Size::new(
            (icon + font * 15.0).max(180.0),
            icon.max((font * 1.4).ceil()) + if compact_rows { 4.0 } else { 10.0 },
        ),
        ViewMode::Details => Size::new(
            0.0,
            icon.max((font * 1.4).ceil()) + if compact_rows { 2.0 } else { 8.0 },
        ),
    }
}

pub fn with_details(mode: ViewMode, cell: Size, icon: f32, font: f32, lines: usize) -> Size {
    let line = (font * SMALL * 1.3).ceil();
    let height = match mode {
        ViewMode::Icons => cell.height + line * lines as f32,
        _ if lines == 0 => cell.height,
        _ => {
            let spare = cell.height - icon.max((font * 1.4).ceil());
            icon.max((font * 1.3).ceil() + line) + spare
        }
    };
    Size::new(cell.width, height)
}

impl Geometry {
    pub fn new(mode: ViewMode, cell: Size, width: f32, count: usize, groups: &[Group]) -> Self {
        let inner = (width - PADDING * 2.0 - SCROLLBAR).max(1.0);
        let (columns, cell) = match mode {
            ViewMode::Details => (1, Size::new(inner, cell.height)),
            _ => {
                let columns = ((inner / cell.width).floor() as usize).max(1);
                (
                    columns,
                    Size::new((inner / columns as f32).floor().max(1.0), cell.height),
                )
            }
        };
        let mut sections = Vec::with_capacity(groups.len().max(1));
        let mut y = PADDING;
        let mut add = |header: bool, items: Range<usize>| {
            let header = header.then(|| {
                let at = y;
                y += GROUP_HEADER;
                at
            });
            let top = y;
            y += items.len().div_ceil(columns) as f32 * cell.height;
            sections.push(Section { header, top, items });
        };
        if groups.is_empty() {
            add(false, 0..count);
        } else {
            for group in groups {
                add(true, group.range.clone());
            }
        }
        Self {
            mode,
            columns,
            cell,
            height: y + PADDING,
            left: PADDING,
            count,
            sections,
        }
    }

    pub fn rect(&self, index: usize) -> Option<Rectangle> {
        let section = self
            .sections
            .iter()
            .find(|section| section.items.contains(&index))?;
        let position = index - section.items.start;
        Some(Rectangle::new(
            Point::new(
                self.left + (position % self.columns) as f32 * self.cell.width,
                section.top + (position / self.columns) as f32 * self.cell.height,
            ),
            self.cell,
        ))
    }

    pub fn hit(&self, point: Point) -> Option<usize> {
        let x = point.x - self.left;
        if x < 0.0 {
            return None;
        }
        let column = (x / self.cell.width) as usize;
        if column >= self.columns {
            return None;
        }
        self.sections.iter().find_map(|section| {
            let y = point.y - section.top;
            if y < 0.0 {
                return None;
            }
            let index =
                section.items.start + (y / self.cell.height) as usize * self.columns + column;
            section.items.contains(&index).then_some(index)
        })
    }

    pub fn item(&self, point: Point) -> Option<usize> {
        let index = self.hit(point)?;
        let inset = match self.mode {
            ViewMode::Details => 0.0,
            _ => 3.0,
        };
        self.rect(index)?
            .shrink(inset)
            .contains(point)
            .then_some(index)
    }

    pub fn within(&self, area: Rectangle) -> Vec<usize> {
        let mut found = Vec::new();
        for section in &self.sections {
            let rows = section.items.len().div_ceil(self.columns);
            let first = ((area.y - section.top) / self.cell.height).floor().max(0.0) as usize;
            let last = ((area.y + area.height - section.top) / self.cell.height).ceil();
            if last <= 0.0 {
                continue;
            }
            for row in first..rows.min(last as usize) {
                for column in 0..self.columns {
                    let index = section.items.start + row * self.columns + column;
                    if section.items.contains(&index)
                        && self
                            .rect(index)
                            .is_some_and(|rect| rect.shrink(4.0).intersects(&area))
                    {
                        found.push(index);
                    }
                }
            }
        }
        found
    }

    pub fn rows(&self, offset: f32, height: f32) -> Vec<Row> {
        let margin = self.cell.height.max(GROUP_HEADER) * 2.0;
        let start = offset - margin;
        let end = offset + height + margin;
        let mut rows = Vec::new();
        for (group, section) in self.sections.iter().enumerate() {
            if let Some(y) = section.header
                && y + GROUP_HEADER >= start
                && y <= end
            {
                rows.push(Row::Header { group, y });
            }
            let total = section.items.len().div_ceil(self.columns);
            let first = ((start - section.top) / self.cell.height).floor().max(0.0) as usize;
            for row in first..total {
                let y = section.top + row as f32 * self.cell.height;
                if y > end {
                    break;
                }
                let from = section.items.start + row * self.columns;
                rows.push(Row::Items {
                    range: from..(from + self.columns).min(section.items.end),
                    y,
                });
            }
        }
        rows
    }

    pub fn visible(&self, offset: f32, height: f32) -> Vec<usize> {
        self.rows(offset, height)
            .into_iter()
            .flat_map(|row| match row {
                Row::Items { range, .. } => range,
                Row::Header { .. } => 0..0,
            })
            .collect()
    }

    pub fn rows_per_page(&self, height: f32) -> usize {
        ((height / self.cell.height).floor() as usize)
            .saturating_sub(1)
            .max(1)
    }

    pub fn reveal(&self, index: usize, offset: f32, height: f32) -> Option<f32> {
        let rect = self.rect(index)?;
        let limit = (self.height - height).max(0.0);
        if rect.y < offset {
            Some((rect.y - PADDING).clamp(0.0, limit))
        } else if rect.y + rect.height > offset + height {
            Some((rect.y + rect.height - height + PADDING).clamp(0.0, limit))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(count: usize) -> Geometry {
        Geometry::new(
            ViewMode::Icons,
            Size::new(100.0, 120.0),
            100.0 * 4.0 + PADDING * 2.0 + SCROLLBAR,
            count,
            &[],
        )
    }

    fn grouped() -> Geometry {
        let groups = [
            Group {
                label: "A".into(),
                range: 0..3,
            },
            Group {
                label: "B".into(),
                range: 3..8,
            },
        ];
        Geometry::new(
            ViewMode::Icons,
            Size::new(100.0, 120.0),
            100.0 * 2.0 + PADDING * 2.0 + SCROLLBAR,
            8,
            &groups,
        )
    }

    #[test]
    fn every_item_is_hit_at_its_own_centre() {
        for geometry in [grid(37), grouped()] {
            for index in 0..geometry.count {
                let centre = geometry.rect(index).unwrap().center();
                assert_eq!(geometry.item(centre), Some(index));
            }
            assert!(geometry.rect(geometry.count).is_none());
        }
    }

    #[test]
    fn empty_space_hits_nothing() {
        let geometry = grid(5);
        assert_eq!(geometry.columns, 4);
        assert_eq!(geometry.hit(Point::new(PADDING + 250.0, 200.0)), None);
        assert_eq!(geometry.hit(Point::new(2.0, 30.0)), None);
        assert_eq!(geometry.hit(Point::new(PADDING + 900.0, 30.0)), None);
        assert_eq!(grouped().hit(Point::new(20.0, PADDING + 5.0)), None);
    }

    #[test]
    fn group_headers_push_items_down() {
        let geometry = grouped();
        assert_eq!(geometry.rect(0).unwrap().y, PADDING + GROUP_HEADER);
        assert_eq!(
            geometry.rect(3).unwrap().y,
            PADDING + GROUP_HEADER * 2.0 + 240.0
        );
        assert_eq!(
            geometry.height,
            PADDING * 2.0 + GROUP_HEADER * 2.0 + 240.0 + 360.0
        );
    }

    #[test]
    fn only_rows_near_the_viewport_are_listed() {
        let geometry = grid(100_000);
        let rows = geometry.rows(120.0 * 5000.0, 600.0);
        assert!(rows.len() < 14);
        assert!(geometry.visible(120.0 * 5000.0, 600.0).contains(&20_004));
        assert!(!geometry.visible(0.0, 600.0).contains(&20_004));
    }

    #[test]
    fn visible_rows_cover_every_item_in_view() {
        let geometry = grouped();
        for offset in 0..geometry.height as usize {
            let offset = offset as f32;
            let visible = geometry.visible(offset, 200.0);
            for index in 0..geometry.count {
                let rect = geometry.rect(index).unwrap();
                if rect.y < offset + 200.0 && rect.y + rect.height > offset {
                    assert!(visible.contains(&index));
                }
            }
        }
    }

    #[test]
    fn rubber_band_selects_what_it_touches() {
        let geometry = grid(12);
        let area = Rectangle::new(Point::new(PADDING + 50.0, 50.0), Size::new(100.0, 120.0));
        assert_eq!(geometry.within(area), vec![0, 1, 4, 5]);
        let nothing = Rectangle::new(Point::new(0.0, -80.0), Size::new(500.0, 20.0));
        assert!(geometry.within(nothing).is_empty());
    }

    #[test]
    fn reveal_scrolls_only_when_needed() {
        let geometry = grid(100);
        assert_eq!(geometry.reveal(0, 0.0, 600.0), None);
        assert_eq!(geometry.reveal(0, 500.0, 600.0), Some(0.0));
        let offset = geometry.reveal(99, 0.0, 600.0).unwrap();
        let rect = geometry.rect(99).unwrap();
        assert!(rect.y + rect.height <= offset + 600.0);
    }

    #[test]
    fn details_use_one_wide_column() {
        let cell = cell_size(ViewMode::Details, 24.0, 14.0, false);
        let geometry = Geometry::new(ViewMode::Details, cell, 800.0, 10, &[]);
        assert_eq!(geometry.columns, 1);
        assert_eq!(geometry.cell.width, 800.0 - PADDING * 2.0 - SCROLLBAR);
        assert_eq!(geometry.item(Point::new(700.0, PADDING + 1.0)), Some(0));
    }

    #[test]
    fn narrow_panes_still_show_one_column() {
        let geometry = Geometry::new(ViewMode::Icons, Size::new(100.0, 100.0), 20.0, 4, &[]);
        assert_eq!(geometry.columns, 1);
        assert!(geometry.rect(3).is_some());
    }
}
