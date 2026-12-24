pub use zestfiles_dnd::Clipboard;

#[cfg(test)]
mod tests {
    #[test]
    fn the_toolkit_clipboard_uses_this_crate() {
        let mut clipboard = unsafe { clipboard_wayland::Clipboard::connect(std::ptr::null_mut()) };
        let closed = "The connection to the compositor is closed.";
        assert_eq!(clipboard.read().unwrap_err().to_string(), closed);
        assert_eq!(clipboard.read_primary().unwrap_err().to_string(), closed);
        assert!(clipboard.write("text".into()).is_ok());
        assert!(clipboard.write_primary("text".into()).is_ok());
    }
}
