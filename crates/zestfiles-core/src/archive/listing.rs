use super::tool::{self, Failure, Tools};
use super::{Format, Item, Listing, names, zip};
use crate::entry::display_name;
use crate::process::{self, Limits, Output};
use crate::{Control, Error, IoContext, Result};
use chrono::{Local, NaiveDateTime, TimeZone};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::SystemTime;

const PROBE_LIMIT: u64 = 256 << 20;
const LISTING_MEMORY: u64 = 4 << 30;
const NO_MEMORY: [&str; 2] = ["Out of memory", "allocate required memory"];
pub(super) const BOOT_FOLDER: &str = "[BOOT]";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Details {
    pub(super) items: Vec<Item>,
    pub(super) encrypted: Vec<(String, u64)>,
    pub(super) charset: Option<&'static str>,
    pub(super) needs_seven_zip: bool,
    pub(super) only_seven_zip: bool,
}

impl Details {
    pub(super) fn total(&self) -> u64 {
        self.items
            .iter()
            .fold(0, |total, item| total.saturating_add(item.size))
    }
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut result = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let code = (bytes[index] == b'\\')
            .then(|| bytes.get(index + 1..index + 4))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match code {
            Some(code) => {
                result.push(code);
                index += 4;
            }
            None => {
                result.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&result).into_owned()
}

fn mtree_time(text: &str) -> Option<SystemTime> {
    let (seconds, nanoseconds) = text.split_once('.').unwrap_or((text, "0"));
    let nanoseconds: u32 = nanoseconds.parse().ok()?;
    tool::unix_time(seconds.parse().ok()?, nanoseconds.min(999_999_999))
}

fn parse_mtree(text: &str) -> Vec<Item> {
    text.lines()
        .filter(|line| !line.starts_with(['#', '/']))
        .filter_map(|line| {
            let mut words = line.split(' ');
            let path = unescape(words.next()?);
            let path = path.strip_prefix("./").unwrap_or(&path).to_string();
            if path.is_empty() || path == "." {
                return None;
            }
            let mut item = Item {
                path,
                size: 0,
                modified: None,
                is_dir: false,
            };
            for word in words {
                match word.split_once('=') {
                    Some(("size", value)) => item.size = value.parse().unwrap_or(0),
                    Some(("time", value)) => item.modified = mtree_time(value),
                    Some(("type", value)) => item.is_dir = value == "dir",
                    _ => {}
                }
            }
            Some(item)
        })
        .collect()
}

fn local_time(text: &str) -> Option<SystemTime> {
    let moment = NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M:%S%.f").ok()?;
    Some(Local.from_local_datetime(&moment).earliest()?.into())
}

fn parse_seven_zip(text: &str) -> Details {
    let mut details = Details::default();
    let mut lines = text.lines().skip_while(|line| *line != "----------");
    lines.next();
    let mut fresh = true;
    let mut encrypted = Vec::new();
    for line in lines {
        if line.is_empty() {
            fresh = true;
            continue;
        }
        let Some((key, value)) = line.split_once(" =") else {
            continue;
        };
        let value = value.strip_prefix(' ').unwrap_or(value);
        if key == "Path" && fresh {
            details.items.push(Item {
                path: value.to_string(),
                size: 0,
                modified: None,
                is_dir: false,
            });
            encrypted.push(false);
        }
        fresh = false;
        let (Some(item), Some(encrypted)) = (details.items.last_mut(), encrypted.last_mut()) else {
            continue;
        };
        match key {
            "Folder" => item.is_dir |= value == "+",
            "Attributes" => item.is_dir |= value.starts_with('D'),
            "Size" => item.size = value.parse().unwrap_or(0),
            "Modified" => item.modified = local_time(value),
            "Encrypted" => *encrypted = value == "+",
            _ => {}
        }
    }
    for (item, encrypted) in details.items.iter().zip(encrypted) {
        if encrypted {
            details.encrypted.push((item.path.clone(), item.size));
        }
    }
    let boot = format!("{BOOT_FOLDER}/");
    details
        .items
        .retain(|item| item.path != BOOT_FOLDER && !item.path.starts_with(&boot));
    details
}

fn parse_unrar(text: &str) -> Details {
    let mut details = Details::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(": ") else {
            continue;
        };
        let key = key.trim();
        if key == "Name" {
            details.items.push(Item {
                path: value.to_string(),
                size: 0,
                modified: None,
                is_dir: false,
            });
            continue;
        }
        let Some(item) = details.items.last_mut() else {
            continue;
        };
        match key {
            "Type" => item.is_dir = value.trim() == "Directory",
            "Size" => item.size = value.trim().parse().unwrap_or(0),
            "mtime" => item.modified = local_time(&value.replace(',', ".")),
            "Flags" if value.contains("encrypted") => {
                let encrypted = (item.path.clone(), item.size);
                details.encrypted.push(encrypted);
            }
            _ => {}
        }
    }
    details
}

