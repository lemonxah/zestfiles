use std::fmt;
use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotWayland,
    HandleUnavailable,
    InvalidSurface,
    Unsupported,
    Closed,
    Timeout,
    CalledFromCallback,
    NoButtonHeld,
    NothingToDrag,
    NoActions,
    RelativePath(PathBuf),
    InvalidIcon,
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotWayland => f.write_str("Drag and drop needs a Wayland window."),
            Self::HandleUnavailable => f.write_str("The window is not ready."),
            Self::InvalidSurface => f.write_str("The window surface is not valid."),
            Self::Unsupported => f.write_str("The compositor does not support drag and drop."),
            Self::Closed => f.write_str("The connection to the compositor is closed."),
            Self::Timeout => f.write_str("The compositor did not answer in time."),
            Self::CalledFromCallback => {
                f.write_str("This cannot be called from the drag and drop event handler.")
            }
            Self::NoButtonHeld => f.write_str("No mouse button is held on this window."),
            Self::NothingToDrag => f.write_str("There are no files to drag."),
            Self::NoActions => f.write_str("No action is allowed for this drag."),
            Self::RelativePath(path) => {
                write!(f, "The path {} is not absolute.", path.display())
            }
            Self::InvalidIcon => f.write_str("The drag image has an invalid size."),
            Self::Io(message) => write!(f, "Drag and drop failed: {message}."),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_is_a_sentence() {
        let all = [
            Error::NotWayland,
            Error::HandleUnavailable,
            Error::InvalidSurface,
            Error::Unsupported,
            Error::Closed,
            Error::Timeout,
            Error::CalledFromCallback,
            Error::NoButtonHeld,
            Error::NothingToDrag,
            Error::NoActions,
            Error::RelativePath("a/b".into()),
            Error::InvalidIcon,
            Error::from(io::Error::other("no space")),
        ];
        for error in all {
            let text = error.to_string();
            assert!(text.ends_with('.'), "{text}");
            assert!(text.chars().next().is_some_and(char::is_uppercase));
        }
        assert_eq!(
            Error::RelativePath("a/b".into()).to_string(),
            "The path a/b is not absolute."
        );
        assert_eq!(
            Error::from(io::Error::other("no space")).to_string(),
            "Drag and drop failed: no space."
        );
    }
}
