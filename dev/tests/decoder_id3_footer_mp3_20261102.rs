// SPDX-License-Identifier: GPL-3.0-only
// Actual core MP3 reads; reference PCM remains the original mpg123 oracle.
use super::*;

struct FooterSource {
    inner: Tagged,
    footer: [u8; 10],
    body: Vec<u8>,
}
impl FooterSource {
    fn new(payload: Arc<Vec<u8>>, revision: u8, body: u32) -> (Self, Calls) {
        assert!(body >= 12); // complete TIT2 header, UTF-8 encoding byte and text
        let (mut inner, calls) = tagged(payload, body + 20, 4, 0x10);
        // tagged() accepts total prefix, while the ID3 size excludes its footer.
        for i in 0..4 {
            inner.header[9 - i] = ((body >> (i * 7)) & 127) as u8;
        }
        inner.header[4] = revision;
        let mut footer = inner.header;
        footer[..3].copy_from_slice(b"3DI");
        let mut frame = vec![b'A'; body as usize];
        frame[..4].copy_from_slice(b"TIT2");
        frame[4..8].fill(0);
        let size = body - 10;
        for i in 0..4 {
            frame[7 - i] = ((size >> (i * 7)) & 127) as u8;
        }
        frame[8..10].fill(0);
        frame[10] = 3;
        (
            Self {
                inner,
                footer,
                body: frame,
            },
            calls,
        )
    }
}
impl AdmittedSource for FooterSource {
    fn identity(&self) -> SourceIdentity {
        self.inner.identity()
    }
    fn byte_len(&self) -> u64 {
        self.inner.byte_len()
    }
    fn read_exact_at(&mut self, at: u64, out: &mut [u8], c: &Cancellation) -> io::Result<()> {
        let footer_at = self.inner.end - 10;
        self.inner.calls.lock().unwrap().push((at, out.len()));
        if let Some((from, canceled)) = self.inner.failure
            && at >= from
            && self.inner.armed.load(std::sync::atomic::Ordering::Acquire)
        {
            if canceled {
                c.request();
                return c.check();
            }
            return Err(io::Error::from_raw_os_error(5));
        }
        c.check()?;
        let end = at
            .checked_add(out.len() as u64)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        if end > self.byte_len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        for (i, b) in out.iter_mut().enumerate() {
            let pos = at + i as u64;
            *b = if pos < 10 {
                self.inner.header[pos as usize]
            } else if (footer_at..self.inner.end).contains(&pos) {
                self.footer[(pos - footer_at) as usize]
            } else if pos >= self.inner.end {
                self.inner.payload[(pos - self.inner.end) as usize]
            } else {
                self.body[(pos - 10) as usize]
            };
        }
        Ok(())
    }
}
fn bounded(calls: &Calls, body: u32) {
    let footer = u64::from(body) + 10;
    for &(at, n) in calls.lock().unwrap().iter() {
        assert!(n <= MAX_READ_BYTES);
        assert!(
            at + n as u64 <= 10
                || (at >= footer && at + n as u64 <= footer + 10)
                || at >= footer + 10
        );
    }
}

#[test]
fn d39_real_mp3_footer_revisions_independent_pcm_trim_count_seek_eof() {
    let mut cases = 0;
    let mut legs = 0;
    for name in ["mp3-cbr", "mp3-mpeg2", "mp3-mpeg25", "mp3-unknown"] {
        let (encoded, oracle) = fixture(name);
        for revision in [0, 1, 254] {
            for body in [15, 65550] {
                let (source, calls) = FooterSource::new(encoded.clone(), revision, body);
                let probe = crate::probe(Box::new(source), Cancellation::default()).unwrap();
                bounded(&calls, body);
                let (source, calls) = FooterSource::new(encoded.clone(), revision, body);
                let mut d =
                    Decoder::open(Box::new(source), Cancellation::default(), segment()).unwrap();
                assert_eq!(d.spec(), &probe.stream);
                suffix(&mut d, &oracle, 0);
                legs += 1;
                let total = (oracle.len() / d.spec().channels) as u64;
                for target in [0, 1, 575, total - 1, total] {
                    let old = d.segment();
                    d.seek(old, target, old.decode_generation + 1).unwrap();
                    suffix(&mut d, &oracle, target);
                    legs += 1;
                }
                bounded(&calls, body);
                cases += 1;
            }
        }
    }
    assert_eq!((cases, legs), (24, 144));
    println!(
        "D39_MP3 cases={cases} original_reference_suffix_EOF_legs={legs} no_opaque_body_reads=true exact_header10_footer10=true"
    );
}

#[test]
fn d39_mp3_footer_actual_read_io_cancel_and_malformed_are_not_profile_fallback() {
    let (encoded, oracle) = fixture("mp3-cbr");
    let mut failures = 0;
    for canceled in [false, true] {
        let (mut source, calls) = FooterSource::new(encoded.clone(), 1, 65550);
        source.inner.failure = Some((source.inner.end - 10, canceled));
        source
            .inner
            .armed
            .store(true, std::sync::atomic::Ordering::Release);
        let error = crate::probe(Box::new(source), Cancellation::default()).unwrap_err();
        assert!(if canceled {
            matches!(error, Error::Canceled)
        } else {
            matches!(error,Error::Io(e) if e.raw_os_error()==Some(5))
        });
        bounded(&calls, 65550);
        failures += 1;
        let (mut source, calls) = FooterSource::new(encoded.clone(), 1, 65550);
        source.inner.failure = Some((source.inner.end - 10, canceled));
        let armed = source.inner.armed.clone();
        let mut d = Decoder::open(Box::new(source), Cancellation::default(), segment()).unwrap();
        suffix(&mut d, &oracle, 0);
        let old = d.segment();
        let cursor = d.position();
        armed.store(true, std::sync::atomic::Ordering::Release);
        let error = d.seek(old, 0, old.decode_generation + 1).unwrap_err();
        assert!(if canceled {
            matches!(error, Error::Canceled)
        } else {
            matches!(error,Error::Io(e) if e.raw_os_error()==Some(5))
        });
        let count = calls.lock().unwrap().len();
        let mut data = [123.0; 4];
        assert!(matches!(
            d.read(old, Output::F32(&mut data)),
            Err(Error::Failed)
        ));
        assert_eq!(data, [123.0; 4]);
        assert_eq!((d.segment(), d.position()), (old, cursor));
        assert_eq!(calls.lock().unwrap().len(), count);
        failures += 1;
    }
    for i in 0..10 {
        let (mut source, _) = FooterSource::new(encoded.clone(), 254, 15);
        source.footer[i] ^= 1;
        assert!(matches!(
            crate::probe(Box::new(source), Cancellation::default()),
            Err(Error::Invalid(_))
        ));
        failures += 1;
    }
    println!(
        "D39_MP3_FAILURE cases={failures} real_footer_IO_cancel_and_all10_malformed_fields=true seek_publication_atomic=true"
    );
}
