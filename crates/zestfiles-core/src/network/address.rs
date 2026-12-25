use super::Protocol;
use crate::{Error, Result};
use std::net::Ipv6Addr;

const PATH: &[u8] = b"!$&'()*+,-./:=@_~";
const NAME: &[u8] = b"-._~";

struct Scheme {
    name: &'static str,
    protocol: Protocol,
    port: u16,
}

const fn scheme(name: &'static str, protocol: Protocol, port: u16) -> Scheme {
    Scheme {
        name,
        protocol,
        port,
    }
}

const SCHEMES: [Scheme; 12] = [
    scheme("smb", Protocol::Smb, 445),
    scheme("sftp", Protocol::Sftp, 22),
    scheme("nfs", Protocol::Nfs, 2049),
    scheme("ftp", Protocol::Ftp, 21),
    scheme("ftps", Protocol::Ftps, 21),
    scheme("ftpis", Protocol::Ftps, 990),
    scheme("dav", Protocol::Dav, 80),
    scheme("davs", Protocol::Davs, 443),
    scheme("afp", Protocol::Afp, 548),
    scheme("mtp", Protocol::Mtp, 0),
    scheme("gphoto2", Protocol::Other, 0),
    scheme("afc", Protocol::Other, 0),
];

const ALIASES: [(&str, &str); 6] = [
    ("ssh", "sftp"),
    ("scp", "sftp"),
    ("cifs", "smb"),
    ("webdav", "dav"),
    ("webdavs", "davs"),
    ("nfs4", "nfs"),
];

const LISTED: &str = "smb, sftp, nfs, ftp, ftps, dav, davs, afp or mtp";

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

fn known(name: &str) -> Option<&'static Scheme> {
    let name = ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(name))
        .map_or(name, |(_, name)| name);
    SCHEMES
        .iter()
        .find(|scheme| scheme.name.eq_ignore_ascii_case(name))
}

pub(super) fn protocol(scheme: &str) -> Protocol {
    known(scheme).map_or(Protocol::Other, |scheme| scheme.protocol)
}

pub(crate) fn escape(bytes: &[u8], allowed: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for byte in bytes {
        if byte.is_ascii_alphanumeric() || allowed.contains(byte) {
            text.push(char::from(*byte));
        } else {
            text.push_str(&format!("%{byte:02X}"));
        }
    }
    text
}

pub(crate) fn escape_path(bytes: &[u8]) -> String {
    escape(bytes, PATH)
}

pub(super) fn unescape(text: &str) -> Vec<u8> {
    percent_encoding::percent_decode_str(text).collect()
}

fn unescape_text(text: &str) -> String {
    String::from_utf8_lossy(&unescape(text)).into_owned()
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Address {
    pub scheme: String,
    pub user: String,
    pub domain: String,
    pub password: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    pub path: Vec<u8>,
}

impl std::fmt::Debug for Address {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Address({})", self.to_uri())
    }
}

