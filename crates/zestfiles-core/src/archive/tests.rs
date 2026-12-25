mod browsing;
mod hostile;
mod room;

use super::tool::Tools;
use super::zip::tests::{Sample, build as build_zip};
use super::*;
use crate::process;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const ENCRYPTED_RAR: &str = "526172211a070100c51a33320301000094b6eb234f02033110060aa4830200f153654c7552ac00010a7365637265742e7478743001000104000102030405060708090a0b0c0d0e0f6465666768696a6b6c6d6e6f707172738b26029405fcf2b026cc5185599547c160579db2684f6a5d2ee367be19b23a3503050000";
const HIDDEN_RAR: &str = "526172211a070100bfbfd206210400000104000102030405060708090a0b0c0d0e0f8b26029405fcf2b026cc51850101010101010101010101010101010102533f250348531ea62ec3f900a69dde02020202020202020202020202020202b5e10cca743ed73fa0fea3e720913e32c2426d36aa4b39cd3dea0f32ff820faf8560228e6badd59082ceb9afef6f5f48b491061f06da72555711774152cc7c6e7115dfc6de088ed76cab981a6d757405984dd8e3b7d99fba25589d30c3c02f4d599547c160579db2684f6a5d2ee367be030303030303030303030303030303034388a9d63149b03e50dbd7fb373f9174";

fn has(programs: &[&str]) -> bool {
    programs
        .iter()
        .all(|program| process::find_program(program).is_some())
}

fn quiet(_: &Progress) {}

