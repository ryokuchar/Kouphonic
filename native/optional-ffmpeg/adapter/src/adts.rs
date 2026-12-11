//! Bounded ADTS framing, accepted raw-block ordinals and known front PCE facts.
//! No demuxer, resync, full AAC authentication, trim inference, I/O, allocation
//! or encoded history. Native decoding remains the sole payload decoder.
//! Integration must feed the original owned callback bytes before native use.

pub const MAX_CALLBACK: usize = 32 * 1024;
pub const MAX_FRAME: usize = 8191;
pub const SAMPLES_PER_FRAME: u64 = 1024;
pub const CODED_TIMEBASE_DEN: u32 = 28_224_000;

/// Constructed only from the checked LC header; channel identities follow the
/// explicit MPEG-2/4 configuration or parsed PCE, never a native count guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configuration {
    rate: u32,
    channels: u32,
    channel_configuration: u8,
    mpeg2: bool,
}
impl Configuration {
    pub fn rate(self) -> u32 {
        self.rate
    }
    pub fn channels(self) -> u32 {
        self.channels
    }
    pub fn speaker_mask(self) -> u64 {
        if self.channels == 1 { 4 } else { 3 }
    }
    pub fn frame_ticks(self) -> u64 {
        u64::from(CODED_TIMEBASE_DEN / self.rate) * SAMPLES_PER_FRAME
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Invalid,
    Unsupported,
    Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: Kind,
    pub message: &'static str,
}

const fn error(kind: Kind, message: &'static str) -> Error {
    Error { kind, message }
}

type Result<T> = std::result::Result<T, Error>;

// Legacy test scopes retain closed/open controls. Non-test gates are enabled
// in this held R263 successor; exact coherent runtime binding stays I-owned.
// Every candidate operation (including reconstruction) stays inside one serial
// test scope; unwinding restores the baseline gate before another test runs.
#[cfg(test)]
std::thread_local! {
    static CRC_CANDIDATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
#[cfg(test)]
pub(crate) fn with_crc_candidate_for_test<T>(f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CRC_CANDIDATE.set(false);
        }
    }
    CRC_CANDIDATE.with(|flag| assert!(!flag.replace(true)));
    let _reset = Reset;
    f()
}
fn crc_candidate_enabled() -> bool {
    #[cfg(test)]
    {
        CRC_CANDIDATE.get()
    }
    #[cfg(not(test))]
    {
        true
    }
}

/// Serial logical-offset-zero proof. Raw blocks are counted only after their
/// entire original transport is covered. Payload needs no retention here;
/// configuration0 requires separately acquired, parsed original PCE facts.
pub struct Framing {
    length: u64,
    seen: u64,
    frames: u64,
    header: [u8; 7],
    used: usize,
    remaining: usize,
    configuration: Option<Configuration>,
    failure: Option<Error>,
    ended: bool,
    transports: u64,
    remaining_blocks: u8,
    pce: Option<PceFacts>,
}

/// Constructible only by complete serial framing at the selected source EOF.
/// This proves syntax/count/coverage, never AAC payload validity or encoder trim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Complete {
    bytes: u64,
    frames: u64,
    samples: u64,
    configuration: Configuration,
}

impl Complete {
    pub fn bytes(self) -> u64 {
        self.bytes
    }
    pub fn frames(self) -> u64 {
        self.frames
    }
    pub fn samples(self) -> u64 {
        self.samples
    }
}

impl Framing {
    pub fn new(length: u64) -> Self {
        Self::with_pce(length, None)
    }
    pub fn with_pce(length: u64, pce: Option<PceFacts>) -> Self {
        Self {
            length,
            seen: 0,
            frames: 0,
            header: [0; 7],
            used: 0,
            remaining: 0,
            configuration: None,
            failure: None,
            ended: false,
            transports: 0,
            remaining_blocks: 0,
            pce,
        }
    }

