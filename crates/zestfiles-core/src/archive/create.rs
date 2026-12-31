use super::extract::Meter;
use super::listing::{self, Details};
use super::stage::Staging;
use super::tool::{self, Failure, Tools};
use super::{Compression, Format, Reports, Task, names, near};
use crate::drives::Drives;
use crate::{Control, Error, IoContext, Progress, Result, network, ops, places};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use walkdir::{DirEntry, WalkDir};

const ARGUMENT_LIMIT: usize = 512 << 10;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Source {
    parent: PathBuf,
    name: OsString,
}

impl Source {
    fn path(&self) -> PathBuf {
        self.parent.join(&self.name)
    }
}

fn collect(sources: &[PathBuf]) -> Result<Vec<Source>> {
    if sources.is_empty() {
        return Err(Error::Invalid("Nothing was selected to compress".into()));
    }
    let mut seen: HashMap<OsString, PathBuf> = HashMap::new();
    let mut result = Vec::new();
    for source in sources {
        let path = std::path::absolute(source).at(source)?;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(Error::Invalid(format!(
                "{} cannot be compressed",
                source.display()
            )));
        };
        fs::symlink_metadata(&path).at(&path)?;
        let parent = parent.canonicalize().at(parent)?;
        match seen.get(name) {
            Some(other) if *other == parent => continue,
            Some(_) => {
                return Err(Error::Invalid(format!(
                    "Two of the selected items are named {}",
                    name.to_string_lossy()
                )));
            }
            None => {}
        }
        seen.insert(name.to_os_string(), parent.clone());
        result.push(Source {
            parent,
            name: name.to_os_string(),
        });
    }
    Ok(result)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Size {
    bytes: u64,
    items: u64,
    files: u64,
}

fn walk(
    sources: &[Source],
    control: &Control,
    visit: &mut dyn FnMut(&DirEntry) -> Result<()>,
) -> Result<()> {
    for source in sources {
        for entry in WalkDir::new(source.path()).follow_root_links(false) {
            control.check()?;
            let entry = entry.map_err(|error| Error::Io {
                path: error.path().unwrap_or(&source.path()).to_path_buf(),
                source: error
                    .into_io_error()
                    .unwrap_or_else(|| io::Error::other("cannot be read")),
            })?;
            visit(&entry)?;
        }
    }
    Ok(())
}

fn is_special(entry: &DirEntry) -> bool {
    let kind = entry.file_type();
    !kind.is_file() && !kind.is_dir() && !kind.is_symlink()
}

fn measure(sources: &[Source], control: &Control) -> Result<(Size, HashSet<OsString>)> {
    use rustix::fs::{Access, access};
    let mut size = Size::default();
    let mut special = HashSet::new();
    walk(sources, control, &mut |entry| {
        size.items += 1;
        if is_special(entry) {
            special.insert(entry.file_name().to_os_string());
        }
        if !entry.file_type().is_file() {
            return Ok(());
        }
        access(entry.path(), Access::READ_OK).at(entry.path())?;
        let metadata = entry.metadata().map_err(io::Error::from).at(entry.path())?;
        size.files += 1;
        size.bytes = size.bytes.saturating_add(metadata.len());
        Ok(())
    })?;
    Ok((size, special))
}

fn without_special(
    sources: Vec<Source>,
    special: &HashSet<OsString>,
    control: &Control,
) -> Result<Vec<Source>> {
    if special.is_empty() {
        return Ok(sources);
    }
    walk(&sources, control, &mut |entry| {
        if is_special(entry) || !special.contains(entry.file_name()) {
            return Ok(());
        }
        Err(Error::Invalid(format!(
            "{} has the same name as a pipe, socket or device in the selection, which this format cannot store. Use a tar format.",
            entry.path().display()
        )))
    })?;
    let kept: Vec<Source> = sources
        .into_iter()
        .filter(|source| !special.contains(&source.name))
        .collect();
    if kept.is_empty() {
        return Err(Error::Invalid(
            "Pipes, sockets and devices cannot be compressed".into(),
        ));
    }
    Ok(kept)
}

fn available_memory(text: &str) -> Option<u64> {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kilobytes: u64 = line.split_whitespace().next()?.parse().ok()?;
    kilobytes.checked_mul(1024)
}

