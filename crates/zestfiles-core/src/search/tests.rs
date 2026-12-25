use super::stream::tests::script;
use super::*;
use std::os::unix::fs::symlink;
use std::sync::Mutex;
use std::time::SystemTime;
use tempfile::TempDir;

struct Machine {
    root: TempDir,
}

const PLOCATE: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/asked"
[ -e "$here/broken" ] && { echo "plocate: cannot read" >&2; exit 1; }
[ "$1" = -0 ] && shift
[ "$1" = -b ] && shift
fold=
[ "$1" = -i ] && { fold=-i; shift; }
[ "$1" = -- ] && shift
list=$(cat "$here/index")
for word; do
    list=$(printf '%s\n' "$list" | grep $fold -F -e "$word")
done
[ -z "$list" ] && exit 1
printf '%s\n' "$list" | tr '\n' '\0'
"#;

impl Machine {
    fn new(files: &[&str]) -> Self {
        let root = tempfile::tempdir().unwrap();
        for name in files {
            let path = root.path().join(name);
            if name.ends_with('/') {
                fs::create_dir_all(path).unwrap();
            } else {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "needle").unwrap();
            }
        }
        fs::create_dir(root.path().join("bin")).unwrap();
        script(&root.path().join("bin/plocate"), PLOCATE);
        let machine = Self { root };
        machine.mount(&[("sys", "ext4", "/dev/sda1")]);
        machine
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn mount(&self, mounts: &[(&str, &str, &str)]) {
        let table: String = mounts
            .iter()
            .enumerate()
            .map(|(at, (path, kind, source))| {
                let path = self.at(path);
                format!(
                    "{at} 1 8:{at} / {} rw - {kind} {source} rw\n",
                    path.display()
                )
            })
            .collect();
        fs::write(self.at("bin/mountinfo"), table).unwrap();
    }

    fn index(&self, names: &[&str]) {
        let lines: Vec<String> = names
            .iter()
            .map(|name| self.at(name).display().to_string())
            .collect();
        fs::write(self.at("bin/index"), lines.join("\n")).unwrap();
    }

    fn asked(&self) -> String {
        fs::read_to_string(self.at("bin/asked")).unwrap_or_default()
    }

    fn tools(&self) -> Tools {
        Tools {
            mountinfo: self.at("bin/mountinfo"),
            plocate: Some(self.at("bin/plocate")),
            database: self.at("bin/index"),
            ..Tools::bare()
        }
    }

    fn search(&self, query: &Query, tools: &Tools, index: bool) -> (Source, Vec<String>, Outcome) {
        let news = Mutex::new((Vec::new(), None));
        let outcome = search(
            &Area::Disks { index },
            query,
            tools,
            &Control::default(),
            &|arrived| {
                let mut news = news.lock().unwrap();
                match arrived {
                    News::Hits(hits) => news.0.extend(hits),
                    News::Source(source) => {
                        assert!(news.0.is_empty());
                        assert!(news.1.replace(source).is_none());
                    }
                }
            },
        )
        .unwrap();
        let (hits, source) = news.into_inner().unwrap();
        (source.unwrap(), self.names(hits), outcome)
    }

    fn names(&self, hits: Vec<Hit>) -> Vec<String> {
        let mut names: Vec<String> = hits
            .iter()
            .map(|hit| {
                let path = hit.entry.path.strip_prefix(self.root.path()).unwrap();
                path.display().to_string()
            })
            .collect();
        names.sort();
        names
    }
}

fn query(text: &str) -> Query {
    Query {
        text: text.into(),
        recursive: true,
        ..Query::default()
    }
}

