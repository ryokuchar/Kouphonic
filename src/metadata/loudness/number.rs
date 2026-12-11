//! Exact bounded decimal comparison precedes any floating conversion.
use crate::eq_contract::LoudnessReason;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Decimal {
    negative: bool,
    digits: Vec<u8>,
    scale: usize,
}
impl Decimal {
    pub(super) fn parse(value: &str, gain: bool) -> Result<Self, LoudnessReason> {
        if value.len() > super::super::MAX_FIELD_BYTES {
            return Err(LoudnessReason::Limit);
        }
        let mut bytes = value.as_bytes().trim_ascii();
        if bytes.len() > 64 {
            return Err(LoudnessReason::Limit);
        }
        if gain && bytes.len() >= 2 && bytes[bytes.len() - 2..].eq_ignore_ascii_case(b"db") {
            bytes = bytes[..bytes.len() - 2].trim_ascii_end();
        }
        if bytes.is_empty() || bytes.len() > 64 || !bytes.is_ascii() {
            return Err(LoudnessReason::Malformed);
        }
        let negative = bytes[0] == b'-';
        if matches!(bytes[0], b'+' | b'-') {
            bytes = &bytes[1..];
        }
        let mut dot = false;
        let mut scale = 0;
        let mut digits = Vec::new();
        for &b in bytes {
            if b == b'.' && !dot {
                dot = true;
                continue;
            }
            if !b.is_ascii_digit() {
                return Err(LoudnessReason::Malformed);
            }
            digits.push(b);
            if dot {
                scale += 1;
            }
        }
        if digits.is_empty() {
            return Err(LoudnessReason::Malformed);
        }
        let first = digits
            .iter()
            .position(|b| *b != b'0')
            .unwrap_or(digits.len());
        digits.drain(..first);
        if digits.is_empty() {
            return Ok(Self {
                negative: false,
                digits: vec![b'0'],
                scale: 0,
            });
        }
        while scale > 0 && digits.last() == Some(&b'0') {
            digits.pop();
            scale -= 1;
        }
        Ok(Self {
            negative,
            digits,
            scale,
        })
    }
    pub(super) fn value(&self) -> f64 {
        let mut text = String::new();
        if self.negative {
            text.push('-');
        }
        if self.scale >= self.digits.len() {
            text.push_str("0.");
            text.extend(std::iter::repeat_n('0', self.scale - self.digits.len()));
            text.extend(self.digits.iter().map(|b| char::from(*b)));
        } else {
            for (i, b) in self.digits.iter().enumerate() {
                if self.scale > 0 && i == self.digits.len() - self.scale {
                    text.push('.');
                }
                text.push(char::from(*b));
            }
        }
        text.parse().expect("bounded canonical decimal")
    }
    /// Compare magnitude exactly against a small nonnegative integer.
    pub(super) fn magnitude_at_most(&self, limit: u16) -> bool {
        let integer_digits = self.digits.len().saturating_sub(self.scale);
        let limit = limit.to_string();
        if integer_digits != limit.len() {
            return integer_digits < limit.len();
        }
        let prefix = &self.digits[..integer_digits];
        match prefix.cmp(limit.as_bytes()) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Greater => false,
            std::cmp::Ordering::Equal => self.digits[integer_digits..].iter().all(|b| *b == b'0'),
        }
    }
    pub(super) fn positive(&self) -> bool {
        !self.negative && self.digits != b"0"
    }
}

pub(super) fn r128(value: &str) -> Result<i16, LoudnessReason> {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 6 {
        return Err(LoudnessReason::Malformed);
    }
    let digits = if matches!(bytes[0], b'+' | b'-') {
        &bytes[1..]
    } else {
        bytes
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(LoudnessReason::Malformed);
    }
    value.parse().map_err(|_| LoudnessReason::Malformed)
}
