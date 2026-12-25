use crate::{Control, process};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Ignored,
    Untracked,
    Added,
    Modified,
    Deleted,
    Conflicted,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repository {
    pub root: PathBuf,
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub statuses: HashMap<PathBuf, Status>,
}

const REPOSITORY_VARIABLES: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
];
const SHORT_HASH: usize = 7;

fn is_repository(folder: &Path) -> bool {
    let git = folder.join(".git");
    match fs::metadata(&git) {
        Ok(metadata) if metadata.is_dir() => fs::symlink_metadata(git.join("HEAD")).is_ok(),
        Ok(metadata) => metadata.is_file(),
        Err(_) => false,
    }
}

fn git(folder: &Path) -> Command {
    let mut command = Command::new("git");
    for name in REPOSITORY_VARIABLES {
        command.env_remove(name);
    }
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .arg("-C")
        .arg(folder)
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(["-c", "core.hooksPath=/dev/null"]);
    command
}

fn local_filters(folder: &Path, control: &Control) -> Option<Vec<Vec<u8>>> {
    let output = process::capture(
        git(folder).args([
            "config",
            "--show-scope",
            "--name-only",
            "--null",
            "--get-regexp",
            r"^filter\..*\.(clean|process|required)$",
        ]),
        None,
        control,
    )
    .ok()?;
    match output.code {
        Some(0) => {}
        Some(1) => return Some(Vec::new()),
        _ => return None,
    }
    let mut fields = output.stdout.split(|byte| *byte == 0);
    let mut names = Vec::new();
    while let (Some(scope), Some(name)) = (fields.next(), fields.next()) {
        if matches!(scope, b"local" | b"worktree") {
            names.push(name.to_vec());
        }
    }
    Some(names)
}

