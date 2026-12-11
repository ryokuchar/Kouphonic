use crate::lyrics_contract::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub source_ordinal: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cue {
    pub id: u32,
    pub row: u32,
    pub raw_ms: u64,
    pub effective_ms: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group {
    pub effective_ms: u64,
    pub first_cue: u32,
    pub cue_count: u32,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Document {
    pub rows: Vec<Row>,
    /// Sorted by effective time, original row ordinal, then timestamp occurrence.
    pub cues: Vec<Cue>,
    pub groups: Vec<Group>,
    pub offset_ms: i64,
    pub synchronized: bool,
    pub eligible: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    DocumentLimit,
    RowLimit,
    CueLimit,
    LineLimit,
    InvalidText,
    TimeOverflow,
}
impl Document {
    pub fn active_group(&self, position_ms: u64) -> Option<usize> {
        self.groups
            .partition_point(|g| g.effective_ms <= position_ms)
            .checked_sub(1)
    }
    pub fn cue(&self, id: u32) -> Option<&Cue> {
        self.cues.iter().find(|c| c.id == id)
    }
    pub fn retained_capacity_bytes(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<Row>()
            + self.rows.iter().map(|r| r.text.capacity()).sum::<usize>()
            + self.cues.capacity() * std::mem::size_of::<Cue>()
            + self.groups.capacity() * std::mem::size_of::<Group>()
    }
}
fn ascii_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t'])
}

/// Exact line timestamp grammar; the same grammar recognizes enhanced word markers.
pub fn timestamp_ms(text: &str) -> Option<u64> {
    let (minutes, seconds) = text.split_once(':')?;
    if minutes.len() < 2 || !minutes.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (seconds, fraction) = seconds
        .split_once('.')
        .map_or((seconds, None), |(a, b)| (a, Some(b)));
    if seconds.len() != 2 || !seconds.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let seconds = seconds.parse::<u64>().ok()?;
    if seconds >= 60 {
        return None;
    }
    let fraction = match fraction {
        None => 0,
        Some(f) if (1..=3).contains(&f.len()) && f.bytes().all(|c| c.is_ascii_digit()) => f
            .parse::<u64>()
            .ok()?
            .checked_mul(10u64.pow(3 - f.len() as u32))?,
        _ => return None,
    };
    let time = minutes
        .parse::<u64>()
        .ok()?
        .checked_mul(60_000)?
        .checked_add(seconds * 1000)?
        .checked_add(fraction)?;
    i64::try_from(time).ok()?;
    Some(time)
}
fn offset(text: &str) -> Option<i64> {
    let integer = ascii_trim(text);
    let digits = integer.strip_prefix(['+', '-']).unwrap_or(integer);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let value = integer.parse::<i64>().ok()?;
    (-600_000..=600_000).contains(&value).then_some(value)
}
enum Header {
    Offset(i64),
    Other,
}
fn header(text: &str) -> Option<Header> {
    let header = ascii_trim(text).strip_prefix('[')?.strip_suffix(']')?;
    let (key, value) = header.split_once(':')?;
    if key == "offset" {
        return offset(value).map(Header::Offset);
    }
    if (matches!(key, "ar" | "al" | "ti" | "au" | "by" | "re" | "ve")
        || (key == "length" && timestamp_ms(ascii_trim(value)).is_some()))
        && !value.contains(['[', ']'])
    {
        Some(Header::Other)
    } else {
        None
    }
}
fn strip_words(text: &str) -> String {
    // Reserve only displayed text as it is encountered. Marker-only lines need
    // no text allocation, and dense markers do not allocate the full source line.
    let mut out = String::new();
    let mut rest = text;
    let mut literal = text;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        // Stop at another opening marker as well: malformed nested markers must not
        // repeatedly scan the same long suffix. Each byte is visited a bounded number of times.
        if let Some(next) = rest[1..].find(['<', '>']) {
            let end = next + 1;
            if rest.as_bytes()[end] == b'>' && timestamp_ms(&rest[1..end]).is_some() {
                // Append each unchanged span once, including any malformed
                // markers. Fully literal lines keep their single allocation.
                out.push_str(&literal[..literal.len() - rest.len()]);
                rest = &rest[end + 1..];
                literal = rest;
                continue;
            }
            rest = &rest[end..];
        } else {
            break;
        }
    }
    // With no retained prefix, copy the final span at its exact size. This also
    // keeps short literal lines from growing and then shrinking a minimum buffer.
    if out.is_empty() {
        return literal.to_owned();
    }
    out.push_str(literal);
    // Word markers are transient syntax, not retained lyric text. Avoid keeping
    // a near-limit input allocation for a short (or empty) displayed row.
    if out.capacity() > out.len().saturating_mul(2) {
        out.shrink_to_fit();
    }
    out
}
pub fn parse(text: &str) -> Result<Document, ParseError> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(ParseError::DocumentLimit);
    }
    if text.contains('\0') {
        return Err(ParseError::InvalidText);
    }
    let mut doc = Document {
        rows: Vec::new(),
        cues: Vec::new(),
        groups: Vec::new(),
        offset_ms: 0,
        synchronized: false,
        eligible: false,
    };
    for (ordinal, line) in text.split('\n').enumerate() {
        if ordinal >= MAX_ROWS {
            return Err(ParseError::RowLimit);
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.len() > MAX_LINE_BYTES {
            return Err(ParseError::LineLimit);
        }
        if let Some(header) = header(line) {
            if let Header::Offset(value) = header {
                doc.offset_ms = value;
            }
            continue;
        }
        let row = doc.rows.len() as u32;
        let mut tail = line.trim_start_matches([' ', '\t']);
        let before = doc.cues.len();
        while let Some(end) = tail
            .strip_prefix('[')
            .and_then(|s| s.find(']').map(|n| n + 1))
        {
            let Some(time) = timestamp_ms(&tail[1..end]) else {
                break;
            };
            if doc.cues.len() >= MAX_CUES {
                return Err(ParseError::CueLimit);
            }
            doc.cues.push(Cue {
                id: doc.cues.len() as u32,
                row,
                raw_ms: time,
                effective_ms: 0,
            });
            tail = &tail[end + 1..];
        }
        // Untimed rows preserve even their outer whitespace. Timed rows remove only markers.
        let text = strip_words(if doc.cues.len() == before { line } else { tail });
        if let Some(header) = header(&text) {
            doc.cues.truncate(before);
            if let Header::Offset(value) = header {
                doc.offset_ms = value;
            }
            continue;
        }
        let nonblank = !text.trim().is_empty();
        doc.eligible |= nonblank;
        doc.synchronized |= nonblank && doc.cues.len() != before;
        doc.rows.push(Row {
            text,
            source_ordinal: ordinal as u32,
        });
    }
    for cue in &mut doc.cues {
        cue.effective_ms =
            effective_time_ms(cue.raw_ms, doc.offset_ms).ok_or(ParseError::TimeOverflow)?;
    }
    // The occurrence ID is unique, so the complete key also gives a stable
    // source order with an in-place sort and no merge-sort scratch allocation.
    doc.cues.sort_unstable_by_key(|c| {
        (
            c.effective_ms,
            doc.rows[c.row as usize].source_ordinal,
            c.id,
        )
    });
    if doc.synchronized {
        for (index, cue) in doc.cues.iter().enumerate() {
            if let Some(group) = doc
                .groups
                .last_mut()
                .filter(|g| g.effective_ms == cue.effective_ms)
            {
                group.cue_count += 1;
            } else {
                doc.groups.push(Group {
                    effective_ms: cue.effective_ms,
                    first_cue: index as u32,
                    cue_count: 1,
                });
            }
        }
    }
    doc.rows.shrink_to_fit();
    doc.cues.shrink_to_fit();
    doc.groups.shrink_to_fit();
    Ok(doc)
}