pub(super) fn password_input(password: Option<&str>) -> Option<Vec<u8>> {
    password.map(|password| format!("{password}\n").into_bytes())
}

fn run(
    command: &mut Command,
    path: &Path,
    password: Option<&str>,
    control: &Control,
) -> Result<Output> {
    let input = password_input(password);
    let output = process::capture(command, input.as_deref(), control)?;
    if output.success {
        return Ok(output);
    }
    Err(failure(command, path, password, &output))
}

fn failure(command: &Command, path: &Path, password: Option<&str>, output: &Output) -> Error {
    Failure {
        program: &display_name(Path::new(command.get_program())),
        archive: &display_name(path),
        folder: path,
        has_password: password.is_some(),
        creating: false,
    }
    .describe(output)
}

fn print_items(
    command: &mut Command,
    path: &Path,
    password: Option<&str>,
    control: &Control,
) -> Result<String> {
    let limits = Limits {
        memory: Some(LISTING_MEMORY),
        ..Limits::default()
    };
    let input = password_input(password);
    let output = process::capture_within(command, input.as_deref(), control, limits)?;
    if output.success {
        return Ok(output.stdout_text());
    }
    let message = output.stderr_text();
    if output.cut || NO_MEMORY.iter().any(|text| message.contains(text)) {
        return Err(Error::Invalid(format!(
            "{} has too many items to be listed",
            display_name(path)
        )));
    }
    Err(failure(command, path, password, &output))
}

pub(super) fn refuse_text(tools: &Tools, path: &Path, control: &Control) -> Result<()> {
    let mut command = tool::command(tools.bsdtar()?);
    command.arg("-tvvqf").arg(path).arg("*");
    let limits = Limits {
        memory: Some(LISTING_MEMORY),
        ..Limits::default()
    };
    let output = process::capture_within(&mut command, None, control, limits)?;
    let text = output
        .stdout_text()
        .lines()
        .any(|line| line.starts_with("Archive Format: mtree"));
    if text {
        return Err(Error::Invalid(format!(
            "{} is not an archive that can be opened",
            display_name(path)
        )));
    }
    Ok(())
}

fn with_bsdtar(tools: &Tools, path: &Path, control: &Control) -> Result<Details> {
    refuse_text(tools, path, control)?;
    let mut command = tool::command(tools.bsdtar()?);
    let mut source = std::ffi::OsString::from("@");
    source.push(path);
    command
        .args(["-cf", "-", "--format=mtree"])
        .args(["--options", "!all,type,size,time"])
        .arg(source);
    let text = print_items(&mut command, path, None, control)?;
    Ok(Details {
        items: parse_mtree(&text),
        ..Details::default()
    })
}

fn with_seven_zip(
    tools: &Tools,
    path: &Path,
    password: Option<&str>,
    control: &Control,
) -> Result<Details> {
    let mut command = tool::command(tools.seven_zip()?);
    command.args(["l", "-slt", "-spd", "--"]).arg(path);
    let text = print_items(&mut command, path, password, control)?;
    Ok(parse_seven_zip(&text))
}

