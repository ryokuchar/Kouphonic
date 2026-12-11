use super::{contract::NativeValue, *};
use crate::metadata::MetadataError;

fn s(f: Family, k: &str) -> Selector {
    Selector::new(f, k, None).unwrap()
}
fn groups(id: FieldId, mapping: &Mapping) -> Vec<Vec<Selector>> {
    use Family::*;
    if id == FieldId::Artist {
        return mapping.artist.iter().cloned().map(|s| vec![s]).collect();
    }
    let (v, i, r): (&[&str], &[&str], &[&str]) = match id {
        FieldId::Title => (&["TITLE"], &["TIT2"], &["INAM"]),
        FieldId::Album => (&["ALBUM"], &["TALB"], &["IPRD"]),
        FieldId::Date => (&["DATE", "YEAR"], &["TDRC", "TYER"], &["ICRD"]),
        FieldId::AlbumArtist => (&["ALBUMARTIST", "ALBUM ARTIST"], &["TPE2"], &[]),
        FieldId::TrackNumber => (&["TRACKNUMBER"], &["TRCK"], &["IPRT", "ITRK"]),
        FieldId::TrackTotal => (&["TRACKTOTAL", "TOTALTRACKS"], &[], &["IFRM"]),
        FieldId::DiscNumber => (&["DISCNUMBER"], &["TPOS"], &[]),
        FieldId::DiscTotal => (&["DISCTOTAL", "TOTALDISCS"], &[], &[]),
        FieldId::Genre => (&["GENRE"], &["TCON"], &["IGNR"]),
        FieldId::Composer => (&["COMPOSER"], &["TCOM"], &["IMUS"]),
        FieldId::OriginalArtist => (&["ORIGINALARTIST"], &["TOPE"], &[]),
        FieldId::Artist => unreachable!(),
    };
    let mut out = Vec::new();
    for (family, keys) in [(Vorbis, v), (Id3v2, i), (RiffInfo, r)] {
        if id == FieldId::Date && family == Vorbis {
            out.push(keys.iter().map(|k| s(family, k)).collect());
        } else {
            out.extend(keys.iter().map(|k| vec![s(family, k)]));
        }
    }
    out
}

fn positive(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok().filter(|n| *n > 0)
}
fn pair(s: &str) -> Option<(u32, Option<u32>)> {
    if let Some((n, t)) = s.split_once('/') {
        Some((positive(n)?, Some(positive(t)?)))
    } else {
        Some((positive(s)?, None))
    }
}
pub(crate) fn date(s: &str) -> Option<CalendarDate> {
    let s = s.trim();
    let b = s.as_bytes();
    if !matches!(b.len(), 4 | 7 | 10)
        || !b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let year = s[..4].parse().ok().filter(|y| *y > 0)?;
    let month = if b.len() >= 7 {
        Some(
            s[5..7]
                .parse::<u8>()
                .ok()
                .filter(|m| (1..=12).contains(m))?,
        )
    } else {
        None
    };
    let day = if b.len() == 10 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month? {
            2 => {
                if leap {
                    29
                } else {
                    28
                }
            }
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        Some(
            s[8..10]
                .parse::<u8>()
                .ok()
                .filter(|d| (1..=days).contains(d))?,
        )
    } else {
        None
    };
    Some(CalendarDate { year, month, day })
}
fn selected(n: &NativeValue) -> SelectedValue {
    SelectedValue {
        text: n.text.clone(),
        selector: n.selector.clone(),
        id3_version: n.id3_version,
        typed: None,
        warnings: Vec::new(),
    }
}

