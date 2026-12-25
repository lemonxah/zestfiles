mod address;
mod reach;
mod session;

use crate::common::read_settings;
use crate::{Control, Error, Result, devices, places, process};
use address::Address;
use rustix::fs::{fstatfs, major, minor, statfs};
use serde::{Deserialize, Serialize};
use session::{Reply, Transcript, converse};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::net::IpAddr;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

pub(crate) use address::escape_path;
pub use reach::{PATIENCE, Reach, usage, within};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    Smb,
    Sftp,
    Nfs,
    Ftp,
    Ftps,
    Dav,
    Davs,
    Afp,
    Mtp,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Fstab,
    Mounted,
    Gvfs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub label: String,
    pub source: String,
    pub path: PathBuf,
    pub protocol: Protocol,
    pub origin: Origin,
    pub mounted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Server {
    pub name: String,
    pub uri: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub name: String,
    pub uri: String,
    pub protocol: Protocol,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Credentials {
    pub user: String,
    pub domain: String,
    pub password: String,
    pub anonymous: bool,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let password = if self.password.is_empty() {
            "none"
        } else {
            "hidden"
        };
        formatter
            .debug_struct("Credentials")
            .field("user", &self.user)
            .field("domain", &self.domain)
            .field("password", &format_args!("{password}"))
            .field("anonymous", &self.anonymous)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Support {
    pub protocol: Protocol,
    pub available: bool,
    pub package: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attempt {
    Mounted(PathBuf),
    UnknownHost(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Mount {
    path: PathBuf,
    kind: String,
    source: Vec<u8>,
}

pub(crate) fn octal_unescape(text: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((byte, tail)) = rest.split_first() {
        if *byte == b'\\'
            && let Some(code) = tail.get(..3)
            && code.iter().all(|digit| (b'0'..=b'7').contains(digit))
            && code[0] < b'4'
        {
            bytes.push(
                code.iter()
                    .fold(0, |value, digit| value * 8 + (digit - b'0')),
            );
            rest = &tail[3..];
        } else {
            bytes.push(*byte);
            rest = tail;
        }
    }
    bytes
}

fn path_from(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes))
}

fn fields(line: &[u8]) -> Vec<&[u8]> {
    line.split(|byte| byte.is_ascii_whitespace())
        .filter(|field| !field.is_empty())
        .collect()
}

fn mount_table(mountinfo: &[u8]) -> Vec<Mount> {
    mountinfo
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
            let split = fields.iter().skip(6).position(|field| *field == b"-")? + 6;
            Some(Mount {
                path: path_from(octal_unescape(fields.get(4)?)),
                kind: String::from_utf8_lossy(fields.get(split + 1)?).into_owned(),
                source: octal_unescape(fields.get(split + 2)?),
            })
        })
        .collect()
}

fn network_type(kind: &str, source: &[u8]) -> Option<Protocol> {
    let kind = kind.to_ascii_lowercase();
    Some(match kind.as_str() {
        "nfs" | "nfs4" => Protocol::Nfs,
        "cifs" | "smb3" | "smbfs" | "fuse.smbnetfs" => Protocol::Smb,
        "sshfs" | "fuse.sshfs" => Protocol::Sftp,
        "curlftpfs" | "fuse.curlftpfs" => Protocol::Ftp,
        "davfs" | "davfs2" | "fuse.davfs" | "fuse.davfs2" => dav_protocol(source),
        "afs" | "afpfs" | "fuse.afpfs" => Protocol::Afp,
        "fuse.simple-mtpfs"
        | "fuse.jmtpfs"
        | "fuse.mtpfs"
        | "fuse.go-mtpfs"
        | "fuse.android-file-transfer"
        | "fuse.aft-mtp-mount" => Protocol::Mtp,
        "9p"
        | "ceph"
        | "fuse.ceph"
        | "fuse.ceph-fuse"
        | "glusterfs"
        | "fuse.glusterfs"
        | "ncpfs"
        | "coda"
        | "lustre"
        | "beegfs"
        | "orangefs"
        | "pvfs2"
        | "rclone"
        | "fuse.rclone"
        | "fuse.s3fs"
        | "s3fs"
        | "fuse.goofys"
        | "fuse.gcsfuse"
        | "fuse.mount-s3"
        | "fuse.juicefs"
        | "fuse.httpfs"
        | "fuse.ipfs"
        | "fuse.seadrive"
        | "fuse.google-drive-ocamlfuse"
        | "fuse.onedriver"
        | "moosefs"
        | "fuse.mfs" => Protocol::Other,
        "fuse" if source.starts_with(b"http://") || source.starts_with(b"https://") => {
            dav_protocol(source)
        }
        "fuse" if source.starts_with(b"curlftpfs#") => Protocol::Ftp,
        "fuse" if source.starts_with(b"sshfs#") => Protocol::Sftp,
        _ => return None,
    })
}

fn dav_protocol(source: &[u8]) -> Protocol {
    if source.starts_with(b"https://") {
        Protocol::Davs
    } else {
        Protocol::Dav
    }
}

fn on_server(folder: &str, server: &str) -> String {
    let folder = folder.trim_end_matches('/');
    match folder.rsplit('/').next() {
        Some(name) if !name.is_empty() => format!("{name} on {server}"),
        _ => server.to_string(),
    }
}

fn source_label(protocol: Protocol, source: &str, path: &Path) -> String {
    let fallback = || crate::entry::display_name(path);
    let source = source
        .strip_prefix("sshfs#")
        .or_else(|| source.strip_prefix("curlftpfs#"))
        .unwrap_or(source);
    let label = if let Some((_, rest)) = source.split_once("://") {
        let (server, folder) = rest.split_once('/').unwrap_or((rest, ""));
        let server = server.rsplit_once('@').map_or(server, |(_, host)| host);
        on_server(folder, server)
    } else if let Some(rest) = source.strip_prefix("//") {
        let (server, folder) = rest.split_once('/').unwrap_or((rest, ""));
        let server = server.rsplit_once('@').map_or(server, |(_, host)| host);
        on_server(folder, server)
    } else if source.starts_with('[')
        && let Some((server, folder)) = source.split_once("]:")
    {
        on_server(folder, &server[1..])
    } else if let Some((server, folder)) = source.split_once(':')
        && protocol != Protocol::Mtp
    {
        let server = server.rsplit_once('@').map_or(server, |(_, host)| host);
        on_server(folder, server)
    } else {
        String::new()
    };
    if label.is_empty() { fallback() } else { label }
}

fn network_mounts(table: &[Mount]) -> Vec<Share> {
    let mut shares: Vec<Share> = Vec::new();
    for mount in table {
        let hidden = shares.iter().position(|share| share.path == mount.path);
        let Some(protocol) = network_type(&mount.kind, &mount.source) else {
            if let Some(index) = hidden
                && mount.kind != "autofs"
            {
                shares.remove(index);
            }
            continue;
        };
        if let Some(index) = hidden {
            shares.remove(index);
        }
        let source = String::from_utf8_lossy(&mount.source).into_owned();
        shares.push(Share {
            label: source_label(protocol, &source, &mount.path),
            source,
            path: mount.path.clone(),
            protocol,
            origin: Origin::Mounted,
            mounted: true,
        });
    }
    shares
}

pub fn parse_mounts(mountinfo: &str) -> Vec<Share> {
    network_mounts(&mount_table(mountinfo.as_bytes()))
}

fn fstab_lines(fstab: &[u8]) -> impl Iterator<Item = Vec<&[u8]>> {
    fstab
        .split(|byte| *byte == b'\n')
        .map(fields)
        .filter(|fields| fields.len() >= 3 && !fields[0].starts_with(b"#"))
}

fn fstab_path(field: &[u8]) -> PathBuf {
    let mut bytes = octal_unescape(field);
    while bytes.len() > 1 && bytes.ends_with(b"/") {
        bytes.pop();
    }
    path_from(bytes)
}

fn fstab_shares(fstab: &[u8]) -> Vec<Share> {
    let mut shares: Vec<Share> = Vec::new();
    for fields in fstab_lines(fstab) {
        let source = octal_unescape(fields[0]);
        let kind = String::from_utf8_lossy(fields[2]).into_owned();
        let Some(protocol) = network_type(&kind, &source) else {
            continue;
        };
        let path = fstab_path(fields[1]);
        if !path.is_absolute() || shares.iter().any(|share| share.path == path) {
            continue;
        }
        let source = String::from_utf8_lossy(&source).into_owned();
        let options = fields.get(3).copied().unwrap_or_default();
        let named = options
            .split(|byte| *byte == b',')
            .find_map(|option| option.strip_prefix(b"x-gvfs-name="))
            .map(|name| {
                let name = String::from_utf8_lossy(&octal_unescape(name)).into_owned();
                String::from_utf8_lossy(&address::unescape(&name)).into_owned()
            })
            .filter(|name| !name.trim().is_empty());
        shares.push(Share {
            label: named.unwrap_or_else(|| source_label(protocol, &source, &path)),
            source,
            path,
            protocol,
            origin: Origin::Fstab,
            mounted: false,
        });
    }
    shares
}

pub fn parse_fstab(fstab: &str) -> Vec<Share> {
    fstab_shares(fstab.as_bytes())
}

fn gvfs_shares(root: &Path, names: &[OsString]) -> Vec<Share> {
    let mut shares: Vec<Share> = names
        .iter()
        .filter_map(|name| {
            let address = Address::from_gvfs(name.to_str()?)?;
            Some(Share {
                label: address.label(),
                source: address.to_uri(),
                path: root.join(name),
                protocol: address.protocol(),
                origin: Origin::Gvfs,
                mounted: true,
            })
        })
        .collect();
    shares.sort_by_cached_key(|share| (share.label.to_lowercase(), share.path.clone()));
    shares
}

fn merge(fstab: Vec<Share>, mounts: Vec<Share>, gvfs: Vec<Share>) -> Vec<Share> {
    let mut shares = fstab;
    for mount in mounts {
        match shares.iter_mut().find(|share| share.path == mount.path) {
            Some(share) => {
                share.mounted = true;
                share.protocol = mount.protocol;
            }
            None => shares.push(mount),
        }
    }
    for share in gvfs {
        if shares.iter().all(|other| other.path != share.path) {
            shares.push(share);
        }
    }
    let labels: Vec<String> = shares.iter().map(|share| share.label.clone()).collect();
    for (index, share) in shares.iter_mut().enumerate() {
        let shared = labels
            .iter()
            .enumerate()
            .any(|(other, label)| other != index && *label == labels[index]);
        if shared {
            let detail = match share.origin {
                Origin::Gvfs => Address::parse(&share.source)
                    .map(|address| address.user)
                    .unwrap_or_default(),
                _ => share.path.display().to_string(),
            };
            if !detail.is_empty() {
                share.label = format!("{} ({detail})", share.label);
            }
        }
    }
    shares
}

fn gvfs_root() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(folder) if !folder.is_empty() => PathBuf::from(folder).join("gvfs"),
        _ => places::home().join(".gvfs"),
    }
}

fn folder_names(folder: &Path) -> Vec<OsString> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|item| item.file_name())
        .collect()
}

fn mountinfo() -> Vec<u8> {
    fs::read("/proc/self/mountinfo").unwrap_or_default()
}

const FUSE: i64 = 0x6573_5546;

fn is_gvfs_device(mountinfo: &[u8], device: u64) -> bool {
    let number = format!("{}:{}", major(device), minor(device));
    mountinfo.split(|byte| *byte == b'\n').any(|line| {
        let mut fields = line.split(|byte| *byte == b' ');
        fields.nth(2) == Some(number.as_bytes())
            && fields.skip_while(|field| *field != b"-").nth(1) == Some(b"fuse.gvfsd-fuse")
    })
}

pub(crate) fn is_gvfs(path: &Path) -> bool {
    statfs(path).is_ok_and(|found| found.f_type == FUSE)
        && fs::metadata(path).is_ok_and(|found| is_gvfs_device(&mountinfo(), found.dev()))
}

