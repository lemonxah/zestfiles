use crate::{IoContext, Result};
use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SAME_ARRIVAL: Duration = Duration::from_secs(10);
const KEPT: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hints {
    pub ignored: bool,
    pub manual: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrivals {
    pub claims: Option<PathBuf>,
    pub blocks: PathBuf,
    pub udev: PathBuf,
}

impl Arrivals {
    pub fn system() -> Self {
        Self {
            claims: std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|folder| folder.is_absolute())
                .map(|folder| folder.join("zestfiles/drives")),
            blocks: "/sys/class/block".into(),
            udev: "/run/udev/data".into(),
        }
    }

    pub fn within(root: &Path) -> Self {
        Self {
            claims: Some(root.join("claims/drives")),
            blocks: root.join("block"),
            udev: root.join("udev"),
        }
    }

    fn block(&self, node: &Path) -> Option<PathBuf> {
        let real = fs::canonicalize(node).unwrap_or_else(|_| node.to_path_buf());
        [real.as_path(), node]
            .into_iter()
            .filter(|node| node.is_absolute())
            .filter_map(|node| Some(self.blocks.join(node.file_name()?)))
            .find(|block| block.is_dir())
    }

    pub fn hints(&self, node: &Path) -> Hints {
        let text = self
            .block(node)
            .and_then(|block| fs::read_to_string(block.join("dev")).ok())
            .and_then(|number| fs::read(self.udev.join(format!("b{}", number.trim()))).ok())
            .unwrap_or_default();
        let value = |name: &str| {
            String::from_utf8_lossy(&text)
                .lines()
                .filter_map(|line| line.strip_prefix("E:")?.split_once('='))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value == "1" || value.eq_ignore_ascii_case("true"))
        };
        Hints {
            ignored: value("UDISKS_IGNORE") == Some(true),
            manual: value("UDISKS_AUTO") == Some(false),
        }
    }

    fn sequence(&self, drive: &Path) -> Option<u64> {
        fs::read_to_string(self.block(drive)?.join("diskseq"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    pub fn claim(&self, drive: &Path, now: SystemTime) -> Result<bool> {
        let Some(file) = &self.claims else {
            return Ok(true);
        };
        if let Some(folder) = file.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(folder)
                .at(folder)?;
        }
        let mut claims = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(file)
            .at(file)?;
        claims.lock().at(file)?;
        let mut bytes = Vec::new();
        claims.read_to_end(&mut bytes).at(file)?;
        let text = String::from_utf8_lossy(&bytes);

        let name = percent_encode(drive.as_os_str().as_bytes(), NON_ALPHANUMERIC).to_string();
        let sequence = self.sequence(drive);
        let key = sequence.map_or_else(|| name.clone(), |number| format!("{name}#{number}"));
        let now = millis(now);
        let taken = text
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(_, known)| *known == key)
            .filter_map(|(time, _)| time.parse::<u64>().ok())
            .any(|time| sequence.is_some() || now.abs_diff(time) < SAME_ARRIVAL.as_millis() as u64);
        if taken {
            return Ok(false);
        }
        let mut lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
        let extra = lines.len().saturating_sub(KEPT - 1);
        lines.drain(..extra);
        let claim = format!("{now} {key}");
        lines.push(&claim);
        let text = lines.join("\n") + "\n";
        claims.seek(SeekFrom::Start(0)).at(file)?;
        claims.set_len(0).at(file)?;
        claims.write_all(text.as_bytes()).at(file)?;
        Ok(true)
    }
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use tempfile::{TempDir, tempdir};

    fn put(root: &Path, name: &str, number: &str, sequence: Option<u64>, properties: &str) {
        let block = root.join("block").join(name);
        fs::create_dir_all(&block).unwrap();
        fs::create_dir_all(root.join("udev")).unwrap();
        fs::write(block.join("dev"), format!("{number}\n")).unwrap();
        if let Some(sequence) = sequence {
            fs::write(block.join("diskseq"), format!("{sequence}\n")).unwrap();
        }
        fs::write(root.join("udev").join(format!("b{number}")), properties).unwrap();
    }

    fn place() -> (TempDir, Arrivals) {
        let root = tempdir().unwrap();
        let arrivals = Arrivals::within(root.path());
        (root, arrivals)
    }

    #[test]
    fn hints_come_from_the_device_database() {
        let (root, arrivals) = place();
        let cases = [
            (
                "sdx1",
                "8:101",
                "S:disk/x\nE:UDISKS_IGNORE=1\n",
                true,
                false,
            ),
            ("sdx2", "8:102", "E:UDISKS_IGNORE=0\n", false, false),
            ("sdx3", "8:103", "E:UDISKS_AUTO=0\nE:ID=é\n", false, true),
            (
                "sdx4",
                "8:104",
                "E:UDISKS_IGNORE=True\nE:UDISKS_AUTO=1\n",
                true,
                false,
            ),
            (
                "sdx5",
                "8:105",
                "E:OTHER_UDISKS_IGNORE=1\nUDISKS_IGNORE=1\n",
                false,
                false,
            ),
        ];
        for (name, number, properties, ignored, manual) in cases {
            put(root.path(), name, number, None, properties);
            assert_eq!(
                arrivals.hints(&Path::new("/dev").join(name)),
                Hints { ignored, manual },
                "{name}"
            );
        }
        assert_eq!(arrivals.hints(Path::new("/dev/missing")), Hints::default());
        assert_eq!(arrivals.hints(Path::new("mtp://sdx1")), Hints::default());
    }

    #[test]
    fn a_drive_is_claimed_once_for_each_connection() {
        let (root, arrivals) = place();
        let drive = Path::new("/dev/sdx");
        put(root.path(), "sdx", "8:100", Some(41), "");
        let now = SystemTime::now();
        assert!(arrivals.claim(drive, now).unwrap());
        assert!(!arrivals.claim(drive, now).unwrap());
        let later = now + Duration::from_secs(90_000);
        assert!(!arrivals.clone().claim(drive, later).unwrap());
        put(root.path(), "sdy", "8:110", Some(42), "");
        assert!(arrivals.claim(Path::new("/dev/sdy"), now).unwrap());
        put(root.path(), "sdx", "8:100", Some(43), "");
        assert!(arrivals.claim(drive, now).unwrap());
        assert!(!arrivals.claim(drive, now).unwrap());
    }

    #[test]
    fn a_drive_without_a_number_can_come_back_after_a_while() {
        let (_root, arrivals) = place();
        let phone = Path::new("mtp://Google Pixel\n1/");
        let now = SystemTime::now();
        assert!(arrivals.claim(phone, now).unwrap());
        assert!(!arrivals.claim(phone, now + Duration::from_secs(5)).unwrap());
        assert!(
            arrivals
                .claim(phone, now + Duration::from_secs(11))
                .unwrap()
        );
    }

    #[test]
    fn only_one_of_many_windows_gets_the_drive() {
        let (root, arrivals) = place();
        put(root.path(), "sdx", "8:100", Some(7), "");
        let won: usize = thread::scope(|scope| {
            let windows: Vec<_> = (0..16)
                .map(|_| scope.spawn(|| arrivals.claim(Path::new("/dev/sdx"), SystemTime::now())))
                .collect();
            windows
                .into_iter()
                .map(|window| usize::from(window.join().unwrap().unwrap()))
                .sum()
        });
        assert_eq!(won, 1);
    }

    #[test]
    fn the_list_of_claims_stays_short_and_survives_damage() {
        let (root, arrivals) = place();
        let file = arrivals.claims.clone().unwrap();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, b"\xff\xfe nonsense\n\nx y z\n").unwrap();
        for number in 0..KEPT as u64 + 20 {
            put(root.path(), "sdx", "8:100", Some(number), "");
            assert!(arrivals.claim(Path::new("/dev/sdx"), UNIX_EPOCH).unwrap());
        }
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().count(), KEPT);
        assert!(!arrivals.claim(Path::new("/dev/sdx"), UNIX_EPOCH).unwrap());
    }

    #[test]
    fn without_a_folder_for_claims_every_window_gets_the_drive() {
        let (_root, arrivals) = place();
        let arrivals = Arrivals {
            claims: None,
            ..arrivals
        };
        for _ in 0..2 {
            assert!(
                arrivals
                    .claim(Path::new("/dev/sdx"), SystemTime::now())
                    .unwrap()
            );
        }
    }
}
