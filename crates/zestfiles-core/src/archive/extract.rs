use super::listing::{self, Details};
use super::stage::{self, Cleaning, Layout, Staging};
use super::tool::{self, Failure, Tools, Usage};
use super::{Catalog, Destination, Format, Report, Reports, Task, names, room};
use crate::drives::Drives;
use crate::entry::display_name;
use crate::process::Output;
use crate::{Control, Error, IoContext, Progress, Result};
use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Means {
    Bsdtar,
    SevenZip,
    Unrar,
    Stream(Format),
}

pub(super) struct Meter<'a> {
    report: &'a dyn Fn(&Progress),
    state: Progress,
}

impl<'a> Meter<'a> {
    pub(super) fn new(report: &'a dyn Fn(&Progress), total_bytes: u64, current: String) -> Self {
        let meter = Self {
            report,
            state: Progress {
                total_bytes,
                current,
                ..Progress::default()
            },
        };
        report(&meter.state);
        meter
    }

    pub(super) fn advance(&mut self, done: u64, current: Option<String>) {
        let limit = self.state.total_bytes.saturating_sub(1);
        self.state.done_bytes = self.state.done_bytes.max(done.min(limit));
        if let Some(current) = current {
            self.state.current = current;
        }
        (self.report)(&self.state);
    }

    pub(super) fn finish(mut self, items: u64) {
        self.state.done_bytes = self.state.total_bytes;
        self.state.total_items = items.max(1);
        self.state.done_items = self.state.total_items;
        (self.report)(&self.state);
    }
}

pub(super) fn means(
    format: Format,
    split: bool,
    details: &Details,
    tools: &Tools,
) -> Result<Vec<Means>> {
    if tool::stream_program(format).is_some() {
        return Ok(vec![Means::Stream(format)]);
    }
    let encrypted = !details.encrypted.is_empty();
    let wanted: &[Means] = match format {
        Format::Zip | Format::Jar if encrypted || split || details.only_seven_zip => {
            &[Means::SevenZip]
        }
        Format::Zip | Format::Jar if details.needs_seven_zip => &[Means::SevenZip, Means::Bsdtar],
        Format::Zip | Format::Jar => &[Means::Bsdtar, Means::SevenZip],
        Format::Rar => &[Means::SevenZip, Means::Unrar],
        Format::SevenZip if encrypted || split => &[Means::SevenZip],
        Format::SevenZip | Format::Cab => &[Means::SevenZip, Means::Bsdtar],
        Format::Iso if details.needs_seven_zip => &[Means::SevenZip, Means::Bsdtar],
        Format::Iso => &[Means::Bsdtar, Means::SevenZip],
        _ => &[Means::Bsdtar],
    };
    let available = |means: &&Means| match means {
        Means::Bsdtar => tools.bsdtar.is_some(),
        Means::SevenZip => tools.seven_zip.is_some(),
        Means::Unrar => tools.unrar.is_some(),
        Means::Stream(_) => true,
    };
    let usable: Vec<Means> = wanted.iter().filter(available).copied().collect();
    if !usable.is_empty() {
        return Ok(usable);
    }
    let missing = match wanted.first() {
        Some(Means::SevenZip) => "7z",
        _ => "bsdtar",
    };
    Err(Error::MissingProgram(missing.into()))
}

pub(super) struct Work<'a> {
    pub(super) archive: &'a Path,
    pub(super) format: Format,
    pub(super) folder: &'a Path,
    pub(super) password: Option<&'a str>,
    pub(super) details: &'a Details,
    pub(super) tools: &'a Tools,
    pub(super) staging: &'a Staging,
    pub(super) wanted: &'a [String],
    pub(super) control: &'a Control,
}

