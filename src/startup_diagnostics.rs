//! Best-effort startup reporting must not prevent the visible error or exit.
use std::{
    fmt,
    io::{self, Write},
};

#[cfg(not(test))]
pub(crate) fn stderr(message: fmt::Arguments<'_>) {
    write_message(&mut io::stderr().lock(), message);
}

fn write_message(out: &mut impl Write, message: fmt::Arguments<'_>) {
    // In a GUI launch stderr may be absent or its redirected consumer may have
    // exited. Preserve the diagnostic when writable; leave failure presentation
    // and the intended exit status to the startup owner if writing fails.
    let _ = out.write_fmt(format_args!("{message}\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_complete_unicode_error_and_one_newline() {
        let mut out = Vec::new();
        let detail = "Cannot open D:\\曲\\é.wav: denied";
        write_message(&mut out, format_args!("Kouphonic: {detail}"));
        assert_eq!(out, format!("Kouphonic: {detail}\n").as_bytes());
    }

    #[test]
    fn broken_stderr_does_not_interrupt_startup_owner() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        write_message(
            &mut Broken,
            format_args!("Kouphonic: generated startup error"),
        );
        // Reaching this point lets the original owner show its dialog and exit.
    }

    #[test]
    fn zero_write_does_not_interrupt_startup_owner() {
        write_message(
            &mut &mut [][..],
            format_args!("Kouphonic: generated startup error"),
        );
    }

    #[test]
    fn interrupted_and_short_writes_preserve_exact_diagnostic() {
        struct Short {
            first: bool,
            bytes: Vec<u8>,
        }
        impl Write for Short {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.first {
                    self.first = false;
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let count = bytes.len().min(2);
                self.bytes.extend_from_slice(&bytes[..count]);
                Ok(count)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut out = Short {
            first: true,
            bytes: Vec::new(),
        };
        write_message(&mut out, format_args!("Kouphonic: {} ({})", "曲", 2));
        assert_eq!(out.bytes, "Kouphonic: 曲 (2)\n".as_bytes());
    }
}