pub(crate) fn is_gvfs_file(file: &fs::File) -> bool {
    fstatfs(file).is_ok_and(|found| found.f_type == FUSE)
        && file
            .metadata()
            .is_ok_and(|found| is_gvfs_device(&mountinfo(), found.dev()))
}

fn fstab() -> Vec<u8> {
    fs::read("/etc/fstab").unwrap_or_default()
}

pub fn shares() -> Vec<Share> {
    let root = gvfs_root();
    merge(
        fstab_shares(&fstab()),
        network_mounts(&mount_table(&mountinfo())),
        gvfs_shares(&root, &folder_names(&root)),
    )
}

const SSH_FILES: usize = 256;

#[derive(Clone, Debug, Default)]
struct SshBlock {
    patterns: Vec<String>,
    options: Vec<(String, String)>,
}

fn ssh_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    for (index, character) in line.char_indices() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '#' if !quoted && !started => break,
            '=' if !quoted && words.is_empty() && started => {
                words.push(std::mem::take(&mut word));
                started = false;
            }
            '=' if !quoted && words.len() == 1 && !started && !line[..index].contains('=') => {}
            _ if character.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            _ => {
                word.push(character);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

fn ssh_includes(pattern: &str, home: &Path) -> Vec<PathBuf> {
    let path = if let Some(rest) = pattern.strip_prefix("~/") {
        home.join(rest)
    } else {
        home.join(".ssh").join(pattern)
    };
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Vec::new();
    };
    let name = name.to_string_lossy();
    if !name.contains(['*', '?', '[']) {
        return vec![path];
    }
    let Ok(matcher) = globset::Glob::new(&name).map(|glob| glob.compile_matcher()) else {
        return Vec::new();
    };
    let mut names: Vec<OsString> = folder_names(folder)
        .into_iter()
        .filter(|found| matcher.is_match(found))
        .filter(|found| !found.as_bytes().starts_with(b".") || name.starts_with('.'))
        .collect();
    names.sort();
    names.into_iter().map(|name| folder.join(name)).collect()
}

fn ssh_text(file: &Path) -> Option<String> {
    let text = read_settings(file).ok()??;
    Some(String::from_utf8_lossy(&text).into_owned())
}

fn ssh_blocks(
    config: &str,
    home: &Path,
    depth: usize,
    files: &mut usize,
    blocks: &mut Vec<SshBlock>,
) {
    for line in config.lines() {
        let mut words = ssh_words(line).into_iter();
        let Some(keyword) = words.next() else {
            continue;
        };
        let values: Vec<String> = words.collect();
        match keyword.to_ascii_lowercase().as_str() {
            "host" => blocks.push(SshBlock {
                patterns: values,
                options: Vec::new(),
            }),
            "match" => blocks.push(SshBlock {
                patterns: if values.first().is_some_and(|value| value == "all") {
                    vec!["*".into()]
                } else {
                    Vec::new()
                },
                options: Vec::new(),
            }),
            "include" if depth < 16 => {
                let patterns = blocks
                    .last()
                    .map_or_else(|| vec!["*".into()], |block| block.patterns.clone());
                for path in values.iter().flat_map(|value| ssh_includes(value, home)) {
                    if *files < SSH_FILES
                        && let Some(text) = ssh_text(&path)
                    {
                        *files += 1;
                        blocks.push(SshBlock {
                            patterns: patterns.clone(),
                            options: Vec::new(),
                        });
                        ssh_blocks(&text, home, depth + 1, files, blocks);
                    }
                }
                blocks.push(SshBlock {
                    patterns,
                    options: Vec::new(),
                });
            }
            option @ ("user" | "port") => {
                if let (Some(block), Some(value)) = (blocks.last_mut(), values.into_iter().next()) {
                    block.options.push((option.to_string(), value));
                }
            }
            _ => {}
        }
    }
}

fn ssh_pattern_matches(patterns: &[String], alias: &str) -> bool {
    let matches = |pattern: &str| {
        globset::GlobBuilder::new(&pattern.replace(['[', ']', '{', '}', '\\'], "?"))
            .build()
            .is_ok_and(|glob| glob.compile_matcher().is_match(alias))
    };
    let mut found = false;
    for pattern in patterns {
        match pattern.strip_prefix('!') {
            Some(pattern) if matches(pattern) => return false,
            Some(_) => {}
            None => found |= matches(pattern),
        }
    }
    found
}

fn ssh_hosts_in(config: &str, home: &Path) -> Vec<Host> {
    let mut blocks = vec![SshBlock {
        patterns: vec!["*".into()],
        options: Vec::new(),
    }];
    ssh_blocks(config, home, 0, &mut 0, &mut blocks);
    let mut hosts: Vec<Host> = Vec::new();
    let aliases = blocks.iter().flat_map(|block| &block.patterns);
    for alias in aliases {
        if alias.is_empty()
            || alias.contains(['*', '?', '!'])
            || hosts.iter().any(|host| host.name == *alias)
        {
            continue;
        }
        let option = |name: &str| {
            blocks
                .iter()
                .filter(|block| ssh_pattern_matches(&block.patterns, alias))
                .flat_map(|block| &block.options)
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let address = Address {
            scheme: "sftp".into(),
            user: option("user")
                .filter(|user| !user.contains('%'))
                .unwrap_or_default(),
            host: alias.clone(),
            port: option("port")
                .and_then(|port| port.parse().ok())
                .filter(|port| *port != 22 && *port != 0),
            ..Address::default()
        };
        hosts.push(Host {
            name: alias.clone(),
            uri: address.to_uri(),
            protocol: Protocol::Sftp,
        });
    }
    hosts
}

pub fn ssh_hosts(config: &str) -> Vec<Host> {
    ssh_hosts_in(config, &places::home())
}

pub fn ssh_config(home: &Path) -> String {
    ssh_text(&home.join(".ssh/config")).unwrap_or_default()
}

const SERVICES: [(&str, &str, &str); 7] = [
    ("_smb._tcp", "Microsoft Windows Network", "smb"),
    ("_sftp-ssh._tcp", "SFTP File Transfer", "sftp"),
    ("_nfs._tcp", "Network File System", "nfs"),
    ("_ftp._tcp", "FTP File Transfer", "ftp"),
    ("_webdav._tcp", "WebDAV File Share", "dav"),
    ("_webdavs._tcp", "Secure WebDAV File Share", "davs"),
    ("_afpovertcp._tcp", "Apple File Sharing", "afp"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Service {
    name: String,
    scheme: &'static str,
    host: String,
    address: String,
    port: u16,
    path: String,
    user: String,
}

fn avahi_unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((byte, tail)) = rest.split_first() {
        rest = tail;
        if *byte != b'\\' {
            bytes.push(*byte);
            continue;
        }
        let code = tail
            .get(..3)
            .and_then(|code| std::str::from_utf8(code).ok())
            .filter(|code| code.bytes().all(|digit| digit.is_ascii_digit()))
            .and_then(|code| code.parse::<u8>().ok());
        if let Some(code) = code {
            bytes.push(code);
            rest = &tail[3..];
        } else if let Some((next, tail)) = tail.split_first() {
            bytes.push(*next);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&bytes)
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn avahi_txt(text: &str) -> Vec<(String, String)> {
    let mut items = Vec::new();
    let mut item = String::new();
    let mut quoted = false;
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        match character {
            '"' if quoted => {
                quoted = false;
                if let Some((key, value)) = std::mem::take(&mut item).split_once('=') {
                    items.push((key.to_ascii_lowercase(), avahi_unescape(value)));
                }
            }
            '"' => quoted = true,
            '\\' if quoted => {
                item.push('\\');
                item.extend(characters.next());
            }
            other if quoted => item.push(other),
            _ => {}
        }
    }
    items
}

fn reach(address: &str) -> u8 {
    match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(address)) if address.is_loopback() => 1,
        Ok(IpAddr::V4(address)) if address.is_link_local() => 3,
        Ok(IpAddr::V4(_)) => 5,
        Ok(IpAddr::V6(address)) if address.is_loopback() => 1,
        Ok(IpAddr::V6(address)) if address.is_unicast_link_local() => 2,
        Ok(IpAddr::V6(_)) => 4,
        Err(_) => 0,
    }
}

fn avahi_services(text: &str) -> Vec<Service> {
    let mut services: Vec<Service> = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.splitn(10, ';').collect();
        if fields.len() < 9 || fields[0] != "=" {
            continue;
        }
        let Some((_, _, scheme)) = SERVICES
            .iter()
            .find(|(kind, description, _)| fields[4] == *kind || fields[4] == *description)
        else {
            continue;
        };
        let Ok(port) = fields[8].parse::<u16>() else {
            continue;
        };
        let txt = avahi_txt(fields.get(9).copied().unwrap_or_default());
        let find = |key: &str| {
            txt.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
        };
        let host = avahi_unescape(fields[6]).trim_end_matches('.').to_string();
        let service = Service {
            name: avahi_unescape(fields[3]),
            scheme,
            address: fields[7].to_string(),
            port,
            path: find("path"),
            user: find("u"),
            host,
        };
        if service.host.is_empty() && reach(&service.address) == 0 {
            continue;
        }
        let same = services.iter_mut().find(|other| {
            other.scheme == service.scheme
                && other.name == service.name
                && other.host == service.host
                && other.port == service.port
        });
        match same {
            Some(other) => {
                if reach(&service.address) > reach(&other.address) {
                    other.address = service.address;
                }
            }
            None => services.push(service),
        }
    }
    services
}

fn service_hosts(services: Vec<Service>, by_name: bool) -> Vec<Host> {
    let mut hosts: Vec<Host> = Vec::new();
    for service in services {
        let numeric = reach(&service.address);
        let server = if service.host.is_empty() || (!by_name && numeric > 2) {
            &service.address
        } else {
            &service.host
        };
        let raw = Address {
            scheme: service.scheme.into(),
            user: service.user,
            host: server.clone(),
            port: Some(service.port).filter(|port| *port != 0),
            path: match service.path.trim_matches('/') {
                "" => Vec::new(),
                path => format!("/{path}").into_bytes(),
            },
            ..Address::default()
        };
        let Ok(address) = Address::parse(&raw.to_uri()) else {
            continue;
        };
        let address = Address {
            port: address
                .port
                .filter(|port| !(address.protocol() == Protocol::Sftp && *port == 22)),
            ..address
        };
        let uri = address.to_uri();
        if hosts.iter().any(|host| host.uri == uri) {
            continue;
        }
        hosts.push(Host {
            name: if service.name.is_empty() {
                service.host.clone()
            } else {
                service.name
            },
            uri,
            protocol: address.protocol(),
        });
    }
    hosts.sort_by_cached_key(|host| (host.name.to_lowercase(), host.uri.clone()));
    hosts
}

pub fn parse_avahi(text: &str) -> Vec<Host> {
    service_hosts(avahi_services(text), true)
}

fn resolves_local_names(nsswitch: &str) -> bool {
    nsswitch
        .lines()
        .filter_map(|line| line.trim().strip_prefix("hosts:"))
        .any(|line| line.split_whitespace().any(|word| word.starts_with("mdns")))
}

pub fn discover(control: &Control) -> Result<Vec<Host>> {
    control.check()?;
    let program = process::find_program("avahi-browse")
        .ok_or_else(|| Error::MissingProgram("avahi-browse".into()))?;
    let by_name =
        resolves_local_names(&fs::read_to_string("/etc/nsswitch.conf").unwrap_or_default());
    discover_with(
        &Program::new(program),
        by_name,
        Duration::from_secs(5),
        control,
    )
}