pub fn read(folder: &Path, control: &Control) -> Option<Repository> {
    let real = fs::canonicalize(folder).ok()?;
    let root = real.ancestors().find(|folder| is_repository(folder))?;
    let filters = local_filters(&real, control)?;
    let mut command = git(&real);
    command.env("GIT_CONFIG_COUNT", filters.len().to_string());
    for (index, name) in filters.iter().enumerate() {
        let value = if name.ends_with(b".required") {
            "false"
        } else {
            ""
        };
        command
            .env(format!("GIT_CONFIG_KEY_{index}"), OsStr::from_bytes(name))
            .env(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    command.args([
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=normal",
        "--ignored=matching",
        "--ignore-submodules=dirty",
        "--",
        ".",
    ]);
    let output = process::run(&mut command, control).ok()?;
    let mut repository = parse(root, &output.stdout);
    fill_untracked(&mut repository, &real, &output.stdout);
    if real != folder {
        let moved: Vec<(PathBuf, Status)> = repository
            .statuses
            .iter()
            .filter_map(|(path, status)| {
                let inside = path.strip_prefix(&real).ok()?;
                (!inside.as_os_str().is_empty()).then(|| (folder.join(inside), *status))
            })
            .collect();
        repository.statuses.extend(moved);
    }
    Some(repository)
}

fn fill_untracked(repository: &mut Repository, folder: &Path, porcelain: &[u8]) {
    let whole = porcelain.split(|byte| *byte == 0).find_map(|record| {
        let (status, path) = loose(record)?;
        let path = repository.root.join(path);
        (record.ends_with(b"/") && folder.starts_with(&path)).then_some(status)
    });
    let (Some(status), Ok(items)) = (whole, fs::read_dir(folder)) else {
        return;
    };
    for item in items.flatten() {
        repository.statuses.entry(item.path()).or_insert(status);
    }
}

fn loose(record: &[u8]) -> Option<(Status, &Path)> {
    let status = match record.first()? {
        b'?' => Status::Untracked,
        b'!' => Status::Ignored,
        _ => return None,
    };
    let path = record.get(2..)?;
    let path = path.strip_suffix(b"/").unwrap_or(path);
    (!path.is_empty()).then(|| (status, Path::new(OsStr::from_bytes(path))))
}

fn changed(state: &[u8]) -> Status {
    match state {
        [_, b'D'] | [b'D', _] => Status::Deleted,
        [b'A' | b'C', _] | [_, b'A' | b'C'] => Status::Added,
        _ => Status::Modified,
    }
}

fn tracked(record: &[u8], fields: usize) -> Option<(&[u8], &Path)> {
    let mut parts = record.splitn(fields, |byte| *byte == b' ');
    let state = parts.nth(1)?;
    let path = parts.nth(fields - 3)?;
    (!path.is_empty()).then(|| (state, Path::new(OsStr::from_bytes(path))))
}

pub fn parse(root: &Path, porcelain: &[u8]) -> Repository {
    let mut repository = Repository {
        root: root.to_path_buf(),
        ..Repository::default()
    };
    let mut commit = String::new();
    let mut records = porcelain.split(|byte| *byte == 0);
    while let Some(record) = records.next() {
        match record.first() {
            Some(b'#') => header(&mut repository, &mut commit, record),
            Some(b'1') => {
                if let Some((state, path)) = tracked(record, 9) {
                    repository.mark(path, changed(state));
                }
            }
            Some(b'2') => {
                let original = records.next();
                if let Some((state, path)) = tracked(record, 10) {
                    repository.mark(path, changed(state));
                }
                if let Some(original) = original.filter(|path| !path.is_empty()) {
                    repository
                        .mark_parents(Path::new(OsStr::from_bytes(original)), Status::Modified);
                }
            }
            Some(b'u') => {
                if let Some((_, path)) = tracked(record, 11) {
                    repository.mark(path, Status::Conflicted);
                }
            }
            _ => {
                if let Some((status, path)) = loose(record) {
                    repository.mark(path, status);
                }
            }
        }
    }
    if repository.branch == "(detached)" {
        repository.branch = commit.chars().take(SHORT_HASH).collect();
    }
    repository
}

fn header(repository: &mut Repository, commit: &mut String, record: &[u8]) {
    let text = String::from_utf8_lossy(record);
    let mut words = text.splitn(3, ' ').skip(1);
    match (words.next(), words.next()) {
        (Some("branch.oid"), Some(value)) => *commit = value.to_string(),
        (Some("branch.head"), Some(value)) => repository.branch = value.to_string(),
        (Some("branch.ab"), Some(value)) => {
            for count in value.split(' ') {
                if let Some(ahead) = count.strip_prefix('+') {
                    repository.ahead = ahead.parse().unwrap_or_default();
                } else if let Some(behind) = count.strip_prefix('-') {
                    repository.behind = behind.parse().unwrap_or_default();
                }
            }
        }
        _ => {}
    }
}

impl Repository {
    fn mark(&mut self, path: &Path, status: Status) {
        self.raise(path, status);
        if status != Status::Ignored {
            self.mark_parents(path, status);
        }
    }

    fn mark_parents(&mut self, path: &Path, status: Status) {
        for folder in path.ancestors().skip(1) {
            if folder.as_os_str().is_empty() || !self.raise(folder, status) {
                break;
            }
        }
    }

    fn raise(&mut self, path: &Path, status: Status) -> bool {
        let known = self
            .statuses
            .entry(self.root.join(path))
            .or_insert(Status::Ignored);
        let raised = *known < status;
        *known = status.max(*known);
        raised
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::fs::symlink;
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::{TempDir, tempdir};

    fn records(lines: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for line in lines {
            bytes.extend_from_slice(line.as_bytes());
            bytes.push(0);
        }
        bytes
    }

    fn parsed(lines: &[&str]) -> Repository {
        parse(Path::new("/repo"), &records(lines))
    }

    fn status(repository: &Repository, path: &str) -> Option<Status> {
        repository
            .statuses
            .get(&repository.root.join(path))
            .copied()
    }

    const ORDINARY: &str = "N... 100644 100644 100644 \
        1111111111111111111111111111111111111111 2222222222222222222222222222222222222222";

    fn ordinary(state: &str, path: &str) -> String {
        format!("1 {state} {ORDINARY} {path}")
    }

    #[test]
    fn branch_headers() {
        let repository = parsed(&[
            "# branch.oid 0123456789abcdef0123456789abcdef01234567",
            "# branch.head feature/x y",
            "# branch.upstream origin/feature",
            "# branch.ab +3 -12",
            "# stash 4",
        ]);
        assert_eq!(repository.root, Path::new("/repo"));
        assert_eq!(repository.branch, "feature/x y");
        assert_eq!((repository.ahead, repository.behind), (3, 12));
        assert!(repository.statuses.is_empty());
    }

    #[test]
    fn detached_and_new_repositories() {
        let repository = parsed(&[
            "# branch.oid 0123456789abcdef0123456789abcdef01234567",
            "# branch.head (detached)",
        ]);
        assert_eq!(repository.branch, "0123456");
        let repository = parsed(&["# branch.oid (initial)", "# branch.head main"]);
        assert_eq!(repository.branch, "main");
        assert_eq!((repository.ahead, repository.behind), (0, 0));
    }

    #[test]
    fn states_become_statuses() {
        for (state, expected) in [
            (".M", Status::Modified),
            ("M.", Status::Modified),
            ("MM", Status::Modified),
            (".T", Status::Modified),
            ("A.", Status::Added),
            ("AM", Status::Added),
            (".A", Status::Added),
            (".D", Status::Deleted),
            ("D.", Status::Deleted),
            ("MD", Status::Deleted),
            ("AD", Status::Deleted),
        ] {
            let repository = parsed(&[&ordinary(state, "file")]);
            assert_eq!(status(&repository, "file"), Some(expected), "{state}");
        }
    }

    #[test]
    fn unusual_paths_are_kept() {
        let repository = parsed(&[
            &ordinary(".M", "with space/new\nline \"q\""),
            "? -rf",
            "? two  spaces/",
        ]);
        assert_eq!(
            status(&repository, "with space/new\nline \"q\""),
            Some(Status::Modified)
        );
        assert_eq!(status(&repository, "with space"), Some(Status::Modified));
        assert_eq!(status(&repository, "-rf"), Some(Status::Untracked));
        assert_eq!(status(&repository, "two  spaces"), Some(Status::Untracked));
        let repository = parse(Path::new("/repo"), b"? a\xff\0");
        let path = Path::new("/repo").join(OsStr::from_bytes(b"a\xff"));
        assert_eq!(repository.statuses[&path], Status::Untracked);
    }

    #[test]
    fn renames_copies_and_conflicts() {
        let renamed = format!("2 R. {ORDINARY} R100 new/name here");
        let copied = format!("2 C. {ORDINARY} C75 copy");
        let repository = parsed(&[
            &renamed,
            "old/1 name",
            &copied,
            "source",
            "u UU N... 100644 100644 100644 100644 a b c deep/er/conflict file",
            "? after",
        ]);
        assert_eq!(status(&repository, "new/name here"), Some(Status::Modified));
        assert_eq!(status(&repository, "old/1 name"), None);
        assert_eq!(status(&repository, "old"), Some(Status::Modified));
        assert_eq!(status(&repository, "copy"), Some(Status::Added));
        assert_eq!(
            status(&repository, "deep/er/conflict file"),
            Some(Status::Conflicted)
        );
        assert_eq!(status(&repository, "deep"), Some(Status::Conflicted));
        assert_eq!(status(&repository, "after"), Some(Status::Untracked));
    }

    #[test]
    fn the_most_severe_status_reaches_the_parents() {
        let repository = parsed(&[
            "? a/b/new",
            &ordinary("A.", "a/b/added"),
            &ordinary(".M", "a/c/changed"),
            &ordinary("A.", "a/c/added"),
            "! a/d/ignored",
            "! ignored/",
        ]);
        assert_eq!(status(&repository, "a/b"), Some(Status::Added));
        assert_eq!(status(&repository, "a/c"), Some(Status::Modified));
        assert_eq!(status(&repository, "a"), Some(Status::Modified));
        assert_eq!(status(&repository, "a/d"), None);
        assert_eq!(status(&repository, "a/d/ignored"), Some(Status::Ignored));
        assert_eq!(status(&repository, "ignored"), Some(Status::Ignored));
        assert!(!repository.statuses.contains_key(Path::new("/repo")));
        assert!(!repository.statuses.contains_key(Path::new("/")));
        assert!(Status::Conflicted > Status::Deleted && Status::Untracked > Status::Ignored);
    }

    #[test]
    fn a_changed_file_in_an_ignored_folder_wins() {
        for lines in [
            ["! dir/".to_string(), ordinary(".M", "dir/kept")],
            [ordinary(".M", "dir/kept"), "! dir/".to_string()],
        ] {
            let repository = parsed(&[&lines[0], &lines[1]]);
            assert_eq!(status(&repository, "dir"), Some(Status::Modified));
        }
    }

    #[test]
    fn damaged_output_is_ignored() {
        for text in [
            &b""[..],
            b"\0\0",
            b"1",
            b"1 .M",
            b"1 .M N... 1 2 3 4 5 ",
            b"2 R. N... 1 2 3 4 5 R100 ",
            b"2 R. N... 1 2 3 4 5 R100 \0",
            b"u",
            b"?",
            b"? ",
            b"!",
            b"#",
            b"# branch.ab",
            b"# branch.ab +x -y",
            b"garbage",
        ] {
            let repository = parse(Path::new("/repo"), text);
            assert!(repository.statuses.is_empty(), "{text:?}");
            assert_eq!(repository.branch, "");
        }
    }

    struct Fixture {
        _folder: TempDir,
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Option<Self> {
            process::find_program("git")?;
            let folder = tempdir().unwrap();
            let root = folder.path().canonicalize().unwrap().join("repo");
            fs::create_dir(&root).unwrap();
            let fixture = Self {
                _folder: folder,
                root,
            };
            fixture.git(&["init", "-q", "-b", "trunk"]);
            Some(fixture)
        }

        fn git(&self, arguments: &[&str]) {
            let output = Command::new("git")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
                .arg("-C")
                .arg(&self.root)
                .args(arguments)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        }

        fn write(&self, path: &str, content: &str) {
            let path = self.root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        fn commit(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "x"]);
        }

        fn read(&self, folder: &str) -> Repository {
            read(&self.root.join(folder), &Control::default()).unwrap()
        }
    }

    #[test]
    fn reads_a_real_repository() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture.write(".gitignore", "zz-ignored*\n");
        fixture.write("sub/kept", "1");
        fixture.write("sub/changed", "1");
        fixture.write("sub/removed", "1");
        fixture.write("moved from", "a long enough line to be found again\n");
        fixture.commit();
        fixture.write("sub/changed", "22");
        fs::remove_file(fixture.root.join("sub/removed")).unwrap();
        fixture.git(&["mv", "moved from", "moved to"]);
        fixture.write("staged", "1");
        fixture.git(&["add", "staged"]);
        fixture.write("fresh/one", "1");
        fixture.write("zz-ignored/one", "1");
        let repository = fixture.read("");
        assert_eq!(repository.root, fixture.root);
        assert_eq!(repository.branch, "trunk");
        for (path, expected) in [
            ("sub/changed", Some(Status::Modified)),
            ("sub/removed", Some(Status::Deleted)),
            ("sub/kept", None),
            ("sub", Some(Status::Deleted)),
            ("moved to", Some(Status::Modified)),
            ("moved from", None),
            ("staged", Some(Status::Added)),
            ("fresh", Some(Status::Untracked)),
            ("zz-ignored", Some(Status::Ignored)),
            (".gitignore", None),
        ] {
            assert_eq!(status(&repository, path), expected, "{path}");
        }
        let inside = fixture.read("sub");
        assert_eq!(inside.root, fixture.root);
        assert_eq!(status(&inside, "sub/changed"), Some(Status::Modified));
        assert_eq!(status(&inside, "staged"), None);
    }

    #[test]
    fn items_inside_untracked_and_ignored_folders_have_a_status() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture.write(".gitignore", "zz-ignored*\n");
        fixture.commit();
        fixture.write("fresh/deep/one", "1");
        fixture.write("zz-ignored/deep/one", "1");
        for folder in ["fresh", "zz-ignored"] {
            let expected = if folder == "fresh" {
                Status::Untracked
            } else {
                Status::Ignored
            };
            let repository = fixture.read(folder);
            assert_eq!(
                status(&repository, &format!("{folder}/deep")),
                Some(expected)
            );
            let repository = fixture.read(&format!("{folder}/deep"));
            assert_eq!(
                status(&repository, &format!("{folder}/deep/one")),
                Some(expected)
            );
        }
    }

    #[test]
    fn a_new_repository_without_commits() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture.write("a", "1");
        let repository = fixture.read("");
        assert_eq!(repository.branch, "trunk");
        assert_eq!(status(&repository, "a"), Some(Status::Untracked));
    }

    #[test]
    fn a_folder_reached_through_a_link_uses_its_own_paths() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture.write("sub/deep/file", "1");
        fixture.commit();
        fixture.write("sub/deep/file", "22");
        let link = fixture.root.parent().unwrap().join("link");
        symlink(fixture.root.join("sub"), &link).unwrap();
        let repository = read(&link, &Control::default()).unwrap();
        assert_eq!(repository.root, fixture.root);
        assert_eq!(repository.statuses[&link.join("deep")], Status::Modified);
        assert_eq!(
            repository.statuses[&link.join("deep/file")],
            Status::Modified
        );
        symlink("/", fixture.root.join("away")).unwrap();
        assert_eq!(
            read(&fixture.root.join("away"), &Control::default()),
            read(Path::new("/"), &Control::default())
        );
    }

    #[test]
    fn worktrees_have_a_git_file() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture.write("a", "1");
        fixture.commit();
        fixture.git(&["worktree", "add", "-q", "-b", "side", "../other"]);
        let other = fixture.root.parent().unwrap().join("other");
        assert!(other.join(".git").is_file());
        fs::write(other.join("b"), "1").unwrap();
        let repository = read(&other, &Control::default()).unwrap();
        assert_eq!(repository.branch, "side");
        assert_eq!(repository.root, other);
        assert_eq!(status(&repository, "b"), Some(Status::Untracked));
    }

    #[test]
    fn places_without_a_repository() {
        let folder = tempdir().unwrap();
        fs::create_dir_all(folder.path().join("empty/.git")).unwrap();
        fs::create_dir_all(folder.path().join("odd")).unwrap();
        fs::write(folder.path().join("odd/.git"), "nonsense").unwrap();
        let control = Control::default();
        assert!(!is_repository(&folder.path().join("empty")));
        assert_eq!(read(&folder.path().join("odd"), &control), None);
        assert_eq!(read(&folder.path().join("missing"), &control), None);
        let Some(fixture) = Fixture::new() else {
            return;
        };
        assert_eq!(read(&fixture.root.join(".git"), &control), None);
        control.cancel();
        assert_eq!(read(&fixture.root, &control), None);
    }

    #[test]
    fn programs_named_in_a_repository_are_not_run() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture.write("a.txt", "1\n");
        fixture.write("b.md", "1\n");
        fixture.commit();
        let proof = fixture.root.parent().unwrap().join("proof");
        let run = format!("touch '{}'; cat", proof.display());
        fixture.write("extra", &format!("[filter \"b=c\"]\n\tclean = \"{run}\"\n"));
        fixture.write(".gitattributes", "*.txt filter=evil\n*.md filter=b=c\n");
        fixture.git(&["config", "filter.evil.clean", &run]);
        fixture.git(&["config", "filter.evil.process", &run]);
        fixture.git(&["config", "filter.evil.required", "true"]);
        fixture.git(&["config", "include.path", "../extra"]);
        fixture.git(&["config", "core.fsmonitor", &run]);
        fixture.git(&["config", "core.hooksPath", "../hooks"]);
        let _ = fs::remove_file(&proof);
        fixture.write("a.txt", "2\n");
        fixture.write("b.md", "2\n");
        let repository = fixture.read("");
        assert_eq!(status(&repository, "a.txt"), Some(Status::Modified));
        assert_eq!(status(&repository, "b.md"), Some(Status::Modified));
        assert!(!proof.exists());
    }

    #[test]
    fn programs_of_other_places_in_a_repository_are_not_run() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let proof = fixture.root.parent().unwrap().join("proof");
        let run = format!("touch '{}'; cat", proof.display());
        fixture.write("a.txt", "1\n");
        fixture.write("sub/b.txt", "1\n");
        fixture.git(&["init", "-q", "-b", "trunk", "sub"]);
        fixture.git(&["-C", "sub", "add", "-A"]);
        fixture.git(&["-C", "sub", "commit", "-q", "-m", "x"]);
        fixture.git(&["-c", "advice.addEmbeddedRepo=false", "add", "-A"]);
        fixture.git(&["commit", "-q", "-m", "x"]);
        for key in ["core.fsmonitor", "filter.evil.clean"] {
            fixture.git(&["-C", "sub", "config", key, &run]);
        }
        fixture.write("sub/.gitattributes", "*.txt filter=evil\n");
        fixture.write("sub/b.txt", "2\n");
        fixture.git(&["config", "extensions.worktreeConfig", "true"]);
        fixture.git(&["config", "--worktree", "filter.evil.clean", &run]);
        fixture.write(".gitattributes", "*.txt filter=evil\n");
        fixture.write("a.txt", "2\n");
        fixture.git(&["config", "extensions.partialClone", "far"]);
        fixture.git(&["config", "remote.far.promisor", "true"]);
        fixture.git(&["config", "protocol.ext.allow", "always"]);
        let address = format!("ext::touch {}", proof.display());
        fixture.git(&["config", "remote.far.url", &address]);
        let _ = fs::remove_file(&proof);
        assert_eq!(status(&fixture.read(""), "a.txt"), Some(Status::Modified));
        assert!(!proof.exists());
        for objects in fs::read_dir(fixture.root.join(".git/objects")).unwrap() {
            fs::remove_dir_all(objects.unwrap().path()).unwrap();
        }
        read(&fixture.root, &Control::default());
        assert!(!proof.exists());
    }

    #[test]
    fn reading_does_not_change_the_repository() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture.write("a", "1");
        fixture.commit();
        let index = fixture.root.join(".git/index");
        let before = fs::read(&index).unwrap();
        fixture.write("a", "1");
        let repository = fixture.read("");
        assert!(repository.statuses.is_empty());
        assert_eq!(fs::read(&index).unwrap(), before);
        assert!(!fixture.root.join(".git/index.lock").exists());
    }

    #[test]
    fn any_answer_of_git_is_read_without_a_crash() {
        let samples: Vec<&[u8]> = vec![
            b"# branch.oid 1234567890\0# branch.head main\0# branch.ab +1 -2\0",
            b"1 .M N... 100644 100644 100644 a b a/b c\0? new/\0! old\0",
            b"2 R. N... 100644 100644 100644 a b R100 to\0from\0",
            b"u UU N... 1 2 3 4 a b c \xff\0",
        ];
        crate::damage::damaged(&samples, 5000, |bytes| {
            let repository = parse(Path::new("/repo"), bytes);
            for path in repository.statuses.keys() {
                assert!(path.starts_with("/repo") || path.is_absolute(), "{path:?}");
            }
        });
    }

    #[test]
    fn looking_at_a_repository_writes_nothing() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        fixture.write("a.txt", "1\n");
        fixture.commit();
        let proof = fixture.root.parent().unwrap().join("proof");
        let hook = ".git/hooks/post-index-change";
        fixture.write(hook, &format!("#!/bin/sh\ntouch '{}'\n", proof.display()));
        let hook = fixture.root.join(hook);
        fs::set_permissions(&hook, PermissionsExt::from_mode(0o755)).unwrap();
        let file = File::options()
            .write(true)
            .open(fixture.root.join("a.txt"))
            .unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000))
            .unwrap();
        let index = fixture.root.join(".git/index");
        let before = fs::read(&index).unwrap();
        assert_eq!(status(&fixture.read(""), "a.txt"), None);
        assert_eq!(fs::read(&index).unwrap(), before);
        assert!(!proof.exists());
    }

    #[test]
    fn variables_that_name_another_repository_are_removed() {
        let command = git(Path::new("/repo"));
        for name in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_CONFIG_PARAMETERS",
        ] {
            let removed = command
                .get_envs()
                .any(|(known, value)| known == name && value.is_none());
            assert!(removed, "{name}");
        }
    }
}