fn folder() -> TempDir {
    tempfile::tempdir().unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn write(folder: &Path, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    Folder(u32),
    File(u32, String),
    Link(PathBuf),
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Node> {
    walkdir::WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .map(|entry| {
            let entry = entry.unwrap();
            let path = entry.path();
            let mode = fs::symlink_metadata(path).unwrap().mode() & 0o7777;
            let node = if entry.path_is_symlink() {
                Node::Link(fs::read_link(path).unwrap())
            } else if entry.file_type().is_dir() {
                Node::Folder(mode)
            } else {
                Node::File(mode, blake3::hash(&fs::read(path).unwrap()).to_string())
            };
            (path.strip_prefix(root).unwrap().to_path_buf(), node)
        })
        .collect()
}

fn sample_tree(root: &Path) {
    write(root, "plain.txt", "hello");
    write(root, "with space/ünï 日本.txt", "unicode");
    write(root, "with space/new\nline", "newline");
    write(root, "with space/back\\slash \"quoted\" * ?", "odd");
    write(root, "-dash", "dash");
    write(root, "@at", "at");
    write(root, ".hidden/.inner", "hidden");
    write(root, "empty.txt", "");
    write(root, "big.bin", vec![7u8; 60_000]);
    let run = write(root, "run.sh", "#!/bin/sh\n");
    fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
    let read_only = write(root, "read-only", "x");
    fs::set_permissions(&read_only, fs::Permissions::from_mode(0o444)).unwrap();
    fs::create_dir(root.join("empty folder")).unwrap();
    symlink("plain.txt", root.join("link")).unwrap();
    symlink("../plain.txt", root.join("with space/up")).unwrap();
    symlink("missing", root.join("dangling")).unwrap();
    let raw = OsString::from_vec(b"raw\xff.txt".to_vec());
    fs::write(root.join(raw), "raw").unwrap();
}

fn children(root: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    paths
}

fn plain(format: Format) -> Compression {
    Compression {
        format,
        level: None,
        password: None,
    }
}

fn pack(sources: &[PathBuf], target: &Path, compression: &Compression) -> Result<PathBuf> {
    create(sources, target, compression, &Control::default(), &quiet)
}

fn unpack(path: &Path, destination: Destination) -> Result<Vec<PathBuf>> {
    extract(path, &destination, None, &Control::default(), &quiet).map(|result| result.created)
}

fn contents(path: &Path) -> Vec<Item> {
    list(path, None, &Control::default()).unwrap()
}

fn paths(items: &[Item]) -> Vec<&str> {
    let mut paths: Vec<&str> = items.iter().map(|item| item.path.as_str()).collect();
    paths.sort();
    paths
}

struct Header<'a> {
    name: &'a str,
    data: &'a [u8],
    kind: u8,
    link: &'a str,
    mode: u32,
}

fn tar_file<'a>(name: &'a str, data: &'a [u8]) -> Header<'a> {
    Header {
        name,
        data,
        kind: b'0',
        link: "",
        mode: 0o644,
    }
}

fn tar_link<'a>(name: &'a str, link: &'a str, kind: u8) -> Header<'a> {
    Header {
        link,
        kind,
        ..tar_file(name, b"")
    }
}

fn build_tar(entries: &[Header]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        let mut block = [0u8; 512];
        let mut put = |offset: usize, bytes: &[u8]| {
            block[offset..offset + bytes.len()].copy_from_slice(bytes);
        };
        put(0, entry.name.as_bytes());
        put(100, format!("{:07o}", entry.mode).as_bytes());
        put(108, b"0000000");
        put(116, b"0000000");
        put(124, format!("{:011o}", entry.data.len()).as_bytes());
        put(136, format!("{:011o}", 1_700_000_000).as_bytes());
        put(148, b"        ");
        put(156, &[entry.kind]);
        put(157, entry.link.as_bytes());
        put(257, b"ustar\x0000");
        put(329, b"0000001");
        put(337, b"0000003");
        let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
        block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend(block);
        out.extend(entry.data);
        out.resize(out.len().next_multiple_of(512), 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

fn rar_header(body: &[u8]) -> Vec<u8> {
    let mut sized = vec![body.len() as u8];
    sized.extend(body);
    let mut out = crc32(&sized).to_le_bytes().to_vec();
    out.extend(sized);
    out
}

fn build_rar(entries: &[(&str, &[u8], Option<&str>)]) -> Vec<u8> {
    let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
    out.extend(rar_header(&[1, 0, 0]));
    for (name, data, link) in entries {
        let mut extra = Vec::new();
        if let Some(link) = link {
            extra.extend([link.len() as u8 + 4, 5, 1, 0, link.len() as u8]);
            extra.extend(link.as_bytes());
        }
        let mode: u32 = if link.is_some() { 0o120777 } else { 0o100644 };
        let mut body = vec![2, if extra.is_empty() { 2 } else { 3 }];
        if !extra.is_empty() {
            body.push(extra.len() as u8);
        }
        body.extend([data.len() as u8, 6, data.len() as u8]);
        body.extend([
            mode as u8 | 0x80,
            (mode >> 7) as u8 | 0x80,
            (mode >> 14) as u8,
        ]);
        body.extend(1_700_000_000u32.to_le_bytes());
        body.extend(crc32(data).to_le_bytes());
        body.extend([0, 1, name.len() as u8]);
        body.extend(name.as_bytes());
        body.extend(&extra);
        out.extend(rar_header(&body));
        out.extend(*data);
    }
    out.extend(rar_header(&[5, 0, 0]));
    out
}

fn rar_volume(number: u8, last: u8, name: &str, part: &[u8], whole: &[u8]) -> Vec<u8> {
    let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
    out.extend(match number {
        0 => rar_header(&[1, 0, 1]),
        _ => rar_header(&[1, 0, 3, number]),
    });
    let mut flags = 2;
    if number > 0 {
        flags |= 8;
    }
    if number < last {
        flags |= 16;
    }
    let sum = crc32(if number < last { part } else { whole });
    let mut body = vec![2, flags, part.len() as u8, 4, whole.len() as u8];
    body.extend([0xa4, 0x83, 0x02]);
    body.extend(sum.to_le_bytes());
    body.extend([0, 1, name.len() as u8]);
    body.extend(name.as_bytes());
    out.extend(rar_header(&body));
    out.extend(part);
    out.extend(rar_header(&[5, 0, u8::from(number < last)]));
    out
}

fn build_cab(name: &str, data: &[u8]) -> Vec<u8> {
    let files = 36 + 8;
    let start = files + 16 + name.len() + 1;
    let total = start + 8 + data.len();
    let mut out = b"MSCF\0\0\0\0".to_vec();
    out.extend((total as u32).to_le_bytes());
    out.extend([0; 4]);
    out.extend((files as u32).to_le_bytes());
    out.extend([0; 4]);
    out.extend([3, 1, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    out.extend((start as u32).to_le_bytes());
    out.extend([1, 0, 0, 0]);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend([0; 4]);
    out.extend([0, 0]);
    out.extend(0x5752u16.to_le_bytes());
    out.extend(0x6000u16.to_le_bytes());
    out.extend([0x20, 0]);
    out.extend(name.as_bytes());
    out.push(0);
    out.extend([0; 4]);
    out.extend((data.len() as u16).to_le_bytes());
    out.extend((data.len() as u16).to_le_bytes());
    out.extend(data);
    out
}

fn compress(program: &str, data: &[u8]) -> Vec<u8> {
    let output = process::capture(
        Command::new(program).arg("-c"),
        Some(data),
        &Control::default(),
    )
    .unwrap();
    assert!(output.success);
    output.stdout
}

fn bsdtar_archive(root: &Path, target: &Path, format: &str, names: &[&str]) {
    process::run(
        Command::new("bsdtar")
            .arg(format!("--format={format}"))
            .arg("-cf")
            .arg(target)
            .arg("-C")
            .arg(root)
            .args(names),
        &Control::default(),
    )
    .unwrap();
}

fn fake_tool(folder: &Path, body: &str) -> PathBuf {
    let path = folder.join("tool");
    process::run(
        Command::new("sh")
            .args([
                "-c",
                "printf '#!/bin/sh\\n[ \"$1\" = -tvvqf ] && exit\\n%s\\n' \"$2\" > \"$1\"; chmod 755 \"$1\"",
                "sh",
            ])
            .arg(&path)
            .arg(body),
        &Control::default(),
    )
    .unwrap();
    path
}

#[test]
fn every_creatable_format_survives_a_round_trip() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    for format in Format::creatable().iter().copied().chain([Format::TarLz4]) {
        let base = folder();
        let tree = base.path().join("tree");
        sample_tree(&tree);
        let out = base.path().join("out");
        fs::create_dir(&out).unwrap();
        let target = out.join(format!("pack.{}", format.extension()));
        let archive = pack(&children(&tree), &target, &plain(format)).unwrap();
        assert_eq!(archive, target, "{format:?}");
        assert_eq!(names_in(&out).len(), 1, "{format:?}");
        assert_eq!(detect(&archive), Some(format));
        assert!(names::by_content(&archive).is_some(), "{format:?}");

        let items = contents(&archive);
        let listed = paths(&items);
        for name in [
            "plain.txt",
            "with space/ünï 日本.txt",
            "-dash",
            "@at",
            ".hidden/.inner",
            "empty folder",
        ] {
            assert!(listed.contains(&name), "{format:?} {name} {listed:?}");
        }
        let big = items.iter().find(|item| item.path == "big.bin").unwrap();
        assert_eq!(big.size, 60_000);
        assert!(!big.is_dir);
        let age = SystemTime::now()
            .duration_since(big.modified.unwrap())
            .unwrap_or_default();
        assert!(age < Duration::from_secs(3 * 3600), "{format:?} {age:?}");
        let empty = items.iter().find(|item| item.path == "empty folder");
        assert!(empty.unwrap().is_dir);

        let created = unpack(&archive, Destination::Here).unwrap();
        assert_eq!(created, [out.join("pack")], "{format:?}");
        let (made, original) = (snapshot(&created[0]), snapshot(&tree));
        for (path, node) in &original {
            assert_eq!(made.get(path), Some(node), "{format:?} {path:?}");
        }
        assert_eq!(made.len(), original.len(), "{format:?}");
        assert_eq!(names_in(&out).len(), 2, "{format:?}");
    }
}

#[test]
fn listed_names_keep_line_breaks() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let source = write(base.path(), "a\nb", "x");
    for format in [Format::Zip, Format::TarGz] {
        let target = base.path().join(format!("p.{}", format.extension()));
        pack(std::slice::from_ref(&source), &target, &plain(format)).unwrap();
        assert_eq!(paths(&contents(&target)), ["a\nb"]);
    }
}

#[test]
fn levels_from_one_to_nine_and_beyond_are_accepted() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let source = write(base.path(), "text", "text ".repeat(3000));
    for format in Format::creatable() {
        for level in [0, 1, 9, 50] {
            let target = base.path().join(format!("{level}.{}", format.extension()));
            let compression = Compression {
                format: *format,
                level: Some(level),
                password: None,
            };
            let archive = pack(std::slice::from_ref(&source), &target, &compression).unwrap();
            let out = base.path().join("out");
            let created = unpack(&archive, Destination::Folder(out.clone())).unwrap();
            assert_eq!(fs::read(&created[0]).unwrap(), fs::read(&source).unwrap());
            fs::remove_dir_all(out).unwrap();
        }
    }
}

#[test]
fn zip_and_7z_work_without_the_7z_program() {
    if !has(&["bsdtar"]) {
        return;
    }
    let tools = Tools {
        bsdtar: process::find_program("bsdtar"),
        ..Tools::default()
    };
    let control = Control::default();
    for format in [Format::Zip, Format::SevenZip] {
        let base = folder();
        let tree = base.path().join("tree");
        write(&tree, "a/b.txt", "text");
        symlink("b.txt", tree.join("a/link")).unwrap();
        let target = base.path().join(format!("p.{}", format.extension()));
        let sources = children(&tree);
        let archive =
            create::create(&sources, &target, &plain(format), &tools, &control, &quiet).unwrap();
        let items = listing::list(&archive, &tools, None, &control).unwrap();
        assert_eq!(paths(&items), ["a", "a/b.txt", "a/link"]);
        let report = extract::extract(
            &archive,
            &Destination::OwnFolder,
            &tools,
            None,
            &control,
            &quiet,
        )
        .unwrap();
        assert_eq!(report.created, [base.path().join("p")]);
        assert_eq!(snapshot(&base.path().join("p")), snapshot(&tree));
        let secret = Compression {
            password: Some("pw".into()),
            ..plain(format)
        };
        let error = create::create(&sources, &target, &secret, &tools, &control, &quiet);
        assert!(matches!(error, Err(Error::MissingProgram(name)) if name == "7z"));
        assert_eq!(names_in(base.path()).len(), 3);
    }
}

#[test]
fn extracting_here_keeps_a_single_item_and_groups_several() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let single = write(
        base.path(),
        "single.tar",
        build_tar(&[tar_file("top/a", b"1"), tar_file("top/b", b"2")]),
    );
    assert_eq!(
        unpack(&single, Destination::Here).unwrap(),
        [base.path().join("top")]
    );
    let lone = write(
        base.path(),
        "lone.tar",
        build_tar(&[tar_file("file.txt", b"1")]),
    );
    assert_eq!(
        unpack(&lone, Destination::Here).unwrap(),
        [base.path().join("file.txt")]
    );
    let many = write(
        base.path(),
        "many.tar",
        build_tar(&[tar_file("a", b"1"), tar_file("b", b"2")]),
    );
    let created = unpack(&many, Destination::Here).unwrap();
    assert_eq!(created, [base.path().join("many")]);
    assert_eq!(names_in(&created[0]), ["a", "b"]);
}

#[test]
fn own_folders_are_not_nested_twice() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let same = write(
        base.path(),
        "app.tar",
        build_tar(&[tar_file("app/a", b"1")]),
    );
    let created = unpack(&same, Destination::OwnFolder).unwrap();
    assert_eq!(created, [base.path().join("app")]);
    assert_eq!(names_in(&created[0]), ["a"]);
    let other = write(
        base.path(),
        "other.tar",
        build_tar(&[tar_file("app/a", b"1")]),
    );
    let created = unpack(&other, Destination::OwnFolder).unwrap();
    assert_eq!(created, [base.path().join("other")]);
    assert_eq!(names_in(&created[0]), ["app"]);
    let file = write(base.path(), "f.tar", build_tar(&[tar_file("f", b"1")]));
    let created = unpack(&file, Destination::OwnFolder).unwrap();
    assert_eq!(names_in(&created[0]), ["f"]);
}