fn discover_with(
    program: &Program,
    by_name: bool,
    limit: Duration,
    control: &Control,
) -> Result<Vec<Host>> {
    let browse = |service: &str| {
        let mut command = program.command();
        command.args(["-r", "-t", "-p", "-k", service]);
        match converse(&mut command, limit, control, None) {
            Ok(transcript) => Ok(String::from_utf8_lossy(&transcript.stdout).into_owned()),
            Err(Error::MissingProgram(_)) => Ok(String::new()),
            Err(error) => Err(error),
        }
    };
    let found = thread::scope(|scope| {
        let browse = &browse;
        let workers: Vec<_> = SERVICES
            .iter()
            .map(|(service, _, _)| scope.spawn(move || browse(service)))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap_or_else(|_| Ok(String::new())))
            .collect::<Result<Vec<String>>>()
    })?;
    Ok(service_hosts(avahi_services(&found.join("\n")), by_name))
}

const BACKENDS: [(Protocol, &str, &str); 9] = [
    (Protocol::Smb, "gvfsd-smb", "gvfs-smb"),
    (Protocol::Sftp, "gvfsd-sftp", "gvfs"),
    (Protocol::Nfs, "gvfsd-nfs", "gvfs-nfs"),
    (Protocol::Ftp, "gvfsd-ftp", "gvfs"),
    (Protocol::Ftps, "gvfsd-ftp", "gvfs"),
    (Protocol::Dav, "gvfsd-dav", "gvfs-dnssd"),
    (Protocol::Davs, "gvfsd-dav", "gvfs-dnssd"),
    (Protocol::Afp, "gvfsd-afp", ""),
    (Protocol::Mtp, "gvfsd-mtp", "gvfs-mtp"),
];

const BACKEND_FOLDERS: [&str; 3] = ["/usr/lib", "/usr/libexec", "/usr/lib/gvfs"];

fn support_in(folders: &[PathBuf], ssh: bool) -> Vec<Support> {
    BACKENDS
        .iter()
        .map(|(protocol, program, package)| {
            let installed = folders.iter().any(|folder| folder.join(program).is_file());
            let needs_ssh = *protocol == Protocol::Sftp && installed && !ssh;
            Support {
                protocol: *protocol,
                available: installed && !needs_ssh,
                package: if needs_ssh { "openssh" } else { package },
            }
        })
        .collect()
}

pub fn support() -> Vec<Support> {
    support_in(
        &BACKEND_FOLDERS.map(PathBuf::from),
        process::find_program("ssh").is_some(),
    )
}

fn protocol_name(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Smb => "Windows shares (SMB)",
        Protocol::Sftp => "SFTP servers",
        Protocol::Nfs => "NFS servers",
        Protocol::Ftp => "FTP servers",
        Protocol::Ftps => "FTPS servers",
        Protocol::Dav | Protocol::Davs => "WebDAV servers",
        Protocol::Afp => "Apple shares (AFP)",
        Protocol::Mtp => "phones (MTP)",
        Protocol::Other => "this address",
    }
}

fn check_support(protocol: Protocol, support: &[Support]) -> Result<()> {
    match support.iter().find(|item| item.protocol == protocol) {
        Some(item) if !item.available => Err(unsupported(protocol, item.package)),
        _ => Ok(()),
    }
}

fn unsupported(protocol: Protocol, package: &str) -> Error {
    let name = protocol_name(protocol);
    Error::Invalid(if package.is_empty() {
        format!("The installed version of gvfs cannot open {name}")
    } else {
        format!("Install the package {package} to open {name}")
    })
}

pub fn normalise_uri(text: &str) -> Result<String> {
    Address::parse(text).map(|address| address.to_uri())
}

pub fn login_place(uri: &str) -> Option<(String, String)> {
    let address = Address::parse(uri).ok()?;
    matches!(
        address.protocol(),
        Protocol::Smb
            | Protocol::Sftp
            | Protocol::Ftp
            | Protocol::Ftps
            | Protocol::Dav
            | Protocol::Davs
            | Protocol::Afp
    )
    .then(|| {
        let server = Address {
            user: String::new(),
            domain: String::new(),
            host: address.host.trim_end_matches('.').to_ascii_lowercase(),
            path: Vec::new(),
            ..address.clone()
        };
        let place = server.to_uri().trim_end_matches('/').to_string();
        (place, address.user)
    })
}

pub fn is_connected(uri: &str) -> bool {
    mounted_folder(uri).is_some()
}

pub fn uri_label(uri: &str) -> String {
    match Address::parse(uri) {
        Ok(address) => address.label(),
        Err(_) => {
            let text = uri.split_once("://").map_or(uri, |(_, rest)| rest);
            let name = text
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(text);
            if name.is_empty() {
                uri.to_string()
            } else {
                String::from_utf8_lossy(&address::unescape(name)).into_owned()
            }
        }
    }
}

pub fn needs_share(uri: &str) -> bool {
    Address::parse(uri)
        .is_ok_and(|address| address.protocol() == Protocol::Smb && address.path.is_empty())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Refusal {
    Password,
    Wrong,
    Code,
    Question(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prompt {
    User,
    Domain,
    Password,
    Choice,
}

fn prompt(tail: &[u8]) -> Option<(Prompt, bool)> {
    let line = tail.rsplit(|byte| *byte == b'\n').next()?;
    let line = line.strip_suffix(b": ")?;
    let (name, default) = match line.iter().position(|byte| *byte == b' ') {
        Some(split) if line[split..].starts_with(b" [") && line.ends_with(b"]") => {
            (&line[..split], true)
        }
        _ => (line, false),
    };
    let prompt = match name {
        b"User" => Prompt::User,
        b"Domain" => Prompt::Domain,
        b"Password" => Prompt::Password,
        b"Choice" => Prompt::Choice,
        _ => return None,
    };
    Some((prompt, default))
}

fn question(tail: &[u8]) -> String {
    let text = String::from_utf8_lossy(tail);
    let mut lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && *line != "Choice:")
        .filter(|line| {
            !line
                .strip_prefix('[')
                .and_then(|line| line.split_once(']'))
                .is_some_and(|(number, _)| number.parse::<u8>().is_ok())
        })
        .collect();
    if lines.len() > 1 {
        lines.remove(0);
    }
    lines.join("\n")
}

struct Dialogue<'a> {
    credentials: Option<&'a Credentials>,
    accept_host: bool,
    passwords: usize,
    questions: usize,
    key_unlocked: bool,
    refusal: Option<Refusal>,
}

impl Dialogue<'_> {
    fn respond(&mut self, tail: &[u8]) -> Reply {
        let Some((prompt, default)) = prompt(tail) else {
            return Reply::Wait;
        };
        let message = String::from_utf8_lossy(tail);
        let for_key = message.contains("passphrase");
        if self.key_unlocked && !for_key {
            self.key_unlocked = false;
            self.passwords = 0;
        }
        let answer = match (prompt, self.credentials) {
            (Prompt::Choice, _) if self.accept_host && self.questions < 3 => {
                self.questions += 1;
                Ok("1")
            }
            (Prompt::Choice, _) => Err(Refusal::Question(question(tail))),
            (_, None) => Err(Refusal::Password),
            (_, Some(credentials)) if credentials.anonymous => Err(Refusal::Password),
            (_, Some(_)) if self.passwords > 0 => Err(if message.contains("verification code") {
                Refusal::Code
            } else {
                Refusal::Wrong
            }),
            (Prompt::User, Some(credentials)) if credentials.user.is_empty() && !default => {
                Err(Refusal::Password)
            }
            (Prompt::User, Some(credentials)) => Ok(credentials.user.as_str()),
            (Prompt::Domain, Some(credentials)) => Ok(credentials.domain.as_str()),
            (Prompt::Password, Some(credentials)) => {
                self.passwords += 1;
                self.key_unlocked = for_key;
                Ok(credentials.password.as_str())
            }
        };
        match answer {
            Ok(text) => Reply::Send(format!("{text}\n").into_bytes()),
            Err(refusal) => {
                self.refusal = Some(refusal);
                Reply::Close
            }
        }
    }
}

fn check_credentials(credentials: &Credentials) -> Result<()> {
    for (name, text) in [
        ("user name", &credentials.user),
        ("domain", &credentials.domain),
        ("password", &credentials.password),
    ] {
        if text.contains(['\n', '\r', '\0']) {
            return Err(Error::Invalid(format!(
                "The {name} contains characters that are not allowed"
            )));
        }
        if text.len() > 250 {
            return Err(Error::Invalid(format!("The {name} is too long")));
        }
    }
    Ok(())
}

struct Program(Vec<OsString>);

impl Program {
    fn new(name: impl Into<OsString>) -> Self {
        Self(vec![name.into()])
    }

    fn command(&self) -> Command {
        let mut parts = self.0.iter();
        let mut command = Command::new(parts.next().map_or(OsStr::new(""), OsString::as_os_str));
        command
            .args(parts)
            .env("LC_ALL", "C.UTF-8")
            .env_remove("LANGUAGE");
        command
    }
}

fn gio_message(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("gio: "))
        .unwrap_or_default();
    let message = match line.split_once(": ") {
        Some((subject, message)) if subject.contains("://") || subject.starts_with('/') => message,
        _ => line,
    };
    message.trim().to_string()
}

fn mount_failure(
    address: &Address,
    message: &str,
    answered: bool,
    limit: Option<Duration>,
) -> Error {
    let server = address.label_of_server();
    if let Some(limit) = limit {
        return Error::Invalid(format!(
            "{server} did not answer within {} seconds",
            limit.as_secs()
        ));
    }
    let lower = message.to_lowercase();
    if lower.contains("anonymous access denied") {
        return Error::PasswordNeeded;
    }
    if lower.contains("location is not mountable")
        || lower.contains("volume doesn\u{2019}t implement mount")
    {
        let package = BACKENDS
            .iter()
            .find(|(protocol, _, _)| *protocol == address.protocol())
            .map_or("", |(_, _, package)| package);
        return unsupported(address.protocol(), package);
    }
    let denied = [
        "permission denied",
        "access denied",
        "authentication",
        "login incorrect",
        "logon failure",
        "dialog cancelled",
    ]
    .iter()
    .any(|text| lower.contains(text));
    if denied && answered {
        return Error::WrongPassword;
    }
    if address.protocol() == Protocol::Smb
        && lower.contains("no such file or directory")
        && let Some(share) = address.segments().first()
    {
        return Error::Invalid(format!(
            "There is no shared folder named {} on {server}",
            String::from_utf8_lossy(share)
        ));
    }
    Error::Invalid(if message.is_empty() {
        format!("{server} cannot be opened")
    } else {
        format!("{server} cannot be opened: {message}")
    })
}

impl Address {
    fn label_of_server(&self) -> String {
        match self.protocol() {
            Protocol::Mtp | Protocol::Other => self.label(),
            _ => self.server(),
        }
    }
}

struct Opener<'a> {
    gio: Program,
    root: PathBuf,
    limit: Duration,
    settle: Duration,
    look: fn(&Path) -> io::Result<()>,
    control: &'a Control,
}

fn look_into(path: &Path) -> io::Result<()> {
    fs::read_dir(path).map(drop)
}

enum Opened {
    Done,
    UnknownHost(String),
}

