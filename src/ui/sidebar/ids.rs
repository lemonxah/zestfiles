use iced::widget::Id;
use std::path::Path;
use zestfiles_core::config::Section;

pub fn scroll() -> Id {
    Id::new("sidebar")
}

pub fn followed() -> Id {
    Id::new("sidebar:followed")
}

pub fn title(section: Section) -> Id {
    Id::from(format!("sidebar:title:{section:?}"))
}

pub fn discover() -> Id {
    Id::new("sidebar:discover")
}

pub fn action(path: &Path) -> Id {
    Id::from(format!("sidebar:action:{path:?}"))
}

pub fn expander(folder: &Path) -> Id {
    Id::from(format!("sidebar:expander:{folder:?}"))
}
