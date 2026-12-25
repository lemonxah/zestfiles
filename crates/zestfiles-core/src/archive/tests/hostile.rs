use super::*;

fn long_tar(name: &[u8], data: &[u8]) -> Vec<u8> {
    let mut text = name.to_vec();
    text.push(0);
    let long = build_tar(&[tar_file("././@LongLink", &text)]);
    let mut out = long[..long.len() - 1024].to_vec();
    out[156] = b'L';
    out[148..156].fill(b' ');
    let sum: u32 = out[..512].iter().map(|byte| u32::from(*byte)).sum();
    out[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let file = build_tar(&[tar_file("x", data)]);
    out.extend(&file[..file.len() - 1024]);
    out
}

#[test]
fn folders_deeper_than_a_path_can_name_leave_nothing_behind() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let name = format!("{}/x", vec!["d".repeat(250); 40].join("/"));
    let mut bytes = long_tar(name.as_bytes(), b"deep");
    bytes.extend(build_tar(&[tar_file("ok", b"fine")]));
    let archive = write(base.path(), "deep.tar", bytes);
    assert!(unpack(&archive, Destination::Here).is_err());
    assert_eq!(names_in(base.path()), ["deep.tar"]);
}

#[test]
fn odd_names_in_a_tar_are_listed_and_unpacked() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    for (index, name) in [
        "#x",
        "a\n/set b",
        "a\\040b",
        " lead",
        "a=b size=9",
        "x\ttab",
        "\u{202e}gnp.exe",
        "\u{1b}[31mred",
        "a/#b/ c",
    ]
    .into_iter()
    .enumerate()
    {
        let archive = write(base.path(), "odd.tar", build_tar(&[tar_file(name, b"12")]));
        let items = contents(&archive);
        assert_eq!(paths(&items), [name]);
        assert_eq!(items[0].size, 2);
        let target = base.path().join(format!("out{index}"));
        unpack(&archive, Destination::Folder(target.clone())).unwrap();
        assert_eq!(fs::read(target.join(name)).unwrap(), b"12", "{name:?}");
    }
}

#[test]
fn a_list_without_end_is_refused() {
    let base = folder();
    let archive = write(base.path(), "bomb.tar", build_tar(&[tar_file("a", b"1")]));
    let tools = Tools {
        bsdtar: Some(fake_tool(base.path(), "exec yes \"./a type=file size=1\"")),
        ..Tools::default()
    };
    let listed = listing::list(&archive, &tools, None, &Control::default());
    assert_eq!(
        listed.unwrap_err().to_string(),
        "bomb.tar has too many items to be listed"
    );
}

#[test]
fn reading_a_list_is_limited_in_memory() {
    let base = folder();
    let archive = write(base.path(), "bomb.tar", build_tar(&[tar_file("a", b"1")]));
    let script = "n=0
while [ \"$(ulimit -v)\" = unlimited ] && [ $n -lt 20000 ]; do n=$((n+1)); done
echo \"./limit-$(ulimit -v) type=file size=1\"";
    let tools = Tools {
        bsdtar: Some(fake_tool(base.path(), script)),
        ..Tools::default()
    };
    let listed = listing::list(&archive, &tools, None, &Control::default()).unwrap();
    assert_ne!(paths(&listed), ["limit-unlimited"]);
    let tools = Tools {
        bsdtar: Some(fake_tool(
            base.path(),
            "echo Fatal Internal Error in libarchive: Out of memory >&2; exit 1",
        )),
        ..Tools::default()
    };
    let listed = listing::list(&archive, &tools, None, &Control::default());
    assert_eq!(
        listed.unwrap_err().to_string(),
        "bomb.tar has too many items to be listed"
    );
}

#[test]
fn a_text_that_names_files_of_this_computer_is_no_archive() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let secret = write(base.path(), "secret/key", "precious");
    let list = format!(
        "#mtree\n./stolen type=file mode=644 size=8 contents={}\n",
        secret.display()
    );
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut packed, list.as_bytes()).unwrap();
    let packed = packed.finish().unwrap();
    let area = base.path().join("area");
    for (name, bytes) in [
        ("a.tar", list.as_bytes()),
        ("b.tar.gz", &packed),
        ("c.cpio", list.as_bytes()),
        ("d.deb", list.as_bytes()),
        ("e.rpm", list.as_bytes()),
        ("f.iso", list.as_bytes()),
        ("g.cab", list.as_bytes()),
        ("h.7z", list.as_bytes()),
        ("i.zip", list.as_bytes()),
    ] {
        let archive = write(&area, name, bytes);
        let listed = super::super::list(&archive, None, &Control::default());
        assert!(listed.is_err(), "{name}: {listed:?}");
        let unpacked = unpack(&archive, Destination::OwnFolder);
        assert!(unpacked.is_err(), "{name}: {unpacked:?}");
        fs::remove_file(&archive).unwrap();
        assert_eq!(fs::read_dir(&area).unwrap().count(), 0, "{name}");
    }
}