    pub fn configuration(&self) -> Option<Configuration> {
        self.configuration
    }
    pub fn completed_frames(&self) -> u64 {
        self.frames
    }
    pub fn completed_transports(&self) -> u64 {
        self.transports
    }
    pub fn packet(&self, bytes: &[u8]) -> Result<Header> {
        let h = packet_header(bytes)?;
        let config = h.configuration.resolve(self.pce)?;
        if self.configuration != Some(config) {
            return Err(error(
                Kind::Unsupported,
                "ADTS packet original configuration",
            ));
        }
        Ok(Header {
            configuration: config,
            ..h
        })
    }
    pub fn covered_bytes(&self) -> u64 {
        self.seen
    }

    pub fn update(&mut self, offset: u64, bytes: &[u8]) -> Result<()> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        let result = self.update_inner(offset, bytes);
        if let Err(e) = result {
            self.failure = Some(e);
        }
        result
    }

    fn update_inner(&mut self, offset: u64, mut bytes: &[u8]) -> Result<()> {
        if self.ended || offset != self.seen {
            return Err(error(Kind::Invalid, "ADTS callback coverage/order"));
        }
        if bytes.is_empty() {
            return Err(error(Kind::Invalid, "ADTS zero-progress callback"));
        }
        if bytes.len() > MAX_CALLBACK {
            return Err(error(Kind::Limit, "ADTS callback bound"));
        }
        if self
            .seen
            .checked_add(bytes.len() as u64)
            .is_none_or(|end| end > self.length)
        {
            return Err(error(Kind::Invalid, "ADTS bytes exceed source extent"));
        }
        while !bytes.is_empty() {
            if self.remaining != 0 {
                let take = self.remaining.min(bytes.len());
                self.remaining -= take;
                self.seen = self
                    .seen
                    .checked_add(take as u64)
                    .ok_or_else(|| error(Kind::Limit, "ADTS coverage overflow"))?;
                bytes = &bytes[take..];
                if self.remaining == 0 {
                    self.frames = self
                        .frames
                        .checked_add(u64::from(self.remaining_blocks))
                        .filter(|frames| frames.checked_mul(SAMPLES_PER_FRAME).is_some())
                        .ok_or_else(|| error(Kind::Limit, "ADTS sample/count overflow"))?;
                    self.transports = self
                        .transports
                        .checked_add(1)
                        .ok_or_else(|| error(Kind::Limit, "ADTS transport count overflow"))?;
                    self.remaining_blocks = 0;
                    self.used = 0;
                }
            } else {
                let take = (7 - self.used).min(bytes.len());
                self.header[self.used..self.used + take].copy_from_slice(&bytes[..take]);
                self.used += take;
                self.seen = self
                    .seen
                    .checked_add(take as u64)
                    .ok_or_else(|| error(Kind::Limit, "ADTS coverage overflow"))?;
                bytes = &bytes[take..];
                if self.used == 7 {
                    let parsed = header(self.header)?;
                    let length = parsed.length;
                    let configuration = parsed.configuration.resolve(self.pce)?;
                    self.remaining_blocks = parsed.blocks;
                    if self
                        .configuration
                        .is_some_and(|first| first != configuration)
                    {
                        return Err(error(Kind::Unsupported, "ADTS configuration changed"));
                    }
                    self.seen
                        .checked_sub(7)
                        .and_then(|start| start.checked_add(length as u64))
                        .filter(|end| *end <= self.length)
                        .ok_or_else(|| error(Kind::Invalid, "ADTS frame exceeds source extent"))?;
                    self.configuration = Some(configuration);
                    self.remaining = length - 7;
                }
            }
        }
        Ok(())
    }

    /// Call on actual source EOF, not estimated duration or demux EOF alone.
    /// Repeating a successful EOF is harmless; any failure stays terminal.
    pub fn finish_at_eof(&mut self, offset: u64) -> Result<Complete> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        let result = self.finish_inner(offset);
        match result {
            Ok(_) => self.ended = true,
            Err(e) => self.failure = Some(e),
        }
        result
    }

    fn finish_inner(&self, offset: u64) -> Result<Complete> {
        if offset != self.length || self.seen != self.length {
            return Err(error(Kind::Invalid, "ADTS incomplete byte coverage at EOF"));
        }
        if self.frames == 0 || self.used != 0 || self.remaining != 0 {
            return Err(error(Kind::Invalid, "ADTS empty/partial frame at EOF"));
        }
        Ok(Complete {
            bytes: self.seen,
            frames: self.frames,
            samples: self
                .frames
                .checked_mul(SAMPLES_PER_FRAME)
                .ok_or_else(|| error(Kind::Limit, "ADTS EOF count overflow"))?,
            configuration: self
                .configuration
                .ok_or_else(|| error(Kind::Invalid, "ADTS missing header facts"))?,
        })
    }
}

