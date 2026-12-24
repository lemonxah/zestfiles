use crate::{Control, Entry, Result, archive};

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text {
        text: String,
        truncated: bool,
    },
    Folder {
        names: Vec<String>,
        total: usize,
    },
    Archive {
        items: Vec<archive::Item>,
        total: usize,
    },
    Image {
        width: u32,
        height: u32,
    },
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub content: Content,
    pub details: Vec<(String, String)>,
}

pub fn load(entry: &Entry, control: &Control) -> Result<Preview> {
    let _ = (entry, control);
    todo!()
}