#[test]
fn collisions_get_free_names_and_leave_existing_files_alone() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    write(base.path(), "top/a", "old");
    let archive = write(
        base.path(),
        "x.tar",
        build_tar(&[tar_file("top/a", b"new")]),
    );
    let first = unpack(&archive, Destination::Here).unwrap();
    let second = unpack(&archive, Destination::Here).unwrap();
    assert_eq!(first, [base.path().join("top (2)")]);
    assert_eq!(second, [base.path().join("top (3)")]);
    assert_eq!(fs::read(base.path().join("top/a")).unwrap(), b"old");
    assert_eq!(fs::read(base.path().join("top (2)/a")).unwrap(), b"new");

    write(base.path(), "x", "a file");
    let created = unpack(&archive, Destination::OwnFolder).unwrap();
    assert_eq!(created, [base.path().join("x (2)")]);

    let target = base.path().join("target");
    write(&target, "one.txt", "old");
    let several = write(
        base.path(),
        "y.tar",
        build_tar(&[tar_file("one.txt", b"new"), tar_file("two.txt", b"new")]),
    );
    let created = unpack(&several, Destination::Folder(target.clone())).unwrap();
    assert_eq!(
        created,
        [target.join("one (2).txt"), target.join("two.txt")]
    );
    assert_eq!(fs::read(target.join("one.txt")).unwrap(), b"old");
}

#[test]
fn a_missing_target_folder_is_made_and_removed_again_on_failure() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let target = base.path().join("new/deep");
    let good = write(base.path(), "g.tar", build_tar(&[tar_file("a", b"1")]));
    let bad = write(base.path(), "b.tar.gz", "nonsense");
    assert!(unpack(&bad, Destination::Folder(target.clone())).is_err());
    assert!(!target.exists());
    let created = unpack(&good, Destination::Folder(target.clone())).unwrap();
    assert_eq!(created, [target.join("a")]);
    let file = write(base.path(), "file", "");
    let error = unpack(&good, Destination::Folder(file)).unwrap_err();
    assert!(error.to_string().ends_with("is not a folder"));
}

#[test]
fn empty_archives_are_handled() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let archives = [
        write(base.path(), "t.tar", build_tar(&[])),
        write(base.path(), "z.zip", build_zip(&[])),
        write(
            base.path(),
            "s.7z",
            unhex("377abcaf271c00048d9bd50f0000000000000000000000000000000000000000"),
        ),
    ];
    for archive in archives {
        assert_eq!(contents(&archive), [], "{archive:?}");
        let created = unpack(&archive, Destination::Here).unwrap();
        assert_eq!(created, [base.path().join(stem(&archive))]);
        assert_eq!(names_in(&created[0]), Vec::<String>::new());
        let inside = Destination::Folder(base.path().join("inside"));
        assert_eq!(unpack(&archive, inside).unwrap(), Vec::<PathBuf>::new());
    }
}

#[test]
fn damaged_archives_fail_and_leave_nothing_behind() {
    if !has(&["bsdtar", "7z", "gzip", "xz", "zstd", "bzip2", "lz4"]) {
        return;
    }
    let source = folder();
    let noise: Vec<u8> = (0..40_000u32)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    write(source.path(), "noise", &noise);
    let formats = Format::creatable().iter().chain([&Format::TarLz4]);
    let mut samples: Vec<(String, Vec<u8>)> = formats
        .map(|format| {
            let name = format!("a.{}", format.extension());
            let target = source.path().join(&name);
            pack(&[source.path().join("noise")], &target, &plain(*format)).unwrap();
            (name, fs::read(target).unwrap())
        })
        .collect();
    for (extension, program) in [
        ("gz", "gzip"),
        ("xz", "xz"),
        ("zst", "zstd"),
        ("bz2", "bzip2"),
        ("lz4", "lz4"),
    ] {
        samples.push((format!("s.{extension}"), compress(program, &noise)));
    }
    samples.push(("r.rar".into(), build_rar(&[("a", &noise[..100], None)])));
    for (name, bytes) in samples {
        for broken in [&bytes[..bytes.len() / 2], b"garbage garbage", b""] {
            let base = folder();
            let archive = write(base.path(), &name, broken);
            for destination in [Destination::Here, Destination::OwnFolder] {
                let result = unpack(&archive, destination);
                let error = result.map(|created| (name.clone(), broken.len(), created));
                assert!(
                    matches!(error, Err(Error::Invalid(_) | Error::Command { .. })),
                    "{name} {} {error:?}",
                    broken.len()
                );
                assert_eq!(names_in(base.path()), [name.as_str()], "{name}");
            }
        }
    }
}

#[test]
fn a_zip_cut_between_two_entries_is_not_taken_for_a_whole_one() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let bytes = build_zip(&[Sample::file(b"a", b"1"), Sample::file(b"b", b"2")]);
    let archive = write(base.path(), "cut.zip", &bytes[..32]);
    let error = unpack(&archive, Destination::Here).unwrap_err();
    assert_eq!(error.to_string(), "cut.zip is damaged or incomplete");
    assert!(list(&archive, None, &Control::default()).is_err());
    let tools = Tools {
        bsdtar: process::find_program("bsdtar"),
        ..Tools::default()
    };
    let result = extract::extract(
        &archive,
        &Destination::Here,
        &tools,
        None,
        &Control::default(),
        &quiet,
    );
    assert!(matches!(result, Err(Error::MissingProgram(name)) if name == "7z"));
    assert_eq!(names_in(base.path()), ["cut.zip"]);
}

#[test]
fn damaged_archives_are_named_in_plain_words() {
    if !has(&["bsdtar", "7z", "gzip"]) {
        return;
    }
    let base = folder();
    for name in ["a.zip", "a.7z", "a.tar.xz", "a.gz", "a.rar", "a.cab"] {
        let archive = write(base.path(), name, "garbage garbage garbage");
        assert_eq!(
            unpack(&archive, Destination::Here).unwrap_err().to_string(),
            format!("{name} is damaged or incomplete")
        );
        let listed = list(&archive, None, &Control::default());
        assert!(
            matches!(listed, Err(Error::Invalid(_))),
            "{name} {listed:?}"
        );
    }
    let text = write(base.path(), "notes.txt", "hello");
    assert_eq!(
        unpack(&text, Destination::Here).unwrap_err().to_string(),
        "notes.txt is not an archive that can be opened"
    );
    assert!(matches!(
        unpack(&base.path().join("missing.zip"), Destination::Here),
        Err(Error::Io { .. })
    ));
    assert!(unpack(base.path(), Destination::Here).is_err());
}

#[test]
fn passwords_protect_zip_and_7z() {
    if !has(&["7z", "bsdtar"]) {
        return;
    }
    for (format, password) in [
        (Format::Zip, "pass word \"'\\$x"),
        (Format::SevenZip, "pässwörd 日本"),
        (Format::SevenZip, "-dash"),
    ] {
        let base = folder();
        let tree = base.path().join("tree");
        write(&tree, "secret name.txt", "secret text");
        write(&tree, "empty", "");
        write(&tree, "folder/inner", "more");
        let target = base.path().join(format!("p.{}", format.extension()));
        let compression = Compression {
            format,
            level: Some(1),
            password: Some(password.into()),
        };
        let archive = pack(&children(&tree), &target, &compression).unwrap();
        let bytes = fs::read(&archive).unwrap();
        let has_text = |text: &[u8]| bytes.windows(text.len()).any(|part| part == text);
        assert!(!has_text(b"secret text"));
        assert_eq!(has_text(b"secret name.txt"), format == Format::Zip);

        let control = Control::default();
        for missing in [None, Some("")] {
            assert!(matches!(
                list(&archive, missing, &control),
                Err(Error::PasswordNeeded)
            ));
            assert!(matches!(
                extract(&archive, &Destination::Here, missing, &control, &quiet),
                Err(Error::PasswordNeeded)
            ));
        }
        assert!(matches!(
            list(&archive, Some("wrong"), &control),
            Err(Error::WrongPassword)
        ));
        assert!(matches!(
            extract(
                &archive,
                &Destination::Here,
                Some("wrong"),
                &control,
                &quiet
            ),
            Err(Error::WrongPassword)
        ));
        assert_eq!(names_in(base.path()).len(), 2, "{format:?}");

        let items = list(&archive, Some(password), &control).unwrap();
        assert_eq!(
            paths(&items),
            ["empty", "folder", "folder/inner", "secret name.txt"]
        );
        let shown = inspect(&archive, None, &control);
        match format {
            Format::Zip => {
                let shown = shown.unwrap();
                assert!(shown.encrypted);
                assert_eq!(shown.items.len(), 4);
            }
            _ => assert!(matches!(shown, Err(Error::PasswordNeeded))),
        }
        assert!(
            inspect(&archive, Some(password), &control)
                .unwrap()
                .encrypted
        );
        let created = extract(
            &archive,
            &Destination::Here,
            Some(password),
            &control,
            &quiet,
        )
        .unwrap()
        .created;
        assert_eq!(snapshot(&created[0]), snapshot(&tree));
    }
}