#[test]
fn everywhere_walks_the_local_disks_and_nothing_else() {
    let machine = Machine::new(&[
        "sys/a-file",
        "sys/data/usb/a-stick",
        "sys/net/a-share",
        "sys/run/a-socket",
        "sys/a-net/x",
        "other/a-outside",
    ]);
    machine.mount(&[
        ("sys", "ext4", "/dev/sda1"),
        ("sys/data/usb", "vfat", "/dev/sdb1"),
        ("sys/net", "nfs4", "server:/x"),
        ("sys/a-net", "cifs", "//server/x"),
        ("sys/run", "tmpfs", "tmpfs"),
    ]);
    let (source, names, outcome) = machine.search(&query("a-"), &machine.tools(), false);
    assert_eq!(source, Source::Disks(NoIndex::Declined));
    assert_eq!(names, ["sys/a-file", "sys/data/usb/a-stick"]);
    assert_eq!(
        outcome,
        Outcome {
            found: 2,
            ..Outcome::default()
        }
    );
    assert!(machine.asked().is_empty());
    let contents = Query {
        contents: true,
        ..query("needle")
    };
    let (source, names, _) = machine.search(&contents, &machine.tools(), true);
    assert_eq!(source, Source::Disks(NoIndex::NoPlainText));
    assert_eq!(names, ["sys/a-file", "sys/data/usb/a-stick"]);
    let none = Tools {
        mountinfo: machine.at("bin/index"),
        ..machine.tools()
    };
    machine.index(&[]);
    let result = search(
        &Area::Disks { index: false },
        &query("a"),
        &none,
        &Control::default(),
        &|_| {},
    );
    assert!(matches!(result, Err(Error::Invalid(_))));
}