impl Work<'_> {
    fn failure<'a>(&'a self, program: &'a str, archive: &'a str) -> Failure<'a> {
        Failure {
            program,
            archive,
            folder: self.folder,
            has_password: self.password.is_some(),
            creating: false,
        }
    }

    fn current(&self, usage: &Usage) -> Option<String> {
        usage
            .files
            .iter()
            .filter_map(|file| file.strip_prefix(&self.staging.files).ok())
            .rfind(|file| !file.as_os_str().is_empty())
            .map(|file| file.to_string_lossy().into_owned())
    }

    fn run(&self, means: Means, meter: &mut Meter) -> Result<Vec<super::Skipped>> {
        let mut input = None;
        let mut command = match means {
            Means::Bsdtar => {
                listing::refuse_text(self.tools, self.archive, self.control)?;
                let mut command = tool::command(self.tools.bsdtar()?);
                command
                    .args(["-x", "--no-same-owner", "--no-same-permissions"])
                    .args((!self.staging.keeps_times()).then_some("-m"))
                    .args(["--passphrase", "-"]);
                if let Some(charset) = self.details.charset {
                    command.args(["--options", &format!("zip:hdrcharset={charset}")]);
                }
                command.arg("-f").arg(self.archive);
                if !self.wanted.is_empty() {
                    command
                        .arg("--")
                        .args(self.wanted.iter().map(|name| tool::literal_pattern(name)));
                }
                command
            }
            Means::SevenZip => {
                let mut command = tool::command(self.tools.seven_zip()?);
                command
                    .args(["x", "-y", "-aou", "-snld", "-spd", "-bso0", "-bsp0"])
                    .arg(format!("-x!{}", listing::BOOT_FOLDER))
                    .args(self.wanted.iter().map(|name| format!("-i!{name}")));
                if self.format == Format::Zip {
                    command.arg("-mcp=65001");
                }
                command.arg("--").arg(self.archive);
                input = listing::password_input(self.password);
                command
            }
            Means::Unrar => {
                let mut command = tool::command(self.tools.unrar()?);
                let password = if self.password.is_some() { "-p" } else { "-p-" };
                command
                    .args(["x", "-y", "-or", "-idq", password, "--"])
                    .arg(self.archive);
                input = listing::password_input(self.password);
                command
            }
            Means::Stream(format) => {
                let script = "out=$1; shift; exec \"$@\" > \"$out\"";
                let mut command = tool::command(Path::new("sh"));
                let inner = tool::stream_command(format, "", self.archive)?;
                command
                    .args(["-c", script, "sh"])
                    .arg(self.staging.files.join(names::stem(self.archive)))
                    .args(inner.get_args().skip(3));
                command
            }
        };
        command.current_dir(&self.staging.files);
        let measured = self.details.total() > 0;
        let output = tool::supervise(&mut command, input.as_deref(), self.control, &mut |usage| {
            let done = if measured { usage.written } else { usage.read };
            meter.advance(done, self.current(usage));
        })?;
        self.judge(means, &output)
    }

    fn judge(&self, means: Means, output: &Output) -> Result<Vec<super::Skipped>> {
        let (program, verdict) = match means {
            Means::Bsdtar => ("bsdtar", tool::judge_bsdtar(output)),
            Means::SevenZip => ("7z", tool::judge_seven_zip(output)),
            Means::Unrar => ("unrar", tool::judge_unrar(output)),
            Means::Stream(format) => (
                tool::stream_program(format).map_or("sh", |(name, _)| name),
                listing::stream_succeeded(format, output).then(Vec::new),
            ),
        };
        verdict.ok_or_else(|| {
            self.failure(program, &display_name(self.archive))
                .describe(output)
        })
    }

    pub(super) fn unpack(
        &self,
        chain: &[Means],
        meter: &mut Meter,
    ) -> Result<(Means, Vec<super::Skipped>)> {
        let mut first = None;
        for means in chain {
            if first.is_some() {
                self.staging.clear()?;
            }
            match self.run(*means, meter) {
                Ok(skipped) => return Ok((*means, skipped)),
                Err(error @ (Error::Invalid(_) | Error::Command { .. })) => {
                    first.get_or_insert(error);
                }
                Err(Error::PasswordNeeded) if *means == Means::Bsdtar && chain.len() > 1 => {
                    first.get_or_insert(Error::PasswordNeeded);
                }
                Err(error) => return Err(error),
            }
        }
        Err(first.unwrap_or_else(|| Error::Invalid("The archive could not be opened".into())))
    }
}

struct Target {
    folder: PathBuf,
    created: bool,
}

impl Target {
    fn new(path: &Path, destination: &Destination) -> Result<Self> {
        let folder = match destination {
            Destination::Folder(folder) => std::path::absolute(folder).at(folder)?,
            _ => path.parent().unwrap_or(Path::new("/")).to_path_buf(),
        };
        match fs::metadata(&folder) {
            Ok(metadata) if metadata.is_dir() => Ok(Self {
                folder,
                created: false,
            }),
            Ok(_) => Err(Error::Invalid(format!(
                "{} is not a folder",
                folder.display()
            ))),
            Err(_) => {
                fs::create_dir_all(&folder).at(&folder)?;
                Ok(Self {
                    folder,
                    created: true,
                })
            }
        }
    }
}

