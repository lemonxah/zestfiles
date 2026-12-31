use rustix::ioctl::{Opcode, Updater, ioctl, opcode};
use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const GROUP: u8 = 0x94;
const NAME: usize = 256;
const PATH: usize = 4080 - NAME;
const MOST: usize = 255;

pub(super) type Uuid = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Time {
    seconds: u64,
    nanoseconds: u32,
}

#[repr(C)]
struct Info {
    id: u64,
    name: [u8; NAME],
    parent_id: u64,
    folder: u64,
    generation: u64,
    flags: u64,
    uuid: Uuid,
    parent: Uuid,
    received: Uuid,
    transactions: [u64; 4],
    changed: Time,
    made: Time,
    sent: Time,
    arrived: Time,
    reserved: [u64; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Reference {
    id: u64,
    folder: u64,
}

#[repr(C)]
struct References {
    least: u64,
    found: [Reference; MOST],
    number: u8,
    reserved: [u8; 7],
}

#[repr(C)]
struct Place {
    folder: u64,
    id: u64,
    name: [u8; NAME],
    path: [u8; PATH],
}

const INFO: Opcode = opcode::read::<Info>(GROUP, 60);
const REFERENCES: Opcode = opcode::read_write::<References>(GROUP, 61);
const PLACE: Opcode = opcode::read_write::<Place>(GROUP, 62);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Subvolume {
    pub(super) id: u64,
    pub(super) uuid: Uuid,
    pub(super) parent: Uuid,
    pub(super) made: SystemTime,
}

pub(super) fn about(folder: BorrowedFd<'_>) -> io::Result<Subvolume> {
    let mut info = Info {
        id: 0,
        name: [0; NAME],
        parent_id: 0,
        folder: 0,
        generation: 0,
        flags: 0,
        uuid: Uuid::default(),
        parent: Uuid::default(),
        received: Uuid::default(),
        transactions: [0; 4],
        changed: Time::default(),
        made: Time::default(),
        sent: Time::default(),
        arrived: Time::default(),
        reserved: [0; 8],
    };
    unsafe { ioctl(folder, Updater::<INFO, Info>::new(&mut info)) }?;
    let made = Duration::new(info.made.seconds, info.made.nanoseconds.min(999_999_999));
    Ok(Subvolume {
        id: info.id,
        uuid: info.uuid,
        parent: info.parent,
        made: SystemTime::UNIX_EPOCH
            .checked_add(made)
            .unwrap_or(SystemTime::UNIX_EPOCH),
    })
}

fn text(bytes: &[u8]) -> OsString {
    let end = bytes.iter().position(|byte| *byte == 0);
    OsString::from_vec(bytes[..end.unwrap_or(bytes.len())].to_vec())
}

fn place(top: BorrowedFd<'_>, reference: Reference) -> io::Result<PathBuf> {
    let mut place = Place {
        folder: reference.folder,
        id: reference.id,
        name: [0; NAME],
        path: [0; PATH],
    };
    unsafe { ioctl(top, Updater::<PLACE, Place>::new(&mut place)) }?;
    Ok(PathBuf::from(text(&place.path)).join(text(&place.name)))
}

#[derive(Default)]
pub(super) struct Inside {
    pub(super) places: Vec<(u64, PathBuf)>,
    pub(super) closed: usize,
}

pub(super) fn inside(top: &impl AsFd) -> io::Result<Inside> {
    let top = top.as_fd();
    let mut inside = Inside::default();
    let mut least = 0;
    loop {
        let mut references = References {
            least,
            found: [Reference::default(); MOST],
            number: 0,
            reserved: [0; 7],
        };
        let answer = unsafe { ioctl(top, Updater::<REFERENCES, References>::new(&mut references)) };
        let more = match answer {
            Ok(()) => false,
            Err(rustix::io::Errno::OVERFLOW) => true,
            Err(error) => return Err(error.into()),
        };
        for reference in &references.found[..usize::from(references.number)] {
            match place(top, *reference) {
                Ok(path) => inside.places.push((reference.id, path)),
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => inside.closed += 1,
                Err(_) => {}
            }
        }
        if !more || references.least <= least {
            return Ok(inside);
        }
        least = references.least;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_requests_have_the_size_the_kernel_expects() {
        assert_eq!(size_of::<Info>(), 504);
        assert_eq!(size_of::<References>(), 4096);
        assert_eq!(size_of::<Place>(), 4096);
        assert_eq!(text(b"home\0\0"), "home");
        assert_eq!(text(b"home"), "home");
    }

    #[test]
    fn another_file_system_gives_an_error() {
        let folder = std::fs::File::open("/proc").unwrap();
        assert!(about(folder.as_fd()).is_err());
        assert!(inside(&folder).is_err());
    }
}
