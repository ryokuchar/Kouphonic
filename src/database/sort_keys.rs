//! Version-3 BINARY keys preserve the existing ASCII-folded Unicode scalar order.
//! ASCII uses one byte; other scalars use three. At 256 scalars the payload is
//! <=768 bytes, avoiding SQLite 4KiB index overflow for four-byte UTF-8 tags.
use super::*;
use rusqlite::functions::FunctionFlags;

pub(super) fn encode(text: &str) -> Vec<u8> {
    // Each admitted scalar costs at most three bytes, and each source scalar
    // occupies at least one UTF-8 byte. This bound needs no sizing scan/growth.
    let mut key = Vec::with_capacity(text.len().saturating_mul(3).min(768));
    for ch in text.chars().take_while(|ch| *ch != '\0').take(256) {
        let scalar = ch.to_ascii_lowercase() as u32;
        if scalar < 128 {
            key.push(scalar as u8);
        } else {
            key.extend_from_slice(&[
                0x80 + (scalar >> 16) as u8,
                (scalar >> 8) as u8,
                scalar as u8,
            ]);
        }
    }
    key
}
#[cfg(test)]
pub(super) fn decode(bytes: &[u8]) -> Result<String, LibraryError> {
    if bytes.len() > 768 {
        return Err(LibraryError::InvalidSource);
    }
    // Only a three-byte encoded scalar can expand to four UTF-8 bytes.
    let mut text = String::with_capacity((bytes.len() + bytes.len() / 3).min(1024));
    decode_into(bytes, |ch| text.push(ch))?;
    Ok(text)
}
fn decode_into(bytes: &[u8], mut emit: impl FnMut(char)) -> Result<(), LibraryError> {
    if bytes.len() > 768 {
        return Err(LibraryError::InvalidSource);
    }
    let mut pos = 0;
    let mut count = 0;
    while pos < bytes.len() {
        let lead = bytes[pos];
        let scalar = if lead < 128 {
            pos += 1;
            u32::from(lead)
        } else {
            if lead > 0x90 || pos + 2 >= bytes.len() {
                return Err(LibraryError::InvalidSource);
            }
            let scalar = (u32::from(lead - 0x80) << 16)
                | (u32::from(bytes[pos + 1]) << 8)
                | u32::from(bytes[pos + 2]);
            pos += 3;
            if scalar < 128 {
                return Err(LibraryError::InvalidSource);
            }
            scalar
        };
        let ch = char::from_u32(scalar).ok_or(LibraryError::InvalidSource)?;
        count += 1;
        if count > 256 || ch == '\0' {
            return Err(LibraryError::InvalidSource);
        }
        emit(ch);
    }
    Ok(())
}
pub(super) fn register(c: &Connection) -> Result<(), LibraryError> {
    c.create_scalar_function(
        "kouphonic_key",
        1,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| {
            let text = ctx.get_raw(0).as_str()?;
            Ok(encode(text))
        },
    )?;
    c.create_scalar_function(
        "kouphonic_order_key",
        1,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| Ok(ordered(ctx.get_raw(0).as_str()?)),
    )?;
    c.create_scalar_function(
        "kouphonic_order_blob",
        1,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| {
            ordered_blob(ctx.get_raw(0).as_blob()?)
                .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))
        },
    )?;
    Ok(())
}