fn with_unrar(
    tools: &Tools,
    path: &Path,
    password: Option<&str>,
    control: &Control,
) -> Result<Details> {
    let mut command = tool::command(tools.unrar()?);
    command
        .args(["lt", if password.is_some() { "-p" } else { "-p-" }, "--"])
        .arg(path);
    let text = print_items(&mut command, path, password, control)?;
    let refused = text.lines().any(|line| {
        line.ends_with(" is not RAR archive") && !line.trim_start().starts_with("Name: ")
    });
    if refused {
        return Err(Error::Invalid(format!(
            "{} is damaged or incomplete",
            display_name(path)
        )));
    }
    Ok(parse_unrar(&text))
}

fn stream(path: &Path, format: Format, control: &Control) -> Result<Details> {
    let script = "exec 3>&1; code=$( { { \"$@\"; echo $? >&4; } | wc -c >&3; } 4>&1 ); exec 3>&-; \
                  exit \"$code\"";
    let mut command = tool::stream_command(format, script, path)?;
    let output = process::capture(&mut command, None, control)?;
    if !stream_succeeded(format, &output) {
        let program = tool::stream_program(format).map_or("sh", |(name, _)| name);
        return Err(Failure {
            program,
            archive: &display_name(path),
            folder: path,
            has_password: false,
            creating: false,
        }
        .describe(&output));
    }
    Ok(Details {
        items: vec![Item {
            path: names::stem(path).to_string_lossy().into_owned(),
            size: output.stdout_text().trim().parse().unwrap_or(0),
            modified: fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok(),
            is_dir: false,
        }],
        ..Details::default()
    })
}

pub(super) fn stream_succeeded(format: Format, output: &Output) -> bool {
    output.success
        || (format == Format::Gz
            && output.code == Some(2)
            && output.stderr_text().contains("ignored"))
}

fn from_zip(entries: &[zip::Entry], tools: &Tools, control: &Control) -> Details {
    let charset = zip::charset(entries, control);
    let items: Vec<Item> = zip::display_names(entries, charset, control)
        .into_iter()
        .zip(entries)
        .map(|(path, entry)| Item {
            path,
            size: if entry.is_dir { 0 } else { entry.size },
            modified: entry.modified,
            is_dir: entry.is_dir,
        })
        .collect();
    let encrypted = items
        .iter()
        .zip(entries)
        .filter(|(_, entry)| entry.encrypted)
        .map(|(item, _)| (item.path.clone(), item.size))
        .collect();
    Details {
        items,
        encrypted,
        charset,
        needs_seven_zip: zip::needs_seven_zip(tools, entries),
        only_seven_zip: false,
    }
}

fn worth_another_try(error: &Error) -> bool {
    matches!(
        error,
        Error::Invalid(_) | Error::Command { .. } | Error::MissingProgram(_)
    )
}

pub(super) fn details(
    path: &Path,
    format: Format,
    tools: &Tools,
    password: Option<&str>,
    control: &Control,
) -> Result<Details> {
    if tool::stream_program(format).is_some() {
        return stream(path, format, control);
    }
    if matches!(format, Format::Zip | Format::Jar)
        && !names::is_split(path)
        && let Some(entries) = zip::read(path)
    {
        let details = from_zip(&entries, tools, control);
        return control.check().map(|()| details);
    }
    if matches!(format, Format::Zip | Format::Jar) {
        return with_seven_zip(tools, path, password, control).map(|details| Details {
            only_seven_zip: true,
            ..details
        });
    }
    if !matches!(
        format,
        Format::SevenZip | Format::Rar | Format::Iso | Format::Cab
    ) {
        return with_bsdtar(tools, path, control);
    }
    let error = match with_seven_zip(tools, path, password, control) {
        Err(error) if worth_another_try(&error) => error,
        result => return result,
    };
    let second = match format {
        Format::Rar if tools.unrar.is_none() => return Err(error),
        Format::Rar => with_unrar(tools, path, password, control),
        _ => with_bsdtar(tools, path, control),
    };
    second.map_err(|other| {
        if worth_another_try(&other) {
            error
        } else {
            other
        }
    })
}