fn workers(processors: usize, memory: Option<u64>, per_worker: u64) -> usize {
    let affordable = memory.map_or(1, |memory| memory / 2 / per_worker.max(1));
    processors
        .min(usize::try_from(affordable).unwrap_or(processors))
        .max(1)
}

fn threads(per_worker: u64) -> usize {
    workers(
        thread::available_parallelism().map_or(1, usize::from),
        fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|text| available_memory(&text)),
        per_worker,
    )
}

fn xz_memory(level: u32) -> u64 {
    let dictionary = match level {
        0 | 1 => 1,
        2 => 2,
        3 | 4 => 4,
        5 | 6 => 8,
        7 => 16,
        8 => 32,
        _ => 64,
    };
    (dictionary * 17) << 20
}

fn zstd_level(level: u32) -> u32 {
    match level {
        0 | 1 => 1,
        2 => 2,
        3 => 3,
        4 => 5,
        5 => 7,
        6 => 9,
        7 => 12,
        8 => 15,
        _ => 19,
    }
}

fn zstd_memory(level: u32) -> u64 {
    let megabytes = match level {
        0..=5 => 32,
        6..=9 => 64,
        10..=15 => 128,
        _ => 256,
    };
    megabytes << 20
}

fn tar_arguments(format: Format, level: Option<u32>) -> Option<Vec<String>> {
    let (kind, module) = match format {
        Format::Tar => return Some(Vec::new()),
        Format::TarGz => ("--gzip", "gzip"),
        Format::TarBz2 => ("--bzip2", "bzip2"),
        Format::TarXz => ("--xz", "xz"),
        Format::TarZst => ("--zstd", "zstd"),
        Format::TarLz4 => ("--lz4", "lz4"),
        Format::Zip => ("--format=zip", "zip"),
        Format::SevenZip => ("--format=7zip", "7zip"),
        _ => return None,
    };
    let mut options = Vec::new();
    let level = if format == Format::TarZst {
        level.map(zstd_level)
    } else {
        level
    };
    if let Some(level) = level {
        options.push(format!("{module}:compression-level={level}"));
    }
    match format {
        Format::TarXz => {
            let threads = threads(xz_memory(level.unwrap_or(6)));
            options.push(format!("xz:threads={threads}"));
        }
        Format::TarZst => {
            let threads = threads(zstd_memory(level.unwrap_or(3)));
            options.push(format!("zstd:threads={threads}"));
        }
        _ => {}
    }
    let mut arguments = vec![kind.to_string()];
    if !options.is_empty() {
        arguments.extend(["--options".to_string(), options.join(",")]);
    }
    Some(arguments)
}

fn has_line_break(name: &OsStr) -> bool {
    name.as_bytes()
        .iter()
        .any(|byte| matches!(byte, b'\n' | b'\r'))
}

fn tar_names(command: &mut Command, sources: &[Source]) -> Option<Vec<u8>> {
    let first = sources.first()?;
    if sources.iter().all(|source| source.parent == first.parent) {
        command
            .arg("-C")
            .arg(&first.parent)
            .args(["--null", "-T", "-"]);
        let names: Vec<&[u8]> = sources
            .iter()
            .map(|source| source.name.as_bytes())
            .collect();
        return Some(names.join(&0));
    }
    let plain = sources.iter().all(|source| {
        source.name != "-C"
            && !has_line_break(&source.name)
            && !has_line_break(source.parent.as_os_str())
    });
    if plain {
        command.args(["-T", "-"]);
        let mut lines = Vec::new();
        for source in sources {
            lines.extend(b"-C\n");
            lines.extend(source.parent.as_os_str().as_bytes());
            lines.push(b'\n');
            lines.extend(source.name.as_bytes());
            lines.push(b'\n');
        }
        return Some(lines);
    }
    for source in sources {
        command.arg("-C").arg(&source.parent);
        let mut name = source.name.as_bytes().to_vec();
        if name.starts_with(b"-") || name.starts_with(b"@") {
            name.splice(0..0, *b"./");
        }
        command.arg(OsString::from_vec(name));
    }
    None
}