#[test]
fn a_password_for_a_plain_archive_is_ignored() {
    if !has(&["7z", "bsdtar"]) {
        return;
    }
    let base = folder();
    let source = write(base.path(), "a", "x");
    let control = Control::default();
    for format in [Format::Zip, Format::SevenZip, Format::TarGz] {
        let target = base.path().join(format!("p.{}", format.extension()));
        pack(std::slice::from_ref(&source), &target, &plain(format)).unwrap();
        assert_eq!(list(&target, Some("pw"), &control).unwrap().len(), 1);
        assert!(!inspect(&target, Some("pw"), &control).unwrap().encrypted);
        let created = extract(
            &target,
            &Destination::OwnFolder,
            Some("pw"),
            &control,
            &quiet,
        );
        assert_eq!(names_in(&created.unwrap().created[0]), ["a"]);
    }
}

#[test]
fn passwords_never_reach_a_command_line() {
    let base = folder();
    let log = base.path().join("log");
    let tool = fake_tool(
        base.path(),
        &format!("printf '%s\\n' \"$@\" >> '{}'; exit 2", log.display()),
    );
    let tools = Tools {
        bsdtar: Some(tool.clone()),
        seven_zip: Some(tool.clone()),
        unrar: Some(tool),
    };
    let control = Control::default();
    let source = write(base.path(), "source", "x");
    let zip = write(
        base.path(),
        "a.zip",
        build_zip(&[Sample {
            flags: 1,
            ..Sample::file(b"a", b"x")
        }]),
    );
    let seven = write(base.path(), "a.7z", b"7z\xbc\xaf\x27\x1c");
    let rar = write(base.path(), "a.rar", b"Rar!\x1a\x07\x01\x00");
    for archive in [zip, seven, rar] {
        let _ = listing::list(&archive, &tools, Some("sesame"), &control);
        let here = Destination::Here;
        let _ = extract::extract(&archive, &here, &tools, Some("sesame"), &control, &quiet);
    }
    for format in [Format::Zip, Format::SevenZip] {
        let compression = Compression {
            password: Some("sesame".into()),
            ..plain(format)
        };
        let target = base.path().join("new");
        let sources = std::slice::from_ref(&source);
        assert!(create::create(sources, &target, &compression, &tools, &control, &quiet).is_err());
        assert!(!target.exists());
    }
    let log = fs::read_to_string(log).unwrap();
    assert!(log.contains("a.zip") && log.contains("a.rar") && log.contains("-mhe=on"));
    assert!(!log.contains("sesame"));
}

#[test]
fn rar_archives_are_read_with_and_without_7z() {
    let find = |name| process::find_program(name);
    let choices = [
        Tools {
            seven_zip: find("7z"),
            ..Tools::default()
        },
        Tools {
            unrar: find("unrar"),
            ..Tools::default()
        },
    ];
    let control = Control::default();
    for tools in choices {
        if tools.seven_zip.is_none() && tools.unrar.is_none() {
            continue;
        }
        let base = folder();
        let many = write(
            base.path(),
            "plain.rar",
            build_rar(&[("dir/ünï code.txt", b"hello", None), ("b", b"1", None)]),
        );
        let items = listing::list(&many, &tools, None, &control).unwrap();
        assert_eq!(paths(&items), ["b", "dir/ünï code.txt"]);
        assert_eq!(items.iter().map(|item| item.size).max(), Some(5));
        assert!(items.iter().all(|item| item.modified.is_some()));
        let here = Destination::Here;
        let report = extract::extract(&many, &here, &tools, None, &control, &quiet).unwrap();
        assert_eq!(report.created, [base.path().join("plain")]);
        let text = base.path().join("plain/dir/ünï code.txt");
        assert_eq!(fs::read(text).unwrap(), b"hello");

        for (name, hex) in [("enc.rar", ENCRYPTED_RAR), ("hidden.rar", HIDDEN_RAR)] {
            let archive = write(base.path(), name, unhex(hex));
            let run = |password| {
                extract::extract(&archive, &here, &tools, password, &control, &quiet)
                    .map(|report| report.created)
            };
            let show = |password| listing::list(&archive, &tools, password, &control);
            assert!(matches!(run(None), Err(Error::PasswordNeeded)), "{name}");
            assert!(matches!(show(None), Err(Error::PasswordNeeded)), "{name}");
            assert!(matches!(run(Some("no")), Err(Error::WrongPassword)));
            assert!(matches!(show(Some("no")), Err(Error::WrongPassword)));
            assert_eq!(paths(&show(Some("pw")).unwrap()), ["secret.txt"]);
            let created = run(Some("pw")).unwrap();
            assert_eq!(created, [base.path().join("secret.txt")]);
            assert_eq!(fs::read(&created[0]).unwrap(), b"secret rar");
            fs::remove_file(&created[0]).unwrap();
        }
        assert_eq!(names_in(base.path()).len(), 4);
    }
}

#[test]
fn rar_parts_open_from_any_part_and_need_all_of_them() {
    let find = |name| process::find_program(name);
    let choices = [
        Tools {
            seven_zip: find("7z"),
            ..Tools::default()
        },
        Tools {
            unrar: find("unrar"),
            ..Tools::default()
        },
        Tools::find(),
    ];
    let here = Destination::Here;
    let control = Control::default();
    for tools in choices {
        if tools.seven_zip.is_none() && tools.unrar.is_none() {
            continue;
        }
        let base = folder();
        let whole = b"first half, second half";
        let first = rar_volume(0, 1, "text", &whole[..11], whole);
        write(base.path(), "x.part1.rar", first);
        let second = write(
            base.path(),
            "x.part2.rar",
            rar_volume(1, 1, "text", &whole[11..], whole),
        );
        let run = |path: &Path| extract::extract(path, &here, &tools, None, &control, &quiet);
        let created = run(&second).unwrap().created;
        assert_eq!(created, [base.path().join("text")]);
        assert_eq!(fs::read(&created[0]).unwrap(), whole);
        fs::remove_file(&created[0]).unwrap();
        fs::remove_file(&second).unwrap();
        let left = run(&base.path().join("x.part1.rar"));
        assert!(matches!(left, Err(Error::Invalid(_))), "{left:?}");
        assert_eq!(names_in(base.path()), ["x.part1.rar"]);
    }
}

#[test]
fn hostile_tar_archives_stay_inside() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let area = base.path().join("area/deep");
    let victim = write(base.path(), "victim/file", "precious");
    let outside = base.path().join("victim");
    let absolute = base.path().join("absolute.txt");
    let outside = outside.to_str().unwrap();
    let archive = write(
        &area,
        "bad.tar",
        build_tar(&[
            tar_file("ok.txt", b"fine"),
            tar_file("../../escape.txt", b"evil"),
            tar_file("sub/../../../escape.txt", b"evil"),
            tar_file(absolute.to_str().unwrap(), b"evil"),
            tar_link("direct", outside, b'2'),
            tar_file("direct/file", b"evil"),
            tar_link("climb", "../../../../victim", b'2'),
            tar_file("climb/file", b"evil"),
            tar_link("hard", victim.to_str().unwrap(), b'1'),
            tar_file("hard", b"evil"),
            tar_link("hard2", "../../../../victim/file", b'1'),
            tar_link("swap", victim.to_str().unwrap(), b'2'),
            tar_file("swap", b"evil"),
            Header {
                mode: 0o6755,
                ..tar_file("suid", b"x")
            },
            tar_link("device", "", b'3'),
            tar_link("block", "", b'4'),
            tar_link("pipe", "", b'6'),
            tar_link("good", "ok.txt", b'2'),
        ]),
    );
    let report = extract_with_report(
        &archive,
        &Destination::Here,
        None,
        &Control::default(),
        &quiet,
    )
    .unwrap();
    assert_eq!(report.created, [area.join("bad")]);
    assert_eq!(fs::read(&victim).unwrap(), b"precious");
    assert_eq!(fs::metadata(&victim).unwrap().nlink(), 1);
    assert_eq!(names_in(base.path()), ["area", "victim"]);
    assert_eq!(names_in(&base.path().join("area")), ["deep"]);
    assert_eq!(names_in(&area), ["bad", "bad.tar"]);
    let bad = area.join("bad");
    for gone in ["direct", "climb", "device", "block", "pipe", "hard2"] {
        assert!(names::is_free(&bad.join(gone)), "{gone}");
    }
    assert_eq!(fs::read(bad.join("good")).unwrap(), b"fine");
    assert_eq!(
        fs::metadata(bad.join("suid")).unwrap().mode() & 0o7777,
        0o755
    );
    assert!(!bad.join("swap").is_symlink());
    let skipped: Vec<&str> = report
        .skipped
        .iter()
        .map(|item| item.path.as_str())
        .collect();
    for name in [
        "direct",
        "climb",
        "device",
        "block",
        "pipe",
        "../../escape.txt",
    ] {
        assert!(skipped.contains(&name), "{name} {skipped:?}");
    }
    let items = contents(&archive);
    assert!(paths(&items).contains(&"ok.txt"));
}