impl Address {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Err(invalid("Enter the address of a server"));
        }
        if text.chars().any(char::is_control) {
            return Err(invalid(
                "The address contains characters that are not allowed",
            ));
        }
        if let Some((name, rest)) = text.split_once("://") {
            let Some(scheme) = known(name) else {
                return Err(invalid(format!("{name} is not supported. Use {LISTED}")));
            };
            return Self::build(scheme.name, rest, true);
        }
        if let Some(rest) = text.strip_prefix("\\\\") {
            return Self::build("smb", &rest.replace('\\', "/"), false);
        }
        if let Some(rest) = text.strip_prefix("//") {
            return Self::build("smb", &rest.replace('\\', "/"), false);
        }
        if text.contains('\\') {
            if text.contains([':', '@', '/']) || text.starts_with('\\') {
                return Err(invalid(format!("{text} is not a server address")));
            }
            return Self::build("smb", &text.replace('\\', "/"), false);
        }
        if text.starts_with(['/', '~']) || text == "." || text.starts_with("./") {
            return Err(invalid(format!(
                "{text} is a folder on this computer, not a server"
            )));
        }
        Self::guess(text)
    }

    fn guess(text: &str) -> Result<Self> {
        let (authority, path) = split_path(text);
        if let Some((_, host)) = authority.rsplit_once('@') {
            if let Some((name, tail)) = host.rsplit_once(':')
                && !name.contains(':')
                && tail.parse::<u16>().is_err()
            {
                if tail.is_empty() && !path.is_empty() {
                    let authority = &authority[..authority.len() - 1];
                    return Self::build("sftp", &format!("{authority}{path}"), false);
                }
                return Err(invalid(format!(
                    "Use the full path of the folder, for example {name}:/{tail}"
                )));
            }
            return Self::build("sftp", text, false);
        }
        if authority.parse::<Ipv6Addr>().is_ok() || authority.starts_with('[') {
            return Self::build("smb", text, false);
        }
        if let Some(host) = authority.strip_suffix(':')
            && !path.is_empty()
        {
            return Self::build("nfs", &format!("{host}{path}"), false);
        }
        if let Some((_, port)) = authority.rsplit_once(':') {
            let scheme = match port {
                "445" => "smb",
                "22" => "sftp",
                "2049" => "nfs",
                "21" => "ftp",
                "80" => "dav",
                "443" => "davs",
                "548" => "afp",
                _ => {
                    return Err(invalid(format!(
                        "Add the protocol, for example sftp://{text}"
                    )));
                }
            };
            return Self::build(scheme, text, false);
        }
        let scheme = match authority.split_once('.') {
            Some((first, _)) if first.eq_ignore_ascii_case("ftp") => "ftp",
            Some((first, _)) if first.eq_ignore_ascii_case("sftp") => "sftp",
            _ => "smb",
        };
        Self::build(scheme, text, false)
    }

    fn build(scheme: &str, rest: &str, encoded: bool) -> Result<Self> {
        let decode = |text: &str| {
            if encoded {
                unescape_text(text)
            } else {
                text.to_string()
            }
        };
        let (authority, path) = split_path(rest);
        let (login, server) = match authority.rsplit_once('@') {
            Some((login, server)) => (login, server),
            None => ("", authority),
        };
        let (login, password) = match login.split_once(':') {
            Some((login, password)) => (login, Some(decode(password))),
            None => (login, None),
        };
        let (domain, user) = match login.split_once(';') {
            Some((domain, user)) if scheme == "smb" => (domain, user),
            _ => ("", login),
        };
        let opaque = matches!(scheme, "mtp" | "gphoto2" | "afc");
        let (host, port) = if opaque {
            (decode(server), None)
        } else {
            split_host(server, &decode)?
        };
        if host.is_empty() {
            return Err(invalid("The address has no server name"));
        }
        let keeps_port = scheme == "sftp";
        let default = known(scheme).map(|scheme| scheme.port);
        Ok(Self {
            scheme: scheme.to_string(),
            user: decode(user),
            domain: decode(domain),
            password,
            host,
            port: port.filter(|port| keeps_port || Some(*port) != default),
            path: clean_path(path, encoded)?,
        })
    }

    pub fn protocol(&self) -> Protocol {
        protocol(&self.scheme)
    }

    pub fn to_uri(&self) -> String {
        let mut uri = format!("{}://", self.scheme);
        if !self.user.is_empty() {
            if !self.domain.is_empty() {
                uri.push_str(&escape(self.domain.as_bytes(), NAME));
                uri.push(';');
            }
            uri.push_str(&escape(self.user.as_bytes(), NAME));
            uri.push('@');
        }
        match bare_ipv6(&self.host) {
            Some(host) => uri.push_str(&format!("[{}]", host.replace('%', "%25"))),
            None => uri.push_str(&escape(self.host.as_bytes(), NAME)),
        }
        if let Some(port) = self.port {
            uri.push_str(&format!(":{port}"));
        }
        if self.path.is_empty() {
            uri.push('/');
        } else {
            uri.push_str(&escape_path(&self.path));
        }
        uri
    }

    pub fn server(&self) -> String {
        match bare_ipv6(&self.host) {
            Some(host) => host.to_string(),
            None => self.host.clone(),
        }
    }

    pub fn segments(&self) -> Vec<&[u8]> {
        self.path
            .split(|byte| *byte == b'/')
            .filter(|segment| !segment.is_empty())
            .collect()
    }

    pub fn label(&self) -> String {
        match self.protocol() {
            Protocol::Mtp => {
                let name = self.host.replace('_', " ");
                if name.starts_with('[') {
                    "Phone".into()
                } else {
                    name
                }
            }
            Protocol::Other if !self.user.is_empty() => format!("{}@{}", self.user, self.host),
            _ => match self.segments().last() {
                Some(folder) => format!("{} on {}", String::from_utf8_lossy(folder), self.server()),
                None => self.server(),
            },
        }
    }

    pub fn from_gvfs(name: &str) -> Option<Self> {
        let (kind, rest) = name.split_once(':')?;
        let mut address = Self::default();
        let mut volume = Vec::new();
        let mut prefix = Vec::new();
        let mut secure = false;
        for pair in rest.split(',') {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            match key {
                "host" | "server" => address.host = unescape_text(value),
                "user" => address.user = unescape_text(value),
                "domain" => address.domain = unescape_text(value),
                "port" => address.port = value.parse().ok(),
                "share" | "volume" => volume = unescape(value),
                "ssl" => secure = value == "true",
                "prefix" => prefix = unescape(value),
                _ => {}
            }
        }
        address.scheme = match kind {
            "smb-share" | "smb-server" => "smb",
            "afp-volume" | "afp-server" => "afp",
            "dav" | "dav+sd" if secure => "davs",
            "dav" | "dav+sd" => "dav",
            "archive" | "admin" | "burn" | "trash" | "recent" | "computer" | "network"
            | "localtest" | "cdda" | "http" => return None,
            other => other,
        }
        .to_string();
        if address.host.is_empty() {
            return None;
        }
        let default = known(&address.scheme).map(|scheme| scheme.port);
        address.port = address.port.filter(|port| Some(*port) != default);
        address.path = if volume.is_empty() {
            join_segments(prefix.split(|byte| *byte == b'/'))
        } else {
            [b"/".as_slice(), &volume].concat()
        };
        Some(address)
    }

    pub fn within(&self, mount: &Self) -> Option<Vec<u8>> {
        let port = |address: &Self| {
            address
                .port
                .or_else(|| known(&address.scheme).map(|scheme| scheme.port))
        };
        let host = |address: &Self| address.server().trim_end_matches('.').to_ascii_lowercase();
        if self.scheme != mount.scheme
            || host(self) != host(mount)
            || port(self) != port(mount)
            || (!self.user.is_empty() && self.user != mount.user)
            || (!self.domain.is_empty()
                && !mount.domain.is_empty()
                && !self.domain.eq_ignore_ascii_case(&mount.domain))
        {
            return None;
        }
        let shares = matches!(self.protocol(), Protocol::Smb | Protocol::Afp);
        let wanted = self.segments();
        let mounted = mount.segments();
        let covered = wanted.len() >= mounted.len()
            && wanted.iter().zip(&mounted).all(|(wanted, mounted)| {
                if shares {
                    String::from_utf8_lossy(wanted).to_lowercase()
                        == String::from_utf8_lossy(mounted).to_lowercase()
                } else {
                    wanted == mounted
                }
            });
        covered.then(|| wanted[mounted.len()..].join(&b'/'))
    }
}