fn bsdtar_command(
    tools: &Tools,
    sources: &[Source],
    compression: &Compression,
    staging: &Staging,
    output: &Path,
) -> Result<(Command, Option<Vec<u8>>)> {
    let level = compression.level.map(|level| level.clamp(1, 9));
    let arguments = tar_arguments(compression.format, level).ok_or_else(|| {
        Error::Invalid(format!(
            "Archives of type {} cannot be created",
            compression.format.extension()
        ))
    })?;
    let mut command = tool::command(tools.bsdtar()?);
    command
        .arg("-c")
        .args(arguments)
        .arg(format!("--exclude={}", staging.name()))
        .arg("-f")
        .arg(output);
    let input = tar_names(&mut command, sources);
    Ok((command, input))
}

fn seven_zip_command(
    program: &Path,
    sources: &[Source],
    compression: &Compression,
    password: Option<&str>,
    special: &HashSet<OsString>,
    staging: &Staging,
    output: &Path,
) -> Result<(Command, Option<Vec<u8>>)> {
    let mut command = tool::command(program);
    command.args(["a", "-y", "-snl", "-spd", "-ssc", "-bso0", "-bsp0"]);
    for name in special {
        let mut argument = OsString::from("-xr!");
        argument.push(name);
        command.arg(argument);
    }
    if compression.format == Format::Zip {
        command.args(["-tzip", "-mcu=on"]);
    } else {
        command.arg("-t7z");
    }
    if let Some(level) = compression.level {
        command.arg(format!("-mx={}", level.clamp(1, 9)));
    }
    if password.is_some() {
        command.args(match compression.format {
            Format::Zip => ["-p", "-mem=AES256"],
            _ => ["-p", "-mhe=on"],
        });
    }
    command.arg(format!("-xr!{}", staging.name()));
    let paths: Vec<PathBuf> = sources.iter().map(Source::path).collect();
    let length: usize = paths.iter().map(|path| path.as_os_str().len() + 9).sum();
    if length <= ARGUMENT_LIMIT {
        command.arg("--").arg(output).args(paths);
    } else {
        let mut lines = String::new();
        for path in &paths {
            let line = path
                .to_str()
                .filter(|line| !line.contains(['\n', '\r', '"']) && line.trim_end() == *line);
            let line = line.ok_or_else(|| {
                Error::Invalid(format!(
                    "Too many items are selected to include the name {}",
                    path.display()
                ))
            })?;
            lines.push_str(line);
            lines.push('\n');
        }
        let list = staging.path("list");
        fs::write(&list, lines).at(&list)?;
        let mut argument = OsString::from("-i@");
        argument.push(&list);
        command.arg("-scsUTF-8").arg(argument).arg("--").arg(output);
    }
    let input = password.map(|password| format!("{password}\n{password}\n").into_bytes());
    Ok((command, input))
}

fn check_password(compression: &Compression) -> Result<Option<&str>> {
    let Some(password) = compression
        .password
        .as_deref()
        .filter(|password| !password.is_empty())
    else {
        return Ok(None);
    };
    if !compression.format.supports_password() {
        return Err(Error::Invalid(
            "Only zip and 7z archives can have a password".into(),
        ));
    }
    if password.contains(char::is_control) {
        return Err(Error::Invalid(
            "The password contains characters that cannot be used".into(),
        ));
    }
    if compression.format == Format::Zip && !password.is_ascii() {
        return Err(Error::Invalid(
            "Zip passwords can only use plain English letters, digits and symbols. Use 7z for other characters."
                .into(),
        ));
    }
    Ok(Some(password))
}

fn confirm_password(
    archive: &Path,
    format: Format,
    tools: &Tools,
    password: &str,
    control: &Control,
) -> Result<()> {
    let refused = |error: Error| match error {
        Error::WrongPassword | Error::PasswordNeeded => {
            Error::Invalid("The archive could not be protected with this password".into())
        }
        other => other,
    };
    let details: Details =
        listing::details(archive, format, tools, Some(password), control).map_err(refused)?;
    if details.encrypted.is_empty() {
        return Err(Error::Invalid(
            "The archive could not be protected with this password".into(),
        ));
    }
    listing::verify(archive, format, &details, tools, password, control).map_err(refused)
}