#[test]
fn hostile_zip_and_rar_archives_stay_inside() {
    let find = |name| process::find_program(name);
    let choices = [
        Tools {
            seven_zip: find("7z"),
            ..Tools::default()
        },
        Tools {
            bsdtar: find("bsdtar"),
            ..Tools::default()
        },
        Tools {
            unrar: find("unrar"),
            ..Tools::default()
        },
    ];
    for tools in choices {
        if tools.seven_zip.is_none() && tools.bsdtar.is_none() && tools.unrar.is_none() {
            continue;
        }
        let base = folder();
        let area = base.path().join("area/deep");
        let victim = write(base.path(), "victim/file", "precious");
        let outside = base.path().join("victim");
        let outside = outside.to_str().unwrap();
        let absolute = base.path().join("absolute.txt");
        let absolute = absolute.to_str().unwrap();
        let climb = "../../../../victim";
        let zip = build_zip(&[
            Sample::file(b"ok.txt", b"fine"),
            Sample::file(b"../../escape.txt", b"evil"),
            Sample::file(absolute.as_bytes(), b"evil"),
            Sample::link(b"direct", outside.as_bytes()),
            Sample::file(b"direct/file", b"evil"),
            Sample::link(b"climb", climb.as_bytes()),
            Sample::file(b"climb/file", b"evil"),
            Sample {
                mode: 0o106755,
                ..Sample::file(b"suid", b"x")
            },
        ]);
        let rar = build_rar(&[
            ("ok.txt", b"fine", None),
            ("../../escape.txt", b"evil", None),
            (absolute, b"evil", None),
            ("direct", b"", Some(outside)),
            ("direct/file", b"evil", None),
            ("climb", b"", Some(climb)),
            ("climb/file", b"evil", None),
        ]);
        let mut archives = Vec::new();
        if tools.unrar.is_none() {
            archives.push(write(&area, "bad.zip", zip));
        }
        if tools.bsdtar.is_none() && absolute.len() < 90 {
            archives.push(write(&area, "bad.rar", rar));
        }
        for archive in archives {
            let report = extract::extract(
                &archive,
                &Destination::OwnFolder,
                &tools,
                None,
                &Control::default(),
                &quiet,
            );
            assert_eq!(fs::read(&victim).unwrap(), b"precious");
            assert_eq!(names_in(&base.path().join("victim")), ["file"]);
            assert_eq!(names_in(base.path()), ["area", "victim"]);
            assert_eq!(names_in(&base.path().join("area")), ["deep"]);
            let report = match report {
                Ok(report) => report,
                Err(error) => {
                    assert!(tools.seven_zip.is_some(), "{error}");
                    assert!(names_in(&area).iter().all(|name| name.starts_with("bad.")));
                    continue;
                }
            };
            let bad = &report.created[0];
            assert_eq!(fs::read(bad.join("ok.txt")).unwrap(), b"fine");
            for entry in walkdir::WalkDir::new(bad) {
                let entry = entry.unwrap();
                assert!(!entry.path_is_symlink(), "{:?}", entry.path());
                let mode = fs::symlink_metadata(entry.path()).unwrap().mode();
                assert_eq!(mode & 0o6000, 0);
            }
            assert!(!report.skipped.is_empty());
            super::stage::remove_all(bad).unwrap();
        }
    }
}

#[test]
fn an_archive_with_only_unsafe_entries_is_refused() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let area = base.path().join("area");
    let archive = write(
        &area,
        "bad.tar",
        build_tar(&[tar_file("../a", b"1"), tar_link("l", "/etc", b'2')]),
    );
    let error = unpack(&archive, Destination::Here).unwrap_err();
    assert_eq!(
        error.to_string(),
        "bad.tar contains nothing that can be extracted safely"
    );
    assert_eq!(names_in(base.path()), ["area"]);
    assert_eq!(names_in(&area), ["bad.tar"]);
}

#[test]
fn single_streams_become_one_file() {
    let programs = [
        (Format::Gz, "gzip"),
        (Format::Xz, "xz"),
        (Format::Zst, "zstd"),
        (Format::Bz2, "bzip2"),
        (Format::Lz4, "lz4"),
    ];
    for (format, program) in programs {
        if !has(&[program]) {
            continue;
        }
        let base = folder();
        let name = format!("notes 1.txt.{}", format.extension());
        let archive = write(base.path(), &name, compress(program, b"some text"));
        let stamp = tool::unix_time(1_600_000_000, 0).unwrap();
        let file = fs::File::options().write(true).open(&archive).unwrap();
        file.set_modified(stamp).unwrap();
        let items = contents(&archive);
        assert_eq!(paths(&items), ["notes 1.txt"]);
        assert_eq!(items[0].size, 9);
        let created = unpack(&archive, Destination::Here).unwrap();
        assert_eq!(created, [base.path().join("notes 1.txt")]);
        assert_eq!(fs::read(&created[0]).unwrap(), b"some text");
        let metadata = fs::metadata(&created[0]).unwrap();
        assert_eq!(metadata.modified().unwrap(), stamp);
        let created = unpack(&archive, Destination::Here).unwrap();
        assert_eq!(created, [base.path().join("notes 1 (2).txt")]);
    }
}

#[test]
fn trailing_bytes_after_gzip_data_are_tolerated() {
    if !has(&["gzip"]) {
        return;
    }
    let base = folder();
    let mut bytes = compress("gzip", b"text");
    bytes.extend(b"rubbish");
    let archive = write(base.path(), "a.gz", bytes);
    let created = unpack(&archive, Destination::Here).unwrap();
    assert_eq!(fs::read(&created[0]).unwrap(), b"text");
    assert_eq!(contents(&archive)[0].size, 4);
}

#[test]
fn content_wins_over_a_wrong_or_missing_extension() {
    if !has(&["bsdtar", "7z", "gzip"]) {
        return;
    }
    let base = folder();
    let zip = build_zip(&[Sample::file(b"page.txt", b"zip")]);
    let comic = write(base.path(), "comic.cbr", &zip);
    assert_eq!(paths(&contents(&comic)), ["page.txt"]);
    let created = unpack(&comic, Destination::OwnFolder).unwrap();
    assert_eq!(names_in(&created[0]), ["page.txt"]);
    let bare = write(base.path(), "bare", &zip);
    assert_eq!(detect(&bare), Some(Format::Zip));
    let created = unpack(&bare, Destination::OwnFolder).unwrap();
    assert_eq!(created, [base.path().join("bare (2)")]);
    let tar = build_tar(&[tar_file("inside", b"tar")]);
    let package = write(base.path(), "p.unitypackage", compress("gzip", &tar));
    assert_eq!(detect(&package), Some(Format::Gz));
    let created = unpack(&package, Destination::OwnFolder).unwrap();
    assert_eq!(created, [base.path().join("p")]);
    assert_eq!(names_in(&created[0]), ["inside"]);
    let named = write(base.path(), "really.gz", &tar);
    let created = unpack(&named, Destination::OwnFolder).unwrap();
    assert_eq!(names_in(&created[0]), ["inside"]);
}