impl Opener<'_> {
    fn new(control: &Control) -> Opener<'_> {
        Opener {
            gio: Program::new("gio"),
            root: gvfs_root(),
            limit: Duration::from_secs(60),
            settle: Duration::from_secs(5),
            look: look_into,
            control,
        }
    }

    fn find(&self, address: &Address) -> Option<PathBuf> {
        let mut best: Option<((bool, usize), PathBuf)> = None;
        for name in folder_names(&self.root) {
            let Some(mount) = name.to_str().and_then(Address::from_gvfs) else {
                continue;
            };
            let Some(inner) = address.within(&mount) else {
                continue;
            };
            let rank = (mount.user == address.user, mount.path.len());
            if best.as_ref().is_none_or(|(found, _)| rank > *found) {
                let folder = self.root.join(&name);
                let path = if inner.is_empty() {
                    folder
                } else {
                    folder.join(OsStr::from_bytes(&inner))
                };
                best = Some((rank, path));
            }
        }
        best.map(|(_, path)| path)
    }

    fn open(
        &self,
        address: &Address,
        credentials: Option<&Credentials>,
        accept_host: bool,
    ) -> Result<Opened> {
        if let Some(credentials) = credentials {
            check_credentials(credentials)?;
        }
        let anonymous = credentials.is_some_and(|credentials| credentials.anonymous);
        let mut command = self.gio.command();
        command.arg("mount");
        if anonymous {
            command.arg("-a");
        }
        command.arg("--").arg(address.to_uri());
        let mut dialogue = Dialogue {
            credentials,
            accept_host,
            passwords: 0,
            questions: 0,
            key_unlocked: false,
            refusal: None,
        };
        let Transcript {
            success,
            timed_out,
            stderr,
            ..
        } = converse(
            &mut command,
            self.limit,
            self.control,
            Some(&mut |tail| dialogue.respond(tail)),
        )?;
        let message = gio_message(&stderr);
        if success || message.to_lowercase().contains("already mounted") {
            return Ok(Opened::Done);
        }
        match dialogue.refusal {
            Some(Refusal::Password) => Err(Error::PasswordNeeded),
            Some(Refusal::Wrong) => Err(Error::WrongPassword),
            Some(Refusal::Code) => Err(Error::Invalid(format!(
                "{} asks for a verification code, which is not supported",
                address.label_of_server()
            ))),
            Some(Refusal::Question(text)) => Ok(Opened::UnknownHost(text)),
            None => Err(mount_failure(
                address,
                &message,
                dialogue.passwords > 0,
                timed_out.then_some(self.limit),
            )),
        }
    }

    fn default_folder(&self, address: &Address) -> Option<Address> {
        let mut command = self.gio.command();
        command
            .args(["mount", "-l", "-i"])
            .env("GIO_USE_VOLUME_MONITOR", "unix");
        let limit = Duration::from_secs(5).min(self.limit);
        let transcript = converse(&mut command, limit, self.control, None).ok()?;
        default_location(&String::from_utf8_lossy(&transcript.stdout), address)
    }

    fn attempt(
        &self,
        address: &Address,
        credentials: Option<&Credentials>,
        accept_host: bool,
    ) -> Result<Attempt> {
        self.control.check()?;
        if address.protocol() == Protocol::Smb && address.path.is_empty() {
            return Err(self.ask_for_share(address, credentials));
        }
        let mut wanted = address.clone();
        if let Some(credentials) = credentials
            && wanted.user.is_empty()
            && !credentials.anonymous
        {
            wanted.user = credentials.user.clone();
        }
        let new = self.find(&wanted).is_none();
        if new && let Opened::UnknownHost(text) = self.open(address, credentials, accept_host)? {
            return Ok(Attempt::UnknownHost(text));
        }
        let mut target = address.clone();
        if address.path.is_empty()
            && address.protocol() == Protocol::Sftp
            && let Some(folder) = self.default_folder(address)
        {
            target.path = folder.path;
        }
        let mut waited = Duration::ZERO;
        loop {
            if let Some(path) = self
                .find(&wanted.with_path(&target.path))
                .or_else(|| self.find(&target))
            {
                let refused = |error: io::Error| error.raw_os_error() == Some(libc::EIO);
                if !new || waited >= self.settle || !(self.look)(&path).is_err_and(refused) {
                    return Ok(Attempt::Mounted(path));
                }
            } else if waited >= self.settle {
                return Err(Error::Invalid(format!(
                    "{} is connected, but its folder is missing because gvfsd-fuse is not running",
                    address.label_of_server()
                )));
            }
            self.control.check()?;
            let step = Duration::from_millis(100);
            thread::sleep(step);
            waited += step;
        }
    }

    fn ask_for_share(&self, address: &Address, credentials: Option<&Credentials>) -> Error {
        let server = address.server();
        let example = format!("Add the name of a shared folder, for example //{server}/share");
        match self.shares(address, credentials) {
            Ok(shares) if !shares.is_empty() => {
                let names: Vec<&str> = shares.iter().map(|share| share.name.as_str()).collect();
                Error::Invalid(format!("{example}. {server} offers {}", names.join(", ")))
            }
            Ok(_) => Error::Invalid(example),
            Err(
                error @ (Error::PasswordNeeded
                | Error::WrongPassword
                | Error::Cancelled
                | Error::MissingProgram(_)),
            ) => error,
            Err(error) => Error::Invalid(format!("{example}. {error}")),
        }
    }

    fn shares(&self, address: &Address, credentials: Option<&Credentials>) -> Result<Vec<Host>> {
        let server = address.with_path(b"");
        self.open(&server, credentials, false)?;
        let mut command = self.gio.command();
        command.arg("list").arg("--").arg(server.to_uri());
        let transcript = converse(&mut command, self.limit, self.control, None)?;
        if !transcript.success {
            return Err(mount_failure(
                &server,
                &gio_message(&transcript.stderr),
                false,
                transcript.timed_out.then_some(self.limit),
            ));
        }
        let mut hosts: Vec<Host> = String::from_utf8_lossy(&transcript.stdout)
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.ends_with('$') && !name.contains('/'))
            .map(|name| Host {
                name: name.to_string(),
                uri: server.with_path(format!("/{name}").as_bytes()).to_uri(),
                protocol: Protocol::Smb,
            })
            .collect();
        hosts.sort_by_cached_key(|host| host.name.to_lowercase());
        hosts.dedup();
        Ok(hosts)
    }
}

impl Address {
    fn with_path(&self, path: &[u8]) -> Self {
        Self {
            path: path.to_vec(),
            ..self.clone()
        }
    }
}

fn default_location(listing: &str, address: &Address) -> Option<Address> {
    listing
        .lines()
        .filter_map(|line| line.trim().strip_prefix("default_location="))
        .filter_map(|uri| Address::parse(uri).ok())
        .find(|found| {
            let root = found.with_path(b"");
            !found.path.is_empty() && address.within(&root).is_some()
        })
}

fn split_login(
    uri: &str,
    credentials: Option<&Credentials>,
) -> Result<(Address, Option<Credentials>)> {
    let mut address = Address::parse(uri)?;
    let password = address.password.take();
    let credentials = match (credentials, password) {
        (Some(credentials), _) => Some(credentials.clone()),
        (None, Some(password)) => Some(Credentials {
            user: address.user.clone(),
            domain: address.domain.clone(),
            password,
            anonymous: false,
        }),
        (None, None) => None,
    };
    Ok((address, credentials))
}

pub fn attempt(
    uri: &str,
    credentials: Option<&Credentials>,
    accept_host: bool,
    control: &Control,
) -> Result<Attempt> {
    control.check()?;
    let (address, credentials) = split_login(uri, credentials)?;
    check_support(address.protocol(), &support())?;
    Opener::new(control).attempt(&address, credentials.as_ref(), accept_host)
}

pub fn connect(uri: &str, credentials: Option<&Credentials>, control: &Control) -> Result<PathBuf> {
    match attempt(uri, credentials, false, control)? {
        Attempt::Mounted(path) => Ok(path),
        Attempt::UnknownHost(text) => Err(Error::Invalid(text)),
    }
}

pub fn server_shares(
    uri: &str,
    credentials: Option<&Credentials>,
    control: &Control,
) -> Result<Vec<Host>> {
    let (address, credentials) = split_login(uri, credentials)?;
    if address.protocol() != Protocol::Smb {
        return Err(Error::Invalid(
            "Only Windows servers can list their shared folders".into(),
        ));
    }
    check_support(address.protocol(), &support())?;
    Opener::new(control).shares(&address, credentials.as_ref())
}

pub(crate) fn mounted_folder(uri: &str) -> Option<PathBuf> {
    Opener::new(&Control::default()).find(&Address::parse(uri).ok()?)
}

pub(crate) fn volume_listing(control: &Control) -> Result<String> {
    let mut command = Program::new("gio").command();
    command.args(["mount", "-l", "-i"]);
    match converse(&mut command, Duration::from_secs(5), control, None) {
        Ok(transcript) => Ok(String::from_utf8_lossy(&transcript.stdout).into_owned()),
        Err(Error::MissingProgram(_)) => Ok(String::new()),
        Err(error) => Err(error),
    }
}

pub(crate) fn disconnect_uri(
    uri: &str,
    label: &str,
    path: Option<&Path>,
    control: &Control,
) -> Result<()> {
    let Some(path) = path.map(Path::to_path_buf).or_else(|| mounted_folder(uri)) else {
        return Ok(());
    };
    let share = Share {
        label: label.to_string(),
        source: uri.to_string(),
        path,
        protocol: Protocol::Other,
        origin: Origin::Gvfs,
        mounted: true,
    };
    disconnect(&share, control)
}

const UNMOUNT_LIMIT: Duration = Duration::from_secs(60);

pub fn disconnect(share: &Share, control: &Control) -> Result<()> {
    match share.origin {
        Origin::Gvfs => disconnect_gvfs(&Program::new("gio"), share, control),
        Origin::Fstab | Origin::Mounted => {
            let fuse = mount_table(&mountinfo())
                .iter()
                .rev()
                .find(|mount| mount.path == share.path && mount.kind != "autofs")
                .map(|mount| mount.kind.starts_with("fuse"));
            match fuse {
                None => Ok(()),
                Some(true) => {
                    let program = ["fusermount3", "fusermount"]
                        .into_iter()
                        .find_map(process::find_program)
                        .unwrap_or_else(|| "fusermount3".into());
                    disconnect_with(Command::new(program).args(["-u", "--"]), share, control)
                }
                Some(false) => disconnect_with(Command::new("umount").arg("--"), share, control),
            }
        }
    }
}

fn disconnect_with(command: &mut Command, share: &Share, control: &Control) -> Result<()> {
    command
        .arg(&share.path)
        .env("LC_ALL", "C.UTF-8")
        .env_remove("LANGUAGE");
    let transcript = converse(command, UNMOUNT_LIMIT, control, None)?;
    if transcript.success {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&transcript.stderr)
        .trim()
        .to_string();
    disconnect_failure(share, &message, transcript.timed_out)
}

fn disconnect_failure(share: &Share, message: &str, timed_out: bool) -> Result<()> {
    let label = &share.label;
    let lower = message.to_lowercase();
    if timed_out {
        return Err(Error::Invalid(format!(
            "{label} could not be disconnected because the server does not answer"
        )));
    }
    if lower.contains("not mounted") {
        return Ok(());
    }
    if lower.contains("busy") {
        return Err(devices::busy(label, &share.path));
    }
    if [
        "superuser",
        "only root",
        "not permitted",
        "permission denied",
        "not found in /etc/mtab",
        "must be root",
    ]
    .iter()
    .any(|text| lower.contains(text))
    {
        return Err(Error::Invalid(format!(
            "Only an administrator can disconnect {label}"
        )));
    }
    Err(Error::Invalid(if message.is_empty() {
        format!("{label} could not be disconnected")
    } else {
        format!("{label} could not be disconnected: {message}")
    }))
}

