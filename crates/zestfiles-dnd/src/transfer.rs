use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::pipe::{PipeFlags, pipe_with};

const CHUNK: usize = 64 * 1024;
const CHUNKS_PER_TURN: usize = 16;
pub const READ_LIMIT: usize = 64 * 1024 * 1024;
pub const READ_TIMEOUT: Duration = Duration::from_secs(3);
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

pub enum Progress<T> {
    Pending,
    Done(T),
}

pub struct Reader {
    file: File,
    data: Vec<u8>,
    limit: usize,
    timeout: Duration,
    deadline: Instant,
}

impl Reader {
    pub fn open() -> io::Result<(Self, OwnedFd)> {
        let (read, write) = pipe_with(PipeFlags::CLOEXEC)?;
        Ok((Self::new(read, READ_LIMIT, READ_TIMEOUT)?, write))
    }

    fn new(fd: OwnedFd, limit: usize, timeout: Duration) -> io::Result<Self> {
        set_nonblocking(fd.as_fd())?;
        Ok(Self {
            file: File::from(fd),
            data: Vec::new(),
            limit,
            timeout,
            deadline: Instant::now() + timeout,
        })
    }

    pub fn advance(&mut self) -> io::Result<Progress<Vec<u8>>> {
        let mut chunk = [0; CHUNK];
        for _ in 0..CHUNKS_PER_TURN {
            match self.file.read(&mut chunk) {
                Ok(0) => return Ok(Progress::Done(std::mem::take(&mut self.data))),
                Ok(count) => {
                    if self.data.len() + count > self.limit {
                        return Err(io::Error::other("too much data was sent"));
                    }
                    self.data.extend_from_slice(&chunk[..count]);
                    self.deadline = Instant::now() + self.timeout;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Progress::Pending)
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }
}

impl AsFd for Reader {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

pub struct Writer {
    file: File,
    data: Arc<[u8]>,
    written: usize,
    timeout: Duration,
    deadline: Instant,
}

impl Writer {
    pub fn new(fd: OwnedFd, data: Arc<[u8]>) -> io::Result<Self> {
        Self::with_timeout(fd, data, WRITE_TIMEOUT)
    }

    fn with_timeout(fd: OwnedFd, data: Arc<[u8]>, timeout: Duration) -> io::Result<Self> {
        set_nonblocking(fd.as_fd())?;
        Ok(Self {
            file: File::from(fd),
            data,
            written: 0,
            timeout,
            deadline: Instant::now() + timeout,
        })
    }

    pub fn advance(&mut self) -> io::Result<Progress<()>> {
        for _ in 0..CHUNKS_PER_TURN {
            let rest = &self.data[self.written..];
            if rest.is_empty() {
                return Ok(Progress::Done(()));
            }
            match self.file.write(&rest[..rest.len().min(CHUNK)]) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(count) => {
                    self.written += count;
                    self.deadline = Instant::now() + self.timeout;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Progress::Pending)
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }
}

impl AsFd for Writer {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

fn set_nonblocking(fd: BorrowedFd<'_>) -> io::Result<()> {
    let flags = fcntl_getfl(fd)?;
    fcntl_setfl(fd, flags | OFlags::NONBLOCK)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending<T>(progress: io::Result<Progress<T>>) -> bool {
        matches!(progress, Ok(Progress::Pending))
    }

    #[test]
    fn reads_until_the_writer_closes() {
        let (mut reader, write) = Reader::open().unwrap();
        let mut write = File::from(write);
        assert!(pending(reader.advance()));
        write.write_all(b"one ").unwrap();
        assert!(pending(reader.advance()));
        write.write_all(b"two").unwrap();
        drop(write);
        match reader.advance().unwrap() {
            Progress::Done(data) => assert_eq!(data, b"one two"),
            Progress::Pending => panic!("not finished"),
        }
    }

    #[test]
    fn data_moves_the_read_deadline() {
        let (mut reader, write) = Reader::open().unwrap();
        let first = reader.deadline();
        std::thread::sleep(Duration::from_millis(2));
        assert!(pending(reader.advance()));
        assert_eq!(reader.deadline(), first);
        File::from(write.try_clone().unwrap())
            .write_all(b"x")
            .unwrap();
        assert!(pending(reader.advance()));
        assert!(reader.deadline() > first);
    }

    #[test]
    fn refuses_more_than_the_limit() {
        let (read, write) = pipe_with(PipeFlags::CLOEXEC).unwrap();
        let mut reader = Reader::new(read, 4, READ_TIMEOUT).unwrap();
        File::from(write).write_all(b"12345").unwrap();
        assert!(reader.advance().is_err());
    }

    #[test]
    fn a_large_write_continues_after_the_pipe_was_full() {
        let data: Arc<[u8]> = (0..300_000u32).map(|value| value as u8).collect();
        let (mut reader, write) = Reader::open().unwrap();
        let mut writer = Some(Writer::new(write, data.clone()).unwrap());
        assert!(pending(writer.as_mut().unwrap().advance()));
        loop {
            if let Some(active) = &mut writer
                && let Progress::Done(()) = active.advance().unwrap()
            {
                writer = None;
            }
            if let Progress::Done(read) = reader.advance().unwrap() {
                assert_eq!(read[..], data[..]);
                break;
            }
        }
    }

    #[test]
    fn writing_nothing_finishes_at_once() {
        let (_reader, write) = Reader::open().unwrap();
        let mut writer = Writer::new(write, Arc::from([])).unwrap();
        assert!(matches!(writer.advance(), Ok(Progress::Done(()))));
    }

    #[test]
    fn writing_to_a_closed_pipe_fails() {
        let (reader, write) = Reader::open().unwrap();
        drop(reader);
        let mut writer = Writer::new(write, Arc::from(*b"data")).unwrap();
        assert!(writer.advance().is_err());
    }

    #[test]
    fn write_deadline_follows_the_timeout() {
        let (_reader, write) = Reader::open().unwrap();
        let writer =
            Writer::with_timeout(write, Arc::from(*b"data"), Duration::from_millis(1)).unwrap();
        assert!(writer.deadline() <= Instant::now() + Duration::from_millis(1));
    }
}