pub fn header(h: [u8; 7]) -> Result<Header> {
    if h[0] != 255 || h[1] & 0xf0 != 0xf0 || h[1] & 6 != 0 {
        return Err(error(Kind::Invalid, "ADTS sync/layer"));
    }
    if h[1] & 1 == 0 && (!crc_candidate_enabled() || h[6] & 3 != 0) || h[2] >> 6 != 1 {
        return Err(error(
            Kind::Unsupported,
            "ADTS LC/protected raw-block profile",
        ));
    }
    let rate = match (h[2] >> 2) & 15 {
        index @ 0..=12 => [
            96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
        ][index as usize],
        13..=15 => return Err(error(Kind::Invalid, "ADTS reserved sample index")),
        _ => unreachable!("four-bit frequency index"),
    };
    if !CODED_TIMEBASE_DEN.is_multiple_of(rate) {
        return Err(error(Kind::Unsupported, "ADTS rate/timebase precision"));
    }
    let channels = ((h[2] & 1) << 2) | (h[3] >> 6);
    if !matches!(channels, 0..=2) || (channels == 0 && h[1] & 1 == 0) {
        return Err(error(
            Kind::Unsupported,
            "ADTS channel configuration subset",
        ));
    }
    let length = (usize::from(h[3] & 3) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
    let minimum = if h[1] & 1 == 0 { 10 } else { 8 };
    if !(minimum..=MAX_FRAME).contains(&length) {
        return Err(error(Kind::Invalid, "ADTS payload-bearing frame extent"));
    }
    Ok(Header {
        length,
        blocks: (h[6] & 3) + 1,
        configuration: Configuration {
            rate,
            channels: u32::from(channels),
            channel_configuration: channels,
            mpeg2: h[1] & 8 != 0,
        },
    })
}

/// Facts copied only from the sole original native decoder's received frame.
/// The future integration must check skip side data on packets as well as frames.
pub struct Decoded {
    pub samples: u32,
    pub pts: i64,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub rate: u32,
    pub channels: u32,
    pub speaker_mask: u64,
    pub lc_profile: bool,
    pub native_f32: bool,
    pub skip_side_data: bool,
}

#[derive(Clone, Copy)]
struct Transport {
    start: u64,
    blocks: u8,
    remaining: u8,
}
#[derive(Default)]
pub struct Timeline {
    decoded: u64,
    configuration: Option<Configuration>,
    timebase: Option<(u32, u32)>,
    staged: Option<Transport>,
    pending: Option<Transport>,
    failure: Option<Error>,
    ended: bool,
}
impl Timeline {
    pub fn decoded_frames(&self) -> u64 {
        self.decoded
    }
    pub fn stage(&mut self, framing: &Framing, header: Header, ordinal: u64) -> Result<()> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        let result = (|| {
            if let Some(e) = framing.failure {
                return Err(e);
            }
            if self.ended
                || self.staged.is_some()
                || self.pending.is_some()
                || ordinal != self.decoded
            {
                return Err(error(Kind::Invalid, "ADTS accepted transport ordering"));
            }
            if header.configuration
                != framing
                    .configuration
                    .ok_or_else(|| error(Kind::Invalid, "ADTS missing source configuration"))?
            {
                return Err(error(Kind::Invalid, "ADTS staged original configuration"));
            }
            let end = ordinal
                .checked_add(u64::from(header.blocks))
                .filter(|n| n.checked_mul(SAMPLES_PER_FRAME).is_some())
                .ok_or_else(|| error(Kind::Limit, "ADTS transport ordinal overflow"))?;
            if end > framing.frames {
                return Err(error(
                    Kind::Invalid,
                    "ADTS transport without complete physical coverage",
                ));
            }
            self.staged = Some(Transport {
                start: ordinal,
                blocks: header.blocks,
                remaining: header.blocks,
            });
            Ok(())
        })();
        if let Err(e) = result {
            self.failure = Some(e);
        }
        result
    }
    /// Native EAGAIN leaves the same staged owning packet untouched. Only an
    /// actual successful send transfers these original block ordinals.
    pub fn accepted(&mut self) -> Result<()> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        if self.pending.is_some() || self.staged.is_none() {
            let e = error(Kind::Invalid, "ADTS packet acceptance without stage");
            self.failure = Some(e);
            return Err(e);
        }
        self.pending = self.staged.take();
        Ok(())
    }
    pub fn observe(&mut self, framing: &Framing, frame: Decoded) -> Result<()> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        let result = self.observe_inner(framing, frame);
        if let Err(e) = result {
            self.failure = Some(e);
        }
        result
    }
    fn observe_inner(&mut self, framing: &Framing, f: Decoded) -> Result<()> {
        if let Some(e) = framing.failure {
            return Err(e);
        }
        let pending = self.pending.ok_or_else(|| {
            error(
                Kind::Invalid,
                "ADTS decoded block without accepted transport",
            )
        })?;
        let ordinal = pending.start + u64::from(pending.blocks - pending.remaining);
        if self.ended || self.decoded >= framing.frames || ordinal != self.decoded {
            return Err(error(Kind::Invalid, "ADTS decoded ordinal/coverage"));
        }
        let configuration = framing
            .configuration
            .ok_or_else(|| error(Kind::Invalid, "ADTS missing configuration"))?;
        if configuration.rate() != f.rate
            || self
                .configuration
                .is_some_and(|first| first != configuration)
            || f.channels != configuration.channels()
            || f.speaker_mask != configuration.speaker_mask()
            || !f.lc_profile
            || !f.native_f32
            || f.skip_side_data
            || self
                .timebase
                .is_some_and(|tb| tb != (f.timebase_num, f.timebase_den))
        {
            return Err(error(
                Kind::Unsupported,
                "ADTS native/trim facts unqualified",
            ));
        }
        if u64::from(f.samples) != SAMPLES_PER_FRAME || f.timebase_num == 0 || f.timebase_den == 0 {
            return Err(error(Kind::Invalid, "ADTS decoded count/timebase"));
        }
        // Missing native PTS is legal only after the first actual raw block of
        // one already accepted multi-block transport. It remains missing in
        // StreamInfo; the coded ordinal is distinct authenticated information.
        if f.pts == i64::MIN {
            if pending.blocks == 1 || pending.remaining == pending.blocks {
                return Err(error(
                    Kind::Invalid,
                    "ADTS first block missing native timestamp",
                ));
            }
        } else {
            if f.pts < 0 {
                return Err(error(Kind::Invalid, "ADTS negative native timestamp"));
            }
            let actual = (f.pts as u128)
                .checked_mul(u128::from(f.timebase_num))
                .and_then(|n| n.checked_mul(u128::from(f.rate)))
                .ok_or_else(|| error(Kind::Limit, "ADTS rational timestamp overflow"))?;
            let expected = u128::from(ordinal)
                .checked_mul(u128::from(SAMPLES_PER_FRAME))
                .and_then(|n| n.checked_mul(u128::from(f.timebase_den)))
                .ok_or_else(|| error(Kind::Limit, "ADTS coded timestamp overflow"))?;
            if actual != expected {
                return Err(error(
                    Kind::Invalid,
                    "ADTS discontinuous rational timestamp",
                ));
            }
        }
        self.decoded = self
            .decoded
            .checked_add(1)
            .filter(|n| n.checked_mul(SAMPLES_PER_FRAME).is_some())
            .ok_or_else(|| error(Kind::Limit, "ADTS decoded count overflow"))?;
        self.pending = if pending.remaining == 1 {
            None
        } else {
            Some(Transport {
                remaining: pending.remaining - 1,
                ..pending
            })
        };
        self.configuration = Some(configuration);
        self.timebase = Some((f.timebase_num, f.timebase_den));
        Ok(())
    }
    pub fn finish(
        &mut self,
        framing: &mut Framing,
        eof_offset: u64,
        published: u64,
    ) -> Result<u64> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        let complete = match framing.finish_at_eof(eof_offset) {
            Ok(c) => c,
            Err(e) => {
                self.failure = Some(e);
                return Err(e);
            }
        };
        if self.staged.is_some()
            || self.pending.is_some()
            || complete.bytes() != framing.covered_bytes()
            || self.decoded != complete.frames()
            || self.configuration != Some(complete.configuration)
            || published != complete.samples()
        {
            let e = error(
                Kind::Invalid,
                "ADTS coded/accepted/decoded/published EOF disagreement",
            );
            self.failure = Some(e);
            return Err(e);
        }
        self.ended = true;
        Ok(complete.samples())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Header {
    length: usize,
    blocks: u8,
    configuration: Configuration,
}
impl Header {
    pub fn length(self) -> usize {
        self.length
    }
    pub fn raw_blocks(self) -> u8 {
        self.blocks
    }
    pub fn configuration(self) -> Configuration {
        self.configuration
    }
    pub fn needs_pce(self) -> bool {
        self.configuration.channel_configuration == 0
    }
}
pub fn packet_header(bytes: &[u8]) -> Result<Header> {
    let h = bytes
        .get(..7)
        .ok_or_else(|| error(Kind::Invalid, "ADTS short native packet"))?;
    let parsed = header(h.try_into().expect("seven checked bytes"))?;
    if parsed.length != bytes.len() {
        return Err(error(Kind::Invalid, "ADTS native packet extent"));
    }
    Ok(parsed)
}
impl Configuration {
    fn resolve(self, pce: Option<PceFacts>) -> Result<Self> {
        if self.channel_configuration != 0 {
            return Ok(self);
        }
        let pce = pce.ok_or_else(|| error(Kind::Unsupported, "ADTS PCE bootstrap required"))?;
        if pce.rate != self.rate {
            return Err(error(Kind::Invalid, "ADTS PCE rate mismatch"));
        }
        Ok(Self {
            channels: pce.channels,
            ..self
        })
    }
}