pub(super) fn keep_stream_details(archive: &Path, output: &Path) {
    let Ok(metadata) = fs::metadata(archive) else {
        return;
    };
    if let (Ok(modified), Ok(file)) = (
        metadata.modified(),
        File::options().write(true).open(output),
    ) {
        let _ = file.set_modified(modified);
    }
    let _ = fs::set_permissions(output, metadata.permissions());
}

fn arrange<'a>(
    destination: &Destination,
    top: &[(std::ffi::OsString, bool)],
    own_name: &'a std::ffi::OsStr,
) -> Layout<'a> {
    let spread = match destination {
        Destination::Here => top.len() == 1,
        Destination::OwnFolder => matches!(top, [(name, true)] if name == own_name),
        Destination::Folder(_) => true,
    };
    if spread {
        Layout::Spread
    } else {
        Layout::Together(own_name)
    }
}

pub(super) fn extract(
    path: &Path,
    destination: &Destination,
    tools: &Tools,
    password: Option<&str>,
    control: &Control,
    progress: &dyn Fn(&Progress),
) -> Result<Report> {
    let task = Task {
        drives: &Drives::none(),
        replaced: None,
        control,
        observer: &Reports(progress),
    };
    extract_on(&task, path, destination, tools, password, None)
}

pub(super) fn extract_on(
    task: &Task<'_>,
    path: &Path,
    destination: &Destination,
    tools: &Tools,
    password: Option<&str>,
    known: Option<&Catalog>,
) -> Result<Report> {
    let control = task.control;
    control.check()?;
    let (path, format) = super::open(path, control)?;
    let details = survey(&path, format, tools, password, control)?;
    let chain = means(format, names::is_split(&path), &details, tools)?;
    if !details.encrypted.is_empty() && password.is_none() {
        return Err(Error::PasswordNeeded);
    }
    let target = Target::new(path.original(), destination)?;
    let result = check_drive(task, &target.folder, &details, known).and_then(|()| {
        let staging = Staging::new(&target.folder)?;
        let work = Work {
            archive: &path,
            format,
            folder: &target.folder,
            password,
            details: &details,
            tools,
            staging: &staging,
            wanted: &[],
            control,
        };
        finish(&work, &chain, destination, &|progress| {
            task.observer.progress(progress);
        })
    });
    if result.is_err() && target.created {
        let _ = fs::remove_dir(&target.folder);
    }
    result
}

fn check_drive(
    task: &Task<'_>,
    folder: &Path,
    details: &Details,
    known: Option<&Catalog>,
) -> Result<()> {
    match (details.items.as_slice(), known) {
        ([], Some(catalog)) => {
            let needed = catalog.bytes(Path::new(""));
            room::check(task, folder, catalog.items(), needed)
        }
        (items, _) => room::check(task, folder, items.iter(), details.total()),
    }
}

pub(super) fn survey(
    path: &Path,
    format: Format,
    tools: &Tools,
    password: Option<&str>,
    control: &Control,
) -> Result<Details> {
    let has_directory = matches!(
        format,
        Format::Zip | Format::Jar | Format::SevenZip | Format::Rar | Format::Iso | Format::Cab
    );
    let own_reader = matches!(format, Format::Zip | Format::Jar);
    if !has_directory || (tools.seven_zip.is_none() && !own_reader) {
        return Ok(Details::default());
    }
    let mut details = match listing::details(path, format, tools, password, control) {
        Err(Error::Invalid(_) | Error::Command { .. } | Error::MissingProgram(_)) => Details {
            only_seven_zip: own_reader,
            ..Details::default()
        },
        result => result?,
    };
    if format == Format::Iso {
        details.needs_seven_zip = names::has_udf(path);
    }
    Ok(details)
}

