use super::App;
use super::message::SidebarMessage;
use crate::ui::splitter::THICKNESS;

pub const SIDEBAR_LEAST: f32 = 120.0;
pub const PREVIEW_LEAST: f32 = 180.0;
pub const FILES_LEAST: f32 = 220.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Panels {
    pub sidebar: f32,
    pub preview: f32,
}

impl Panels {
    pub fn fit(window: f32, sidebar: f32, preview: f32) -> Self {
        let mut panels = Self { sidebar, preview };
        let missing = |panels: &Self| {
            FILES_LEAST - (window - panels.beside(panels.sidebar) - panels.beside(panels.preview))
        };
        let shrink = |width: f32, least: f32, by: f32| (width - by.max(0.0)).max(least.min(width));
        panels.preview = shrink(panels.preview, PREVIEW_LEAST, missing(&panels));
        if missing(&panels) > 0.0 {
            panels.preview = 0.0;
        }
        panels.sidebar = shrink(panels.sidebar, SIDEBAR_LEAST, missing(&panels));
        if missing(&panels) > 0.0 {
            panels.sidebar = 0.0;
        }
        panels
    }

    pub fn beside(&self, width: f32) -> f32 {
        if width > 0.0 { width + THICKNESS } else { 0.0 }
    }
}

impl App {
    pub fn panels(&self) -> Panels {
        let interface = &self.config.interface;
        let shown = |on: bool, width: f32| if on { width } else { 0.0 };
        Panels::fit(
            self.window.width,
            shown(interface.sidebar, interface.sidebar_width),
            shown(interface.preview, interface.preview_width),
        )
    }

    pub(super) fn resize_panels(&mut self, sidebar: f32, preview: f32) {
        let panels = self.panels();
        let resized = if sidebar != 0.0 && panels.sidebar > 0.0 {
            SidebarMessage::Resized(panels.sidebar + sidebar)
        } else if preview != 0.0 && panels.preview > 0.0 {
            SidebarMessage::PreviewResized(panels.preview + preview)
        } else {
            return;
        };
        self.sidebar_message(resized);
        self.sidebar_message(SidebarMessage::ResizeDone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_windows_keep_the_chosen_widths() {
        let panels = Panels::fit(1200.0, 210.0, 280.0);
        assert_eq!((panels.sidebar, panels.preview), (210.0, 280.0));
        assert_eq!(Panels::fit(1200.0, 0.0, 0.0), Panels::default());
    }

    #[test]
    fn the_preview_gives_way_before_the_sidebar() {
        let panels = Panels::fit(660.0, 210.0, 280.0);
        assert_eq!(panels.sidebar, 210.0);
        assert!(panels.preview < 280.0 && panels.preview >= PREVIEW_LEAST);
        let panels = Panels::fit(560.0, 210.0, 280.0);
        assert_eq!((panels.sidebar, panels.preview), (210.0, 0.0));
        let panels = Panels::fit(400.0, 210.0, 280.0);
        assert!(panels.sidebar < 210.0 && panels.sidebar >= SIDEBAR_LEAST);
        assert_eq!(Panels::fit(300.0, 210.0, 280.0), Panels::default());
    }

    #[test]
    fn the_files_always_keep_their_room() {
        for window in (250..1400).step_by(7) {
            for (sidebar, preview) in [(0.0, 300.0), (480.0, 700.0), (120.0, 180.0), (210.0, 0.0)] {
                let window = window as f32;
                let panels = Panels::fit(window, sidebar, preview);
                let left = window - panels.beside(panels.sidebar) - panels.beside(panels.preview);
                assert!(left >= FILES_LEAST.min(window), "{window} {panels:?}");
                assert!(panels.sidebar <= sidebar && panels.preview <= preview);
            }
        }
    }
}
