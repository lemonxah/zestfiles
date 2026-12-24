use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Units {
    #[default]
    Binary,
    Decimal,
    Bytes,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DateStyle {
    #[default]
    Relative,
    Iso,
    Long,
    Custom(String),
}

pub fn size(bytes: u64, units: Units) -> String {
    let _ = (bytes, units);
    todo!()
}

pub fn date(time: SystemTime, style: &DateStyle, now: SystemTime) -> String {
    let _ = (time, style, now);
    todo!()
}

pub fn duration(length: Duration) -> String {
    let _ = length;
    todo!()
}

pub fn permissions(mode: u32) -> String {
    let _ = mode;
    todo!()
}

pub fn count(amount: usize, singular: &str, plural: &str) -> String {
    let _ = (amount, singular, plural);
    todo!()
}

pub fn parse_size(text: &str) -> Option<u64> {
    let _ = text;
    todo!()
}