fn finish(
    work: &Work,
    chain: &[Means],
    destination: &Destination,
    progress: &dyn Fn(&Progress),
) -> Result<Report> {
    let total = match work.details.total() {
        0 => fs::metadata(work.archive).at(work.archive)?.len(),
        total => total,
    };
    let mut meter = Meter::new(progress, total, display_name(work.archive));
    let (means, refused) = work.unpack(chain, &mut meter)?;
    let files = &work.staging.files;
    if let Means::Stream(_) = means {
        keep_stream_details(work.archive, &files.join(names::stem(work.archive)));
    }
    let cleaning = Cleaning {
        placeholders: if means == Means::SevenZip {
            &refused
        } else {
            &[]
        },
        charset: work.details.charset.filter(|_| means == Means::SevenZip),
        writable: work.format == Format::Iso,
    };
    let mut contents = stage::clean(files, &cleaning, work.control)?;
    let own_name = names::folder_name(work.archive);
    let layout = loop {
        let layout = arrange(destination, &stage::top_level(files)?, &own_name);
        let siblings_known = matches!(layout, Layout::Together(_));
        if stage::drop_escaping_links(files, &mut contents, siblings_known)? == 0 {
            break layout;
        }
    };
    let mut skipped = refused;
    let known: HashSet<String> = skipped.iter().map(|item| item.path.clone()).collect();
    let found = std::mem::take(&mut contents.skipped).into_iter();
    skipped.extend(found.filter(|item| !known.contains(&item.path)));
    if contents.items == 0 && !skipped.is_empty() {
        return Err(Error::Invalid(format!(
            "{} contains nothing that can be extracted safely",
            display_name(work.archive)
        )));
    }
    work.control.check()?;
    let created = stage::deliver(work.staging, &contents, work.folder, &layout)?;
    meter.finish(contents.items);
    Ok(Report { created, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn all() -> Tools {
        Tools {
            bsdtar: Some("bsdtar".into()),
            seven_zip: Some("7z".into()),
            unrar: Some("unrar".into()),
        }
    }

    #[test]
    fn programs_are_chosen_by_format_and_need() {
        let plain = Details::default();
        let secret = Details {
            encrypted: vec![("a".into(), 1)],
            ..Details::default()
        };
        let rare = Details {
            needs_seven_zip: true,
            ..Details::default()
        };
        let odd = Details {
            only_seven_zip: true,
            ..Details::default()
        };
        let pick =
            |format, split, details: &Details| means(format, split, details, &all()).unwrap();
        assert_eq!(
            pick(Format::Zip, false, &plain),
            [Means::Bsdtar, Means::SevenZip]
        );
        assert_eq!(
            pick(Format::Zip, false, &rare),
            [Means::SevenZip, Means::Bsdtar]
        );
        assert_eq!(pick(Format::Zip, false, &secret), [Means::SevenZip]);
        assert_eq!(pick(Format::Jar, false, &odd), [Means::SevenZip]);
        assert_eq!(pick(Format::Zip, true, &plain), [Means::SevenZip]);
        assert_eq!(
            pick(Format::Rar, false, &secret),
            [Means::SevenZip, Means::Unrar]
        );
        assert_eq!(pick(Format::TarGz, false, &plain), [Means::Bsdtar]);
        assert_eq!(pick(Format::Gz, false, &plain), [Means::Stream(Format::Gz)]);
        assert_eq!(pick(Format::Iso, false, &rare)[0], Means::SevenZip);
        assert_eq!(pick(Format::Iso, false, &plain)[0], Means::Bsdtar);
    }

    #[test]
    fn missing_programs_are_reported_by_name() {
        let none = Tools::default();
        let details = Details::default();
        for (format, name) in [
            (Format::SevenZip, "7z"),
            (Format::Tar, "bsdtar"),
            (Format::Rar, "7z"),
        ] {
            let error = means(format, false, &details, &none).unwrap_err();
            assert_eq!(error.to_string(), format!("{name} is not installed"));
        }
    }

    #[test]
    fn meters_never_go_back_and_end_full() {
        let seen = RefCell::new(Vec::new());
        let report = |progress: &Progress| seen.borrow_mut().push(progress.clone());
        let mut meter = Meter::new(&report, 100, "a.zip".into());
        meter.advance(40, Some("one".into()));
        meter.advance(20, None);
        meter.advance(500, None);
        meter.finish(3);
        let seen = seen.into_inner();
        let done: Vec<u64> = seen.iter().map(|progress| progress.done_bytes).collect();
        assert_eq!(done, [0, 40, 40, 99, 100]);
        assert_eq!(seen[2].current, "one");
        assert_eq!(seen[4].done_items, 3);
        assert_eq!(seen[4].fraction(), 1.0);
    }

    #[test]
    fn meters_without_bytes_end_full() {
        let last = RefCell::new(Progress::default());
        let report = |progress: &Progress| *last.borrow_mut() = progress.clone();
        let mut meter = Meter::new(&report, 0, String::new());
        meter.advance(10, None);
        assert_eq!(last.borrow().fraction(), 0.0);
        meter.finish(0);
        assert_eq!(last.borrow().fraction(), 1.0);
    }
}
