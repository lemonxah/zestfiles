use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestfiles_core::icons::IconTheme;

#[derive(Clone, Debug)]
pub enum Icon {
    Svg(iced::widget::svg::Handle),
    Image(iced::widget::image::Handle),
}

#[derive(Default)]
pub struct Icons {
    theme: Option<Arc<IconTheme>>,
    found: RefCell<HashMap<(String, u32), Option<Icon>>>,
}

impl Icons {
    pub fn new(theme: Arc<IconTheme>) -> Self {
        Self {
            theme: Some(theme),
            found: RefCell::default(),
        }
    }

    pub fn name(&self) -> &str {
        self.theme.as_ref().map_or("", |theme| &theme.name)
    }

    pub fn theme(&self) -> Option<Arc<IconTheme>> {
        self.theme.clone()
    }

    pub fn path(&self, names: &[&str], size: u32) -> Option<PathBuf> {
        self.theme.as_ref()?.find(names, size)
    }

    pub fn find(&self, names: &[&str], size: u32) -> Option<Icon> {
        let theme = self.theme.as_ref()?;
        let key = (names.join("\n"), size);
        if let Some(known) = self.found.borrow().get(&key) {
            return known.clone();
        }
        let icon = theme.find(names, size).map(|path| load(&path));
        self.found.borrow_mut().insert(key, icon.clone());
        icon
    }
}

fn load(path: &Path) -> Icon {
    let path = PathBuf::from(path);
    if path
        .extension()
        .is_some_and(|extension| extension == "svg" || extension == "svgz")
    {
        Icon::Svg(iced::widget::svg::Handle::from_path(path))
    } else {
        Icon::Image(iced::widget::image::Handle::from_path(path))
    }
}