fn split_path(text: &str) -> (&str, &str) {
    text.split_at(text.find('/').unwrap_or(text.len()))
}

fn bare_ipv6(host: &str) -> Option<&str> {
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    let (address, zone) = host.split_once('%').unwrap_or((host, "lo"));
    let named = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte);
    (address.parse::<Ipv6Addr>().is_ok() && !zone.is_empty() && zone.bytes().all(named))
        .then_some(host)
}

fn split_host(server: &str, decode: &impl Fn(&str) -> String) -> Result<(String, Option<u16>)> {
    let wrong = |host: &str| invalid(format!("{host} is not a valid server name"));
    if let Some(rest) = server.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(|| wrong(server))?;
        let host = decode(host);
        let host = bare_ipv6(&host).ok_or_else(|| wrong(server))?.to_string();
        let port = match tail {
            "" => None,
            tail => Some(parse_port(
                tail.strip_prefix(':').ok_or_else(|| wrong(server))?,
            )?),
        };
        return Ok((host, port));
    }
    if server.parse::<Ipv6Addr>().is_ok() {
        return Ok((server.to_string(), None));
    }
    let (host, port) = match server.split_once(':') {
        Some((host, "")) => (host, None),
        Some((host, port)) => (host, Some(parse_port(port)?)),
        None => (server, None),
    };
    let host = decode(host);
    if host.chars().any(|character| {
        character.is_whitespace()
            || character.is_control()
            || r#"/\?#@<>"'|^{}`&%[]:;,=*+!$()"#.contains(character)
    }) {
        return Err(wrong(&host));
    }
    Ok((host, port))
}