fn wait_until_gone(path: &Path) {
    let (Some(root), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(3)
        && folder_names(root).iter().any(|other| other == name)
    {
        thread::sleep(Duration::from_millis(20));
    }
}

fn disconnect_gvfs(gio: &Program, share: &Share, control: &Control) -> Result<()> {
    for target in [OsStr::new(&share.source), share.path.as_os_str()] {
        let mut command = gio.command();
        command.args(["mount", "-u", "--"]).arg(target);
        let transcript = converse(&mut command, UNMOUNT_LIMIT, control, None)?;
        if transcript.success {
            wait_until_gone(&share.path);
            return Ok(());
        }
        let message = gio_message(&transcript.stderr);
        let gone = ["not mounted", "containing mount", "enclosing mount"]
            .iter()
            .any(|text| message.to_lowercase().contains(text));
        if !gone {
            return disconnect_failure(share, &message, transcript.timed_out);
        }
    }
    Ok(())
}

fn is_automount(fstab: &[u8], path: &Path) -> bool {
    fstab_lines(fstab).any(|fields| {
        fstab_path(fields[1]) == path
            && fields.get(3).is_some_and(|options| {
                options.split(|byte| *byte == b',').any(|option| {
                    option == b"x-systemd.automount" || option == b"comment=systemd.automount"
                })
            })
    })
}

pub fn mount_share(share: &Share, control: &Control) -> Result<PathBuf> {
    if share.mounted || share.origin != Origin::Fstab || is_automount(&fstab(), &share.path) {
        return Ok(share.path.clone());
    }
    let mut command = Command::new("mount");
    command
        .arg("--")
        .arg(&share.path)
        .env("LC_ALL", "C.UTF-8")
        .env_remove("LANGUAGE");
    let transcript = converse(&mut command, UNMOUNT_LIMIT, control, None)?;
    if transcript.success {
        return Ok(share.path.clone());
    }
    let message = String::from_utf8_lossy(&transcript.stderr)
        .trim()
        .to_string();
    mount_share_failure(share, &message, transcript.timed_out)
}

fn mount_share_failure(share: &Share, message: &str, timed_out: bool) -> Result<PathBuf> {
    let label = &share.label;
    let lower = message.to_lowercase();
    if lower.contains("already mounted") {
        return Ok(share.path.clone());
    }
    Err(Error::Invalid(if timed_out {
        format!("{label} does not answer")
    } else if [
        "superuser",
        "only root",
        "not permitted",
        "permission denied",
    ]
    .iter()
    .any(|text| lower.contains(text))
    {
        format!("Only an administrator can connect {label}")
    } else if message.is_empty() {
        format!("{label} could not be connected")
    } else {
        format!("{label} could not be connected: {message}")
    }))
}

fn remote_mount<'a>(table: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    let mut best: Option<&Mount> = None;
    for mount in table {
        if path.starts_with(&mount.path)
            && best.is_none_or(|found| {
                mount.path.components().count() >= found.path.components().count()
            })
        {
            best = Some(mount);
        }
    }
    best.filter(|mount| match mount.kind.as_str() {
        "fuse.gvfsd-fuse" => path != mount.path,
        "autofs" => true,
        kind => network_type(kind, &mount.source).is_some(),
    })
}

fn plain_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut plain = PathBuf::new();
    for part in absolute.components() {
        match part {
            std::path::Component::ParentDir => {
                plain.pop();
            }
            std::path::Component::CurDir => {}
            part => plain.push(part),
        }
    }
    plain
}

pub fn is_remote(path: &Path) -> bool {
    Reach::now().is_far(path)
}

fn automounted_in(mountinfo: &[u8], path: &Path) -> bool {
    mount_table(mountinfo)
        .iter()
        .any(|mount| mount.kind == "autofs" && path.starts_with(&mount.path))
}