pub(super) fn create(
    sources: &[PathBuf],
    target: &Path,
    compression: &Compression,
    tools: &Tools,
    control: &Control,
    progress: &dyn Fn(&Progress),
) -> Result<PathBuf> {
    let task = Task {
        drives: &Drives::none(),
        replaced: None,
        control,
        observer: &Reports(progress),
    };
    create_on(&task, sources, target, compression, tools)
}

pub(super) fn create_on(
    task: &Task<'_>,
    sources: &[PathBuf],
    target: &Path,
    compression: &Compression,
    tools: &Tools,
) -> Result<PathBuf> {
    let folder = target.parent().unwrap_or(Path::new("/"));
    let cache = places::cache_dir().join("zestfiles");
    let through = network::is_gvfs(folder).then_some(cache.as_path());
    create_through(task, through, sources, target, compression, tools)
}

fn carry(
    output: &Path,
    folder: &Path,
    name: &OsStr,
    control: &Control,
    progress: &dyn Fn(&Progress),
) -> Result<(Staging, PathBuf)> {
    let staging = Staging::new(folder)?;
    let carried = staging.path("archive.part");
    let input = File::open(output).at(output)?;
    let size = input.metadata().at(output)?.len();
    let mut meter = Meter::new(progress, size, name.to_string_lossy().into_owned());
    let mut done = 0;
    let file = File::create_new(&carried).at(folder)?;
    ops::copy_data(
        &input,
        &file,
        &folder.join(name),
        ops::Method::Range,
        control,
        &mut |bytes| {
            done += bytes;
            meter.advance(done, None);
        },
    )?;
    Drives::none().settle(&file).at(folder)?;
    Ok((staging, carried))
}

fn is_read_in_order(source: &Source) -> bool {
    network::is_gvfs(&source.parent)
        && WalkDir::new(source.path())
            .into_iter()
            .flatten()
            .filter(|entry| entry.file_type().is_file())
            .find(|entry| entry.metadata().is_ok_and(|metadata| metadata.len() > 1))
            .is_some_and(|entry| near::is_only_read_in_order(entry.path()))
}

fn bring_near(sources: &mut [Source], cache: &Path, control: &Control) -> Result<Staging> {
    fs::create_dir_all(cache).at(cache)?;
    let staging = Staging::new(cache)?;
    let mut engine = ops::Engine::strict(ops::Transfer::Copy, control);
    for source in sources {
        ops::transfer_exact(
            &mut engine,
            &source.path(),
            &staging.files.join(&source.name),
        )?;
        source.parent.clone_from(&staging.files);
    }
    Ok(staging)
}

fn check_room(task: &Task<'_>, folder: &Path, through: Option<&Path>, size: Size) -> Result<()> {
    for place in [Some(folder), through].into_iter().flatten() {
        ops::check_room(task.drives, place, size.bytes, task.control, task.observer)?;
    }
    Ok(())
}

