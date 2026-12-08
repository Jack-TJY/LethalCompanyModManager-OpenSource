use std::{collections::BTreeSet, ops::Range};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct FieldKey {
    pub section: String,
    pub key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldKind {
    Boolean,
    Integer,
    Number,
    Text,
    Choice,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    #[serde(flatten)]
    pub id: FieldKey,
    pub kind: FieldKind,
    pub type_name: String,
    pub value: String,
    pub description: String,
    pub default_value: Option<String>,
    pub min: Option<String>,
    pub max: Option<String>,
    pub choices: Vec<String>,
    #[serde(skip)]
    pub location: Range<usize>,
}

impl Field {
    pub fn accepts(&self, value: &str) -> bool {
        if value != value.trim() || value.chars().any(char::is_control) {
            return false;
        }
        if !self.choices.is_empty() && !self.choices.iter().any(|choice| choice == value) {
            return false;
        }
        match self.kind {
            FieldKind::Boolean => {
                value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false")
            }
            FieldKind::Integer => {
                number_in_bounds(integer(&self.type_name, value), &self.min, &self.max)
            }
            FieldKind::Number => {
                number_in_bounds(float(&self.type_name, value), &self.min, &self.max)
            }
            FieldKind::Text | FieldKind::Choice => true,
        }
    }
}

fn number_in_bounds<T: PartialOrd + std::str::FromStr>(
    value: Option<T>,
    min: &Option<String>,
    max: &Option<String>,
) -> bool {
    value.is_some_and(|value| {
        min.as_ref()
            .is_none_or(|min| min.parse::<T>().is_ok_and(|min| value >= min))
            && max
                .as_ref()
                .is_none_or(|max| max.parse::<T>().is_ok_and(|max| value <= max))
    })
}

fn integer(kind: &str, value: &str) -> Option<i128> {
    match kind {
        "SByte" => value.parse::<i8>().ok().map(i128::from),
        "Byte" => value.parse::<u8>().ok().map(i128::from),
        "Int16" => value.parse::<i16>().ok().map(i128::from),
        "UInt16" => value.parse::<u16>().ok().map(i128::from),
        "Int32" => value.parse::<i32>().ok().map(i128::from),
        "UInt32" => value.parse::<u32>().ok().map(i128::from),
        "Int64" => value.parse::<i64>().ok().map(i128::from),
        "UInt64" => value.parse::<u64>().ok().map(i128::from),
        _ => None,
    }
}

fn float(kind: &str, value: &str) -> Option<f64> {
    let value = if kind == "Single" {
        f64::from(value.parse::<f32>().ok()?)
    } else {
        value.parse::<f64>().ok()?
    };
    value.is_finite().then_some(value)
}

#[derive(Default)]
struct Comments<'a> {
    description: Vec<&'a str>,
    type_name: Option<&'a str>,
    default_value: Option<&'a str>,
    allowed: Option<&'a str>,
    range: Option<&'a str>,
    flags: bool,
}

impl<'a> Comments<'a> {
    fn read(&mut self, line: &'a str) {
        if let Some(value) = line.strip_prefix("## ") {
            self.description.push(value);
        } else if let Some(value) = line.strip_prefix("# Setting type: ") {
            self.type_name = Some(value);
        } else if let Some(value) = line.strip_prefix("# Default value:") {
            self.default_value = Some(value.trim_start());
        } else if let Some(value) = line.strip_prefix("# Acceptable values:") {
            self.allowed = Some(value);
        } else if let Some(value) = line.strip_prefix("# Acceptable value range:") {
            self.range = Some(value.trim());
        } else if line.starts_with("# Multiple values can be set") {
            self.flags = true;
        }
    }

    fn field(self, id: FieldKey, value: &str, location: Range<usize>) -> Option<Field> {
        let type_name = self.type_name?;
        if self.flags {
            return None;
        }
        let choices: Vec<String> = self
            .allowed
            .map(|list| list.split(',').map(str::trim).map(str::to_owned).collect())
            .unwrap_or_default();
        let kind = match type_name {
            "Boolean" => FieldKind::Boolean,
            "String" => FieldKind::Text,
            "SByte" | "Byte" | "Int16" | "UInt16" | "Int32" | "UInt32" | "Int64" | "UInt64" => {
                FieldKind::Integer
            }
            "Single" | "Double" => FieldKind::Number,
            _ if !choices.is_empty() => FieldKind::Choice,
            _ => return None,
        };
        let (min, max) = match self.range {
            Some(range) => {
                let (lower, upper) = range.strip_prefix("From ")?.split_once(" to ")?;
                let (min, max) = match kind {
                    FieldKind::Integer => (
                        integer(type_name, lower)?.to_string(),
                        integer(type_name, upper)?.to_string(),
                    ),
                    FieldKind::Number => (
                        float(type_name, lower)?.to_string(),
                        float(type_name, upper)?.to_string(),
                    ),
                    _ => return None,
                };
                (Some(min), Some(max))
            }
            None => (None, None),
        };
        let field = Field {
            id,
            type_name: type_name.to_owned(),
            kind,
            value: value.to_owned(),
            location,
            description: self.description.join("\n"),
            default_value: self.default_value.map(str::to_owned),
            min,
            max,
            choices,
        };
        // Unsupported encodings and stale values remain intact; a valid default still allows repair.
        (field.accepts(value)
            || field
                .default_value
                .as_deref()
                .is_some_and(|value| field.accepts(value)))
        .then_some(field)
    }
}

pub(super) fn fields(text: &str) -> Vec<Field> {
    let mut section = "";
    let mut comments = Comments::default();
    let mut seen = BTreeSet::new();
    let mut duplicate = BTreeSet::new();
    let mut fields = Vec::new();
    for (offset, raw) in lines(text) {
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.starts_with('#') {
            comments.read(line);
            continue;
        }
        let metadata = std::mem::take(&mut comments);
        if let Some(group) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            section = group;
        } else if let Some((left, right)) = line.split_once('=') {
            let key = left.trim();
            if key.is_empty() || section.is_empty() {
                continue;
            }
            let id = FieldKey {
                section: section.to_owned(),
                key: key.to_owned(),
            };
            if !seen.insert(id.clone()) {
                duplicate.insert(id);
                continue;
            }
            let value = right.trim();
            let start = offset + (right.trim_start().as_ptr() as usize - raw.as_ptr() as usize);
            if let Some(field) = metadata.field(id, value, start..start + value.len()) {
                fields.push(field);
            }
        }
    }
    fields.retain(|field| !duplicate.contains(&field.id));
    fields
}

fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    std::iter::from_fn(move || {
        let rest = text.get(offset..).filter(|rest| !rest.is_empty())?;
        let end = rest.find(['\r', '\n']).unwrap_or(rest.len());
        let line = (offset, &rest[..end]);
        let ending = if rest[end..].starts_with("\r\n") {
            2
        } else {
            usize::from(end < rest.len())
        };
        offset += end + ending;
        Some(line)
    })
}