#[test]
fn package_and_image_formats_are_read() {
    if !has(&["bsdtar", "7z", "gzip"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    write(&tree, "debian-binary", "2.0\n");
    write(&tree, "folder/a file.txt", "text");
    let flat = ["debian-binary"];
    let deep = ["debian-binary", "folder"];
    bsdtar_archive(&tree, &base.path().join("a.deb"), "argnu", &flat);
    bsdtar_archive(&tree, &base.path().join("a.cpio"), "newc", &deep);
    bsdtar_archive(&tree, &base.path().join("a.iso"), "iso9660", &deep);
    bsdtar_archive(&tree, &base.path().join("a.jar"), "zip", &deep);
    write(
        base.path(),
        "a.cab",
        build_cab("folder\\a file.txt", b"text"),
    );
    let mut rpm = b"\xed\xab\xee\xdb\x03\0\0\0".to_vec();
    rpm.resize(96, 0);
    for _ in 0..2 {
        rpm.extend(b"\x8e\xad\xe8\x01\0\0\0\0\0\0\0\0\0\0\0\0");
    }
    let cpio = fs::read(base.path().join("a.cpio")).unwrap();
    rpm.extend(compress("gzip", &cpio));
    write(base.path(), "a.rpm", rpm);
    for (name, format) in [
        ("a.deb", Format::Deb),
        ("a.cpio", Format::Cpio),
        ("a.iso", Format::Iso),
        ("a.jar", Format::Jar),
        ("a.cab", Format::Cab),
        ("a.rpm", Format::Rpm),
    ] {
        let archive = base.path().join(name);
        assert_eq!(detect(&archive), Some(format));
        assert!(names::by_content(&archive).is_some(), "{name}");
        let listed = contents(&archive);
        assert!(!listed.is_empty(), "{name}");
        let created = unpack(&archive, Destination::OwnFolder).unwrap();
        let text = created[0].join("folder/a file.txt");
        if format == Format::Deb {
            assert_eq!(names_in(&created[0]), ["debian-binary"]);
        } else {
            assert_eq!(fs::read(&text).unwrap(), b"text", "{name}");
            assert!(paths(&listed).contains(&"folder/a file.txt"), "{name}");
            fs::write(&text, "changed").unwrap();
        }
        fs::remove_dir_all(&created[0]).unwrap();
    }
}

#[test]
fn split_archives_open_from_any_part_and_need_the_first() {
    if !has(&["7z"]) {
        return;
    }
    let base = folder();
    let noise: Vec<u8> = (0..30_000u32)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 11) as u8)
        .collect();
    write(base.path(), "in/noise", &noise);
    for (kind, name) in [("-t7z", "v.7z"), ("-tzip", "v.zip")] {
        process::run(
            Command::new("7z")
                .args(["a", kind, "-mx=0", "-v10k", "-bso0"])
                .arg(base.path().join(name))
                .arg(base.path().join("in/noise")),
            &Control::default(),
        )
        .unwrap();
        let second = base.path().join(format!("{name}.002"));
        assert!(detect(&second).is_some());
        assert_eq!(contents(&second)[0].size, 30_000);
        let created = unpack(&second, Destination::Here).unwrap();
        assert_eq!(created, [base.path().join("noise")]);
        assert_eq!(fs::read(&created[0]).unwrap(), noise);
        fs::remove_file(&created[0]).unwrap();
        let first = base.path().join(format!("{name}.001"));
        let third = base.path().join(format!("{name}.003"));
        fs::remove_file(&third).unwrap();
        let before = names_in(base.path());
        assert!(unpack(&first, Destination::Here).is_err());
        assert_eq!(names_in(base.path()), before);
        fs::remove_file(&first).unwrap();
        assert_eq!(
            unpack(&second, Destination::Here).unwrap_err().to_string(),
            format!("The first part, {name}.001, is missing")
        );
    }
}

#[test]
fn names_in_utf8_without_a_mark_are_kept() {
    if !has(&["7z"]) {
        return;
    }
    for host in [0, 3] {
        let base = folder();
        let sample = Sample {
            host,
            ..Sample::file("日本/é.txt".as_bytes(), b"1")
        };
        let archive = write(base.path(), "a.zip", build_zip(&[sample]));
        assert_eq!(paths(&contents(&archive)), ["日本/é.txt"]);
        let created = unpack(&archive, Destination::Here).unwrap();
        assert_eq!(created, [base.path().join("日本")]);
        assert_eq!(names_in(&created[0]), ["é.txt"]);
    }
}

#[test]
fn old_japanese_and_windows_names_are_decoded() {
    if !has(&["bsdtar", "iconv", "7z"]) {
        return;
    }
    let base = folder();
    let dos = |name: &'static [u8], data: &'static [u8]| Sample {
        host: 0,
        mode: 0,
        ..Sample::file(name, data)
    };
    let archive = write(
        base.path(),
        "booth.zip",
        build_zip(&[
            dos(b"\x93\xfa\x96{/\x95\\.txt", b"1"),
            dos(b"\x93\xfa\x96{/readme.txt", b"2"),
        ]),
    );
    let expected = ["日本/readme.txt", "日本/表.txt"];
    assert_eq!(paths(&contents(&archive)), expected);
    for tools in [
        Tools {
            bsdtar: process::find_program("bsdtar"),
            ..Tools::default()
        },
        Tools {
            seven_zip: process::find_program("7z"),
            ..Tools::default()
        },
    ] {
        let report = extract::extract(
            &archive,
            &Destination::Here,
            &tools,
            None,
            &Control::default(),
            &quiet,
        )
        .unwrap();
        assert_eq!(report.created, [base.path().join("日本")]);
        assert_eq!(names_in(&report.created[0]), ["readme.txt", "表.txt"]);
        fs::remove_dir_all(&report.created[0]).unwrap();
    }
    let windows = write(
        base.path(),
        "win.zip",
        build_zip(&[dos(b"dir\\caf\x82.txt", b"1")]),
    );
    assert_eq!(paths(&contents(&windows)), ["dir/café.txt"]);
    let created = unpack(&windows, Destination::Here).unwrap();
    assert_eq!(created, [base.path().join("dir")]);
    assert_eq!(names_in(&created[0]), ["café.txt"]);
}

#[test]
fn entries_with_the_same_name_are_both_kept() {
    if !has(&["7z"]) {
        return;
    }
    let base = folder();
    let archive = write(
        base.path(),
        "twice.zip",
        build_zip(&[
            Sample::file(b"a.txt", b"one"),
            Sample::file(b"a.txt", b"two"),
        ]),
    );
    let created = unpack(&archive, Destination::Here).unwrap();
    let mut texts: Vec<Vec<u8>> = children(&created[0])
        .iter()
        .map(|path| fs::read(path).unwrap())
        .collect();
    texts.sort();
    assert_eq!(texts, [b"one".to_vec(), b"two".to_vec()]);
}

#[test]
fn archives_with_odd_names_open() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    write(base.path(), "wild1.zip", "not this one");
    for name in ["wild*.zip", "-x.zip", "@y.zip", "new\nline.zip", " a .zip"] {
        let archive = write(
            base.path(),
            name,
            build_zip(&[Sample::file(b"one", b"1"), Sample::file(b"two", b"2")]),
        );
        let created = unpack(&archive, Destination::Here).unwrap();
        assert_eq!(created, [base.path().join(stem(&archive))]);
        let tools = Tools {
            seven_zip: process::find_program("7z"),
            ..Tools::default()
        };
        let report = extract::extract(
            &archive,
            &Destination::Here,
            &tools,
            None,
            &Control::default(),
            &quiet,
        );
        assert_eq!(names_in(&report.unwrap().created[0]), ["one", "two"]);
    }
    let raw = base
        .path()
        .join(OsString::from_vec(b"raw\xff.tar".to_vec()));
    fs::write(&raw, build_tar(&[tar_file("a", b"1"), tar_file("b", b"2")])).unwrap();
    let created = unpack(&raw, Destination::Here).unwrap();
    assert_eq!(
        created,
        [base.path().join(OsString::from_vec(b"raw\xff".to_vec()))]
    );
}