fn probe(details: &Details, format: Format) -> Option<&str> {
    let simple =
        |name: &str| !name.contains(|letter: char| letter.is_control() || letter == '\u{fffd}');
    let mut candidates = details
        .encrypted
        .iter()
        .filter(|(name, size)| simple(name) && *size <= PROBE_LIMIT);
    let chosen = match format {
        Format::SevenZip => candidates.find(|(_, size)| *size > 0),
        _ => candidates.min_by_key(|(_, size)| *size),
    };
    chosen.map(|(name, _)| name.as_str())
}

pub(super) fn verify(
    path: &Path,
    format: Format,
    details: &Details,
    tools: &Tools,
    password: &str,
    control: &Control,
) -> Result<()> {
    let Some(name) = probe(details, format) else {
        return Ok(());
    };
    let with_unrar = || {
        let mut command = tool::command(tools.unrar()?);
        command.args(["t", "-idq", "-p", "--"]).arg(path).arg(name);
        run(&mut command, path, Some(password), control).map(drop)
    };
    let has_unrar = format == Format::Rar && tools.unrar.is_some();
    if has_unrar && tools.seven_zip.is_none() {
        return with_unrar();
    }
    let mut command = tool::command(tools.seven_zip()?);
    command
        .args(["t", "-spd", "-bso0", "-bsp0"])
        .arg(format!("-i!{name}"))
        .arg("--")
        .arg(path);
    match run(&mut command, path, Some(password), control) {
        Err(error) if has_unrar && worth_another_try(&error) => with_unrar(),
        result => result.map(drop),
    }
}

pub(super) fn inspect(
    path: &Path,
    tools: &Tools,
    password: Option<&str>,
    control: &Control,
) -> Result<Listing> {
    let (path, format) = super::open(path, control)?;
    let details = details(&path, format, tools, password, control)?;
    Ok(Listing {
        encrypted: !details.encrypted.is_empty(),
        items: details.items,
    })
}

pub(super) fn list(
    path: &Path,
    tools: &Tools,
    password: Option<&str>,
    control: &Control,
) -> Result<Vec<Item>> {
    let (path, format) = super::open(path, control)?;
    let details = details(&path, format, tools, password, control)?;
    match password {
        _ if details.encrypted.is_empty() => {}
        None => return Err(Error::PasswordNeeded),
        Some(password) => verify(&path, format, &details, tools, password, control)?,
    }
    Ok(details.items)
}

