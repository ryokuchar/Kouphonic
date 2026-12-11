use crate::*;
use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::{Arc, Mutex},
};
use symphonia::core::io::MediaSource;

#[derive(Default)]
pub(crate) struct Meter {
    pub remaining: u64,
    pub fault: Option<Error>,
    pub bytes: u64,
    pub max_read: usize,
}
pub(crate) type SharedMeter = Arc<Mutex<Meter>>;

/// A completed source error is authoritative. Interrupted denotes cancellation
/// only with a requested token; successful completion still observes cancellation.
pub(crate) fn complete_read(result: io::Result<()>, cancel: &Cancellation) -> Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::Interrupted && cancel.is_requested() => {
            Err(Error::Canceled)
        }
        Err(e) => Err(Error::Io(e)),
        Ok(()) => cancel.check().map_err(|_| Error::Canceled),
    }
}

/// Demuxers may replace a source failure with a generic error or even EOF.
/// Recover its retained cause first, then honor returned errors before a flag.
pub(crate) fn complete<T>(
    meter: &SharedMeter,
    cancel: &Cancellation,
    result: Result<T>,
) -> Result<T> {
    if let Some(e) = meter.lock().expect("private meter").fault.take() {
        return Err(e);
    }
    let value = result?;
    cancel.check().map_err(|_| Error::Canceled)?;
    Ok(value)
}

/// One checked virtual header plus one unchanged source audio range. This
/// removes metadata allocation/index growth from the decoding dependency.
pub(crate) struct View {
    pub source: Box<dyn AdmittedSource>,
    pub cancel: Cancellation,
    pub header: Vec<u8>,
    pub audio_offset: u64,
    pub audio_len: u64,
    pub pos: u64,
    pub meter: SharedMeter,
}
impl View {
    fn len(&self) -> u64 {
        self.header.len() as u64 + self.audio_len
    }
    fn fail(&self, error: Error) -> io::Error {
        self.meter
            .lock()
            .expect("private meter")
            .fault
            .get_or_insert(error);
        // Do not return Interrupted: std read_exact may automatically retry it.
        io::Error::other("Admitted source read failed; original cause retained")
    }
}
impl Read for View {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        if self.cancel.is_requested() {
            return Err(self.fail(Error::Canceled));
        }
        if dst.is_empty() || self.pos == self.len() {
            return Ok(0);
        }
        let n = (dst.len() as u64)
            .min(MAX_READ_BYTES as u64)
            .min(self.len() - self.pos) as usize;
        {
            let mut meter = self.meter.lock().expect("private meter");
            if meter.fault.is_some() {
                return Err(io::Error::other("Source owner failed"));
            }
            if meter.remaining < n as u64 {
                drop(meter);
                return Err(self.fail(Error::Limit("source operation read budget")));
            }
            meter.remaining -= n as u64;
            meter.bytes += n as u64;
            meter.max_read = meter.max_read.max(n);
        }
        let h = self.header.len() as u64;
        let prefix = if self.pos < h {
            n.min((h - self.pos) as usize)
        } else {
            0
        };
        if prefix > 0 {
            dst[..prefix]
                .copy_from_slice(&self.header[self.pos as usize..self.pos as usize + prefix]);
        }
        if prefix < n {
            let offset = self.audio_offset + self.pos + prefix as u64 - h;
            let result = self
                .source
                .read_exact_at(offset, &mut dst[prefix..n], &self.cancel);
            if let Err(e) = complete_read(result, &self.cancel) {
                return Err(self.fail(e));
            }
        }
        if self.cancel.is_requested() {
            return Err(self.fail(Error::Canceled));
        }
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for View {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        if self.cancel.is_requested() {
            return Err(self.fail(Error::Canceled));
        }
        let pos = match from {
            SeekFrom::Start(v) => i128::from(v),
            SeekFrom::End(v) => i128::from(self.len()) + i128::from(v),
            SeekFrom::Current(v) => i128::from(self.pos) + i128::from(v),
        };
        if pos < 0 || pos > i128::from(self.len()) {
            return Err(self.fail(Error::Invalid("source seek range")));
        }
        self.pos = pos as u64;
        Ok(self.pos)
    }
}
impl MediaSource for View {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len())
    }
}

#[cfg(test)]
#[path = "../../../dev/tests/decoder_source_boundary.rs"]
mod boundary_tests;