fn parse_port(text: &str) -> Result<u16> {
    match text.parse::<u16>() {
        Ok(port) if port > 0 && text.bytes().all(|byte| byte.is_ascii_digit()) => Ok(port),
        _ => Err(invalid(format!("{text} is not a valid port"))),
    }
}

fn clean_path(path: &str, encoded: bool) -> Result<Vec<u8>> {
    let mut segments: Vec<Vec<u8>> = Vec::new();
    for segment in path.split('/') {
        let segment = if encoded {
            unescape(segment)
        } else {
            segment.as_bytes().to_vec()
        };
        match segment.as_slice() {
            b"" | b"." => {}
            b".." => {
                segments.pop();
            }
            bytes if bytes.contains(&b'/') || bytes.contains(&0) => {
                return Err(invalid(
                    "The address contains characters that are not allowed",
                ));
            }
            _ => segments.push(segment),
        }
    }
    Ok(join_segments(segments.iter().map(Vec::as_slice)))
}

fn join_segments<'a>(segments: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    segments
        .filter(|segment| !segment.is_empty())
        .flat_map(|segment| [b"/".as_slice(), segment])
        .collect::<Vec<_>>()
        .concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri(text: &str) -> String {
        Address::parse(text)
            .unwrap_or_else(|error| panic!("{text}: {error}"))
            .to_uri()
    }

    fn message(text: &str) -> String {
        match Address::parse(text) {
            Ok(address) => panic!("{text} became {}", address.to_uri()),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn plain_text_becomes_an_address() {
        for (text, expected) in [
            ("nas", "smb://nas/"),
            ("  nas  ", "smb://nas/"),
            ("nas.local", "smb://nas.local/"),
            ("nas/media/films", "smb://nas/media/films"),
            ("192.168.1.5", "smb://192.168.1.5/"),
            ("my_nas-2", "smb://my_nas-2/"),
            ("//nas/share", "smb://nas/share"),
            ("//nas", "smb://nas/"),
            ("//nas/My Files/100%", "smb://nas/My%20Files/100%25"),
            ("//nas/a%20b", "smb://nas/a%2520b"),
            ("\\\\nas\\share\\sub dir\\", "smb://nas/share/sub%20dir"),
            ("\\\\nas", "smb://nas/"),
            ("nas\\share", "smb://nas/share"),
            ("user@host", "sftp://user@host/"),
            ("user@host/srv/a b", "sftp://user@host/srv/a%20b"),
            ("user@host:2222", "sftp://user@host:2222/"),
            ("user@host:2222/srv", "sftp://user@host:2222/srv"),
            ("user@host:/srv/data", "sftp://user@host/srv/data"),
            ("user@[fe80::1]:22/x", "sftp://user@[fe80::1]:22/x"),
            ("host:/export/home", "nfs://host/export/home"),
            ("host:/", "nfs://host/"),
            ("10.0.0.1:/export/backup", "nfs://10.0.0.1/export/backup"),
            ("ftp.example.com/x", "ftp://ftp.example.com/x"),
            ("FTP.example.com", "ftp://FTP.example.com/"),
            ("sftp.example.com", "sftp://sftp.example.com/"),
            ("ftpserver", "smb://ftpserver/"),
            ("nas:22", "sftp://nas:22/"),
            ("nas:21", "ftp://nas/"),
            ("nas:80/dav", "dav://nas/dav"),
            ("nas:443", "davs://nas/"),
            ("nas:445/x", "smb://nas/x"),
            ("nas:548", "afp://nas/"),
            ("nas:2049/x", "nfs://nas/x"),
            ("fe80::1", "smb://[fe80::1]/"),
            ("[fe80::1]/share", "smb://[fe80::1]/share"),
        ] {
            assert_eq!(uri(text), expected, "{text}");
        }
    }

    #[test]
    fn full_uris_are_normalised() {
        for (text, expected) in [
            ("smb://nas/share", "smb://nas/share"),
            ("SMB://NAS/Share/", "smb://NAS/Share"),
            ("smb://nas", "smb://nas/"),
            ("smb://nas:445/x", "smb://nas/x"),
            ("smb://nas:4450/x", "smb://nas:4450/x"),
            ("smb://WORK;me@nas/x", "smb://WORK;me@nas/x"),
            ("cifs://nas/x", "smb://nas/x"),
            ("smb://nas/a%20b/c d/%zz", "smb://nas/a%20b/c%20d/%25zz"),
            ("smb://nas//a/./b/../c", "smb://nas/a/c"),
            ("smb://nas/a?b#c", "smb://nas/a%3Fb%23c"),
            ("ssh://me@box:2222/srv", "sftp://me@box:2222/srv"),
            ("scp://box/x", "sftp://box/x"),
            ("sftp://box:22/", "sftp://box:22/"),
            ("sftp://first%2Elast@box", "sftp://first.last@box/"),
            ("sftp://a%40b@box", "sftp://a%40b@box/"),
            ("sftp://a@b@box", "sftp://a%40b@box/"),
            ("nfs://nas/export", "nfs://nas/export"),
            ("nfs4://nas/export", "nfs://nas/export"),
            ("ftp://host:21/x", "ftp://host/x"),
            ("ftps://host/x", "ftps://host/x"),
            ("ftpis://host:990/x", "ftpis://host/x"),
            ("dav://host:80/x", "dav://host/x"),
            (
                "davs://host:443/remote.php/dav/",
                "davs://host/remote.php/dav",
            ),
            ("webdav://host/x", "dav://host/x"),
            ("webdavs://host/x", "davs://host/x"),
            ("afp://mac/Volume", "afp://mac/Volume"),
            ("mtp://Google_Pixel_8/", "mtp://Google_Pixel_8/"),
            ("mtp://[usb:001,006]/", "mtp://%5Busb%3A001%2C006%5D/"),
            (
                "sftp://[fe80::1%25eth0]:2222/x",
                "sftp://[fe80::1%25eth0]:2222/x",
            ),
            ("smb://nas/\u{e9}", "smb://nas/%C3%A9"),
            ("smb://nas/%FF", "smb://nas/%FF"),
        ] {
            assert_eq!(uri(text), expected, "{text}");
            assert_eq!(uri(expected), expected, "{expected}");
        }
    }

    #[test]
    fn passwords_never_stay_in_the_uri() {
        let address = Address::parse("ftp://me:s%3Acret@host/x").unwrap();
        assert_eq!(address.password.as_deref(), Some("s:cret"));
        assert_eq!(address.to_uri(), "ftp://me@host/x");
        assert_eq!(uri("me:secret@box"), "sftp://me@box/");
    }

    #[test]
    fn unusable_text_is_explained() {
        for (text, expected) in [
            ("", "Enter the address"),
            ("   ", "Enter the address"),
            ("http://example.com", "http is not supported. Use smb, sftp"),
            ("file:///home/me", "file is not supported"),
            ("gopher://x", "davs, afp or mtp"),
            ("://nas", "is not supported"),
            ("/home/me", "folder on this computer"),
            ("~/x", "folder on this computer"),
            (".", "folder on this computer"),
            ("C:\\Users", "not a server address"),
            ("\\nas", "not a server address"),
            ("smb://", "no server name"),
            ("smb:///share", "no server name"),
            ("//", "no server name"),
            ("\\\\", "no server name"),
            ("@", "no server name"),
            ("nas:2222", "Add the protocol, for example sftp://nas:2222"),
            ("smb://nas:0/", "not a valid port"),
            ("smb://nas:70000/", "not a valid port"),
            ("smb://nas:x/", "not a valid port"),
            ("smb://nas:+5/", "not a valid port"),
            ("me@box:docs", "box:/docs"),
            ("hello world", "not a valid server name"),
            ("smb://a%2Fb/", "not a valid server name"),
            ("smb://[nonsense]/", "not a valid server name"),
            ("smb://[fe80::1/", "not a valid server name"),
            ("smb://[fe80::1]x/", "not a valid server name"),
            ("smb://[fe80::1%25a%2Fb]/", "not a valid server name"),
            ("smb://[fe80::1%25]/", "not a valid server name"),
            ("nas\nx", "not allowed"),
            ("smb://nas/a%2Fb", "not allowed"),
            ("smb://nas/a%00b", "not allowed"),
        ] {
            let message = message(text);
            assert!(message.contains(expected), "{text}: {message}");
        }
    }

    #[test]
    fn labels_are_readable() {
        for (text, expected) in [
            ("smb://nas/media", "media on nas"),
            ("smb://nas/media/films", "films on nas"),
            ("smb://nas", "nas"),
            ("sftp://me@box:2222", "box"),
            ("sftp://box/srv/My%20data", "My data on box"),
            ("sftp://[fe80::1]/", "fe80::1"),
            ("mtp://Google_Pixel_8/", "Google Pixel 8"),
            ("mtp://[usb:001,006]/", "Phone"),
        ] {
            assert_eq!(Address::parse(text).unwrap().label(), expected, "{text}");
        }
    }

    #[test]
    fn gvfs_folder_names_become_addresses() {
        for (name, expected, label) in [
            (
                "smb-share:domain=WORK,port=4450,server=nas,share=my%20media,user=me",
                "smb://WORK;me@nas:4450/my%20media",
                "my media on nas",
            ),
            ("smb-server:server=nas", "smb://nas/", "nas"),
            ("sftp:host=box,user=me", "sftp://me@box/", "box"),
            (
                "sftp:host=%5Bfe80::1%5D,port=2222",
                "sftp://[fe80::1]:2222/",
                "fe80::1",
            ),
            (
                "ftp:host=127.0.0.1,port=2121",
                "ftp://127.0.0.1:2121/",
                "127.0.0.1",
            ),
            ("ftps:host=h", "ftps://h/", "h"),
            ("ftpis:host=h", "ftpis://h/", "h"),
            (
                "dav:host=cloud.example.com,ssl=true,user=me,prefix=%2Fremote.php%2Fdav",
                "davs://me@cloud.example.com/remote.php/dav",
                "dav on cloud.example.com",
            ),
            ("dav:host=h,ssl=false", "dav://h/", "h"),
            (
                "nfs:host=nas,prefix=%2Fexport%2Fdata",
                "nfs://nas/export/data",
                "data on nas",
            ),
            (
                "afp-volume:host=mac,user=me,volume=Docs",
                "afp://me@mac/Docs",
                "Docs on mac",
            ),
            (
                "mtp:host=Google_Pixel_8",
                "mtp://Google_Pixel_8/",
                "Google Pixel 8",
            ),
            (
                "google-drive:host=gmail.com,user=me",
                "google-drive://me@gmail.com/",
                "me@gmail.com",
            ),
        ] {
            let address = Address::from_gvfs(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(address.to_uri(), expected, "{name}");
            assert_eq!(address.label(), label, "{name}");
        }
        for name in [
            "",
            "plain",
            "trash:",
            "sftp:user=me",
            "archive:host=file%253A%252F%252F%252Fx.zip",
            "computer:host=x",
        ] {
            assert_eq!(Address::from_gvfs(name), None, "{name}");
        }
    }

    #[test]
    fn an_address_is_found_inside_its_mount() {
        let inside = |target: &str, mount: &str| {
            Address::parse(target)
                .unwrap()
                .within(&Address::from_gvfs(mount).unwrap())
                .map(|path| String::from_utf8(path).unwrap())
        };
        let share = "smb-share:server=nas,share=media,user=me";
        for (target, mount, expected) in [
            ("smb://nas/media", share, Some("")),
            ("smb://NAS/Media/a b/c", share, Some("a b/c")),
            ("smb://me@nas/media", share, Some("")),
            ("smb://you@nas/media", share, None),
            ("smb://nas/media2", share, None),
            ("smb://nas/", share, None),
            ("smb://nas:4450/media", share, None),
            ("smb://nas.local/media", share, None),
            ("ftp://nas/media", share, None),
            ("sftp://box/srv/x", "sftp:host=box", Some("srv/x")),
            ("sftp://box:22/", "sftp:host=box", Some("")),
            ("sftp://box.:22/", "sftp:host=box", Some("")),
            ("sftp://box/", "sftp:host=box,port=2222", None),
            ("sftp://[fe80::1]/x", "sftp:host=%5Bfe80::1%5D", Some("x")),
            (
                "nfs://nas/export/data/x",
                "nfs:host=nas,prefix=%2Fexport%2Fdata",
                Some("x"),
            ),
            (
                "nfs://nas/Export/data",
                "nfs:host=nas,prefix=%2Fexport%2Fdata",
                None,
            ),
            ("davs://h/a", "dav:host=h,ssl=true,prefix=%2Fa", Some("")),
            ("dav://h/a", "dav:host=h,ssl=true,prefix=%2Fa", None),
            (
                "smb://OTHER;me@nas/media",
                "smb-share:server=nas,share=media,user=me,domain=WORK",
                None,
            ),
        ] {
            assert_eq!(
                inside(target, mount).as_deref(),
                expected,
                "{target} {mount}"
            );
        }
    }

    #[test]
    fn protocols_follow_the_scheme() {
        for (name, expected) in [
            ("smb", Protocol::Smb),
            ("SFTP", Protocol::Sftp),
            ("ssh", Protocol::Sftp),
            ("nfs", Protocol::Nfs),
            ("ftp", Protocol::Ftp),
            ("ftps", Protocol::Ftps),
            ("ftpis", Protocol::Ftps),
            ("dav", Protocol::Dav),
            ("davs", Protocol::Davs),
            ("afp", Protocol::Afp),
            ("mtp", Protocol::Mtp),
            ("google-drive", Protocol::Other),
        ] {
            assert_eq!(protocol(name), expected, "{name}");
        }
    }

    #[test]
    fn any_address_survives_being_written_and_read() {
        const PARTS: [&str; 34] = [
            "a",
            "B",
            "1",
            ".",
            "-",
            "_",
            ":",
            "@",
            "%",
            "%40",
            "%2F",
            "%25",
            "/",
            "//",
            "\\",
            "[",
            "]",
            "::1",
            "fe80::1%eth0",
            " ",
            "ü",
            "日",
            "?",
            "#",
            ";",
            "=",
            "&",
            "+",
            "~",
            "smb://",
            "sftp://",
            "ftp://",
            "dav://",
            "nfs://",
        ];
        let mut state: u64 = 88_172_645_463_325_252;
        let mut next = |limit: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % limit as u64) as usize
        };
        let mut read = 0;
        for _ in 0..20_000 {
            let count = 1 + next(8);
            let text: String = (0..count).map(|_| PARTS[next(PARTS.len())]).collect();
            let Ok(mut address) = Address::parse(&text) else {
                continue;
            };
            read += 1;
            let uri = address.to_uri();
            address.password = None;
            if address.user.is_empty() {
                address.domain.clear();
            }
            assert_eq!(Address::parse(&uri).unwrap(), address, "{text}");
            assert!(!uri.contains(char::is_whitespace), "{text}");
        }
        assert!(read > 1_000);
    }
}