pub(super) fn readable(path: &Path) -> Result<()> {
    let metadata = fs::metadata(path).at(path)?;
    let problem = if !metadata.is_file() {
        "is not a file"
    } else if metadata.len() == 0 {
        "is empty"
    } else {
        return fs::File::open(path).at(path).map(drop);
    };
    Err(Error::Invalid(format!("{} {problem}", display_name(path))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mtree_output_is_parsed() {
        let text = "#mtree\n\
                    . time=1.0 mode=755 type=dir\n\
                    /set type=file\n\
                    ./dir\\040a time=1700000000.5 type=dir\n\
                    ./dir\\040a/new\\012line\\134x time=-3.0 type=file size=12\n\
                    ./link time=0.0 type=link\n\
                    ./\\303\\274 type=file size=1\n\
                    ./raw\\377 type=file size=x\n";
        let items = parse_mtree(text);
        assert_eq!(items.len(), 5);
        assert_eq!(items[0].path, "dir a");
        assert!(items[0].is_dir);
        assert_eq!(items[0].modified, tool::unix_time(1_700_000_000, 5));
        assert_eq!(items[1].path, "dir a/new\nline\\x");
        assert_eq!(items[1].size, 12);
        assert_eq!(items[1].modified, tool::unix_time(-3, 0));
        assert_eq!(items[3].path, "ü");
        assert_eq!(items[3].modified, None);
        assert_eq!(items[4].path, "raw\u{fffd}");
        assert_eq!(items[4].size, 0);
        assert_eq!(parse_mtree(""), []);
    }

    #[test]
    fn seven_zip_output_is_parsed() {
        let text = "7-Zip\n\n--\nPath = a.7z\nType = 7z\n\n----------\n\
                    Path = dir\nSize = 0\nModified = \nAttributes = D drwxr-xr-x\nEncrypted = -\n\n\
                    Path = dir/a = b\nFolder = -\nSize = 10\nModified = 2024-05-06 07:08:09.5\n\
                    Encrypted = +\nComment = one\nPath = fake\n\n\
                    Path = other\nFolder = +\nSize = \n\n\
                    Path = [BOOT]/Boot-NoEmul.img\nSize = 2048\n\n\
                    Path = last\nSize = 3\n";
        let details = parse_seven_zip(text);
        let paths: Vec<&str> = details
            .items
            .iter()
            .map(|item| item.path.as_str())
            .collect();
        assert_eq!(paths, ["dir", "dir/a = b", "other", "last"]);
        assert!(details.items[0].is_dir && details.items[2].is_dir);
        assert!(!details.items[1].is_dir);
        assert!(details.items[1].modified.is_some());
        assert_eq!(details.items[0].modified, None);
        assert_eq!(details.encrypted, [("dir/a = b".to_string(), 10)]);
        assert_eq!(details.total(), 13);
        assert_eq!(parse_seven_zip("Path = x\n"), Details::default());
    }

    #[test]
    fn unrar_output_is_parsed() {
        let text = "Archive: enc.rar\nDetails: RAR 5\n\n\
                    \x20       Name: secret: one.txt\n        Type: File\n        Size: 10\n\
                    \x20      mtime: 2023-11-15 00:13:20,000000000\n       Flags: encrypted \n\n\
                    \x20       Name: dir\n        Type: Directory\n";
        let details = parse_unrar(text);
        assert_eq!(details.items.len(), 2);
        assert_eq!(details.items[0].path, "secret: one.txt");
        assert_eq!(details.items[0].size, 10);
        assert!(details.items[0].modified.is_some());
        assert!(details.items[1].is_dir);
        assert_eq!(details.encrypted, [("secret: one.txt".to_string(), 10)]);
    }

    #[test]
    fn probes_pick_a_small_plain_entry() {
        let entry = |name: &str, size| (name.to_string(), size);
        let details = Details {
            encrypted: vec![
                entry("empty", 0),
                entry("odd\n", 1),
                entry("large", PROBE_LIMIT + 1),
                entry("nine", 9),
                entry("five", 5),
            ],
            ..Details::default()
        };
        assert_eq!(probe(&details, Format::Zip), Some("empty"));
        assert_eq!(probe(&details, Format::SevenZip), Some("nine"));
        assert_eq!(probe(&Details::default(), Format::Zip), None);
    }

    #[test]
    fn totals_do_not_overflow() {
        let item = Item {
            path: "a".into(),
            size: u64::MAX,
            modified: None,
            is_dir: false,
        };
        let details = Details {
            items: vec![item.clone(), item],
            ..Details::default()
        };
        assert_eq!(details.total(), u64::MAX);
    }

    #[test]
    fn broken_escapes_are_kept_as_text() {
        assert_eq!(unescape("a\\0"), "a\\0");
        assert_eq!(unescape("a\\999"), "a\\999");
        assert_eq!(unescape("é\\040é"), "é é");
    }

    #[test]
    fn damaged_lists_are_read_without_a_crash() {
        let mtree = "#mtree\n. type=dir\n/set type=file\n\
                     ./a\\040b/c time=-1.5 type=file size=12\n./\\377 size=x time=1.\n";
        let seven_zip = "Path = a.7z\n----------\nPath = a/b\nFolder = -\nSize = 5\n\
                         Modified = 2024-01-02 03:04:05.123\nEncrypted = +\n\nPath = [BOOT]/x\n\
                         Attributes = D\n";
        let unrar = "        Name: a b\n        Type: File\n        Size: 12\n\
                     mtime: 2024-01-02 03:04:05,000\n       Flags: encrypted\n";
        crate::damage::damaged_text(&[mtree, seven_zip, unrar], 5000, |text| {
            for item in parse_mtree(text) {
                assert!(!item.path.is_empty());
            }
            parse_seven_zip(text).total();
            parse_unrar(text).total();
        });
    }
}