fn create_through(
    task: &Task<'_>,
    through: Option<&Path>,
    sources: &[PathBuf],
    target: &Path,
    compression: &Compression,
    tools: &Tools,
) -> Result<PathBuf> {
    let control = task.control;
    let progress = |progress: &Progress| task.observer.progress(progress);
    control.check()?;
    let format = compression.format;
    let password = check_password(compression)?;
    if tar_arguments(format, None).is_none() {
        return Err(Error::Invalid(format!(
            "Archives of type {} cannot be created",
            format.extension()
        )));
    }
    let mut sources = collect(sources)?;
    let target = std::path::absolute(target).at(target)?;
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(Error::Invalid("The archive needs a name".into()));
    };
    let (size, special) = measure(&sources, control)?;
    let with_seven_zip = matches!(format, Format::Zip | Format::SevenZip)
        && (tools.seven_zip.is_some() || password.is_some());
    if with_seven_zip {
        sources = without_special(sources, &special, control)?;
    }
    if let Some(through) = through {
        fs::create_dir_all(through).at(through)?;
    }
    check_room(task, folder, through, size)?;
    let _near = sources
        .iter()
        .any(is_read_in_order)
        .then(|| {
            bring_near(
                &mut sources,
                &places::cache_dir().join("zestfiles"),
                control,
            )
        })
        .transpose()?;
    let staging = Staging::new(through.unwrap_or(folder))?;
    let output = staging.path("archive.part");
    let (mut command, input) = if with_seven_zip {
        seven_zip_command(
            tools.seven_zip()?,
            &sources,
            compression,
            password,
            &special,
            &staging,
            &output,
        )?
    } else {
        bsdtar_command(tools, &sources, compression, &staging, &output)?
    };
    command.current_dir(&staging.files);
    let mut parents: Vec<&Path> = sources
        .iter()
        .map(|source| source.parent.as_path())
        .collect();
    parents.sort_unstable();
    parents.dedup();
    parents.truncate(64);
    let mut meter = Meter::new(
        &progress,
        size.bytes,
        sources[0].name.to_string_lossy().into_owned(),
    );
    let result = tool::supervise(&mut command, input.as_deref(), control, &mut |usage| {
        let current = usage
            .files
            .iter()
            .filter(|file| !file.starts_with(staging.path("")))
            .find_map(|file| {
                parents
                    .iter()
                    .filter_map(|parent| file.strip_prefix(parent).ok())
                    .find(|rest| !rest.as_os_str().is_empty())
            })
            .map(|file| file.to_string_lossy().into_owned());
        meter.advance(usage.read, current);
    })?;
    if !result.success {
        return Err(Failure {
            program: if with_seven_zip { "7z" } else { "bsdtar" },
            archive: &name.to_string_lossy(),
            folder,
            has_password: true,
            creating: true,
        }
        .describe(&result));
    }
    if let Some(password) = password.filter(|_| size.files > 0) {
        confirm_password(&output, format, tools, password, control)?;
    }
    let carried = through
        .map(|_| carry(&output, folder, name, control, &progress))
        .transpose()?;
    let output = carried.as_ref().map_or(&output, |(_, carried)| carried);
    if carried.is_none() {
        File::open(output)
            .and_then(|file| file.sync_all())
            .at(&target)?;
    }
    control.check()?;
    let created = names::place(output, folder, name, false)?;
    meter.finish(size.items);
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_archive_for_a_server_is_built_on_this_computer() {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path().canonicalize().unwrap();
        let (server, near) = (base.join("server"), base.join("cache/zestfiles"));
        fs::create_dir_all(&server).unwrap();
        fs::write(base.join("song"), vec![7; 300_000]).unwrap();
        let tools = Tools::find();
        for (format, name) in [(Format::Zip, "a.zip"), (Format::TarGz, "a.tar.gz")] {
            let compression = Compression {
                format,
                level: None,
                password: None,
            };
            let create = |control: &Control, progress: &dyn Fn(&Progress)| {
                let task = Task {
                    drives: &Drives::none(),
                    replaced: None,
                    control,
                    observer: &Reports(progress),
                };
                create_through(
                    &task,
                    Some(&near),
                    &[base.join("song")],
                    &server.join(name),
                    &compression,
                    &tools,
                )
            };
            let seen = std::cell::RefCell::new(Vec::new());
            let made = create(&Control::default(), &|progress| {
                seen.borrow_mut().push(progress.current.clone());
            });
            assert_eq!(made.unwrap(), server.join(name));
            let size = fs::metadata(server.join(name)).unwrap().len();
            assert!(size > 0 && size < 300_000);
            let seen = seen.borrow();
            assert_eq!(seen.first().unwrap(), "song");
            assert!(seen.iter().any(|current| current == name));
            let control = Control::default();
            let stopped = create(&control, &|progress| {
                if progress.current == name {
                    control.cancel();
                }
            });
            assert!(matches!(stopped, Err(Error::Cancelled)));
        }
        let left = |folder: &Path| fs::read_dir(folder).unwrap().count();
        assert_eq!((left(&server), left(&near)), (2, 0));
    }

    #[test]
    fn sources_that_are_read_in_order_only_are_copied_first() {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path().canonicalize().unwrap();
        fs::create_dir_all(base.join("server/songs")).unwrap();
        fs::write(base.join("server/songs/one"), b"one").unwrap();
        fs::write(base.join("server/two"), b"two").unwrap();
        let paths = ["songs", "two"].map(|name| base.join("server").join(name));
        let mut sources = collect(&paths).unwrap();
        assert!(!sources.iter().any(is_read_in_order));
        let cache = base.join("cache");
        let staging = bring_near(&mut sources, &cache, &Control::default()).unwrap();
        assert!(sources.iter().all(|source| source.parent == staging.files));
        assert_eq!(fs::read(sources[0].path().join("one")).unwrap(), b"one");
        assert_eq!(fs::read(sources[1].path()).unwrap(), b"two");
        drop(staging);
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
        assert_eq!(fs::read(&paths[1]).unwrap(), b"two");
    }

    #[test]
    fn sources_are_checked_and_flattened() {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path().canonicalize().unwrap();
        fs::create_dir_all(base.join("one")).unwrap();
        fs::create_dir_all(base.join("two")).unwrap();
        for name in ["one/a", "one/b", "two/a", "two/c"] {
            fs::write(base.join(name), name).unwrap();
        }
        let get =
            |names: &[&str]| collect(&names.iter().map(|name| base.join(name)).collect::<Vec<_>>());
        let found = get(&["one/a", "two/c", "one/a", "two/../one/a"]).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].path(), base.join("two/c"));
        assert_eq!(
            get(&["one/a", "two/a"]).unwrap_err().to_string(),
            "Two of the selected items are named a"
        );
        assert!(matches!(get(&["one/missing"]), Err(Error::Io { .. })));
        assert!(collect(&[]).is_err());
        assert!(collect(&[PathBuf::from("/")]).is_err());
    }

    #[test]
    fn sizes_count_files_but_not_link_targets() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("a"), b"12345").unwrap();
        fs::create_dir(folder.path().join("b")).unwrap();
        fs::write(folder.path().join("b/.hidden"), b"123").unwrap();
        std::os::unix::fs::symlink("a", folder.path().join("link")).unwrap();
        let sources = collect(&[
            folder.path().join("a"),
            folder.path().join("b"),
            folder.path().join("link"),
        ])
        .unwrap();
        let (size, special) = measure(&sources, &Control::default()).unwrap();
        assert!(special.is_empty());
        assert_eq!(
            size,
            Size {
                bytes: 8,
                items: 4,
                files: 2
            }
        );
    }

    #[test]
    fn workers_fit_in_memory() {
        assert_eq!(workers(32, Some(8 << 30), 1 << 30), 4);
        assert_eq!(workers(4, Some(64 << 30), 1 << 30), 4);
        assert_eq!(workers(32, Some(1 << 20), 1 << 30), 1);
        assert_eq!(workers(32, None, 1 << 30), 1);
        assert_eq!(
            available_memory("MemTotal: 5 kB\nMemAvailable:   36 kB\n"),
            Some(36 << 10)
        );
        assert_eq!(available_memory(""), None);
        assert!(xz_memory(9) > xz_memory(1) && zstd_memory(19) > zstd_memory(1));
    }

    #[test]
    fn levels_become_tool_options() {
        let of = |format, level| tar_arguments(format, level).unwrap().join(" ");
        assert_eq!(of(Format::Tar, Some(9)), "");
        assert_eq!(
            of(Format::TarGz, Some(4)),
            "--gzip --options gzip:compression-level=4"
        );
        assert_eq!(of(Format::TarBz2, None), "--bzip2");
        assert!(of(Format::TarZst, Some(9)).contains("zstd:compression-level=19,zstd:threads="));
        assert!(of(Format::TarXz, Some(3)).contains("xz:compression-level=3,xz:threads="));
        assert!(of(Format::TarXz, None).starts_with("--xz --options xz:threads="));
        assert_eq!(tar_arguments(Format::Rar, None), None);
        let levels: Vec<u32> = (1..=9).map(zstd_level).collect();
        assert!(levels.is_sorted_by(|a, b| a < b));
    }

    #[test]
    fn passwords_are_limited_to_what_the_format_can_hold() {
        let check = |format, password: &str| {
            let compression = Compression {
                format,
                level: None,
                password: Some(password.into()),
            };
            check_password(&compression).map(|found| found.map(str::to_string))
        };
        assert_eq!(check(Format::Tar, "").unwrap(), None);
        assert_eq!(
            check(Format::SevenZip, "pässwörd").unwrap().unwrap(),
            "pässwörd"
        );
        assert!(check(Format::Zip, "pässwörd").is_err());
        assert!(check(Format::SevenZip, "two\nlines").is_err());
        assert!(check(Format::TarGz, "secret").is_err());
    }
}
