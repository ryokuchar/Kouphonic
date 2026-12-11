//! Exact decimal extraction and lexicographic SQLite order.
use super::invalid;
use std::{fmt, io};

#[cfg(test)]
#[path = "../../dev/tests/field_decimal_properties.rs"]
mod property_tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberError {
    NonAscii,
    Malformed,
}
impl fmt::Display for NumberError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NonAscii => "selected source contains non-ASCII characters",
            Self::Malformed => "requested value is not a signed decimal",
        })
    }
}

pub(crate) fn nonblank(text: &str) -> bool {
    text.bytes().any(|b| !matches!(b, b' ' | b'\x09'..=b'\x0d'))
}

pub(crate) fn extract(text: &str, index: Option<u16>) -> Result<Option<String>, NumberError> {
    if !text.is_ascii() {
        return Err(NumberError::NonAscii);
    }
    let component = match index {
        Some(index) => text
            .split(|c: char| !matches!(c, '0'..='9' | '.' | ' ' | '+' | '-'))
            .nth(usize::from(index)),
        None => Some(text),
    };
    let Some(component) = component
        .map(|s| s.trim_matches(' '))
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let negative = component.starts_with('-');
    let digits = component.strip_prefix(['+', '-']).unwrap_or(component);
    let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if digits == "."
        || digits.is_empty()
        || !integer
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(NumberError::Malformed);
    }
    let integer = integer.trim_start_matches('0');
    let fraction = fraction.trim_end_matches('0');
    if integer.is_empty() && fraction.is_empty() {
        return Ok(Some("0".into()));
    }
    let mut normalized = String::with_capacity(component.len() + 1);
    if negative {
        normalized.push('-');
    }
    normalized.push_str(if integer.is_empty() { "0" } else { integer });
    if !fraction.is_empty() {
        normalized.push('.');
        normalized.push_str(fraction);
    }
    Ok(Some(normalized))
}

pub(super) fn sort_key(canonical: &str) -> io::Result<Vec<u8>> {
    if canonical.len() > super::MAX_VALUE_BYTES
        || !matches!(extract(canonical, None), Ok(Some(s)) if s == canonical)
    {
        return Err(invalid("Invalid exact decimal projection"));
    }
    let mut key = Vec::with_capacity(canonical.len() + 5);
    key.push(3);
    if canonical == "0" {
        key.push(1);
        return Ok(key);
    }
    let negative = canonical.starts_with('-');
    key.push(if negative { 0 } else { 2 });
    let magnitude = canonical.trim_start_matches('-');
    let (integer, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    // Integer digit count compares magnitude first. Canonical fractional
    // digits can then compare as bytes, with an end byte below all digits.
    key.extend_from_slice(&(integer.len() as u16).to_be_bytes());
    key.extend_from_slice(integer.as_bytes());
    key.extend_from_slice(fraction.as_bytes());
    key.push(0);
    if negative {
        for byte in &mut key[2..] {
            *byte = !*byte;
        }
    }
    Ok(key)
}