#[test]
fn progress_starts_empty_never_falls_and_ends_full() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    write(&tree, "a", vec![1u8; 200_000]);
    write(&tree, "b", vec![2u8; 100_000]);
    for format in [Format::Zip, Format::SevenZip, Format::TarZst] {
        let seen = RefCell::new(Vec::new());
        let report = |progress: &Progress| seen.borrow_mut().push(progress.clone());
        let control = Control::default();
        let target = base.path().join(format!("p.{}", format.extension()));
        let sources = children(&tree);
        create(&sources, &target, &plain(format), &control, &report).unwrap();
        let made = seen.take();
        assert_eq!(made[0].total_bytes, 300_000);
        assert_eq!(made.last().unwrap().done_items, 2);
        extract(&target, &Destination::Here, None, &control, &report).unwrap();
        for updates in [made, seen.take()] {
            assert_eq!(updates[0].fraction(), 0.0);
            assert!(!updates[0].current.is_empty());
            assert!(updates.is_sorted_by(|a, b| a.fraction() <= b.fraction()));
            let last = updates.last().unwrap();
            assert_eq!(last.fraction(), 1.0);
            assert_eq!(last.done_bytes, last.total_bytes);
            assert_eq!(last.done_items, last.total_items);
        }
        fs::remove_dir_all(base.path().join("p")).unwrap();
    }
    let empty = write(base.path(), "empty", "");
    let last = RefCell::new(Progress::default());
    let report = |progress: &Progress| *last.borrow_mut() = progress.clone();
    let target = base.path().join("empty.tar");
    create(
        &[empty],
        &target,
        &plain(Format::Tar),
        &Control::default(),
        &report,
    )
    .unwrap();
    assert_eq!(last.borrow().fraction(), 1.0);
}

#[test]
fn progress_moves_while_a_program_runs() {
    let base = folder();
    let tool = fake_tool(
        base.path(),
        "exec 5>big; head -c 40000 /dev/zero >&5; printf 1 >&5; sleep 0.4",
    );
    let archive = write(
        base.path(),
        "a.zip",
        build_zip(&[Sample::file(b"big", &[0; 60_000])]),
    );
    let tools = Tools {
        bsdtar: Some(tool),
        ..Tools::default()
    };
    let seen = RefCell::new(Vec::new());
    extract::extract(
        &archive,
        &Destination::Here,
        &tools,
        None,
        &Control::default(),
        &|progress| seen.borrow_mut().push(progress.clone()),
    )
    .unwrap();
    let seen = seen.into_inner();
    assert!(seen.len() >= 4, "{seen:?}");
    let middle = &seen[seen.len() - 2];
    assert_eq!(middle.total_bytes, 60_000);
    assert!(middle.done_bytes > 0 && middle.done_bytes < 60_000);
    assert_eq!(middle.current, "big");
}

#[test]
fn cancelling_stops_the_program_and_cleans_up() {
    let base = folder();
    let bin = base.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let tool = fake_tool(
        &bin,
        "mkdir -p deep; echo x > deep/file; chmod 0 deep; sleep 30",
    );
    let tools = Tools {
        bsdtar: Some(tool.clone()),
        seven_zip: Some(tool),
        ..Tools::default()
    };
    let area = base.path().join("area");
    let tar = write(&area, "a.tar", build_tar(&[tar_file("a", b"1")]));
    let zip = write(&area, "a.zip", build_zip(&[Sample::file(b"a", b"1")]));
    let before = names_in(&area);
    let started = Instant::now();
    for archive in [&tar, &zip] {
        let control = Control::default();
        let calls = Cell::new(0);
        let result = extract::extract(archive, &Destination::Here, &tools, None, &control, &|_| {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                control.cancel();
            }
        });
        assert!(matches!(result, Err(Error::Cancelled)));
        assert_eq!(names_in(&area), before);
    }
    for format in [Format::Tar, Format::Zip] {
        let control = Control::default();
        let calls = Cell::new(0);
        let result = create::create(
            std::slice::from_ref(&tar),
            &area.join("new.archive"),
            &plain(format),
            &tools,
            &control,
            &|_| {
                calls.set(calls.get() + 1);
                if calls.get() == 3 {
                    control.cancel();
                }
            },
        );
        assert!(matches!(result, Err(Error::Cancelled)));
        assert_eq!(names_in(&area), before);
    }
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn nothing_starts_when_already_cancelled() {
    let base = folder();
    let archive = write(base.path(), "a.tar", build_tar(&[tar_file("a", b"1")]));
    let control = Control::default();
    control.cancel();
    assert!(matches!(
        extract(&archive, &Destination::Here, None, &control, &quiet),
        Err(Error::Cancelled)
    ));
    assert!(matches!(
        list(&archive, None, &control),
        Err(Error::Cancelled)
    ));
    let target = base.path().join("b.tar");
    let result = create(&[archive], &target, &plain(Format::Tar), &control, &quiet);
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(names_in(base.path()), ["a.tar"]);
}

#[test]
fn pausing_holds_an_extraction_until_resumed() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let archive = write(base.path(), "a.tar", build_tar(&[tar_file("a", b"1")]));
    let control = Control::default();
    control.pause();
    let other = control.clone();
    let path = archive.clone();
    let worker = std::thread::spawn(move || {
        extract(&path, &Destination::Here, None, &other, &quiet).map(|result| result.created)
    });
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(names_in(base.path()), ["a.tar"]);
    control.resume();
    assert_eq!(worker.join().unwrap().unwrap(), [base.path().join("a")]);
}

#[test]
fn a_failing_program_falls_back_to_the_next_one() {
    if !has(&["7z"]) {
        return;
    }
    let base = folder();
    let bin = base.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let tools = Tools {
        bsdtar: Some(fake_tool(
            &bin,
            "echo half > partial; echo 'x: Unsupported ZIP compression method' >&2; exit 1",
        )),
        seven_zip: process::find_program("7z"),
        ..Tools::default()
    };
    let archive = write(
        base.path(),
        "a.zip",
        build_zip(&[Sample::file(b"one", b"1"), Sample::file(b"two", b"2")]),
    );
    let report = extract::extract(
        &archive,
        &Destination::Here,
        &tools,
        None,
        &Control::default(),
        &quiet,
    )
    .unwrap();
    assert_eq!(names_in(&report.created[0]), ["one", "two"]);
}

#[test]
fn a_full_disk_is_reported_as_such() {
    let base = folder();
    let bin = base.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let tool = fake_tool(
        &bin,
        "echo 'a: Write failed: No space left on device' >&2; exit 1",
    );
    let tools = Tools {
        bsdtar: Some(tool),
        ..Tools::default()
    };
    let area = base.path().join("area");
    let archive = write(&area, "a.tar", build_tar(&[tar_file("a", b"1")]));
    let control = Control::default();
    let here = Destination::Here;
    let error = extract::extract(&archive, &here, &tools, None, &control, &quiet).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("{}: the disk is full", area.display())
    );
    let target = area.join("b.tar");
    let sources = std::slice::from_ref(&archive);
    let compression = plain(Format::Tar);
    let error = create::create(sources, &target, &compression, &tools, &control, &quiet);
    assert!(error.unwrap_err().to_string().ends_with("the disk is full"));
    assert_eq!(names_in(&area), ["a.tar"]);
}

#[test]
fn a_folder_without_write_access_is_named() {
    if !has(&["bsdtar"]) || rustix::process::geteuid().is_root() {
        return;
    }
    let base = folder();
    let area = base.path().join("area");
    let archive = write(&area, "a.tar", build_tar(&[tar_file("a", b"1")]));
    fs::set_permissions(&area, fs::Permissions::from_mode(0o555)).unwrap();
    let error = unpack(&archive, Destination::Here).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("{}: permission denied", area.display())
    );
    fs::set_permissions(&area, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&archive, fs::Permissions::from_mode(0o0)).unwrap();
    let error = unpack(&archive, Destination::Here).unwrap_err();
    assert!(error.to_string().ends_with("a.tar: permission denied"));
}

#[test]
fn creating_never_replaces_the_target() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let source = write(base.path(), "a", "x");
    for format in [Format::TarGz, Format::Zip] {
        let name = format!("p.{}", format.extension());
        let target = write(base.path(), &name, "existing");
        let made = pack(std::slice::from_ref(&source), &target, &plain(format)).unwrap();
        assert_eq!(
            made,
            base.path().join(format!("p (2).{}", format.extension()))
        );
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        assert_eq!(paths(&contents(&made)), ["a"]);
    }
}