// A run's next scalar is lower (including EOF) or higher than this scalar.
// For a fixed scalar, ordering is: one/lower, many/lower (length ascending),
// many/higher (length descending), one/higher. Distinct scalars occupy disjoint
// four-value intervals, so unsigned byte ordering matches the old scalar order.
// A single scalar costs <=3 bytes; a run costs <=4 for >=2 scalars: <=768 total.
pub(super) fn ordered(text: &str) -> Vec<u8> {
    let mut chars = text
        .chars()
        .take_while(|ch| *ch != '\0')
        .take(256)
        .map(|ch| ch.to_ascii_lowercase())
        .peekable();
    let mut key = Vec::with_capacity(text.len().saturating_mul(3).min(768));
    while let Some(ch) = chars.next() {
        let mut length = 1u16;
        while chars.peek() == Some(&ch) {
            chars.next();
            length += 1;
        }
        let higher = chars.peek().is_some_and(|next| *next > ch);
        push_run(&mut key, ch, length, higher);
    }
    key
}
fn ordered_blob(bytes: &[u8]) -> Result<Vec<u8>, LibraryError> {
    // Date indexes already hold bounded scalar keys. Feed their validated
    // scalars directly to the same encoder, without a temporary UTF-8 String.
    if bytes.len() > 768 {
        return Err(LibraryError::InvalidSource);
    }
    let mut encoder = OrderEncoder::new(bytes.len());
    decode_into(bytes, |ch| encoder.push(ch))?;
    Ok(encoder.finish())
}
struct OrderEncoder {
    key: Vec<u8>,
    run: Option<char>,
    length: u16,
}
impl OrderEncoder {
    fn new(source_bytes: usize) -> Self {
        Self {
            key: Vec::with_capacity(source_bytes.saturating_mul(3).min(768)),
            run: None,
            length: 0,
        }
    }
    fn push(&mut self, ch: char) {
        let ch = ch.to_ascii_lowercase();
        if self.run == Some(ch) {
            self.length += 1;
        } else {
            if let Some(previous) = self.run {
                push_run(&mut self.key, previous, self.length, ch > previous);
            }
            self.run = Some(ch);
            self.length = 1;
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if let Some(ch) = self.run {
            push_run(&mut self.key, ch, self.length, false);
        }
        self.key
    }
}
// Text keys keep their established run loop without a new call per run.
#[inline(always)]
fn push_run(key: &mut Vec<u8>, ch: char, length: u16, higher: bool) {
    let kind = match (length > 1, higher) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) => 2,
        (false, true) => 3,
    };
    let word = (ch as u32) * 4 + kind;
    if word < 128 {
        key.push(word as u8);
    } else if word < 512 {
        key.extend_from_slice(&[0x80 + (word >> 8) as u8, word as u8]);
    } else {
        let value = word - 512;
        key.extend_from_slice(&[0x82 + (value >> 16) as u8, (value >> 8) as u8, value as u8]);
    }
    if length > 1 {
        let count = (length - 2) as u8;
        key.push(if higher { 254 - count } else { count });
    }
}
pub(super) fn decode_ordered(bytes: &[u8]) -> Result<String, LibraryError> {
    if bytes.len() > 768 {
        return Err(LibraryError::InvalidSource);
    }
    let mut text = String::with_capacity(1024);
    let mut pos = 0;
    let mut count = 0;
    while pos < bytes.len() {
        let lead = bytes[pos];
        pos += 1;
        let word = if lead < 128 {
            u32::from(lead)
        } else if lead < 0x82 {
            let low = *bytes.get(pos).ok_or(LibraryError::InvalidSource)?;
            pos += 1;
            (u32::from(lead - 0x80) << 8) | u32::from(low)
        } else {
            let tail = bytes.get(pos..pos + 2).ok_or(LibraryError::InvalidSource)?;
            pos += 2;
            512 + ((u32::from(lead - 0x82) << 16) | (u32::from(tail[0]) << 8) | u32::from(tail[1]))
        };
        let ch = char::from_u32(word / 4)
            .filter(|ch| *ch != '\0')
            .ok_or(LibraryError::InvalidSource)?;
        let kind = word % 4;
        let length = if kind == 1 || kind == 2 {
            let run = *bytes.get(pos).ok_or(LibraryError::InvalidSource)?;
            pos += 1;
            if run == 255 {
                return Err(LibraryError::InvalidSource);
            }
            usize::from(if kind == 2 { 254 - run } else { run }) + 2
        } else {
            1
        };
        count += length;
        if count > 256 {
            return Err(LibraryError::InvalidSource);
        }
        for _ in 0..length {
            text.push(ch);
        }
    }
    if ordered(&text) != bytes {
        return Err(LibraryError::InvalidSource);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn date_blob_streaming_preserves_keys_and_rejects_complete_invalid_payloads() {
        let c = Connection::open_in_memory().unwrap();
        register(&c).unwrap();
        let mut inputs = vec![vec![], b"AABaa".to_vec(), encode("2026-11-09")];
        for ch in [
            '\u{1}',
            '\u{1f}',
            ' ',
            '\u{7f}',
            '\u{80}',
            '音',
            '😀',
            '\u{10ffff}',
        ] {
            for length in [1, 2, 3, 255, 256] {
                for tail in ["", "A", "b", "音", "😀"] {
                    inputs.push(encode(&format!("{}{tail}", ch.to_string().repeat(length))));
                }
            }
        }
        // Includes valid prefixes with malformed tails and noncanonical scalar
        // spellings, which must retain the old decoder's complete validation.
        inputs.extend([
            vec![0],
            vec![b'a', 0],
            vec![0x80],
            vec![0x80, 0, 1],
            vec![0x80, 0xd8, 0],
            vec![0x91, 0, 0],
            vec![b'a'; 257],
            vec![b'a'; 769],
        ]);
        let mut random = 19u32;
        for length in 0..32 {
            for _ in 0..128 {
                inputs.push(
                    (0..length)
                        .map(|_| {
                            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                            (random >> 24) as u8
                        })
                        .collect(),
                );
            }
        }
        for bytes in inputs {
            let expected = decode(&bytes).map(|text| ordered(&text));
            let direct = ordered_blob(&bytes);
            let sql = c.query_row("SELECT kouphonic_order_blob(?1)", [&bytes], |r| {
                r.get::<_, Vec<u8>>(0)
            });
            match expected {
                Ok(key) => {
                    assert_eq!(direct.unwrap(), key, "{bytes:?}");
                    assert_eq!(sql.unwrap(), key, "{bytes:?}");
                }
                Err(_) => {
                    assert!(direct.is_err(), "{bytes:?}");
                    assert!(sql.is_err(), "{bytes:?}");
                }
            }
        }
    }
    #[test]
    fn compressed_expansion_and_noncanonical_inputs_keep_exact_bounds() {
        let text = "😀".repeat(256);
        let key = ordered(&text);
        assert_eq!(key.len(), 4);
        let decoded = decode_ordered(&key).unwrap();
        assert_eq!(decoded, text);
        assert_eq!(decoded.len(), 1024);
        // A small scalar in the two-byte alternative spelling must not
        // become a canonical key; 257 compressed scalars exceed scratch bounds.
        assert!(decode_ordered(&[0x80, 4]).is_err());
        let mut overflow = key;
        overflow.extend_from_slice(&ordered("b"));
        assert!(decode_ordered(&overflow).is_err());
        assert!(decode_ordered(&[0x91, 0xff, 0xff]).is_err());
        assert_eq!(decode(&encode("A\0😀")).unwrap(), "a");
    }
    #[test]
    fn parity_table_r2_run_keys_exact_order_prefix_roundtrip_and_bounds() {
        let mut texts = vec![
            String::new(),
            "A\0ignored".into(),
            "AA".into(),
            "aB".into(),
            "a@".into(),
        ];
        for ch in ['\u{1}', 'a', '\u{7f}', '\u{80}', '音', '😀', '\u{10ffff}'] {
            for count in [1, 2, 3, 4, 127, 128, 255, 256, 300] {
                for tail in ["", "b", "A", "音", "😀"] {
                    texts.push(format!("{}{tail}", ch.to_string().repeat(count)));
                }
            }
        }
        let mut random = 41u32;
        for _ in 0..1000 {
            let mut text = String::new();
            for _ in 0..12 {
                random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                if let Some(ch) = char::from_u32(random % 0x110000).filter(|ch| *ch != '\0') {
                    text.push(ch);
                }
            }
            texts.push(text);
        }
        let folded = |text: &str| {
            text.chars()
                .take_while(|ch| *ch != '\0')
                .take(256)
                .map(|ch| ch.to_ascii_lowercase())
                .collect::<String>()
        };
        let mut oracle = texts.iter().map(|s| folded(s)).collect::<Vec<_>>();
        oracle.sort();
        texts.sort_by_key(|s| ordered(s));
        let actual = texts
            .iter()
            .map(|s| {
                let key = ordered(s);
                assert!(key.len() <= 768);
                assert_eq!(decode_ordered(&key).unwrap(), folded(s));
                decode_ordered(&key).unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, oracle);
        let unique = (0x10000..0x10100)
            .map(|n| char::from_u32(n).unwrap())
            .collect::<String>();
        assert_eq!(ordered(&unique).len(), 768);
        assert_eq!(ordered(&"😀".repeat(256)).len(), 4);
        for bad in [
            vec![0],
            vec![0xff],
            vec![0x80],
            vec![5, 255],
            vec![b'x'; 769],
        ] {
            assert!(decode_ordered(&bad).is_err());
        }
    }
    #[test]
    fn parity_table_r1_binary_keys_preserve_scalar_order_fold_and_exact_prefix() {
        let mut texts = vec![
            "".to_owned(),
            "A".into(),
            "a".into(),
            "aé".into(),
            "a😀".into(),
            "é".into(),
            "éa".into(),
            "音".into(),
            "😀".into(),
        ];
        for scalar in [1, 31, 127, 128, 255, 256, 65535, 65536, 0x10ffff] {
            texts.push(char::from_u32(scalar).unwrap().to_string());
        }
        let mut random = 17u32;
        for _ in 0..1000 {
            let mut text = String::new();
            for _ in 0..4 {
                random = random.wrapping_mul(1664525).wrapping_add(1013904223);
                if let Some(ch) = char::from_u32(random % 0x110000)
                    && ch != '\0'
                {
                    text.push(ch);
                }
            }
            texts.push(text);
        }
        let mut oracle = texts
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect::<Vec<_>>();
        oracle.sort();
        texts.sort_by_key(|s| encode(s));
        assert_eq!(
            texts
                .iter()
                .map(|s| decode(&encode(s)).unwrap())
                .collect::<Vec<_>>(),
            oracle
        );
        assert_eq!(encode("A\0ignored"), encode("a"));
        let c = Connection::open_in_memory().unwrap();
        register(&c).unwrap();
        for text in ["A\0ignored", "ÄÉ音😀", "ABCé😀", ""] {
            let old: String = c
                .query_row("SELECT lower(substr(?1,1,256))", [text], |r| r.get(0))
                .unwrap();
            let key: Vec<u8> = c
                .query_row("SELECT kouphonic_key(?1)", [text], |r| r.get(0))
                .unwrap();
            assert_eq!(decode(&key).unwrap(), old);
        }
        let long = "😀".repeat(300);
        let key = encode(&long);
        assert_eq!(key.len(), 768);
        assert_eq!(decode(&key).unwrap(), "😀".repeat(256));
        for invalid in [
            vec![0x80],
            vec![0x80, 0, 1],
            vec![0x91, 0, 0],
            vec![0x80, 0xd8, 0],
            vec![0],
            vec![b'a'; 257],
        ] {
            assert!(decode(&invalid).is_err());
        }
    }
}
