use super::{Query, TypeFilter};
use crate::format::parse_size;
use chrono::{DateTime, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
    #[default]
    Folder,
    Home,
    Everywhere,
}

impl Scope {
    pub const ALL: [Self; 3] = [Self::Folder, Self::Home, Self::Everywhere];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Period {
    #[default]
    Any,
    Hour,
    Day,
    Week,
    Month,
    Year,
    BeforeMonth,
    BeforeYear,
    Between,
}

impl Period {
    pub const ALL: [Self; 9] = [
        Self::Any,
        Self::Hour,
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Year,
        Self::BeforeMonth,
        Self::BeforeYear,
        Self::Between,
    ];

    pub fn limits(self, now: SystemTime) -> (Option<SystemTime>, Option<SystemTime>) {
        let ago = |days: u64| now.checked_sub(Duration::from_secs(days * 86_400));
        match self {
            Self::Any | Self::Between => (None, None),
            Self::Hour => (now.checked_sub(Duration::from_secs(3600)), None),
            Self::Day => (ago(1), None),
            Self::Week => (ago(7), None),
            Self::Month => (ago(30), None),
            Self::Year => (ago(365), None),
            Self::BeforeMonth => (None, ago(30)),
            Self::BeforeYear => (None, ago(365)),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Form {
    #[serde(skip)]
    pub open: bool,
    pub least: String,
    pub most: String,
    pub period: Period,
    pub from: String,
    pub to: String,
    pub endings: String,
}

impl Form {
    pub fn times(&self, now: SystemTime) -> (Option<SystemTime>, Option<SystemTime>) {
        match self.period {
            Period::Between => (
                days(&self.from).map(|(first, _)| first),
                days(&self.to).map(|(_, last)| last),
            ),
            period => period.limits(now),
        }
    }

    pub fn same_times(&self, other: &Self) -> bool {
        self.period == other.period
            && (self.period != Period::Between
                || (&self.from, &self.to) == (&other.from, &other.to))
    }

    pub fn apply(&self, query: &mut Query, now: SystemTime) {
        self.apply_sizes(query);
        (query.modified_after, query.modified_before) = self.times(now);
    }

    pub fn apply_sizes(&self, query: &mut Query) {
        query.min_size = parse_size(&self.least);
        query.max_size = parse_size(&self.most);
        query.endings = endings(&self.endings);
    }

    pub fn problem(&self, kind: TypeFilter) -> Option<&'static str> {
        if is_bad_size(&self.least) || is_bad_size(&self.most) {
            return Some("Sizes are written like 500 KB or 1.5 GB");
        }
        if self.period == Period::Between {
            if is_bad_date(&self.from) || is_bad_date(&self.to) {
                return Some("Dates are written like 2026-05-31, 2026-05 or 2026");
            }
            if let (Some(from), Some(to)) = self.times(SystemTime::UNIX_EPOCH)
                && from > to
            {
                return Some("The first date is after the last date");
            }
        }
        if kind == TypeFilter::Endings
            && endings(&self.endings).is_empty()
            && !self.endings.trim().is_empty()
        {
            return Some("Name endings are written like jpg, png, tar.gz");
        }
        None
    }
}

pub fn is_bad_size(text: &str) -> bool {
    !text.trim().is_empty() && parse_size(text).is_none()
}

pub fn is_bad_date(text: &str) -> bool {
    !text.trim().is_empty() && days(text).is_none()
}

pub fn endings(text: &str) -> Vec<String> {
    let mut endings: Vec<String> = Vec::new();
    for word in text.split(|letter: char| letter.is_whitespace() || matches!(letter, ',' | ';')) {
        let word = word.trim_start_matches('*');
        if word.trim_start_matches('.').is_empty() {
            continue;
        }
        let ending = if word.starts_with(char::is_alphanumeric) {
            format!(".{word}")
        } else {
            word.to_string()
        };
        let ending = super::normalized(&ending).to_lowercase();
        if !endings.contains(&ending) {
            endings.push(ending);
        }
    }
    endings
}

fn local(time: NaiveDateTime) -> Option<DateTime<Local>> {
    Local.from_local_datetime(&time).earliest().or_else(|| {
        Local
            .from_local_datetime(&(time + TimeDelta::hours(1)))
            .earliest()
    })
}

fn days(text: &str) -> Option<(SystemTime, SystemTime)> {
    let parts: Vec<&str> = text.trim().split('-').collect();
    let number = |text: &str, most: usize| {
        ((1..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse::<u32>().ok())
            .flatten()
    };
    let year = number(parts.first()?, 4).filter(|_| parts[0].len() == 4)?;
    let year = i32::try_from(year).ok()?;
    let (first, next) = match parts[1..] {
        [] => (
            NaiveDate::from_ymd_opt(year, 1, 1)?,
            NaiveDate::from_ymd_opt(year + 1, 1, 1)?,
        ),
        [month] => {
            let first = NaiveDate::from_ymd_opt(year, number(month, 2)?, 1)?;
            (first, first.checked_add_months(Months::new(1))?)
        }
        [month, day] => {
            let first = NaiveDate::from_ymd_opt(year, number(month, 2)?, number(day, 2)?)?;
            (first, first.succ_opt()?)
        }
        _ => return None,
    };
    let first = local(first.and_time(NaiveTime::MIN))?;
    let next = local(next.and_time(NaiveTime::MIN))?;
    Some((
        first.into(),
        SystemTime::from(next).checked_sub(Duration::from_nanos(1))?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: u32, day: u32) -> SystemTime {
        Local
            .with_ymd_and_hms(year, month, day, 0, 0, 0)
            .earliest()
            .unwrap()
            .into()
    }

    fn between(from: &str, to: &str) -> Form {
        Form {
            period: Period::Between,
            from: from.into(),
            to: to.into(),
            ..Form::default()
        }
    }

    #[test]
    fn dates_reach_from_the_start_of_the_first_day_to_the_end_of_the_last() {
        let end = |time: SystemTime| Some(time - Duration::from_nanos(1));
        for (from, to, first, next) in [
            ("2024-02-28", "2024-02-29", at(2024, 2, 28), at(2024, 3, 1)),
            ("2024-12", "2024-12", at(2024, 12, 1), at(2025, 1, 1)),
            (" 2023 ", "2024", at(2023, 1, 1), at(2025, 1, 1)),
            ("2024-1-2", "2024-1-2", at(2024, 1, 2), at(2024, 1, 3)),
        ] {
            assert_eq!(
                between(from, to).times(SystemTime::now()),
                (Some(first), end(next)),
                "{from} {to}"
            );
        }
        assert_eq!(
            between("2024", "").times(SystemTime::now()),
            (Some(at(2024, 1, 1)), None)
        );
        assert_eq!(between("", "").times(SystemTime::now()), (None, None));
    }

    #[test]
    fn other_texts_are_not_dates() {
        for text in [
            "24",
            "2024-",
            "2024-13",
            "2023-02-29",
            "2024-1-2-3",
            "today",
            "31.5.2024",
            "-2024",
            "20245",
            "2024-+1",
            "2024--1",
        ] {
            assert!(is_bad_date(text), "{text}");
            assert_eq!(
                between(text, "").times(SystemTime::now()),
                (None, None),
                "{text}"
            );
            assert!(
                between("", text).problem(TypeFilter::Any).is_some(),
                "{text}"
            );
        }
        assert!(!is_bad_date("  "));
        assert!(between("2024", "2024").problem(TypeFilter::Any).is_none());
        assert!(
            between("2025", "2024")
                .problem(TypeFilter::Any)
                .unwrap()
                .contains("after")
        );
        let hidden = Form {
            period: Period::Any,
            ..between("nonsense", "")
        };
        assert!(hidden.problem(TypeFilter::Any).is_none());
    }

    #[test]
    fn dates_are_only_compared_while_they_are_used() {
        let day = Form {
            period: Period::Day,
            ..Form::default()
        };
        let typed = Form {
            from: "2024".into(),
            ..day.clone()
        };
        assert!(day.same_times(&typed));
        assert!(!between("2024", "").same_times(&between("2025", "")));
        assert!(!between("2024", "").same_times(&day));
    }

    #[test]
    fn endings_are_read_from_a_list_in_any_usual_form() {
        assert_eq!(
            endings("jpg, .PNG; *.gif  tar.gz"),
            [".jpg", ".png", ".gif", ".tar.gz"]
        );
        assert_eq!(endings("_backup ~ jpg JPG"), ["_backup", "~", ".jpg"]);
        assert!(endings(" , ;; . *. * ").is_empty());
        let form = Form {
            endings: "*.".into(),
            ..Form::default()
        };
        assert!(form.problem(TypeFilter::Endings).is_some());
        assert!(form.problem(TypeFilter::Any).is_none());
        assert!(Form::default().problem(TypeFilter::Endings).is_none());
    }

    #[test]
    fn a_form_fills_in_the_query() {
        let form = Form {
            least: "1 KB".into(),
            most: "nonsense".into(),
            endings: "rs".into(),
            ..between("2024", "2024")
        };
        let mut query = Query::default();
        form.apply(&mut query, SystemTime::now());
        assert_eq!(query.min_size, parse_size("1 KB"));
        assert!(query.min_size.is_some());
        assert_eq!(query.max_size, None);
        assert_eq!(query.endings, [".rs"]);
        assert_eq!(query.modified_after, Some(at(2024, 1, 1)));
        assert!(query.modified_before.unwrap() < at(2025, 1, 1));
        assert!(form.problem(TypeFilter::Any).unwrap().contains("Sizes"));
    }
}