pub(super) fn resolve(
    native: &[NativeValue],
    mapping: &Mapping,
) -> Result<Snapshot, MetadataError> {
    let mut fields = Vec::with_capacity(12);
    let mut bytes = 0usize;
    let mut count = 0usize;
    for id in FieldId::ALL {
        let mut values = Vec::new();
        // Totals never borrow a lower-family value when the selected number has
        // already established its family. Explicit same-family total wins pair.
        let number = match id {
            FieldId::TrackTotal => fields
                .iter()
                .find(|f: &&SelectedField| f.field == FieldId::TrackNumber),
            FieldId::DiscTotal => fields
                .iter()
                .find(|f: &&SelectedField| f.field == FieldId::DiscNumber),
            _ => None,
        }
        .and_then(|f| f.values.first());
        for group in groups(id, mapping) {
            let matches: Vec<_> = native
                .iter()
                .filter(|n| {
                    group.contains(&n.selector)
                        && number.is_none_or(|v| n.selector.family() == v.selector.family())
                        && !n.text.trim().is_empty()
                })
                .collect();
            if matches.is_empty() {
                continue;
            }
            if id.is_list() {
                values = matches.iter().map(|n| selected(n)).collect();
            } else {
                let mut v = selected(matches[0]);
                if matches[1..].iter().any(|n| n.text != v.text) {
                    v.warnings.push(ValueWarning::ScalarConflict);
                }
                values.push(v);
            }
            break;
        }
        if let Some(number) = number {
            let pair_total = number.text.split_once('/').map(|(_, t)| t);
            if values.is_empty() {
                if let Some(t) = pair_total.filter(|t| !t.trim().is_empty()) {
                    let mut v = number.clone();
                    v.text = t.to_owned();
                    v.typed = None;
                    v.warnings.clear();
                    values.push(v);
                }
            } else if let Some(t) = pair_total
                && positive(t) != positive(&values[0].text)
            {
                values[0].warnings.push(ValueWarning::ConflictingTotal);
            }
        }
        for v in &mut values {
            if matches!(id, FieldId::TrackNumber | FieldId::DiscNumber) {
                match pair(&v.text) {
                    Some((n, t)) if t.is_none_or(|t| n <= t) => {
                        v.typed = Some(TypedValue::Number(n))
                    }
                    Some(_) => v.warnings.push(ValueWarning::NumberExceedsTotal),
                    None => v.warnings.push(ValueWarning::InvalidNumber),
                }
            } else if matches!(id, FieldId::TrackTotal | FieldId::DiscTotal) {
                if let Some(n) = positive(&v.text) {
                    v.typed = Some(TypedValue::Number(n));
                } else {
                    v.warnings.push(ValueWarning::InvalidNumber);
                }
                if let Some(number) = number {
                    if pair(&number.text).is_none() {
                        v.typed = None;
                        v.warnings.push(ValueWarning::InvalidNumber);
                    } else if pair(&number.text)
                        .zip(positive(&v.text))
                        .is_some_and(|((n, _), t)| n > t)
                    {
                        v.typed = None;
                        v.warnings.push(ValueWarning::NumberExceedsTotal);
                    }
                }
            } else if id == FieldId::Date {
                if let Some(d) = date(&v.text) {
                    v.typed = Some(TypedValue::Date(d));
                } else {
                    v.warnings.push(ValueWarning::InvalidDate);
                }
            } else if id == FieldId::Genre && v.selector.family() == Family::Id3v2 {
                // Preserve numeric/parenthesized spellings; no generic genre expansion.
                v.warnings.push(ValueWarning::LiteralId3Genre);
            }
        }
        count += values.len();
        bytes += values.iter().map(|v| v.text.len()).sum::<usize>();
        if values.len() > MAX_VALUES_PER_FIELD || count > MAX_VALUES || bytes > MAX_SELECTED_BYTES {
            return Err(MetadataError::Limit("selected text values"));
        }
        fields.push(SelectedField { field: id, values });
    }
    // An explicit total can also contradict the number's typed projection.
    for (n, t) in [
        (FieldId::TrackNumber, FieldId::TrackTotal),
        (FieldId::DiscNumber, FieldId::DiscTotal),
    ] {
        let number = fields
            .iter()
            .find(|f| f.field == n)
            .and_then(|f| f.values.first())
            .and_then(|v| pair(&v.text))
            .map(|p| p.0);
        let total = fields
            .iter()
            .find(|f| f.field == t)
            .and_then(|f| f.values.first())
            .and_then(|v| positive(&v.text));
        if number.zip(total).is_some_and(|(n, t)| n > t) {
            for f in fields.iter_mut().filter(|f| f.field == n || f.field == t) {
                if let Some(v) = f.values.first_mut() {
                    v.typed = None;
                    if !v.warnings.contains(&ValueWarning::NumberExceedsTotal) {
                        v.warnings.push(ValueWarning::NumberExceedsTotal);
                    }
                }
            }
        }
    }
    Ok(Snapshot {
        fields,
        mapping_revision: mapping.revision,
    })
}