/// One front SCE/CPE with no side/back/LFE/associated/coupling elements.
/// At most34 fixed +3 flags +11 optional mix bits +5 front =53 bits;
/// byte alignment ends by56, then8 length +255*8 comment =2104 bits/263 bytes.
/// This is a source-derived bootstrap bound, never an encoded AAC frame cap.
pub const MAX_PCE_BYTES: usize = 263;
pub const MAX_BOOTSTRAP: usize = 7 + MAX_PCE_BYTES;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PceFacts {
    rate: u32,
    channels: u32,
    element_tag: u8,
    instance_tag: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pce {
    facts: PceFacts,
    encoded: [u8; MAX_PCE_BYTES],
    used: u16,
}
impl Pce {
    pub fn facts(self) -> PceFacts {
        self.facts
    }
    pub fn encoded(&self) -> &[u8] {
        &self.encoded[..usize::from(self.used)]
    }
}
// The bounded original descriptor stays on the acquisition stack; boxing it
// would introduce a new allocator/lifetime into this allocation-free parser.
#[allow(clippy::large_enum_variant)]
pub enum PceRead {
    Need(usize),
    Complete(Pce),
}
enum PceParse {
    Need(usize),
    Fault(Error),
}
struct PceBits<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl PceBits<'_> {
    fn read(&mut self, n: usize) -> std::result::Result<u32, PceParse> {
        let end = self.at + n;
        if end > MAX_PCE_BYTES * 8 {
            return Err(PceParse::Fault(error(
                Kind::Limit,
                "ADTS PCE bootstrap bit bound",
            )));
        }
        if end > self.bytes.len() * 8 {
            return Err(PceParse::Need(end.div_ceil(8)));
        }
        let mut v = 0;
        for bit in self.at..end {
            v = (v << 1) | u32::from((self.bytes[bit / 8] >> (7 - bit % 8)) & 1);
        }
        self.at = end;
        Ok(v)
    }
}
fn parse_pce(bytes: &[u8], rate: u32) -> std::result::Result<(PceFacts, usize), PceParse> {
    let mut b = PceBits { bytes, at: 0 };
    if b.read(3)? != 5 {
        return Err(PceParse::Fault(error(
            Kind::Unsupported,
            "ADTS configuration0 requires leading PCE bootstrap",
        )));
    }
    let instance_tag = b.read(4)? as u8;
    if b.read(2)? != 1 {
        return Err(PceParse::Fault(error(
            Kind::Unsupported,
            "ADTS PCE non-LC object",
        )));
    }
    let rate_index = b.read(4)? as usize;
    let rates = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    if rates.get(rate_index).copied() != Some(rate) {
        return Err(PceParse::Fault(error(
            Kind::Invalid,
            "ADTS PCE sampling index mismatch",
        )));
    }
    let front = b.read(4)?;
    let side = b.read(4)?;
    let back = b.read(4)?;
    let lfe = b.read(2)?;
    let assoc = b.read(3)?;
    let coupling = b.read(4)?;
    if (front, side, back, lfe, assoc, coupling) != (1, 0, 0, 0, 0, 0) {
        return Err(PceParse::Fault(error(
            Kind::Unsupported,
            "ADTS PCE positioned front-only program",
        )));
    }
    if b.read(1)? != 0 {
        b.read(4)?;
    }
    if b.read(1)? != 0 {
        b.read(4)?;
    }
    if b.read(1)? != 0 {
        b.read(3)?;
    }
    let channels = if b.read(1)? != 0 { 2 } else { 1 };
    let element_tag = b.read(4)? as u8;
    let pad = (8 - b.at % 8) % 8;
    b.read(pad)?;
    let comment = b.read(8)? as usize;
    let mut height_extension = false;
    for index in 0..comment {
        let byte = b.read(8)?;
        height_extension |= index == 0 && comment >= 3 && byte == 0xac;
    }
    if height_extension {
        return Err(PceParse::Fault(error(
            Kind::Unsupported,
            "ADTS PCE height extension requires role/CRC owner",
        )));
    }
    Ok((
        PceFacts {
            rate,
            channels,
            element_tag,
            instance_tag,
        },
        b.at / 8,
    ))
}
pub fn pce_prefix(header: Header, bytes: &[u8]) -> Result<PceRead> {
    if !header.needs_pce() {
        return Err(error(
            Kind::Invalid,
            "ADTS PCE bootstrap without configuration0",
        ));
    }
    match parse_pce(bytes, header.configuration().rate()) {
        Ok((facts, used)) => {
            if used > header.length - 7 {
                return Err(error(Kind::Invalid, "ADTS PCE exceeds physical frame"));
            }
            let mut encoded = [0; MAX_PCE_BYTES];
            encoded[..used].copy_from_slice(&bytes[..used]);
            Ok(PceRead::Complete(Pce {
                facts,
                encoded,
                used: used as u16,
            }))
        }
        Err(PceParse::Need(n)) => {
            if n > header.length - 7 {
                return Err(error(Kind::Invalid, "ADTS truncated PCE physical frame"));
            }
            Ok(PceRead::Need(n))
        }
        Err(PceParse::Fault(e)) => Err(e),
    }
}

// Configuration0 product promotion also requires the original provider PCE
// capture and matched sole-parser in-band role/configuration guard. The
// isolated component can qualify this exact candidate without product pins.
#[cfg(test)]
thread_local! {static PCE_CANDIDATE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
#[cfg(test)]
pub(crate) fn with_pce_candidate_for_test<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            PCE_CANDIDATE.with(|s| s.set(self.0));
        }
    }
    let old = PCE_CANDIDATE.with(|s| s.replace(true));
    let _reset = Reset(old);
    f()
}
pub(crate) fn pce_candidate_enabled() -> bool {
    #[cfg(test)]
    {
        PCE_CANDIDATE.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        true
    }
}
