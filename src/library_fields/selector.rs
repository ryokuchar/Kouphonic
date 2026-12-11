//! Native identities and lossless editor syntax; no implicit fallback selectors.
use super::{FieldValueKind, NativeFamily, invalid};
use serde::{Deserialize, Serialize};
use std::io;

pub(super) const MAX_SELECTOR_LINE_BYTES: usize = 1024;

#[cfg(test)]
#[path = "../../dev/tests/selector_text.rs"]
mod text_tests;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NativeSelector {
    Text { key: String },
    Id3UserText { description: String },
    Mp4Freeform { mean: String, name: String },
    Component { index: u16, identity: Box<Self> },
    Literal { identity: Box<Self> },
    Genre { identity: Box<Self> },
}
impl NativeSelector {
    pub fn component(index: u16, key: &str) -> Self {
        Self::Component {
            index,
            identity: Box::new(Self::Text { key: key.into() }),
        }
    }
    pub fn identity(&self) -> &Self {
        match self {
            Self::Component { identity, .. }
            | Self::Literal { identity }
            | Self::Genre { identity } => identity,
            _ => self,
        }
    }
    pub fn component_index(&self) -> Option<u16> {
        match self {
            Self::Component { index, .. } => Some(*index),
            _ => None,
        }
    }
    pub fn is_ordinary(&self) -> bool {
        matches!(
            self,
            Self::Text { .. } | Self::Id3UserText { .. } | Self::Mp4Freeform { .. }
        )
    }
    pub fn retained_capacity_bytes(&self) -> usize {
        match self {
            Self::Text { key } => key.capacity(),
            Self::Id3UserText { description } => description.capacity(),
            Self::Mp4Freeform { mean, name } => mean.capacity() + name.capacity(),
            Self::Component { identity, .. }
            | Self::Literal { identity }
            | Self::Genre { identity } => {
                std::mem::size_of::<Self>() + identity.retained_capacity_bytes()
            }
        }
    }
    pub fn normalized(&self, family: NativeFamily, kind: FieldValueKind) -> io::Result<Self> {
        use NativeSelector::*;
        let native = self.identity();
        let key = native.key();
        let pair = family == NativeFamily::Mp4 && matches!(key, "trkn" | "disk");
        let genre = family == NativeFamily::Mp4 && key == "gnre";
        let identity = match native {
            Text { key } if pair || genre => Text { key: key.clone() },
            Text { key } => Text {
                key: normalize_key(family, key)?,
            },
            Id3UserText { description } if family == NativeFamily::Id3v2 => {
                exact(description)?;
                native.clone()
            }
            Mp4Freeform { mean, name } if family == NativeFamily::Mp4 => {
                exact(mean)?;
                exact(name)?;
                native.clone()
            }
            _ => {
                return Err(invalid(
                    "Use one operation and an identity from the selected family",
                ));
            }
        };
        match self {
            Component { index, .. }
                if kind.is_number() && !genre && *index <= 4096 && (!pair || *index <= 1) =>
            {
                Ok(Component {
                    index: *index,
                    identity: Box::new(identity),
                })
            }
            Literal { .. } if kind != FieldValueKind::Date && !pair => Ok(Literal {
                identity: Box::new(identity),
            }),
            Genre { .. }
                if genre && matches!(kind, FieldValueKind::Text | FieldValueKind::TextList) =>
            {
                Ok(Genre {
                    identity: Box::new(identity),
                })
            }
            selector if selector.is_ordinary() && !genre && kind.is_number() => Ok(Component {
                index: 0,
                identity: Box::new(identity),
            }),
            selector if selector.is_ordinary() && !pair && !genre => Ok(identity),
            _ => Err(invalid(
                "Selector operation is incompatible with the value type or native identity",
            )),
        }
    }
    pub fn key(&self) -> &str {
        match self {
            Self::Text { key } => key,
            Self::Id3UserText { .. } => "TXXX",
            Self::Mp4Freeform { .. } => "----",
            Self::Component { identity, .. }
            | Self::Literal { identity }
            | Self::Genre { identity } => identity.key(),
        }
    }
    pub fn editor_line(&self) -> String {
        let mut bytes = Vec::with_capacity(self.editor_line_len());
        self.write_editor_line(&mut bytes)
            .expect("string serialization");
        String::from_utf8(bytes).expect("JSON selector spelling is UTF-8")
    }
    pub(crate) fn editor_line_len(&self) -> usize {
        struct Count(usize);
        impl io::Write for Count {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0 += bytes.len();
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut count = Count(0);
        self.write_editor_line(&mut count)
            .expect("string serialization");
        count.0
    }
    fn write_editor_line(&self, out: &mut impl io::Write) -> io::Result<()> {
        let q = |out: &mut _, s: &str| serde_json::to_writer(out, s).map_err(io::Error::other);
        match self {
            Self::Text { key } => q(out, key),
            Self::Id3UserText { description } => {
                out.write_all(b"TXXX:")?;
                q(out, description)
            }
            Self::Mp4Freeform { mean, name } => {
                out.write_all(b"freeform:")?;
                q(&mut *out, mean)?;
                out.write_all(b":")?;
                q(out, name)
            }
            Self::Component { index, identity } => {
                write!(out, "{index}:")?;
                identity.write_editor_line(out)
            }
            Self::Literal { identity } => {
                out.write_all(b"literal:")?;
                identity.write_editor_line(out)
            }
            Self::Genre { identity } => {
                out.write_all(b"genre:")?;
                identity.write_editor_line(out)
            }
        }
    }
    pub fn parse_line(line: &str, family: NativeFamily, kind: FieldValueKind) -> io::Result<Self> {
        if line.len() > MAX_SELECTOR_LINE_BYTES || line.contains(['\r', '\n']) {
            return Err(invalid("Selector line exceeds its bound"));
        }
        let quoted = |s: &str| {
            serde_json::from_str::<String>(s)
                .map_err(|_| invalid("Use a JSON-quoted native identity"))
        };
        let identity = |s: &str, bare: bool| -> io::Result<Self> {
            if s.starts_with('"') {
                Ok(Self::Text { key: quoted(s)? })
            } else if let Some(s) = s.strip_prefix("TXXX:") {
                Ok(Self::Id3UserText {
                    description: quoted(s)?,
                })
            } else if let Some(s) = s.strip_prefix("freeform:") {
                let mut stream = serde_json::Deserializer::from_str(s).into_iter::<String>();
                let mean = stream
                    .next()
                    .and_then(Result::ok)
                    .ok_or_else(|| invalid("Invalid freeform mean"))?;
                let rest = s
                    .get(stream.byte_offset()..)
                    .and_then(|s| s.strip_prefix(':'))
                    .ok_or_else(|| invalid("Expected freeform mean:name"))?;
                Ok(Self::Mp4Freeform {
                    mean,
                    name: quoted(rest)?,
                })
            } else if bare
                && !(family == NativeFamily::Mp4 && matches!(s, "trkn" | "disk" | "gnre"))
            {
                Ok(Self::Text { key: s.into() })
            } else {
                Err(invalid(
                    "Use a quoted key, TXXX description, or freeform identity after an operation",
                ))
            }
        };
        let parsed = match line.split_once(':') {
            Some(("literal", rest)) => Self::Literal {
                identity: Box::new(identity(rest, false)?),
            },
            Some(("genre", rest)) => Self::Genre {
                identity: Box::new(Self::Text { key: quoted(rest)? }),
            },
            Some(("pair-total" | "number" | "total", _)) => {
                return Err(invalid("Unsupported selector operation"));
            }
            Some((digits, rest))
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) =>
            {
                let index = digits.trim_start_matches('0');
                let index = if index.is_empty() {
                    0
                } else {
                    index
                        .parse::<u16>()
                        .map_err(|_| invalid("Component index must be 0–4096"))?
                };
                Self::Component {
                    index,
                    identity: Box::new(identity(rest, false)?),
                }
            }
            _ => identity(line, true)?,
        };
        let selector = parsed.normalized(family, kind)?;
        if selector.editor_line_len() > MAX_SELECTOR_LINE_BYTES {
            return Err(invalid("Canonical selector line exceeds its bound"));
        }
        Ok(selector)
    }
}
fn exact(s: &str) -> io::Result<()> {
    if s.is_empty() || s.len() > 128 || s.contains('\0') {
        Err(invalid(
            "Exact native descriptions must use 1–128 UTF-8 bytes without NUL",
        ))
    } else {
        Ok(())
    }
}
/// Native APEv2 item identity. Configured selectors retain their separate
/// 128-byte product bound; the carrier can skip native keys up to 255 bytes.
pub(crate) fn valid_ape_key(key: &str) -> bool {
    (2..=255).contains(&key.len())
        && key.bytes().all(|b| (0x20..=0x7e).contains(&b))
        && !["ID3", "TAG", "OGGS", "MP+"]
            .iter()
            .any(|reserved| key.eq_ignore_ascii_case(reserved))
}
fn normalize_key(family: NativeFamily, key: &str) -> io::Result<String> {
    if key.is_empty() || key.len() > 128 || key.contains('\0') {
        return Err(invalid("Invalid native key length"));
    }
    let normalized = match family {
        NativeFamily::Vorbis => {
            if !key.is_ascii() || key.bytes().any(|b| !(32..=125).contains(&b) || b == b'=') {
                return Err(invalid("Use a native printable ASCII key"));
            }
            key.to_ascii_uppercase()
        }
        NativeFamily::Ape => {
            if !valid_ape_key(key) {
                return Err(invalid(
                    "Use a 2–128-byte printable ASCII APE key without a reserved identity",
                ));
            }
            key.to_ascii_uppercase()
        }
        NativeFamily::Id3v2 => {
            let key = if key.len() == 3 {
                lofty::id3::v2::upgrade_v2(key).unwrap_or(key)
            } else {
                key
            };
            if key.len() != 4
                || !key.starts_with('T')
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                || matches!(key, "TXXX" | "TIPL" | "TMCL")
            {
                return Err(invalid(
                    "Use a descriptive ID3 text frame, or exact TXXX description",
                ));
            }
            key.into()
        }
        NativeFamily::RiffInfo => {
            if key.len() != 4
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Err(invalid("Use an uppercase native INFO FourCC"));
            }
            key.into()
        }
        NativeFamily::Mp4 => {
            // ISO FourCC is four bytes; © uses the original Latin-1 code point.
            if key.chars().count() != 4
                || key.chars().any(|c| !(32..=255).contains(&(c as u32)))
                || matches!(key, "covr" | "----" | "trkn" | "disk" | "gnre")
            {
                return Err(invalid(
                    "Use a text MP4 FourCC or an explicit freeform/numeric selector",
                ));
            }
            key.into()
        }
    };
    if matches!(family, NativeFamily::Vorbis | NativeFamily::Ape)
        && matches!(
            normalized.as_str(),
            "METADATA_BLOCK_PICTURE"
                | "COVERART"
                | "COVERARTMIME"
                | "COVER ART (FRONT)"
                | "COVER ART (BACK)"
        )
    {
        return Err(invalid("Artwork is not a descriptive field"));
    }
    Ok(normalized)
}
