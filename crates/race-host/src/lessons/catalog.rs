use crate::assets::{document, rows, table_attr as attr, Client};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    /// Numeric value of the hexadecimal challenge key.
    Exam(u8),
    /// Decimal step, never the shared runner id.
    School(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Driving,
    Timed,
    ChangeItem,
    Unsupported,
}

#[derive(Debug)]
pub struct Course {
    pub key: Id,
    pub title: String,
    pub track: String,
    pub limit_ms: Option<u32>,
    pub laps: u32,
    pub kind: Kind,
    pub grade: Option<u8>,
    pub start_hint: Option<String>,
    pub pass_message: Option<String>,
}

fn number(node: &Value, key: &str) -> Result<u32, String> {
    attr(node, key)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("Invalid course field {key}"))
}

fn parse(key: Id, row: &Value, locale: &Value) -> Result<Course, String> {
    let mut limit_ms = attr(row, "time").map(|_| number(row, "time")).transpose()?;
    let mut track = attr(row, "track").ok_or("Missing course track")?;
    let mut grade = None;
    let kind = match key {
        Id::Exam(id) => {
            // Time deltas also occur on rows without the track replacement flag.
            if attr(locale, "time").is_some() {
                limit_ms = Some(
                    limit_ms
                        .ok_or("Missing base time")?
                        .checked_add(number(locale, "time")?)
                        .ok_or("Invalid course time")?,
                );
            }
            if attr(locale, "needToUpdateChData") == Some("true") {
                track = attr(locale, "track").unwrap_or(track);
            }
            if attr(row, "isGetLicense") == Some("true") {
                grade = Some(id >> 4);
            }
            match id {
                0 => Kind::Driving,
                0x03 | 0x05 | 0x10 | 0x13 | 0x15 | 0x20 | 0x22 | 0x24 | 0x25 | 0x30 | 0x32
                | 0x35 | 0x43 | 0x44 | 0x45 => Kind::Timed,
                _ => Kind::Unsupported,
            }
        }
        Id::School(step) => match (step, number(row, "id")?) {
            (1, 0) => Kind::Driving,
            (_, 20) => Kind::Timed,
            (19, 9)
                if attr(row, "itemSlotCnt") == Some("1")
                    && attr(row, "itemslot0") == Some("timeBomb")
                    && attr(row, "itemslot1") == Some("magnet")
                    && attr(row, "oneTime") == Some("TRUE") =>
            {
                Kind::ChangeItem
            }
            _ => Kind::Unsupported,
        },
    };
    let laps = attr(row, "lap").map_or(Ok(1), |_| number(row, "lap"))?;
    if !(1..=8).contains(&laps)
        || track.is_empty()
        || !track
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || (limit_ms.unwrap_or(0) == 0 && matches!(kind, Kind::Timed | Kind::ChangeItem))
    {
        return Err("Invalid course parameters".into());
    }
    Ok(Course {
        key,
        track: track.into(),
        limit_ms,
        laps,
        kind,
        grade,
        title: attr(locale, "name").ok_or("Missing lesson title")?.into(),
        start_hint: attr(row, "startTutoScene").map(str::to_owned),
        pass_message: attr(locale, "passMsg").map(str::to_owned),
    })
}

/// Only the matching native catalog is eligible, even if legacy files coexist.
pub fn list(data: &Path) -> Result<Vec<Course>, String> {
    let mut client = Client::open_with_region(data, crate::Region::Auto)?;
    let (rules, locale, school) = if client.is_p872() {
        (
            "track_/common/challenge.bml",
            "track_/common/challengeLocale@cn.bml",
            false,
        )
    } else if client.is_p3563() {
        (
            "etc_/riderSchool/riderSchool@cn.xml",
            "etc_/riderSchool/riderSchoolLocale@cn.xml",
            true,
        )
    } else {
        return Err("Unsupported lesson catalog".into());
    };
    let rules = document(&mut client, rules)?;
    let locale = document(&mut client, locale)?;
    let (tag, field) = if school {
        ("item", "step")
    } else {
        ("challenge", "id")
    };
    let mut index = BTreeMap::new();
    for row in rows(&rules, tag) {
        if index
            .insert(attr(row, field).ok_or("Missing course key")?, row)
            .is_some()
        {
            return Err("Duplicate course rule".into());
        }
    }
    let localized: Vec<_> = if school {
        rows(&locale, "category")
            .filter(|cat| attr(cat, "catLevel") != Some("0"))
            .flat_map(|cat| rows(cat, tag))
            .collect()
    } else {
        rows(&locale, tag).collect()
    };
    let mut courses = Vec::new();
    for item in localized {
        let value = attr(item, field).ok_or("Missing course reference")?;
        let rule = index
            .remove(value)
            .ok_or("Duplicate or unknown course reference")?;
        let key = if school {
            Id::School(value.parse().map_err(|_| "Invalid school step")?)
        } else {
            Id::Exam(
                u8::from_str_radix(value.strip_prefix("0x").ok_or("Invalid exam key")?, 16)
                    .map_err(|_| "Invalid exam key")?,
            )
        };
        let mut course = parse(key, rule, item)?;
        if let Id::Exam(id) = key {
            if course.pass_message.is_none() {
                let k = format!(
                    "{}_{}",
                    id >> 4,
                    if course.grade.is_some() { "get" } else { "yet" }
                );
                course.pass_message = rows(&locale, "passMsg")
                    .find(|msg| attr(msg, "k") == Some(k.as_str()))
                    .and_then(|msg| attr(msg, "v"))
                    .map(str::to_owned);
            }
        }
        courses.push(course);
    }
    if courses.is_empty() || school && !index.is_empty() {
        return Err("Incomplete lesson catalog".into());
    }
    Ok(courses)
}