#[test]
fn an_archive_made_inside_its_own_source_leaves_itself_out() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    for format in [Format::TarGz, Format::Zip, Format::SevenZip] {
        let base = folder();
        let tree = base.path().join("tree");
        write(&tree, "a", "x");
        let target = tree.join(format!("p.{}", format.extension()));
        let made = pack(std::slice::from_ref(&tree), &target, &plain(format)).unwrap();
        assert_eq!(paths(&contents(&made)), ["tree", "tree/a"], "{format:?}");
    }
}

#[test]
fn sources_from_several_folders_are_flattened() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    for odd in [false, true] {
        let base = folder();
        let sources = [
            write(base.path(), "one/-a", "1"),
            write(base.path(), "two two/@b", "2"),
            write(base.path(), "two two/c/d", "3")
                .parent()
                .unwrap()
                .into(),
            write(base.path(), if odd { "th\nree/e" } else { "three/e" }, "4"),
        ];
        for format in [Format::TarXz, Format::Zip, Format::SevenZip] {
            let target = base.path().join(format!("p.{}", format.extension()));
            pack(&sources, &target, &plain(format)).unwrap();
            let created = unpack(&target, Destination::Here).unwrap();
            assert_eq!(names_in(&created[0]), ["-a", "@b", "c", "e"], "{format:?}");
            assert_eq!(fs::read(created[0].join("c/d")).unwrap(), b"3");
            assert_eq!(fs::read(created[0].join("@b")).unwrap(), b"2");
            fs::remove_dir_all(&created[0]).unwrap();
        }
    }
}

#[test]
fn creation_problems_are_reported_before_anything_is_written() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let one = write(base.path(), "in/one/a", "1");
    let two = write(base.path(), "in/two/a", "2");
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let target = out.join("p.zip");
    let zip = plain(Format::Zip);
    assert!(pack(&[], &target, &zip).is_err());
    assert_eq!(
        pack(&[one.clone(), two], &target, &zip)
            .unwrap_err()
            .to_string(),
        "Two of the selected items are named a"
    );
    assert!(matches!(
        pack(&[base.path().join("missing")], &target, &zip),
        Err(Error::Io { .. })
    ));
    for format in [
        Format::Rar,
        Format::Gz,
        Format::Bz2,
        Format::Xz,
        Format::Zst,
        Format::Lz4,
        Format::Iso,
        Format::Deb,
        Format::Rpm,
        Format::Cab,
        Format::Cpio,
        Format::Jar,
    ] {
        let error = pack(std::slice::from_ref(&one), &target, &plain(format)).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Archives of type {} cannot be created", format.extension())
        );
    }
    let secret = Compression {
        password: Some("pw".into()),
        ..plain(Format::TarGz)
    };
    assert_eq!(
        pack(std::slice::from_ref(&one), &target, &secret)
            .unwrap_err()
            .to_string(),
        "Only zip and 7z archives can have a password"
    );
    let nowhere = base.path().join("nowhere/p.zip");
    assert!(matches!(
        pack(std::slice::from_ref(&one), &nowhere, &zip),
        Err(Error::Io { .. })
    ));
    if !rustix::process::geteuid().is_root() {
        fs::set_permissions(&one, fs::Permissions::from_mode(0o0)).unwrap();
        let folder = one.parent().unwrap().to_path_buf();
        for format in [Format::Zip, Format::Tar] {
            let error = pack(std::slice::from_ref(&folder), &target, &plain(format)).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "{}: permission denied",
                    one.canonicalize().unwrap().display()
                )
            );
        }
    }
    assert_eq!(names_in(&out), Vec::<String>::new());
}

#[test]
fn sockets_and_pipes_do_not_block_creation() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    write(&tree, "a", "x");
    write(&tree, "PIPE", "upper case");
    let _socket = std::os::unix::net::UnixListener::bind(tree.join("socket")).unwrap();
    rustix::fs::mkfifoat(rustix::fs::CWD, tree.join("pipe"), rustix::fs::Mode::RWXU).unwrap();
    for format in [Format::Zip, Format::SevenZip, Format::Tar] {
        let target = base.path().join(format!("p.{}", format.extension()));
        pack(std::slice::from_ref(&tree), &target, &plain(format)).unwrap();
        let created = unpack(&target, Destination::OwnFolder).unwrap();
        assert_eq!(fs::read(created[0].join("tree/a")).unwrap(), b"x");
        assert_eq!(names_in(&created[0].join("tree")), ["PIPE", "a"]);
        fs::remove_dir_all(&created[0]).unwrap();
    }
    let target = base.path().join("q.zip");
    let zip = plain(Format::Zip);
    let error = pack(&[tree.join("pipe")], &target, &zip).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Pipes, sockets and devices cannot be compressed"
    );
    pack(&[tree.join("pipe"), tree.join("a")], &target, &zip).unwrap();
    assert_eq!(paths(&contents(&target)), ["a"]);
    write(&tree, "other/pipe", "a real file");
    let error = pack(&[tree], &base.path().join("r.zip"), &zip).unwrap_err();
    assert!(error.to_string().contains("other/pipe has the same name"));
}

#[test]
fn very_long_selections_are_packed() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    fs::create_dir(&tree).unwrap();
    let sources: Vec<PathBuf> = (0..2400)
        .map(|index| {
            let path = tree.join(format!("{index:05} {}", "é".repeat(110)));
            fs::write(&path, "").unwrap();
            path
        })
        .collect();
    for format in [Format::Zip, Format::Tar] {
        let target = base.path().join(format!("p.{}", format.extension()));
        pack(&sources, &target, &plain(format)).unwrap();
        assert_eq!(contents(&target).len(), 2400, "{format:?}");
    }
    let mut odd = sources;
    odd.push(write(&tree, "new\nline", ""));
    let error = pack(&odd, &base.path().join("q.zip"), &plain(Format::Zip)).unwrap_err();
    assert!(error.to_string().starts_with("Too many items are selected"));
}

#[test]
fn every_format_has_an_extension_that_leads_back_to_it() {
    let base = folder();
    let all = [
        Format::Zip,
        Format::SevenZip,
        Format::Tar,
        Format::TarGz,
        Format::TarBz2,
        Format::TarXz,
        Format::TarZst,
        Format::TarLz4,
        Format::Rar,
        Format::Gz,
        Format::Bz2,
        Format::Xz,
        Format::Zst,
        Format::Lz4,
        Format::Iso,
        Format::Deb,
        Format::Rpm,
        Format::Cab,
        Format::Cpio,
        Format::Jar,
    ];
    for format in all {
        let path = write(base.path(), &format!("x.{}", format.extension()), "");
        assert_eq!(detect(&path), Some(format));
        assert_eq!(stem(&path), "x");
        assert_eq!(first_volume(&path), path);
        assert_eq!(
            format.supports_password(),
            matches!(format, Format::Zip | Format::SevenZip)
        );
    }
}

#[test]
fn no_program_is_started_before_the_password_is_known() {
    let base = folder();
    let log = base.path().join("log");
    let tool = fake_tool(base.path(), &format!("echo started >> '{}'", log.display()));
    let tools = Tools {
        seven_zip: Some(tool),
        ..Tools::default()
    };
    let secret = Sample {
        flags: 1,
        ..Sample::file(b"a", b"x")
    };
    let zip = write(base.path(), "a.zip", build_zip(&[secret]));
    let control = Control::default();
    let result = extract::extract(&zip, &Destination::Here, &tools, None, &control, &quiet);
    assert!(matches!(result, Err(Error::PasswordNeeded)), "{result:?}");
    assert!(!log.exists());
}

#[test]
fn an_archive_that_does_not_open_with_its_new_password_is_not_kept() {
    let base = folder();
    let secret = Sample {
        flags: 1,
        ..Sample::file(b"a", b"x")
    };
    let made = write(base.path(), "made", build_zip(&[secret]));
    let tool = fake_tool(
        base.path(),
        &format!(
            "case $1 in a) while [ \"$1\" != -- ]; do shift; done; cp '{}' \"$2\";; \
             *) echo 'ERROR: Wrong password : a' >&2; exit 2;; esac",
            made.display()
        ),
    );
    let tools = Tools {
        seven_zip: Some(tool),
        ..Tools::default()
    };
    let compression = Compression {
        password: Some("sesame".into()),
        ..plain(Format::Zip)
    };
    let source = write(base.path(), "source", "x");
    let target = base.path().join("new.zip");
    let control = Control::default();
    let result = create::create(&[source], &target, &compression, &tools, &control, &quiet);
    assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
    assert!(!target.exists());
}
