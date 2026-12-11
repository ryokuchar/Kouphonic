//! Count bounded encoded bytes before allocating their retained exact backing.
use super::{MAX_SETTINGS_BYTES, invalid};
use serde::Serialize;
use std::io::{self, Write};

struct Count(usize);
impl Write for Count {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_SETTINGS_BYTES - self.0 {
            return Err(invalid("Settings payload exceeds its byte limit"));
        }
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode(value: &impl Serialize, writer: &mut impl Write) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *writer, value)
        .map_err(|error| invalid(error.to_string()))?;
    writer.write_all(b"\n")
}

pub(super) fn document(value: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut count = Count(0);
    encode(value, &mut count)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(count.0)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    if bytes.capacity() != count.0 {
        return Err(io::Error::from(io::ErrorKind::OutOfMemory));
    }
    bytes.resize(count.0, 0);
    // A fixed slice also refuses any unexpectedly larger second serialization;
    // neither pass can grow beyond its admitted encoded extent.
    let mut output = io::Cursor::new(bytes.as_mut_slice());
    encode(value, &mut output)?;
    if output.position() != count.0 as u64 {
        return Err(invalid("Settings encoded extent changed between passes"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_encoded_capacity_preserves_unicode_escapes_and_newline() {
        for value in ["", "曲🎼é", "\"\\\n\r\t\u{0000}"] {
            let actual = document(&value).unwrap();
            let mut expected = serde_json::to_vec_pretty(value).unwrap();
            expected.push(b'\n');
            assert_eq!(actual, expected);
            assert_eq!(actual.capacity(), expected.len());
        }
    }

    #[test]
    fn full_encoded_limit_includes_escaping_quotes_and_final_newline() {
        for value in [
            "a".repeat(MAX_SETTINGS_BYTES - 3),
            "\n".repeat((MAX_SETTINGS_BYTES - 3) / 2) + "a",
        ] {
            let bytes = document(&value).unwrap();
            assert_eq!(bytes.len(), MAX_SETTINGS_BYTES);
            assert_eq!(bytes.capacity(), bytes.len());
            assert_eq!(serde_json::from_slice::<String>(&bytes).unwrap(), value);
            assert!(document(&(value + "a")).is_err());
        }
    }

    #[test]
    fn changed_second_pass_extent_fails_without_growing_storage() {
        struct Changing(std::cell::Cell<bool>, bool);
        impl Serialize for Changing {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let second = self.0.replace(true);
                serializer.serialize_str(if second == self.1 { "longer" } else { "x" })
            }
        }
        for growing in [true, false] {
            assert!(document(&Changing(std::cell::Cell::new(false), growing)).is_err());
        }
    }
}
