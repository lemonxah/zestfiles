use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod text {
    use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, percent_encode};
    use serde::{Deserialize, Deserializer, Serializer};
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    const ENCODED: &AsciiSet = &CONTROLS.add(b'%');

    pub fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&percent_encode(path.as_os_str().as_bytes(), ENCODED))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
        let text = String::deserialize(deserializer)?;
        Ok(OsString::from_vec(percent_decode_str(&text).collect()).into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Existing {
    Refuse,
    Replace,
    Merge,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub files: Option<u32>,
    pub folders: Option<u32>,
    pub owner: Option<u32>,
    pub group: Option<u32>,
    pub inside: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Step {
    Copy {
        #[serde(with = "text")]
        from: PathBuf,
        #[serde(with = "text")]
        to: PathBuf,
        existing: Existing,
    },
    Move {
        #[serde(with = "text")]
        from: PathBuf,
        #[serde(with = "text")]
        to: PathBuf,
        existing: Existing,
    },
    Link {
        #[serde(with = "text")]
        target: PathBuf,
        #[serde(with = "text")]
        link: PathBuf,
    },
    Delete {
        #[serde(with = "text")]
        path: PathBuf,
    },
    Folder {
        #[serde(with = "text")]
        path: PathBuf,
    },
    File {
        #[serde(with = "text")]
        path: PathBuf,
    },
    Access {
        #[serde(with = "text")]
        path: PathBuf,
        access: Access,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Report {
    Ready,
    Total {
        items: u64,
        bytes: u64,
    },
    Progress {
        items: u64,
        bytes: u64,
        #[serde(with = "text")]
        current: PathBuf,
    },
    Failed {
        #[serde(with = "text")]
        path: PathBuf,
        reason: String,
    },
    Stayed {
        #[serde(with = "text")]
        path: PathBuf,
    },
    Done {
        step: usize,
    },
    End {
        cancelled: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn every_name_survives_the_way_to_the_helper() {
        for name in [
            &b"/a b/\xff\xfe"[..],
            b"/new\nline%41",
            "/ünï \"x\"\\".as_bytes(),
            b"/%",
        ] {
            let path = PathBuf::from(OsStr::from_bytes(name));
            let step = Step::Copy {
                from: path.clone(),
                to: path,
                existing: Existing::Refuse,
            };
            let line = serde_json::to_string(&step).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Step>(&line).unwrap(), step);
        }
        let unknown = r#"{"Delete":{"path":"/a","quiet":true}}"#;
        assert!(serde_json::from_str::<Step>(unknown).is_err());
    }
}
