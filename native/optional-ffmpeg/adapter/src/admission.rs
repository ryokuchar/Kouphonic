//! Bounded structural admission, not a replacement codec/container decoder.
//! Every byte comes from the same admitted callback lease. Unsupported syntax
//! is refused before PCM; FFmpeg still owns actual stream and codec inspection.
use crate::decode::Fault;
use kouphonic_ffmpeg_abi::*;
use std::sync::atomic::{AtomicBool, Ordering};
type Result<T> = std::result::Result<T, Fault>;
#[derive(Default)]
pub struct Mp4 {
    movie_scale: u32,
    tracks: Tracks,
    pub opus_recognition_cost: (u64, u32),
}
#[derive(Clone, Copy)]
enum Edit {
    Single {
        duration: u64,
        media: u64,
    },
    Leading {
        empty: u64,
        duration: u64,
        media: u64,
    },
    // Known, structurally checked grammar outside the selected-track profile.
    Unsupported,
}
#[derive(Clone, Copy, Default)]
struct Track {
    id: u32,
    scale: u32,
    edit: Option<Edit>,
}
// Fixed operation-stack summary, same checked 32-track traversal.
struct Tracks {
    entries: [Track; 32],
    len: usize,
}
impl Default for Tracks {
    fn default() -> Self {
        Self {
            entries: [Track::default(); 32],
            len: 0,
        }
    }
}
impl Tracks {
    #[cfg(test)]
    fn capacity(&self) -> usize {
        32
    }
    fn len(&self) -> usize {
        self.len
    }
    fn push(&mut self, value: Track) {
        self.entries[self.len] = value;
        self.len += 1;
    }
}
impl std::ops::Deref for Tracks {
    type Target = [Track];
    fn deref(&self) -> &[Track] {
        &self.entries[..self.len]
    }
}
impl std::ops::DerefMut for Tracks {
    fn deref_mut(&mut self) -> &mut [Track] {
        &mut self.entries[..self.len]
    }
}
#[cfg(test)]
impl<const N: usize> From<[Track; N]> for Tracks {
    fn from(entries: [Track; N]) -> Self {
        let mut t = Self::default();
        for e in entries {
            t.push(e);
        }
        t
    }
}
#[cfg(test)]
pub(crate) fn stack_layout() -> (usize, usize) {
    (size_of::<Mp4>(), size_of::<Reader<'static>>())
}
#[cfg(test)]
pub(crate) fn presentation_control_layout() -> (usize, usize) {
    (std::mem::size_of::<Track>(), std::mem::size_of::<Edit>())
}
impl Mp4 {
    pub fn media_scale(&self, id: i32) -> Result<u32> {
        Ok(self.selected(id)?.scale)
    }
    fn selected(&self, id: i32) -> Result<&Track> {
        self.tracks
            .iter()
            // The matched MOV reader stores the carrier's u32 bits in an int.
            // Preserve that representation, including the high half of IDs.
            .find(|t| t.id == id as u32)
            .ok_or_else(|| Fault::new(UNSUPPORTED, "Selected MP4 track identity"))
    }
    /// Only the selected carrier's explicit edit establishes AAC presentation
    /// extent. Generic demux duration (including mdhd/stts estimates) is not trim.
    #[cfg(test)]
    pub fn aac_total(&self, id: i32, rate: u32) -> Result<Option<u64>> {
        self.aac_presentation(id, rate).map(|p| p.map(|p| p.total))
    }
    pub fn aac_presentation(
        &self,
        id: i32,
        rate: u32,
    ) -> Result<Option<crate::mp4_presentation::Aac>> {
        let track = self.selected(id)?;
        let (empty, duration, media) = match track.edit {
            None => return Ok(None),
            Some(Edit::Single { duration, media }) => (0, duration, media),
            Some(Edit::Leading {
                empty,
                duration,
                media,
            }) => (empty, duration, media),
            Some(Edit::Unsupported) => {
                return Err(Fault::new(UNSUPPORTED, "Selected AAC edit profile"));
            }
        };
        crate::mp4_presentation::aac(empty, duration, media, self.movie_scale, track.scale, rate)
            .map(Some)
    }
    pub fn alac(&self, id: i32) -> Result<()> {
        match self.selected(id)?.edit {
            None | Some(Edit::Single { media: 0, .. }) => Ok(()),
            _ => Err(Fault::new(UNSUPPORTED, "Selected ALAC edit profile")),
        }
    }
    pub fn alac_presentation(
        &self,
        id: i32,
        cookie: &[u8],
        facts: crate::mp4_presentation::AlacFacts,
    ) -> Result<Option<crate::mp4_presentation::Alac>> {
        let track = self.selected(id)?;
        match track.edit {
            None => Ok(None),
            Some(Edit::Single { duration, media: 0 }) => crate::mp4_presentation::Alac::new(
                duration,
                self.movie_scale,
                track.scale,
                id as u32,
                cookie,
                facts,
            )
            .map(Some),
            _ => Err(Fault::new(UNSUPPORTED, "Selected ALAC edit profile")),
        }
    }
}

struct Reader<'a> {
    source: Source,
    cancel: &'a AtomicBool,
    work: usize,
    requests: u32,
    atoms: usize,
    mp4: Mp4,
}
impl Reader<'_> {
    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<()> {
        if offset
            .checked_add(out.len() as u64)
            .is_none_or(|n| n > self.source.length)
        {
            return Err(Fault::new(INVALID, "Truncated container structure"));
        }
        self.work = self
            .work
            .checked_add(out.len())
            .ok_or_else(|| Fault::new(LIMIT, "Admission overflow"))?;
        if self.work > 256 * 1024 {
            return Err(Fault::new(LIMIT, "Admission byte budget"));
        }
        let mut done = 0;
        while done < out.len() {
            if self.requests >= 65536 {
                return Err(Fault::new(LIMIT, "Admission request budget"));
            }
            self.requests += 1;
            if self.cancel.load(Ordering::Acquire) {
                return Err(Fault::new(CANCELED, "Canceled"));
            }
            let mut actual = 0;
            let mut cause = 0;
            let cap = (out.len() - done).min(32768) as u32;
            let status = unsafe {
                (self.source.read_at.unwrap())(
                    self.source.context,
                    offset + done as u64,
                    out.as_mut_ptr().add(done),
                    cap,
                    &mut actual,
                    &mut cause,
                )
            };
            if actual > cap || (status == OK && actual == 0) || (status != OK && actual != 0) {
                return Err(Fault::new(INTERNAL, "Invalid admission read result"));
            }
            if status != OK {
                return Err(Fault {
                    status: if status == CANCELED { CANCELED } else { IO },
                    cause,
                    native: 0,
                    message: "Admission source read",
                });
            }
            done += actual as usize;
        }
        Ok(())
    }
    fn atoms(&mut self, mut pos: u64, end: u64, depth: u32, track: Option<usize>) -> Result<()> {
        if depth > 5 {
            return Err(Fault::new(LIMIT, "Atom nesting"));
        }
        while pos < end {
            self.atoms += 1;
            if self.atoms > 4096 {
                return Err(Fault::new(LIMIT, "Atom count"));
            }
            let mut head = [0; 16];
            self.read(pos, &mut head[..8])?;
            let mut size = u64::from(u32::from_be_bytes(head[..4].try_into().unwrap()));
            let header = if size == 1 {
                self.read(pos + 8, &mut head[8..])?;
                size = u64::from_be_bytes(head[8..].try_into().unwrap());
                16
            } else {
                8
            };
            if size == 0 {
                size = end - pos;
            }
            let next = pos
                .checked_add(size)
                .filter(|n| *n <= end && size >= header)
                .ok_or_else(|| Fault::new(INVALID, "Atom extent"))?;
            let body = pos + header;
            match &head[4..8] {
                b"moof" | b"mvex" | b"cmov" => {
                    return Err(Fault::new(
                        UNSUPPORTED,
                        "Fragmented/compressed MP4 unsupported",
                    ));
                }
                b"trak" => {
                    if self.mp4.tracks.len() >= 32 {
                        return Err(Fault::new(LIMIT, "MP4 track count"));
                    }
                    let index = self.mp4.tracks.len();
                    self.mp4.tracks.push(Track::default());
                    self.atoms(body, next, depth + 1, Some(index))?;
                    let id = self.mp4.tracks[index].id;
                    if id == 0 || self.mp4.tracks[..index].iter().any(|t| t.id == id) {
                        return Err(Fault::new(INVALID, "Duplicate/missing MP4 track ID"));
                    }
                }
                b"moov" | b"edts" | b"mdia" | b"minf" | b"dinf" | b"stbl" => {
                    self.atoms(body, next, depth + 1, track)?
                }
                b"stsd" => {
                    if track.is_none() || next - body < 8 {
                        return Err(Fault::new(INVALID, "MP4 sample description context/extent"));
                    }
                    let mut entry = [0; 8];
                    self.read(body, &mut entry)?;
                    let count = u32::from_be_bytes(entry[4..8].try_into().unwrap());
                    // Matched MOV allocates two arrays at this cardinality and
                    // has a 1024-entry implementation ceiling. Legal excess is
                    // a resource refusal, not a malformed-grammar assertion.
                    if count > 1024 || count as usize > 4096 - self.atoms {
                        return Err(Fault::new(LIMIT, "MP4 sample description atom work"));
                    }
                    let mut at = body + 8;
                    for _ in 0..count {
                        if next - at < 8 {
                            return Err(Fault::new(INVALID, "MP4 sample entry extent"));
                        }
                        self.read(at, &mut entry)?;
                        self.atoms += 1;
                        let size = u64::from(u32::from_be_bytes(entry[..4].try_into().unwrap()));
                        at = at
                            .checked_add(size)
                            .filter(|n| size >= 16 && *n <= next)
                            .ok_or_else(|| Fault::new(INVALID, "MP4 sample entry extent"))?;
                    }
                    if at != next {
                        return Err(Fault::new(INVALID, "MP4 sample description count/extent"));
                    }
                }
                b"mvhd" | b"tkhd" | b"mdhd" => {
                    let mut data = [0; 24];
                    if next - body < 4 {
                        return Err(Fault::new(INVALID, "MP4 header extent"));
                    }
                    self.read(body, &mut data[..4])?;
                    let offset = match data[0] {
                        0 => 12,
                        1 => 20,
                        _ => return Err(Fault::new(UNSUPPORTED, "MP4 header version")),
                    };
                    if next - body < (offset + 4) as u64 {
                        return Err(Fault::new(INVALID, "MP4 header extent"));
                    }
                    self.read(body, &mut data[..offset + 4])?;
                    let value = u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap());
                    let dest = match &head[4..8] {
                        b"mvhd" => &mut self.mp4.movie_scale,
                        b"tkhd" => {
                            &mut self.mp4.tracks[track
                                .ok_or_else(|| Fault::new(INVALID, "Track header context"))?]
                            .id
                        }
                        _ => {
                            &mut self.mp4.tracks[track
                                .ok_or_else(|| Fault::new(INVALID, "Media header context"))?]
                            .scale
                        }
                    };
                    if *dest != 0 || value == 0 {
                        return Err(Fault::new(INVALID, "Duplicate/zero MP4 header value"));
                    }
                    *dest = value;
                }
                b"elst" => {
                    let index = track.ok_or_else(|| Fault::new(INVALID, "Edit track context"))?;
                    if self.mp4.tracks[index].edit.is_some() {
                        return Err(Fault::new(INVALID, "Duplicate MP4 edit"));
                    }
                    let mut edit = [0; 20];
                    if next - body < 8 {
                        return Err(Fault::new(INVALID, "Edit extent"));
                    }
                    self.read(body, &mut edit[..8])?;
                    let stride = match edit[0] {
                        0 => 12u64,
                        1 => 20,
                        _ => return Err(Fault::new(UNSUPPORTED, "Unknown MP4 edit version")),
                    };
                    if edit[1..4] != [0; 3] {
                        return Err(Fault::new(UNSUPPORTED, "Unknown MP4 edit flags"));
                    }
                    let count = u32::from_be_bytes(edit[4..8].try_into().unwrap());
                    let entries = u64::from(count)
                        .checked_mul(stride)
                        .and_then(|n| n.checked_add(8))
                        .ok_or_else(|| Fault::new(INVALID, "Edit entry extent"))?;
                    if next - body != entries {
                        return Err(Fault::new(INVALID, "Edit entry extent"));
                    }
                    let mut disposition = Edit::Unsupported;
                    let mut leading = None;
                    for entry in 0..count {
                        self.read(
                            body + 8 + u64::from(entry) * stride,
                            &mut edit[..stride as usize],
                        )?;
                        let (duration, media, rate) = if stride == 12 {
                            (
                                u64::from(u32::from_be_bytes(edit[..4].try_into().unwrap())),
                                i64::from(i32::from_be_bytes(edit[4..8].try_into().unwrap())),
                                &edit[8..12],
                            )
                        } else {
                            (
                                u64::from_be_bytes(edit[..8].try_into().unwrap()),
                                i64::from_be_bytes(edit[8..16].try_into().unwrap()),
                                &edit[16..20],
                            )
                        };
                        if media < -1 {
                            return Err(Fault::new(INVALID, "Invalid MP4 edit media time"));
                        }
                        if count == 2 && entry == 0 && media == -1 && rate == [0, 1, 0, 0] {
                            leading = Some(duration);
                        }
                        if count == 2
                            && entry == 1
                            && media >= 0
                            && rate == [0, 1, 0, 0]
                            && let Some(empty) = leading
                        {
                            disposition = Edit::Leading {
                                empty,
                                duration,
                                media: media as u64,
                            };
                        }
                        if count == 1 && media >= 0 && rate == [0, 1, 0, 0] {
                            disposition = Edit::Single {
                                duration,
                                media: media as u64,
                            };
                        }
                    }
                    self.mp4.tracks[index].edit = Some(disposition);
                }
                b"dref" => {
                    let mut dref = [0; 20];
                    if next - body != 20 {
                        return Err(Fault::new(
                            UNSUPPORTED,
                            "External/multiple media references",
                        ));
                    }
                    self.read(body, &mut dref)?;
                    if dref[..8] != [0, 0, 0, 0, 0, 0, 0, 1]
                        || dref[8..12] != [0, 0, 0, 12]
                        || &dref[12..16] != b"url "
                        || dref[16..] != [0, 0, 0, 1]
                    {
                        return Err(Fault::new(UNSUPPORTED, "External media reference"));
                    }
                }
                _ => {}
            }
            pos = next;
        }
        Ok(())
    }
}
pub struct AdtsBootstrap {
    pub bytes: [u8; 7],
    pub requests: u32,
    pub work: u64,
    pub observation: crate::source_envelope::Observation,
}
type Inspection = (u32, Mp4, Option<AdtsBootstrap>);
/// Original callback work shared across the two serial large-edit constructors.
/// The parser retains its independent structural limits. This synchronous
/// wrapper exists only during inspection; no returned descriptor stores it.
struct OperationRead<'a> {
    source: Source,
    cancel: &'a AtomicBool,
    work: &'a mut u64,
    requests: &'a mut u32,
    failure: Option<Fault>,
}
unsafe extern "C" fn operation_read(
    opaque: *mut std::ffi::c_void,
    offset: u64,
    out: *mut u8,
    cap: u32,
    actual: *mut u32,
    cause: *mut u64,
) -> u32 {
    let state = unsafe { &mut *opaque.cast::<OperationRead<'_>>() };
    unsafe {
        *actual = 0;
        *cause = 0;
    }
    if state.failure.is_some() {
        return IO;
    }
    if state.cancel.load(Ordering::Acquire) {
        return CANCELED;
    }
    let remaining = (64u64 * 1024 * 1024).saturating_sub(*state.work);
    if remaining == 0 || *state.requests >= 65536 {
        state.failure = Some(Fault::new(LIMIT, "Constructor aggregate read budget"));
        return IO;
    }
    let cap = cap.min(remaining.min(u64::from(u32::MAX)) as u32);
    if cap == 0 {
        state.failure = Some(Fault::new(INTERNAL, "Invalid budgeted admission request"));
        return IO;
    }
    *state.requests += 1;
    let status = unsafe {
        (state.source.read_at.unwrap())(state.source.context, offset, out, cap, actual, cause)
    };
    let received = unsafe { *actual };
    if received > cap || (status == OK && received == 0) || (status != OK && received != 0) {
        state.failure = Some(Fault::new(INTERNAL, "Invalid budgeted admission result"));
        unsafe {
            *actual = 0;
            *cause = 0;
        }
        return IO;
    }
    if status == OK {
        *state.work += u64::from(received);
    }
    // Classify a completed I/O result before any concurrent cancellation.
    status
}
pub fn inspect_with_operation(
    source: Source,
    cancel: &AtomicBool,
    work: &mut u64,
    requests: &mut u32,
) -> Result<Inspection> {
    let mut state = OperationRead {
        source,
        cancel,
        work,
        requests,
        failure: None,
    };
    let guarded = Source {
        context: (&mut state as *mut OperationRead<'_>).cast(),
        read_at: Some(operation_read),
        ..source
    };
    let result = inspect(guarded, cancel);
    if let Some(failure) = state.failure {
        return Err(failure);
    }
    let (admitted, mut mp4, bootstrap) = result?;
    if cancel.load(Ordering::Acquire) {
        return Err(Fault::new(CANCELED, "Canceled"));
    }
    if admitted == MP4 {
        mp4.opus_recognition_cost = (*state.work, *state.requests);
    }
    Ok((admitted, mp4, bootstrap))
}
#[cfg(test)]
pub(crate) fn operation_read_layout() -> usize {
    std::mem::size_of::<OperationRead<'_>>()
}

pub fn inspect(source: Source, cancel: &AtomicBool) -> Result<Inspection> {
    let mut r = Reader {
        source,
        cancel,
        work: 0,
        requests: 0,
        atoms: 0,
        mp4: Mp4::default(),
    };
    let mut h = [0; 32];
    if source.length < 4 {
        return Err(Fault::new(INVALID, "Short content signature"));
    }
    let first = source.length.min(7) as usize;
    r.read(0, &mut h[..first])?;
    if h.starts_with(b"ID3") {
        if source.length < 10 {
            return Err(Fault::new(INVALID, "Short ID3 envelope header"));
        }
        r.read(7, &mut h[7..10])?;
        let envelope = match crate::source_envelope::parse_header(&h[..10], source.length)
            .map_err(crate::decode::envelope_fault)?
        {
            crate::source_envelope::Acquisition::Verified(envelope) => envelope,
            crate::source_envelope::Acquisition::FooterRequired(pending) => {
                let mut footer = [0; 10];
                r.read(pending.footer_offset(), &mut footer)?;
                crate::source_envelope::verify_footer(pending, &footer)
                    .map_err(crate::decode::envelope_fault)?
            }
        };
        let mut bytes = [0; 7];
        r.read(envelope.audio_start(), &mut bytes)?;
        if bytes[0] != 0xff || bytes[1] & 0xf6 != 0xf0 {
            return Err(Fault::new(UNSUPPORTED, "ID3 optional source is not ADTS"));
        }
        return Ok((
            ADTS,
            r.mp4,
            Some(AdtsBootstrap {
                bytes,
                requests: r.requests,
                work: r.work as u64,
                observation: crate::source_envelope::Observation::id3(envelope, &bytes)
                    .map_err(crate::decode::envelope_fault)?,
            }),
        ));
    }
    if h[0] == 0xff && h[1] & 0xf6 == 0xf0 {
        if first != 7 {
            return Err(Fault::new(INVALID, "Short ADTS bootstrap"));
        }
        return Ok((
            ADTS,
            r.mp4,
            Some(AdtsBootstrap {
                bytes: h[..7].try_into().unwrap(),
                requests: r.requests,
                work: r.work as u64,
                observation: crate::source_envelope::Observation::raw(&h[..7], source.length)
                    .map_err(crate::decode::envelope_fault)?,
            }),
        ));
    }
    if source.length > 7 {
        r.read(7, &mut h[7..source.length.min(32) as usize])?;
    }
    if &h[..4] == b"fLaC" {
        return Ok((FLAC, r.mp4, None));
    }
    if &h[..4] == b"RIFF" && &h[8..12] == b"WAVE" {
        return Ok((WAV, r.mp4, None));
    }
    if &h[..4] == b"OggS" {
        r.mp4.opus_recognition_cost = (r.work as u64, r.requests);
        return Ok((OGG, r.mp4, None));
    }
    if &h[..4] == b"wvpk" {
        crate::wavpack::source_header(h, source.length)?;
        // Reuse the existing prefix-cost relay for WV as well as Ogg.
        r.mp4.opus_recognition_cost = (r.work as u64, r.requests);
        return Ok((WAVPACK, r.mp4, None));
    }
    if h[0] == 0xff && h[1] & 0xf6 == 0xf0 {
        return Err(Fault::new(INTERNAL, "ADTS bootstrap routing"));
    }
    // Leading skip is opaque BMFF padding, like free/wide. Recognition still
    // enters the same checked atom walk; native stream/codec admission follows.
    if matches!(
        &h[4..8],
        b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide"
    ) {
        r.atoms(0, source.length, 0, None)?;
        r.mp4.opus_recognition_cost = (r.work as u64, r.requests);
        return Ok((MP4, r.mp4, None));
    }
    Err(Fault::new(UNSUPPORTED, "Unrecognized admitted container"))
}
/// Authenticate the entire original identification page before any FFmpeg
/// demux/probing path can initialize an Opus codec. Scratch is dropped before
/// AVIO/format/codec acquisition; no complete page copy is retained natively.
pub fn opus_header(
    source: Source,
    owner: crate::backing::Owner,
) -> Result<(crate::opus_header::Header, u64, u32)> {
    opus_header_with_extent(source,owner).map(|(h,w,r,_)|(h,w,r))
}
pub(crate) fn opus_header_with_extent(source:Source,owner:crate::backing::Owner)->Result<(crate::opus_header::Header,u64,u32,u64)>{
    let mut r = Reader {
        source,
        cancel: owner.cancel,
        work: 0,
        requests: 0,
        atoms: 0,
        mp4: Mp4::default(),
    };
    let mut proof = crate::opus_header::FirstPage::default();
    let mut scratch =
        crate::backing::Backing::new([0u8; 32768], owner, crate::backing::Site::Scratch)?;
    let mut at = 0;
    while proof.needed() != 0 {
        let n = proof.needed().min(scratch.len());
        r.read(at, &mut scratch[..n])?;
        proof
            .feed(&scratch[..n])
            .map_err(crate::decode::opus_fault)?;
        at += n as u64;
    }
    let header = proof.finish().map_err(crate::decode::opus_fault)?;
    header
        .admit_resources(crate::opus_header::STATE_LIMIT)
        .map_err(crate::decode::opus_fault)?;
    Ok((header, r.work as u64, r.requests,at))
}

pub use crate::wavpack::Packet as WavpackPacket;
#[cfg(test)]
pub use crate::wavpack::packet as wavpack_packet;

pub fn wavpack_header(
    source: Source,
    cancel: &AtomicBool,
) -> Result<(crate::wavpack::SourceFacts, u64, u32)> {
    let mut r = Reader {
        source,
        cancel,
        work: 0,
        requests: 0,
        atoms: 0,
        mp4: Mp4::default(),
    };
    let mut header = [0; 32];
    r.read(0, &mut header)?;
    let result = crate::wavpack::source_header(header, source.length)?;
    if cancel.load(Ordering::Acquire) {
        return Err(Fault::new(CANCELED, "Canceled"));
    }
    Ok((result, r.work as u64, r.requests))
}
/// Native demux skips zero-audio metadata blocks between selected packets.
/// Authenticate precisely that physical gap, never an omitted audio packet.
pub fn wavpack_gap(
    source: Source,
    cancel: &AtomicBool,
    mut at: u64,
    end: u64,
) -> Result<(u64, u32)> {
    if at > end || end > source.length {
        return Err(Fault::new(INVALID, "WV metadata gap extent"));
    }
    let mut r = Reader {
        source,
        cancel,
        work: 0,
        requests: 0,
        atoms: 0,
        mp4: Mp4::default(),
    };
    for _ in 0..4096 {
        if at == end {
            return Ok((r.work as u64, r.requests));
        }
        if end - at < 32 {
            return Err(Fault::new(INVALID, "WV short metadata gap header"));
        }
        let mut h = [0; 32];
        r.read(at, &mut h)?;
        if &h[..4] != b"wvpk"
            || !(0x402..=0x410).contains(&u16::from_le_bytes(h[8..10].try_into().unwrap()))
            || u32::from_le_bytes(h[20..24].try_into().unwrap()) != 0
        {
            return Err(Fault::new(INVALID, "WV skipped original audio/header"));
        }
        let size = u64::from(u32::from_le_bytes(h[4..8].try_into().unwrap())) + 8;
        at = at
            .checked_add(size)
            .filter(|n| size >= 32 && *n <= end)
            .ok_or_else(|| Fault::new(INVALID, "WV metadata gap block extent"))?;
    }
    if at == end {
        Ok((r.work as u64, r.requests))
    } else {
        Err(Fault::new(LIMIT, "WV metadata gap work"))
    }
}
/// Prove that actual native EOF did not hide a partial last group. Metadata
/// bodies are opaque; exact original physical descriptors delimit their tail.
pub fn wavpack_end(source: Source, cancel: &AtomicBool, mut at: u64) -> Result<(u64, u32)> {
    let mut r = Reader {
        source,
        cancel,
        work: 0,
        requests: 0,
        atoms: 0,
        mp4: Mp4::default(),
    };
    let mut end = source.length;
    if at > end {
        return Err(Fault::new(INVALID, "WV physical EOF anchor extent"));
    }
    if end - at >= 128 {
        let mut tag = [0; 3];
        r.read(end - 128, &mut tag)?;
        if &tag == b"TAG" {
            end -= 128;
        }
    }
    for _ in 0..4096 {
        if at == end {
            return Ok((r.work as u64, r.requests));
        }
        if at > end || end - at < 32 {
            return Err(Fault::new(INVALID, "WV incomplete physical tail"));
        }
        let mut header = [0; 32];
        r.read(at, &mut header)?;
        let mut footer = [0; 32];
        r.read(end - 32, &mut footer)?;
        if &footer[..8] == b"APETAGEX" {
            let word = |h: &[u8; 32], i| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
            let has_header = word(&footer, 20) & 0x80000000 != 0;
            let physical =
                u64::from(word(&footer, 12)).checked_add(if has_header { 32 } else { 0 });
            if physical == Some(end - at) {
                if !matches!(word(&footer, 8), 1000 | 2000)
                    || word(&footer, 12) < 32
                    || word(&footer, 20) & 0x20000000 != 0
                    || footer[24..] != [0; 8]
                    || has_header
                        && (&header[..8] != b"APETAGEX"
                            || header[8..20] != footer[8..20]
                            || word(&header, 20) != word(&footer, 20) | 0x20000000
                            || header[24..] != [0; 8])
                {
                    return Err(Fault::new(INVALID, "WV original APE tail extent"));
                }
                return Ok((r.work as u64, r.requests));
            }
        }
        if &header[..4] != b"wvpk"
            || u32::from_le_bytes(header[20..24].try_into().unwrap()) != 0
            || !(0x402..=0x410).contains(&u16::from_le_bytes(header[8..10].try_into().unwrap()))
        {
            return Err(Fault::new(INVALID, "WV unconsumed original audio/tail"));
        }
        let size = u64::from(u32::from_le_bytes(header[4..8].try_into().unwrap())) + 8;
        at = at
            .checked_add(size)
            .filter(|n| size >= 32 && *n <= end)
            .ok_or_else(|| Fault::new(INVALID, "WV trailing metadata block extent"))?;
    }
    if at == end {
        Ok((r.work as u64, r.requests))
    } else {
        Err(Fault::new(LIMIT, "WV metadata tail work"))
    }
}

/// Native FLAC's fixed-size, first STREAMINFO only. No encoded frame parser.
pub struct FlacHeader {
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
    pub total: u64,
    pub md5: [u8; 16],
    pub streaminfo: [u8; 34],
}
pub fn flac_header(source: Source, cancel: &AtomicBool) -> Result<FlacHeader> {
    let mut r = Reader {
        source,
        cancel,
        work: 0,
        requests: 0,
        atoms: 0,
        mp4: Mp4::default(),
    };
    let mut header = [0u8; 42];
    r.read(0, &mut header)?;
    if &header[..4] != b"fLaC" || header[4] & 0x7f != 0 || header[5..8] != [0, 0, 34] {
        return Err(Fault::new(INVALID, "Native FLAC STREAMINFO"));
    }
    let value = u64::from_be_bytes(header[18..26].try_into().unwrap());
    let rate = (value >> 44) as u32;
    let channels = ((value >> 41) & 7) as u32 + 1;
    let bits = ((value >> 36) & 31) as u32 + 1;
    if !(7350..=384000).contains(&rate) || !(4..=32).contains(&bits) {
        return Err(Fault::new(UNSUPPORTED, "FLAC header profile"));
    }
    Ok(FlacHeader {
        rate,
        channels,
        bits,
        total: value & 0xf_ffff_ffff,
        md5: header[26..42].try_into().unwrap(),
        streaminfo: header[8..42].try_into().unwrap(),
    })
}

#[cfg(test)]
#[cfg(any())] // Historical unavailable include_bytes fixture; baseline retained.
#[path = "../../../../dev/tests/r15-support/ffmpeg_mp4_skip_admission.rs"]
mod mp4_skip;

#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_mp4_selected_edits_20261102.rs"]
mod selected_edits;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_native_track_identity_uses_carrier_bits() {
        for id in [
            1,
            0x7fff_ffff,
            0x8000_0000,
            0x8000_0001,
            0xffff_fffe,
            u32::MAX,
        ] {
            let mut mp4 = Mp4 {
                movie_scale: 48000,
                tracks: Tracks::from([Track {
                    id,
                    scale: 48000,
                    edit: Some(Edit::Single {
                        duration: 32777,
                        media: 1024,
                    }),
                }]),
                ..Mp4::default()
            };
            assert_eq!(mp4.aac_total(id as i32, 48000).unwrap(), Some(32777));
            mp4.tracks[0].edit = None;
            assert_eq!(mp4.aac_total(id as i32, 48000).unwrap(), None);
        }
    }
    #[test]
    fn missing_track_identity_never_substitutes_another_track() {
        let mp4 = Mp4 {
            movie_scale: 48000,
            tracks: Tracks::from([
                Track {
                    id: 1,
                    scale: 48000,
                    edit: Some(Edit::Single {
                        duration: 32777,
                        media: 1024,
                    }),
                },
                Track {
                    id: 0x8000_0001,
                    scale: 48000,
                    edit: None,
                },
            ]),
            ..Mp4::default()
        };
        for missing in [0, 2, i32::MIN, -1] {
            assert_eq!(
                mp4.aac_total(missing, 48000).unwrap_err().status,
                UNSUPPORTED
            );
        }
        assert_eq!(mp4.aac_total(0x8000_0001u32 as i32, 48000).unwrap(), None);
    }
}

#[path="metadata_budget.rs"]
mod metadata_budget;
pub(crate) use metadata_budget::inspect as metadata_budget;