pub fn is_local_disk(path: &Path) -> bool {
    let mounts = mountinfo();
    !Reach::of(&mounts).is_far(path) && !automounted_in(&mounts, &plain_path(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use tempfile::{TempDir, tempdir};

    const MOUNTINFO: &str = r"42 1 259:2 / / rw,noatime shared:1 - ext4 /dev/nvme0n1p2 rw
56 42 0:52 / /tmp rw,noatime shared:191 - tmpfs tmpfs rw
68 62 0:55 / /home/me/shared rw,relatime shared:203 - autofs systemd-1 rw,fd=117,direct
142 68 0:121 / /home/me/shared rw,relatime shared:485 - nfs4 10.0.0.1:/export/backup rw,vers=4.2,addr=10.0.0.1
143 42 0:122 / /mnt/My\040Media\134x\011y rw,relatime - cifs //nas/My\040Media rw,username=me
144 42 0:123 / /mnt/box rw master:4 propagate_from:2 - fuse.sshfs me@box:/srv/data rw
145 42 0:124 / /mnt/home rw - fuse.sshfs me@box: rw
146 42 0:125 / /mnt/drive rw - fuse.rclone gdrive: rw
147 42 0:126 / /mnt/cloud rw - fuse https://cloud.example.com/remote.php/dav rw
148 42 0:127 / /mnt/host rw - 9p hostshare rw,trans=virtio
149 42 0:128 / /mnt/six rw - nfs [fe80::1]:/export rw
150 42 0:129 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
151 42 0:130 / /run/user/1000/doc rw - fuse.portal portal rw
152 42 0:131 / /net/auto rw - autofs /etc/auto.nfs rw
broken line
";

    const FSTAB: &str = "# comment\n\
        UUID=1 / ext4 noatime 0 1\n\
        /swapfile none swap defaults 0 0\n\
        10.0.0.1:/export/backup  /home/me/shared  nfs4  _netdev,hard,x-systemd.automount,x-systemd.idle-timeout=600  0 0\n\
        \t//nas/films /mnt/films/ cifs credentials=/root/x,x-gvfs-name=Film%20library 0 0\n\
        #//nas/old /mnt/old cifs defaults 0 0\n\
        me@box:/srv /mnt/My\\040box fuse.sshfs noauto,user\n\
        nas:/x none nfs defaults 0 0\n\
        nas:/again /mnt/films nfs defaults 0 0\n\
        short line\n";

    fn share(label: &str, source: &str, path: &str, protocol: Protocol, origin: Origin) -> Share {
        Share {
            label: label.into(),
            source: source.into(),
            path: path.into(),
            protocol,
            origin,
            mounted: origin != Origin::Fstab,
        }
    }

    fn mounted(label: &str, source: &str, path: &str, protocol: Protocol) -> Share {
        share(label, source, path, protocol, Origin::Mounted)
    }

    #[test]
    fn only_the_folder_of_gvfs_is_taken_for_gvfs() {
        let is = |minor| is_gvfs_device(MOUNTINFO.as_bytes(), rustix::fs::makedev(0, minor));
        assert!(is(129));
        assert!(!is(130) && !is(122) && !is(123) && !is(7));
        assert!(!is_gvfs_device(b"", rustix::fs::makedev(0, 129)));
        let root = tempdir().unwrap();
        assert!(!is_gvfs(root.path()));
        assert!(!is_gvfs(Path::new("/proc/self/nothing")));
        assert!(!is_gvfs_file(&fs::File::open(root.path()).unwrap()));
    }

    #[test]
    fn mountinfo_lists_only_network_mounts() {
        assert_eq!(
            parse_mounts(MOUNTINFO),
            [
                mounted(
                    "backup on 10.0.0.1",
                    "10.0.0.1:/export/backup",
                    "/home/me/shared",
                    Protocol::Nfs
                ),
                mounted(
                    "My Media on nas",
                    "//nas/My Media",
                    "/mnt/My Media\\x\ty",
                    Protocol::Smb
                ),
                mounted(
                    "data on box",
                    "me@box:/srv/data",
                    "/mnt/box",
                    Protocol::Sftp
                ),
                mounted("box", "me@box:", "/mnt/home", Protocol::Sftp),
                mounted("gdrive", "gdrive:", "/mnt/drive", Protocol::Other),
                mounted(
                    "dav on cloud.example.com",
                    "https://cloud.example.com/remote.php/dav",
                    "/mnt/cloud",
                    Protocol::Davs
                ),
                mounted("host", "hostshare", "/mnt/host", Protocol::Other),
                mounted(
                    "export on fe80::1",
                    "[fe80::1]:/export",
                    "/mnt/six",
                    Protocol::Nfs
                ),
            ]
        );
        assert!(parse_mounts("").is_empty());
    }

    #[test]
    fn a_local_mount_on_top_hides_the_network_mount() {
        let text = "1 1 0:1 / /mnt/a rw - nfs nas:/a rw\n2 1 0:2 / /mnt/a rw - ext4 /dev/sda1 rw\n";
        assert!(parse_mounts(text).is_empty());
        let text = "1 1 0:1 / /mnt/a rw - nfs nas:/a rw\n2 1 0:2 / /mnt/a rw - nfs nas:/b rw\n";
        assert_eq!(parse_mounts(text)[0].source, "nas:/b");
        assert_eq!(parse_mounts(text).len(), 1);
    }

    #[test]
    fn paths_keep_bytes_that_are_not_text() {
        let table = mount_table(b"1 1 0:1 / /mnt/\xff\\040x rw - nfs nas:/a rw\n");
        assert_eq!(table[0].path.as_os_str().as_bytes(), b"/mnt/\xff x");
        assert_eq!(octal_unescape(b"a\\04 \\400\\089\\"), b"a\\04 \\400\\089\\");
    }

    #[test]
    fn folders_below_an_automount_are_known() {
        let below = |path: &str| automounted_in(MOUNTINFO.as_bytes(), Path::new(path));
        assert!(below("/home/me/shared"));
        assert!(below("/home/me/shared/films"));
        assert!(below("/net/auto/x"));
        assert!(!below("/home/me"));
        assert!(!below("/home/me/shared films"));
        assert!(!below("/tmp"));
    }

    #[test]
    fn network_types_map_to_protocols() {
        for (kind, source, expected) in [
            ("nfs", "", Some(Protocol::Nfs)),
            ("cifs", "", Some(Protocol::Smb)),
            ("smb3", "", Some(Protocol::Smb)),
            ("fuse.sshfs", "", Some(Protocol::Sftp)),
            ("fuse", "sshfs#me@box:", Some(Protocol::Sftp)),
            ("fuse", "curlftpfs#ftp://host/", Some(Protocol::Ftp)),
            ("fuse.curlftpfs", "", Some(Protocol::Ftp)),
            ("davfs", "http://h/", Some(Protocol::Dav)),
            ("davfs", "https://h/", Some(Protocol::Davs)),
            ("fuse.jmtpfs", "", Some(Protocol::Mtp)),
            ("afpfs", "", Some(Protocol::Afp)),
            ("ceph", "", Some(Protocol::Other)),
            ("fuse", "/dev/sda1", None),
            ("fuseblk", "/dev/sda1", None),
            ("fuse.gocryptfs", "", None),
            ("ext4", "", None),
            ("overlay", "", None),
        ] {
            assert_eq!(network_type(kind, source.as_bytes()), expected, "{kind}");
        }
    }

    #[test]
    fn fstab_lists_network_entries_as_not_mounted() {
        assert_eq!(
            parse_fstab(FSTAB),
            [
                share(
                    "backup on 10.0.0.1",
                    "10.0.0.1:/export/backup",
                    "/home/me/shared",
                    Protocol::Nfs,
                    Origin::Fstab
                ),
                share(
                    "Film library",
                    "//nas/films",
                    "/mnt/films",
                    Protocol::Smb,
                    Origin::Fstab
                ),
                share(
                    "srv on box",
                    "me@box:/srv",
                    "/mnt/My box",
                    Protocol::Sftp,
                    Origin::Fstab
                ),
            ]
        );
        assert!(parse_fstab("").is_empty());
    }

    #[test]
    fn automounts_are_recognised_in_fstab() {
        let fstab = FSTAB.as_bytes();
        assert!(is_automount(fstab, Path::new("/home/me/shared")));
        assert!(!is_automount(fstab, Path::new("/mnt/films")));
        assert!(!is_automount(fstab, Path::new("/nowhere")));
    }

    #[test]
    fn merged_shares_appear_once() {
        let names: Vec<OsString> = [
            "smb-share:server=nas,share=media,user=me",
            "sftp:host=box,user=you",
            "sftp:host=box,user=me",
            "archive:host=x",
            "junk",
        ]
        .map(OsString::from)
        .to_vec();
        let root = Path::new("/run/user/1000/gvfs");
        let shares = merge(
            parse_fstab(FSTAB),
            parse_mounts(
                "1 1 0:1 / /home/me/shared rw - autofs systemd-1 rw\n\
                 2 1 0:2 / /home/me/shared rw - nfs4 10.0.0.1:/export/backup rw\n\
                 3 1 0:3 / /mnt/extra rw - nfs nas:/extra rw\n",
            ),
            gvfs_shares(root, &names),
        );
        let found: Vec<(&str, Origin, bool)> = shares
            .iter()
            .map(|share| (share.label.as_str(), share.origin, share.mounted))
            .collect();
        assert_eq!(
            found,
            [
                ("backup on 10.0.0.1", Origin::Fstab, true),
                ("Film library", Origin::Fstab, false),
                ("srv on box", Origin::Fstab, false),
                ("extra on nas", Origin::Mounted, true),
                ("box (me)", Origin::Gvfs, true),
                ("box (you)", Origin::Gvfs, true),
                ("media on nas", Origin::Gvfs, true),
            ]
        );
        assert_eq!(shares[6].source, "smb://me@nas/media");
        assert_eq!(shares[6].path, root.join(&names[0]));
        assert_eq!(shares[6].protocol, Protocol::Smb);
    }

    #[test]
    fn an_idle_automount_is_not_mounted() {
        let shares = merge(
            parse_fstab(FSTAB),
            parse_mounts("1 1 0:1 / /home/me/shared rw - autofs systemd-1 rw\n"),
            Vec::new(),
        );
        assert!(!shares[0].mounted);
    }

    #[test]
    fn remote_paths_follow_the_longest_mount() {
        let far = |mounts: &[u8], path: &str| Reach::of(mounts).is_far(Path::new(path));
        let remote = |path: &str| far(MOUNTINFO.as_bytes(), path);
        for path in [
            "/home/me/shared",
            "/home/me/shared/deep/file",
            "/mnt/My Media\\x\ty/film",
            "/mnt/box/x",
            "/mnt/drive",
            "/run/user/1000/gvfs/sftp:host=box/x",
            "/net/auto/server",
        ] {
            assert!(remote(path), "{path}");
        }
        for path in [
            "/",
            "/home/me",
            "/home/me/shared2",
            "/tmp/x",
            "/run/user/1000/gvfs",
            "/run/user/1000/doc/x",
            "/mnt",
            "relative",
        ] {
            assert!(!remote(path), "{path}");
        }
        let idle = b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:1 / /home/me/shared rw - autofs systemd-1 rw\n3 1 0:2 / /boot rw - autofs systemd-1 rw\n";
        assert!(far(idle, "/home/me/shared/x"));
        assert!(far(idle, "/boot/x"));
        assert!(!far(idle, "/home/me"));
        assert!(!far(b"", "/home/me/shared/x"));
    }

    #[test]
    fn a_mount_inside_a_share_is_reached_through_it_and_one_above_hides_it() {
        let text = b"1 0 0:1 / /mnt/nas rw - nfs nas:/ rw\n2 1 8:1 / /mnt/nas/usb rw - ext4 /dev/sdb1 rw\n";
        let far = |mounts: &[u8], path: &str| Reach::of(mounts).is_far(Path::new(path));
        assert!(far(text, "/mnt/nas/x"));
        assert!(far(text, "/mnt/nas/usb/x"));
        let stacked =
            b"1 0 0:1 / /mnt/a rw - nfs nas:/ rw\n2 1 8:1 / /mnt/a rw - ext4 /dev/sdb1 rw\n";
        assert!(!far(stacked, "/mnt/a/x"));
    }

    #[test]
    fn dots_are_resolved_without_touching_the_path() {
        assert_eq!(plain_path(Path::new("/a/./b/../c")), Path::new("/a/c"));
        assert_eq!(plain_path(Path::new("/../..")), Path::new("/"));
        assert!(plain_path(Path::new("x")).is_absolute());
    }

    fn hosts(found: &[Host]) -> Vec<(&str, &str)> {
        found
            .iter()
            .map(|host| (host.name.as_str(), host.uri.as_str()))
            .collect()
    }

    #[test]
    fn ssh_hosts_use_aliases_and_inherited_options() {
        let config = r#"
# comment
Host box
    HostName 10.0.0.5
    User me
    Port 2222
Host=quoted
  User="first last"
Host a b *.example.com !c
  Port 22
Host b
  User ignored
  Port 2200
Match host box
  User never
Host "with space" bad%user
  User %r
Host box
  User second
Host *
  User everyone
"#;
        let found = ssh_hosts_in(config, Path::new("/nowhere"));
        assert_eq!(
            hosts(&found),
            [
                ("box", "sftp://me@box:2222/"),
                ("quoted", "sftp://first%20last@quoted/"),
                ("a", "sftp://everyone@a/"),
                ("b", "sftp://ignored@b/"),
                ("with space", "sftp://with%20space/"),
                ("bad%user", "sftp://bad%25user/"),
            ]
        );
        assert!(found.iter().all(|host| host.protocol == Protocol::Sftp));
        assert!(ssh_hosts_in("", Path::new("/nowhere")).is_empty());
        assert!(ssh_hosts_in("Host *\n User x\nHost", Path::new("/nowhere")).is_empty());
    }

    #[test]
    fn ssh_includes_are_followed() {
        let dir = tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        fs::create_dir_all(ssh.join("conf.d")).unwrap();
        fs::write(ssh.join("conf.d/b"), "Host second\n User two\n").unwrap();
        fs::write(ssh.join("conf.d/a"), "Host first\n").unwrap();
        fs::write(ssh.join("conf.d/.hidden"), "Host hidden\n").unwrap();
        fs::write(ssh.join("loop"), "Host looped\nInclude loop\n").unwrap();
        fs::write(dir.path().join("abs"), "User shared\n").unwrap();
        let config = format!(
            "Include conf.d/*\nInclude ~/.ssh/loop missing\nHost last\nInclude {}\n Port 99\n",
            dir.path().join("abs").display()
        );
        let found = ssh_hosts_in(&config, dir.path());
        assert_eq!(
            hosts(&found),
            [
                ("first", "sftp://first/"),
                ("second", "sftp://two@second/"),
                ("looped", "sftp://looped/"),
                ("last", "sftp://shared@last:99/"),
            ]
        );
    }

    #[test]
    fn ssh_files_that_include_each_other_end() {
        let dir = tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        fs::create_dir_all(ssh.join("conf.d")).unwrap();
        for index in 10..40 {
            let text = format!("Host first{index}\nInclude conf.d/*\nHost last{index}\n");
            fs::write(ssh.join(format!("conf.d/{index}")), text).unwrap();
        }
        fs::write(ssh.join("config"), b"# \xff\nInclude conf.d/*\nHost end\n").unwrap();
        let found = ssh_hosts_in(&ssh_config(dir.path()), dir.path());
        let names: Vec<&str> = found.iter().map(|host| host.name.as_str()).collect();
        assert_eq!(names.first(), Some(&"first10"));
        assert_eq!(names.last(), Some(&"end"));
        assert_eq!(ssh_config(&dir.path().join("nobody")), "");
    }

    #[test]
    fn a_file_included_for_two_hosts_counts_for_both() {
        let dir = tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        fs::write(ssh.join("common"), "User me\n").unwrap();
        let config = "Host one\nInclude common\nHost two\nInclude common\n";
        assert_eq!(
            hosts(&ssh_hosts_in(config, dir.path())),
            [("one", "sftp://me@one/"), ("two", "sftp://me@two/")]
        );
    }

    const AVAHI: &str = r#"+;eth0;IPv4;My\032NAS;_smb._tcp;local
=;eth0;IPv6;My\032NAS;_smb._tcp;local;nas.local;fe80::1;445;
=;eth0;IPv4;My\032NAS;_smb._tcp;local;nas.local;192.168.1.9;445;
=;lo;IPv4;My\032NAS;_smb._tcp;local;nas.local;127.0.0.1;445;
=;eth0;IPv4;box\032\091aa\058bb\093;_sftp-ssh._tcp;local;box.local;192.168.1.10;22;
=;eth0;IPv4;box2;SFTP File Transfer;local;box2.local;192.168.1.11;2222;"u=me" "note=a;b"
=;eth0;IPv4;Caf\195\169;_nfs._tcp;local;nas.local;192.168.1.9;2049;"path=/export/a b"
=;eth0;IPv4;files;_ftp._tcp;local;nas.local;192.168.1.9;21;
=;eth0;IPv4;cloud;_webdav._tcp;local;nas.local;192.168.1.9;8080;"path=/dav/" "u="
=;eth0;IPv4;cloud s;_webdavs._tcp;local;nas.local;192.168.1.9;443;"txtvers=1" "path=/x \"y\""
=;eth0;IPv4;mac;_afpovertcp._tcp;local;mac.local;192.168.1.12;548;
=;eth0;IPv4;printer;_ipp._tcp;local;printer.local;192.168.1.13;631;
=;eth0;IPv4;badport;_smb._tcp;local;x.local;192.168.1.14;none;
=;eth0;IPv4;nohost;_smb._tcp;local;;;445;
=;short
-;eth0;IPv4;My\032NAS;_smb._tcp;local
"#;

    #[test]
    fn avahi_services_become_hosts() {
        let found = parse_avahi(AVAHI);
        assert_eq!(
            hosts(&found),
            [
                ("box [aa:bb]", "sftp://box.local/"),
                ("box2", "sftp://me@box2.local:2222/"),
                ("Caf\u{e9}", "nfs://nas.local/export/a%20b"),
                ("cloud", "dav://nas.local:8080/dav"),
                ("cloud s", "davs://nas.local/x%20%22y%22"),
                ("files", "ftp://nas.local/"),
                ("mac", "afp://mac.local/"),
                ("My NAS", "smb://nas.local/"),
            ]
        );
        let protocols: Vec<Protocol> = found.iter().map(|host| host.protocol).collect();
        assert_eq!(
            protocols,
            [
                Protocol::Sftp,
                Protocol::Sftp,
                Protocol::Nfs,
                Protocol::Dav,
                Protocol::Davs,
                Protocol::Ftp,
                Protocol::Afp,
                Protocol::Smb,
            ]
        );
        assert!(parse_avahi("").is_empty());
    }

    #[test]
    fn addresses_replace_names_that_would_not_resolve() {
        let found = service_hosts(avahi_services(AVAHI), false);
        assert!(hosts(&found).contains(&("My NAS", "smb://192.168.1.9/")));
        let link_local = "=;eth0;IPv6;n;_smb._tcp;local;n.local;fe80::1;445;\n";
        assert_eq!(
            service_hosts(avahi_services(link_local), false)[0].uri,
            "smb://n.local/"
        );
        assert!(resolves_local_names(
            "passwd: files\nhosts: files mdns_minimal [NOTFOUND=return] dns\n"
        ));
        assert!(!resolves_local_names("hosts: files resolve dns\n"));
        assert!(!resolves_local_names(""));
    }

    #[test]
    fn avahi_text_is_unescaped() {
        assert_eq!(
            avahi_unescape(r"a\032b\\c\.d\195\169\999"),
            "a b\\c.d\u{e9}999"
        );
        assert_eq!(avahi_unescape("tail\\"), "tail");
        assert_eq!(avahi_unescape(r"line\010break"), "line break");
    }

    #[test]
    fn support_names_the_package() {
        let dir = tempdir().unwrap();
        let folders = [dir.path().join("missing"), dir.path().to_path_buf()];
        for name in ["gvfsd-sftp", "gvfsd-ftp"] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        let table = |ssh| -> Vec<(Protocol, bool, &str)> {
            support_in(&folders, ssh)
                .into_iter()
                .map(|item| (item.protocol, item.available, item.package))
                .collect()
        };
        assert_eq!(
            table(true),
            [
                (Protocol::Smb, false, "gvfs-smb"),
                (Protocol::Sftp, true, "gvfs"),
                (Protocol::Nfs, false, "gvfs-nfs"),
                (Protocol::Ftp, true, "gvfs"),
                (Protocol::Ftps, true, "gvfs"),
                (Protocol::Dav, false, "gvfs-dnssd"),
                (Protocol::Davs, false, "gvfs-dnssd"),
                (Protocol::Afp, false, ""),
                (Protocol::Mtp, false, "gvfs-mtp"),
            ]
        );
        assert_eq!(table(false)[1], (Protocol::Sftp, false, "openssh"));
        let list = support_in(&folders, true);
        let text = |protocol| check_support(protocol, &list).unwrap_err().to_string();
        assert_eq!(
            text(Protocol::Smb),
            "Install the package gvfs-smb to open Windows shares (SMB)"
        );
        assert_eq!(
            text(Protocol::Afp),
            "The installed version of gvfs cannot open Apple shares (AFP)"
        );
        assert!(check_support(Protocol::Ftp, &list).is_ok());
        assert!(check_support(Protocol::Other, &list).is_ok());
    }

    #[test]
    fn uri_helpers() {
        assert_eq!(normalise_uri(" nas/x ").unwrap(), "smb://nas/x");
        assert!(normalise_uri("telnet://x").is_err());
        assert_eq!(uri_label("sftp://box/a%20b"), "a b on box");
        assert_eq!(uri_label("google-drive://me/some%20folder/"), "some folder");
        assert_eq!(uri_label("trash:///"), "trash:///");
        assert!(needs_share("smb://nas/"));
        assert!(needs_share("nas"));
        assert!(!needs_share("smb://nas/media"));
        assert!(!needs_share("sftp://box/"));
        assert!(!needs_share(""));
    }

    #[test]
    fn prompts_are_recognised_only_at_the_end() {
        assert_eq!(prompt(b"Enter it\nUser: "), Some((Prompt::User, false)));
        assert_eq!(prompt(b"User [me]: "), Some((Prompt::User, true)));
        assert_eq!(
            prompt(b"Domain [WORK GROUP]: "),
            Some((Prompt::Domain, true))
        );
        assert_eq!(prompt(b"Password: "), Some((Prompt::Password, false)));
        assert_eq!(prompt(b"[1] Yes\nChoice: "), Some((Prompt::Choice, false)));
        for text in ["", "User:", "User: \n", "Enter user: ", "Password: x", "\n"] {
            assert_eq!(prompt(text.as_bytes()), None, "{text:?}");
        }
    }

    #[test]
    fn gio_errors_lose_their_prefix() {
        assert_eq!(
            gio_message(b"\n** (process:1): WARNING **: noise\ngio: ftp://127.0.0.1:2121/: Location is already mounted\n"),
            "Location is already mounted"
        );
        assert_eq!(gio_message(b"gio: /run/x: Oops: why"), "Oops: why");
        assert_eq!(gio_message(b"gio: No such thing: x"), "No such thing: x");
        assert_eq!(gio_message(b""), "");
    }

    #[test]
    fn failures_are_explained() {
        let error = |uri: &str, message: &str, answered: bool| {
            mount_failure(&Address::parse(uri).unwrap(), message, answered, None)
        };
        assert!(matches!(
            error("ftp://h", "Anonymous access denied", false),
            Error::PasswordNeeded
        ));
        assert!(matches!(
            error("sftp://h", "Permission denied", true),
            Error::WrongPassword
        ));
        assert_eq!(
            error("sftp://h", "Permission denied", false).to_string(),
            "h cannot be opened: Permission denied"
        );
        assert_eq!(
            error(
                "smb://nas/films",
                "Failed to mount Windows share: No such file or directory",
                true
            )
            .to_string(),
            "There is no shared folder named films on nas"
        );
        assert_eq!(
            error("smb://nas/films", "Location is not mountable", false).to_string(),
            "Install the package gvfs-smb to open Windows shares (SMB)"
        );
        assert_eq!(
            error("sftp://h", "", false).to_string(),
            "h cannot be opened"
        );
        assert_eq!(
            mount_failure(
                &Address::parse("nfs://h/x").unwrap(),
                "",
                false,
                Some(Duration::from_secs(60))
            )
            .to_string(),
            "h did not answer within 60 seconds"
        );
    }

    #[test]
    fn default_locations_come_from_the_listing() {
        let listing = "Mount(0): me on box -> sftp://box/\n  Type: GDaemonMount\n  default_location=sftp://box/home/me\nMount(1): x -> ftp://h/\n  default_location=ftp://h/\n";
        let find = |uri: &str| {
            default_location(listing, &Address::parse(uri).unwrap()).map(|found| found.to_uri())
        };
        assert_eq!(find("sftp://box/").as_deref(), Some("sftp://box/home/me"));
        assert_eq!(find("sftp://other/"), None);
        assert_eq!(find("ftp://h/"), None);
    }

    struct Fake {
        dir: TempDir,
        control: Control,
    }

    impl Fake {
        fn new(script: &str) -> Self {
            let dir = tempdir().unwrap();
            fs::create_dir(dir.path().join("gvfs")).unwrap();
            let header = format!(
                "root='{0}/gvfs'\nprintf '%s|' \"$@\" >> '{0}/calls'\nprintf '\\n' >> '{0}/calls'\n",
                dir.path().display()
            );
            fs::write(dir.path().join("gio"), header + script).unwrap();
            Self {
                dir,
                control: Control::default(),
            }
        }

        fn program(&self) -> Program {
            Program(vec!["sh".into(), self.dir.path().join("gio").into()])
        }

        fn root(&self) -> PathBuf {
            self.dir.path().join("gvfs")
        }

        fn opener(&self) -> Opener<'_> {
            Opener {
                gio: self.program(),
                root: self.root(),
                limit: Duration::from_secs(20),
                settle: Duration::from_millis(200),
                look: look_into,
                control: &self.control,
            }
        }

        fn attempt(
            &self,
            uri: &str,
            credentials: Option<&Credentials>,
            accept: bool,
        ) -> Result<Attempt> {
            let (address, credentials) = split_login(uri, credentials)?;
            assert_eq!(address.password, None);
            self.opener()
                .attempt(&address, credentials.as_ref(), accept)
        }

        fn calls(&self) -> Vec<String> {
            fs::read_to_string(self.dir.path().join("calls"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    fn login(user: &str, password: &str) -> Credentials {
        Credentials {
            user: user.into(),
            password: password.into(),
            ..Credentials::default()
        }
    }

    thread_local! {
        static REFUSALS: Cell<u32> = const { Cell::new(0) };
    }

    #[test]
    fn a_new_folder_is_shown_when_it_answers() {
        let look = |_: &Path| {
            let left = REFUSALS.get();
            REFUSALS.set(left.saturating_sub(1));
            match left {
                0 => Ok(()),
                1 => Err(io::Error::from_raw_os_error(libc::EACCES)),
                _ => Err(io::Error::from_raw_os_error(libc::EIO)),
            }
        };
        let fake = Fake::new("mkdir -p \"$root/ftp:host=h\"");
        let address = Address::parse("ftp://h/").unwrap();
        let tried = |refusals: u32| {
            REFUSALS.set(refusals);
            let opener = Opener {
                look,
                ..fake.opener()
            };
            let Attempt::Mounted(path) = opener.attempt(&address, None, false).unwrap() else {
                panic!("not mounted");
            };
            assert_eq!(path, fake.root().join("ftp:host=h"));
            REFUSALS.get()
        };
        assert_eq!(tried(2), 0);
        assert_eq!(tried(2), 2);
        fs::remove_dir(fake.root().join("ftp:host=h")).unwrap();
        assert_eq!(tried(100), 98);
        assert_eq!(fake.calls().len(), 2);
    }

    const FTP_LOGIN: &str = r#"
[ "$2" = -a ] && { echo "gio: $4: Anonymous access denied" >&2; exit 2; }
default=''
while :; do
  printf 'Authentication Required\nEnter user and password for "h":\n'
  printf 'User%s: ' "$default"; read -r user || { echo; exit 2; }
  printf 'Password: '; read -r password || { echo; exit 2; }
  echo
  if [ "$user" = 'my name' ] && [ "$password" = 'p%s "w' ]; then mkdir "$root/ftp:host=h"; exit 0; fi
  default=" [$user]"
done
"#;

    #[test]
    fn debug_output_hides_passwords() {
        let text = format!(
            "{:?} {:?} {:?}",
            login("ada", "hunter2"),
            Address::parse("smb://ada:hunter2@nas/films").unwrap(),
            Credentials::default(),
        );
        assert!(!text.contains("hunter2"), "{text}");
        assert!(text.contains("ada") && text.contains("smb://ada@nas/films"));
    }

    #[test]
    fn a_login_belongs_to_the_server_and_the_user_in_the_address() {
        let place = |uri: &str| {
            let (server, account) = login_place(uri)?;
            Some(format!("{server} {account}"))
        };
        for (uri, expected) in [
            ("smb://nas/films", "smb://nas "),
            ("smb://NAS./music/new", "smb://nas "),
            ("//nas/films", "smb://nas "),
            ("smb://HOME;ada@nas/films", "smb://nas ada"),
            ("sftp://ada:hunter2@box:2222/srv", "sftp://box:2222 ada"),
            ("davs://cloud/remote.php", "davs://cloud "),
        ] {
            assert_eq!(place(uri).as_deref(), Some(expected), "{uri}");
        }
        for uri in ["nfs://nas/films", "mtp://phone/", "/home/ada", ""] {
            assert_eq!(place(uri), None, "{uri}");
        }
    }

    #[test]
    fn a_login_is_answered_from_the_credentials() {
        let fake = Fake::new(FTP_LOGIN);
        assert!(matches!(
            fake.attempt("ftp://h/", None, false),
            Err(Error::PasswordNeeded)
        ));
        assert!(matches!(
            fake.attempt("ftp://h/", Some(&login("me", "bad")), false),
            Err(Error::WrongPassword)
        ));
        assert!(matches!(
            fake.attempt("ftp://h/", Some(&login("", "x")), false),
            Err(Error::PasswordNeeded)
        ));
        let anonymous = Credentials {
            anonymous: true,
            ..Credentials::default()
        };
        assert!(matches!(
            fake.attempt("ftp://h/", Some(&anonymous), false),
            Err(Error::PasswordNeeded)
        ));
        let good = login("my name", "p%s \"w");
        assert_eq!(
            fake.attempt("ftp://h/pub/a%20b", Some(&good), false)
                .unwrap(),
            Attempt::Mounted(fake.root().join("ftp:host=h/pub/a b"))
        );
        let calls = fake.calls();
        assert_eq!(calls.len(), 5);
        assert!(calls.iter().all(|call| !call.contains("p%s")));
        assert_eq!(calls[3], "mount|-a|--|ftp://h/|");
        assert_eq!(calls[4], "mount|--|ftp://h/pub/a%20b|");
    }

    #[test]
    fn a_password_in_the_address_is_used_but_not_passed_on() {
        let fake = Fake::new(
            "printf 'Domain [WORK]: '; read d; printf 'Password: '; read p; [ \"$d-$p\" = -secret ] && mkdir \"$root/smb-share:server=nas,share=media,user=me\"",
        );
        assert_eq!(
            fake.attempt("smb://me:secret@nas/media", None, false)
                .unwrap(),
            Attempt::Mounted(fake.root().join("smb-share:server=nas,share=media,user=me"))
        );
        assert_eq!(fake.calls(), ["mount|--|smb://me@nas/media|"]);
    }

    #[test]
    fn an_open_mount_is_reused_without_asking() {
        let fake = Fake::new("exit 9");
        fs::create_dir(fake.root().join("ftp:host=h")).unwrap();
        fs::create_dir(fake.root().join("ftp:host=h,user=me")).unwrap();
        assert_eq!(
            fake.attempt("ftp://h/x", None, false).unwrap(),
            Attempt::Mounted(fake.root().join("ftp:host=h/x"))
        );
        assert_eq!(
            fake.attempt("ftp://me@h/", None, false).unwrap(),
            Attempt::Mounted(fake.root().join("ftp:host=h,user=me"))
        );
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn already_mounted_counts_as_success() {
        let fake = Fake::new(
            "mkdir \"$root/nfs:host=nas,prefix=%2Fexport\"; echo \"gio: $3: Location is already mounted\" >&2; exit 2",
        );
        assert_eq!(
            fake.attempt("nas:/export/data", None, false).unwrap(),
            Attempt::Mounted(fake.root().join("nfs:host=nas,prefix=%2Fexport/data"))
        );
    }

    #[test]
    fn a_missing_mount_folder_is_reported() {
        let fake = Fake::new("exit 0");
        let error = fake.attempt("ftp://h/", None, false).unwrap_err();
        assert!(error.to_string().contains("gvfsd-fuse is not running"));
    }

    const UNKNOWN_HOST: &str = r#"
case "$*" in
*-l*) printf 'Mount(0): box -> sftp://box/\n  default_location=sftp://box/home/me\n'; exit 0;;
esac
printf 'Identity Verification Failed\nVerifying the identity of "box" failed.\n\nThe identity is "SHA256:abc".\n[1] Log In Anyway\n[2] Cancel Login\nChoice: '
read -r choice || { echo; echo "gio: $3: Login dialog cancelled" >&2; exit 2; }
[ "$choice" = 1 ] && mkdir "$root/sftp:host=box"
"#;

    #[test]
    fn an_unknown_host_is_only_accepted_on_request() {
        let fake = Fake::new(UNKNOWN_HOST);
        assert_eq!(
            fake.attempt("sftp://box", None, false).unwrap(),
            Attempt::UnknownHost(
                "Verifying the identity of \"box\" failed.\nThe identity is \"SHA256:abc\".".into()
            )
        );
        assert!(folder_names(&fake.root()).is_empty());
        assert_eq!(
            fake.attempt("sftp://box", None, true).unwrap(),
            Attempt::Mounted(fake.root().join("sftp:host=box/home/me"))
        );
        assert_eq!(
            fake.attempt("sftp://box/srv", None, false).unwrap(),
            Attempt::Mounted(fake.root().join("sftp:host=box/srv"))
        );
    }

    #[test]
    fn a_key_passphrase_may_be_followed_by_a_password() {
        let script = |second: &str| {
            format!(
                "printf 'Enter passphrase for secure key for x:\\nPassword: '; read a; echo\n\
                 printf '{second}\\nPassword: '; read b || exit 2; echo\n\
                 [ \"$a$b\" = pp ] && mkdir \"$root/sftp:host=box\"\n"
            )
        };
        let fake = Fake::new(&script("Enter password for x:"));
        assert!(
            fake.attempt("sftp://box/a", Some(&login("me", "p")), false)
                .is_ok()
        );
        let fake = Fake::new(&script("Enter passphrase for secure key for x:"));
        assert!(matches!(
            fake.attempt("sftp://box/a", Some(&login("me", "p")), false),
            Err(Error::WrongPassword)
        ));
        let fake = Fake::new(
            &script("Enter passphrase for secure key for x:")
                .replacen("passphrase for secure key", "password", 1)
                .replace("passphrase for secure key", "verification code"),
        );
        let error = fake
            .attempt("sftp://box/a", Some(&login("me", "p")), false)
            .unwrap_err();
        assert!(error.to_string().contains("verification code"), "{error}");
    }

    #[test]
    fn a_server_without_a_share_lists_its_shares() {
        let fake = Fake::new(
            "case \"$1\" in mount) exit 0;; list) printf 'media\\nIPC$\\nBackup files\\nadmin$\\n';; esac",
        );
        let error = fake.attempt("smb://nas", None, false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Add the name of a shared folder, for example //nas/share. nas offers Backup files, media"
        );
        let shares = fake
            .opener()
            .shares(&Address::parse("smb://me@nas/ignored").unwrap(), None)
            .unwrap();
        assert_eq!(
            hosts(&shares),
            [
                ("Backup files", "smb://me@nas/Backup%20files"),
                ("media", "smb://me@nas/media")
            ]
        );
        assert!(fake.calls().contains(&"list|--|smb://me@nas/|".to_string()));
        let fake = Fake::new("[ \"$1\" = mount ] || exit 0");
        assert_eq!(
            fake.attempt("smb://nas", None, false)
                .unwrap_err()
                .to_string(),
            "Add the name of a shared folder, for example //nas/share"
        );
        let fake = Fake::new("printf 'User: '; read u || exit 2");
        assert!(matches!(
            fake.attempt("smb://nas", None, false),
            Err(Error::PasswordNeeded)
        ));
        let fake = Fake::new("echo 'gio: smb://nas/: No route to host' >&2; exit 2");
        assert!(
            fake.attempt("smb://nas", None, false)
                .unwrap_err()
                .to_string()
                .ends_with("nas cannot be opened: No route to host")
        );
    }

    #[test]
    fn a_silent_server_times_out() {
        let fake = Fake::new("sleep 30");
        let mut opener = fake.opener();
        assert!(Opener::new(&Control::default()).limit <= Duration::from_secs(60));
        opener.limit = Duration::from_millis(200);
        let error = opener
            .attempt(&Address::parse("ftp://h").unwrap(), None, false)
            .unwrap_err();
        assert!(error.to_string().starts_with("h did not answer"));
    }

    #[test]
    fn connecting_can_be_cancelled() {
        let fake = Fake::new("sleep 30");
        let control = fake.control.clone();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            control.cancel();
        });
        assert!(matches!(
            fake.attempt("ftp://h", None, false),
            Err(Error::Cancelled)
        ));
        worker.join().unwrap();
        assert!(matches!(
            connect("ftp://h", None, &fake.control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn credentials_that_cannot_be_sent_are_refused() {
        let fake = Fake::new("exit 0");
        for (bad, text) in [
            (login("a\nb", ""), "user name contains"),
            (login("a", "x\ny"), "password contains"),
            (login("a", &"x".repeat(300)), "password is too long"),
            (
                Credentials {
                    domain: "\0".into(),
                    ..Credentials::default()
                },
                "domain contains",
            ),
        ] {
            let error = fake.attempt("ftp://h", Some(&bad), false).unwrap_err();
            assert!(error.to_string().contains(text), "{error}");
        }
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn a_missing_gio_is_named() {
        let fake = Fake::new("");
        let mut opener = fake.opener();
        opener.gio = Program::new("/nowhere/gio");
        assert!(matches!(
            opener.attempt(&Address::parse("ftp://h").unwrap(), None, false),
            Err(Error::MissingProgram(name)) if name == "gio"
        ));
    }

    fn gvfs_share(fake: &Fake) -> Share {
        Share {
            label: "h".into(),
            source: "ftp://h/".into(),
            path: fake.root().join("ftp:host=h"),
            protocol: Protocol::Ftp,
            origin: Origin::Gvfs,
            mounted: true,
        }
    }

    #[test]
    fn gvfs_shares_are_unmounted_by_uri_then_by_folder() {
        let fake = Fake::new("exit 0");
        disconnect_gvfs(&fake.program(), &gvfs_share(&fake), &fake.control).unwrap();
        assert_eq!(fake.calls(), ["mount|-u|--|ftp://h/|"]);

        let fake = Fake::new(
            "case \"$4\" in ftp:*) echo \"gio: $4: The specified location is not mounted\" >&2; exit 2;; esac",
        );
        let share = gvfs_share(&fake);
        disconnect_gvfs(&fake.program(), &share, &fake.control).unwrap();
        assert_eq!(
            fake.calls()[1],
            format!("mount|-u|--|{}|", share.path.display())
        );

        let fake = Fake::new("echo \"gio: $4: The specified location is not mounted\" >&2; exit 2");
        disconnect_gvfs(&fake.program(), &gvfs_share(&fake), &fake.control).unwrap();
        assert_eq!(fake.calls().len(), 2);

        let fake = Fake::new("echo \"gio: $4: File system is busy\" >&2; exit 2");
        let error =
            disconnect_gvfs(&fake.program(), &gvfs_share(&fake), &fake.control).unwrap_err();
        assert_eq!(error.to_string(), "h is in use");
    }

    #[test]
    fn a_disconnected_server_is_gone_from_the_list() {
        let fake =
            Fake::new("(sleep 0.2; rmdir \"$root/ftp:host=h\") < /dev/null > /dev/null 2>&1 &");
        let share = gvfs_share(&fake);
        fs::create_dir(&share.path).unwrap();
        disconnect_gvfs(&fake.program(), &share, &fake.control).unwrap();
        assert!(!share.path.exists());
    }

    #[test]
    fn unmount_messages_are_translated() {
        let share = mounted(
            "media on nas",
            "//nas/media",
            "/nowhere/media",
            Protocol::Smb,
        );
        let text = |message: &str, late: bool| {
            disconnect_failure(&share, message, late).map_err(|error| error.to_string())
        };
        assert_eq!(text("umount: /nowhere/media: not mounted.", false), Ok(()));
        assert_eq!(
            text(
                "umount: /nowhere/media: must be superuser to unmount.",
                false
            ),
            Err("Only an administrator can disconnect media on nas".into())
        );
        assert_eq!(
            text("umount: /nowhere/media: target is busy.", false),
            Err("media on nas is in use".into())
        );
        assert_eq!(
            text("fusermount3: failed: Something", false),
            Err("media on nas could not be disconnected: fusermount3: failed: Something".into())
        );
        assert_eq!(
            text("", true),
            Err("media on nas could not be disconnected because the server does not answer".into())
        );
        let ok = mount_share_failure(&share, "mount: /x already mounted", false).unwrap();
        assert_eq!(ok, share.path);
        let text = |message: &str, late: bool| {
            mount_share_failure(&share, message, late)
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            text("mount: /x: must be superuser to use mount.", false),
            "Only an administrator can connect media on nas"
        );
        assert_eq!(text("", true), "media on nas does not answer");
        assert_eq!(text("", false), "media on nas could not be connected");
        assert_eq!(
            text("mount: bad", false),
            "media on nas could not be connected: mount: bad"
        );
    }

    #[test]
    fn disconnecting_something_that_is_not_mounted_is_fine() {
        let control = Control::default();
        let share = mounted("x", "nas:/x", "/nowhere/zestfiles-test", Protocol::Nfs);
        disconnect(&share, &control).unwrap();
        assert_eq!(mount_share(&share, &control).unwrap(), share.path);
        disconnect_uri("mtp://zestfiles-test-phone/", "x", None, &control).unwrap();
    }

    #[test]
    fn discovery_reads_what_arrived_before_the_limit() {
        let fake = Fake::new(
            "[ \"$1 $2 $3 $4\" = '-r -t -p -k' ] || exit 1\n\
             case \"$5\" in\n\
             _smb._tcp) printf '=;eth0;IPv4;nas;_smb._tcp;local;nas.local;192.168.1.9;445;\\n'; sleep 30;;\n\
             _ftp._tcp) printf '=;eth0;IPv4;old;_ftp._tcp;local;old.local;192.168.1.8;21;\\n';;\n\
             _nfs._tcp) echo broken >&2; exit 1;;\n\
             esac",
        );
        let found =
            discover_with(&fake.program(), true, Duration::from_secs(2), &fake.control).unwrap();
        assert_eq!(
            hosts(&found),
            [("nas", "smb://nas.local/"), ("old", "ftp://old.local/")]
        );
    }

    #[test]
    fn discovery_without_avahi_is_empty() {
        let control = Control::default();
        let limit = Duration::from_secs(5);
        let missing = Program::new("/nowhere/avahi-browse");
        assert!(
            discover_with(&missing, true, limit, &control)
                .unwrap()
                .is_empty()
        );
        let off =
            Fake::new("echo 'Failed to create client object: Daemon not running' >&2; exit 1");
        assert!(
            discover_with(&off.program(), true, limit, &control)
                .unwrap()
                .is_empty()
        );
        control.cancel();
        assert!(matches!(discover(&control), Err(Error::Cancelled)));
    }

    #[test]
    fn servers_are_stored_with_defaults() {
        let server: Server = serde_json::from_str("{\"uri\":\"smb://nas/\"}").unwrap();
        assert_eq!(server.uri, "smb://nas/");
        assert_eq!(server.name, "");
    }
}
