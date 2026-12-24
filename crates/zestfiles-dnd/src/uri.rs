use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode, percent_encode};

const ESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

pub fn encode(paths: &[PathBuf]) -> Vec<u8> {
    let mut list = Vec::new();
    for path in paths {
        list.extend_from_slice(b"file://");
        for part in percent_encode(path.as_os_str().as_bytes(), ESCAPED) {
            list.extend_from_slice(part.as_bytes());
        }
        list.extend_from_slice(b"\r\n");
    }
    list
}

pub fn decode(list: &[u8], hostname: &[u8]) -> Vec<PathBuf> {
    list.split(|byte| matches!(byte, b'\n' | b'\r' | 0))
        .filter_map(|line| decode_line(line.trim_ascii(), hostname))
        .collect()
}

fn decode_line(line: &[u8], hostname: &[u8]) -> Option<PathBuf> {
    let (scheme, rest) = line.split_at_checked(5)?;
    if !scheme.eq_ignore_ascii_case(b"file:") {
        return None;
    }
    let path = match rest.strip_prefix(b"//") {
        Some(rest) => {
            let slash = rest.iter().position(|byte| *byte == b'/')?;
            let (host, path) = rest.split_at(slash);
            let local = host.is_empty()
                || host.eq_ignore_ascii_case(b"localhost")
                || host.eq_ignore_ascii_case(hostname);
            local.then_some(path)?
        }
        None => rest,
    };
    let bytes: Vec<u8> = percent_decode(path).collect();
    let path = PathBuf::from(OsString::from_vec(bytes));
    let valid = path.is_absolute() && !path.as_os_str().as_bytes().contains(&0);
    valid.then_some(path)
}

pub fn plain(paths: &[PathBuf]) -> Vec<u8> {
    let lines: Vec<_> = paths
        .iter()
        .map(|path: &PathBuf| Path::to_string_lossy(path))
        .collect();
    lines.join("\n").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(bytes: &[u8]) -> PathBuf {
        PathBuf::from(OsString::from_vec(bytes.to_vec()))
    }

    fn decoded(list: &[u8]) -> Vec<PathBuf> {
        decode(list, b"box")
    }

    #[test]
    fn encodes_with_crlf_after_every_line() {
        let list = encode(&[path(b"/a"), path(b"/b c")]);
        assert_eq!(list, b"file:///a\r\nfile:///b%20c\r\n");
    }

    #[test]
    fn encodes_reserved_and_raw_bytes() {
        let list = encode(&[path(b"/x/a#b?c%d\n\xff'\"-_.~")]);
        assert_eq!(list, b"file:///x/a%23b%3Fc%25d%0A%FF%27%22-_.~\r\n");
    }

    #[test]
    fn round_trips_every_byte_a_name_can_hold() {
        let mut name = b"/".to_vec();
        name.extend((1..=255u8).filter(|byte| *byte != b'/'));
        let paths = vec![path(&name), path(b"/-leading dash"), path(b"/ ")];
        assert_eq!(decoded(&encode(&paths)), paths);
    }

    #[test]
    fn accepts_the_local_host_forms() {
        let list = b"file:///a\r\nfile://localhost/b\r\nfile://BOX/c\r\nfile:/d\r\nFILE:///e";
        assert_eq!(
            decoded(list),
            ["/a", "/b", "/c", "/d", "/e"].map(PathBuf::from)
        );
    }

    #[test]
    fn ignores_what_is_not_a_local_file() {
        let list = b"# file:///comment\r\nhttps://example.org/x\r\nfile://other/x\r\nfile:rel\r\n\
            file://nohostpath\r\nsmb://host/x\r\n\r\nfile\r\n/plain/path\r\nfile:///nul%00x";
        assert_eq!(decoded(list), Vec::<PathBuf>::new());
    }

    #[test]
    fn tolerates_bare_newlines_trailing_nul_and_padding() {
        assert_eq!(
            decoded(b"file:///a\nfile:///b \r\n\0"),
            ["/a", "/b"].map(PathBuf::from)
        );
    }

    #[test]
    fn keeps_unencoded_and_broken_escapes_as_they_are() {
        assert_eq!(
            decoded("file:///100%\r\nfile:///a%zz#b?c\r\nfile:///ü".as_bytes()),
            ["/100%", "/a%zz#b?c", "/ü"].map(PathBuf::from)
        );
    }

    #[test]
    fn decodes_empty_input_to_nothing() {
        assert_eq!(decoded(b""), Vec::<PathBuf>::new());
    }

    #[test]
    fn plain_text_has_one_path_per_line() {
        assert_eq!(plain(&[path(b"/a b"), path(b"/c")]), b"/a b\n/c");
        assert_eq!(plain(&[path(b"/\xff")]), "/\u{fffd}".as_bytes());
    }
}