#[test]
fn the_index_answers_a_search_for_a_name() {
    let machine = Machine::new(&[
        "sys/Report one.txt",
        "sys/deep/two-report/",
        "sys/deep/report.new",
        "sys/deep/.report",
        "sys/.cache/report",
        "sys/listed/report",
        "sys/net/report",
    ]);
    machine.mount(&[
        ("sys", "ext4", "/dev/sda1"),
        ("sys/net", "nfs4", "server:/x"),
    ]);
    fs::write(machine.at("sys/.hidden"), "listed\n").unwrap();
    machine.index(&[
        "sys/Report one.txt",
        "sys/deep/two-report",
        "sys/deep/.report",
        "sys/.cache/report",
        "sys/listed/report",
        "sys/net/report",
        "sys/gone/report",
        "sys/report/unrelated",
    ]);
    let (source, names, outcome) = machine.search(&query("report"), &machine.tools(), true);
    let written = fs::metadata(machine.at("bin/index"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(source, Source::Index(Some(written)));
    assert_eq!(names, ["sys/Report one.txt", "sys/deep/two-report"]);
    assert_eq!(outcome.found, 2);
    assert!(
        machine.asked().ends_with("-0 -b -i -- report\n"),
        "{}",
        machine.asked()
    );
    let hidden = Query {
        hidden: true,
        ..query("report")
    };
    let (_, names, _) = machine.search(&hidden, &machine.tools(), true);
    assert_eq!(
        names,
        [
            "sys/.cache/report",
            "sys/Report one.txt",
            "sys/deep/.report",
            "sys/deep/two-report",
            "sys/listed/report",
        ]
    );
    let exact = Query {
        case_sensitive: true,
        ..query("Rep*txt")
    };
    let (_, names, _) = machine.search(&exact, &machine.tools(), true);
    assert_eq!(names, ["sys/Report one.txt"]);
    assert!(machine.asked().ends_with("-0 -b -- Rep txt\n"));
    let folders = Query {
        kind: TypeFilter::Folders,
        ..query("report")
    };
    let (_, names, _) = machine.search(&folders, &machine.tools(), true);
    assert_eq!(names, ["sys/deep/two-report"]);
}

#[test]
fn a_disk_that_the_index_leaves_out_is_read() {
    let machine = Machine::new(&[
        "sys/mnt/usb/report",
        "sys/mnt/usb/deep/report",
        "sys/report",
    ]);
    machine.mount(&[
        ("sys", "ext4", "/dev/sda1"),
        ("sys/mnt/usb", "ext4", "/dev/sdb1"),
    ]);
    machine.index(&["sys/report"]);
    let (source, names, _) = machine.search(&query("report"), &machine.tools(), true);
    assert!(matches!(source, Source::Index(_)));
    assert_eq!(
        names,
        [
            "sys/mnt/usb/deep/report",
            "sys/mnt/usb/report",
            "sys/report"
        ]
    );
}

#[test]
fn without_a_usable_index_the_disks_are_read() {
    let machine = Machine::new(&["sys/report", "sys/deep/report"]);
    let everything = ["sys/deep/report", "sys/report"];
    machine.index(&["sys/report"]);
    for plocate in [None, Some(machine.at("bin/removed"))] {
        let missing = Tools {
            plocate,
            ..machine.tools()
        };
        let (source, names, _) = machine.search(&query("report"), &missing, true);
        assert_eq!(source, Source::Disks(NoIndex::NotInstalled));
        assert_eq!(names, everything);
    }
    machine.index(&[]);
    let (source, names, _) = machine.search(&query("report"), &machine.tools(), true);
    assert_eq!(
        source,
        Source::Disks(NoIndex::Failed("the index is empty".into()))
    );
    assert_eq!(names, everything);
    fs::write(machine.at("bin/broken"), "").unwrap();
    let (source, names, _) = machine.search(&query("report"), &machine.tools(), true);
    assert_eq!(source, Source::Disks(NoIndex::Failed("cannot read".into())));
    assert_eq!(names, everything);
    let regex = Query {
        regex: true,
        ..query("^report$")
    };
    let (source, names, _) = machine.search(&regex, &machine.tools(), true);
    assert_eq!(source, Source::Disks(NoIndex::NoPlainText));
    assert_eq!(names, everything);
}

#[test]
fn cancelling_ends_the_index_program() {
    let machine = Machine::new(&["sys/report"]);
    machine.index(&["sys/report"]);
    script(
        &machine.at("bin/plocate"),
        "#!/bin/sh\n[ \"$2\" = -- ] && { printf '%s\\0' \"$3/x\"; exit; }\nexec sleep 100\n",
    );
    let control = Control::default();
    let other = control.clone();
    let tools = machine.tools();
    let started = Instant::now();
    let result = search(
        &Area::Disks { index: true },
        &query("report"),
        &tools,
        &control,
        &move |news| {
            assert!(matches!(news, News::Source(Source::Index(_))));
            other.cancel();
        },
    );
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(50));
}

#[test]
fn a_search_stops_at_the_limit_and_says_so() {
    let machine = Machine::new(&[]);
    fs::create_dir(machine.at("sys")).unwrap();
    for at in 0..300 {
        fs::write(machine.at(&format!("sys/file{at}")), "").unwrap();
    }
    let tools = Tools {
        most: 40,
        ..machine.tools()
    };
    for index in [false, true] {
        let names: Vec<String> = (0..300).map(|at| format!("sys/file{at}")).collect();
        machine.index(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let (_, names, outcome) = machine.search(&query("file"), &tools, index);
        assert_eq!(
            (names.len(), outcome.found, outcome.limited),
            (40, 40, true)
        );
    }
    let tools = Tools {
        most: 300,
        ..machine.tools()
    };
    let (_, names, outcome) = machine.search(&query("file"), &tools, true);
    assert_eq!((names.len(), outcome.limited), (300, false));
}

#[test]
fn a_name_and_a_text_are_asked_together() {
    let machine = Machine::new(&["sys/a.txt", "sys/b.txt", "sys/a.rs"]);
    fs::write(machine.at("sys/a.txt"), "one\ntwo").unwrap();
    let both = Query {
        contents: true,
        name: "*.txt".into(),
        ..query("needle")
    };
    let folder = Area::Folder(machine.at("sys"));
    let ask = |query: &Query| {
        let hits = Mutex::new(Vec::new());
        search(
            &folder,
            query,
            &Tools::bare(),
            &Control::default(),
            &|news| {
                if let News::Hits(found) = news {
                    hits.lock().unwrap().extend(found);
                }
            },
        )
        .unwrap();
        machine.names(hits.into_inner().unwrap())
    };
    assert_eq!(ask(&both), ["sys/b.txt"]);
    let name = Query {
        text: String::new(),
        ..both.clone()
    };
    assert_eq!(ask(&name), ["sys/a.txt", "sys/b.txt"]);
    assert!(name.has_text());
    let ignored = Query {
        contents: false,
        ..name
    };
    assert_eq!(ask(&ignored).len(), 3);
    assert!(!ignored.has_text());
    let regex = Query {
        regex: true,
        name: r"^B\.".into(),
        text: "ne+dle$".into(),
        ..both
    };
    assert_eq!(ask(&regex), ["sys/b.txt"]);
}

#[test]
fn own_endings_choose_files() {
    let machine = Machine::new(&[
        "sys/a.JPG",
        "sys/b.tar.gz",
        "sys/c.gz",
        "sys/folder.jpg/",
        "sys/.jpg",
        "sys/jpg",
    ]);
    let endings = |endings: &[&str]| Query {
        kind: TypeFilter::Endings,
        endings: endings.iter().map(|ending| (*ending).to_string()).collect(),
        hidden: true,
        ..query("")
    };
    let tools = machine.tools();
    let (_, names, _) = machine.search(&endings(&[".jpg", ".tar.gz"]), &tools, false);
    assert_eq!(names, ["sys/a.JPG", "sys/b.tar.gz"]);
    assert!(endings(&[".jpg"]).has_filters());
    assert!(!endings(&[]).has_filters());
    let (_, names, _) = machine.search(&endings(&[]), &tools, false);
    assert_eq!(names.len(), 6);
}

#[test]
fn single_paths_are_checked_against_a_search() {
    let machine = Machine::new(&[
        "sys/report",
        "sys/deep/report",
        "sys/deep/other",
        "sys/.x/report",
        "else/report",
    ]);
    let check_with = |area: &Area, query: &Query, contents| {
        let paths = [
            "sys/report",
            "sys/deep/report",
            "sys/deep/other",
            "sys/.x/report",
            "else/report",
            "sys/gone/report",
            "sys",
        ];
        let paths = paths.iter().map(|name| machine.at(name)).collect();
        let control = Control::default();
        let hits = recheck(
            area,
            query,
            &machine.tools(),
            paths,
            Vec::new(),
            contents,
            &control,
        )
        .unwrap();
        machine.names(hits)
    };
    let check = |area: &Area, query: &Query| check_with(area, query, true);
    let sys = Area::Folder(machine.at("sys"));
    assert_eq!(
        check(&sys, &query("report")),
        ["sys/deep/report", "sys/report"]
    );
    let flat = Query {
        recursive: false,
        ..query("report")
    };
    assert_eq!(check(&sys, &flat), ["sys/report"]);
    let disks = Area::Disks { index: true };
    assert_eq!(
        check(&disks, &query("report")),
        ["sys/deep/report", "sys/report"]
    );
    let contents = Query {
        contents: true,
        ..query("needle")
    };
    fs::write(machine.at("sys/report"), "changed").unwrap();
    assert_eq!(
        check(&sys, &contents),
        ["sys/deep/other", "sys/deep/report"]
    );
    let quick = check_with(&sys, &contents, false);
    assert_eq!(quick, ["sys/deep/other", "sys/deep/report", "sys/report"]);
    let old = Query {
        modified_before: Some(SystemTime::UNIX_EPOCH),
        ..query("report")
    };
    assert!(check(&sys, &old).is_empty());
}

#[test]
fn folders_that_came_back_are_searched_inside() {
    let machine = Machine::new(&[
        "sys/report",
        "sys/deep/report",
        "sys/deep/more/report",
        "sys/.x/report",
        "else/report",
    ]);
    symlink(machine.at("else"), machine.at("sys/link")).unwrap();
    let check = |query: &Query, folders: &[&str]| {
        let folders = folders.iter().map(|name| machine.at(name)).collect();
        let area = Area::Folder(machine.at("sys"));
        let tools = machine.tools();
        let control = Control::default();
        let hits = recheck(&area, query, &tools, Vec::new(), folders, true, &control);
        machine.names(hits.unwrap())
    };
    let inside = ["sys/deep/more/report", "sys/deep/report"];
    assert_eq!(check(&query("report"), &["sys/deep"]), inside);
    let several = [
        "sys",
        "sys/deep/more",
        "sys/deep",
        "sys/.x",
        "sys/link",
        "sys/gone",
        "sys/report",
        "else",
    ];
    assert_eq!(check(&query("report"), &several), inside);
    let flat = Query {
        recursive: false,
        ..query("report")
    };
    assert!(check(&flat, &["sys/deep"]).is_empty());
}
