//! Original Opus ID-page grammar and exact matched libopus resource accounting.
//! No I/O, codec allocation, gain processing or runtime credential authority.
pub const MAX_PAGE: usize = 27 + 255 + 255 * 255;
#[allow(dead_code)] // Host capture shares this bound; native preflight streams.
pub const BITMAP_BYTES: usize = MAX_PAGE.div_ceil(8);
pub const STATE_LIMIT: u64 = 8 * 1024 * 1024;
// Existing 4096-step native operation admits one stereo decoder per step.
// Charge every decoded channel of every encoded stream, regardless of routing.
pub const CHANNEL_STEPS: u32 = 4096 * 2;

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
fn error(kind: Kind, message: &'static str) -> Error {
    Error { kind, message }
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub version: u8,
    pub channels: u8,
    pub family: u8,
    pub streams: u8,
    pub coupled: u8,
    pub mapping: [u8; 8],
    pub pre_skip: u16,
    pub gain: i16,
    pub packet_bytes: u32,
}
impl Header {
    pub fn mask(self) -> u64 {
        [4, 3, 7, 0x33, 0x37, 0x3f, 0x70f, 0x63f][self.channels as usize - 1]
    }
    pub fn decoded_channels(self) -> u32 {
        u32::from(self.streams) + u32::from(self.coupled)
    }
    /// Exact x64 float/static1.6.1 sizing formula, not a copied opaque layout.
    /// Public matched sizing witnesses: decoder18468/27236, MS18744/27512.
    /// align8 gives header272 and per-state18472/27240. Source/config/runtime
    /// identity must be rebound if the upstream build changes.
    pub fn state_bytes(self) -> u64 {
        272 + u64::from(self.coupled) * 27240 + u64::from(self.streams - self.coupled) * 18472
    }
    pub fn admit_resources(self, state_limit: u64) -> Result<u64> {
        let bytes = self.state_bytes();
        if bytes > state_limit {
            return Err(error(Kind::Limit, "Opus encoded decoder state"));
        }
        Ok(bytes)
    }
}
pub fn parse(prefix: &[u8], packet_bytes: usize) -> Result<Header> {
    if prefix.len() < 19 || packet_bytes < 19 || &prefix[..8] != b"OpusHead" {
        return Err(error(Kind::Invalid, "OpusHead required fields"));
    }
    let version = prefix[8];
    let channels = prefix[9];
    let family = prefix[18];
    if version >= 16 {
        return Err(error(Kind::Unsupported, "OpusHead incompatible version"));
    }
    if channels == 0 {
        return Err(error(Kind::Invalid, "OpusHead zero channels"));
    }
    if !matches!(family, 0 | 1) {
        return Err(error(Kind::Unsupported, "Opus channel meaning unavailable"));
    }
    if (family == 0 && channels > 2) || channels > 8 {
        return Err(error(Kind::Invalid, "Opus mapping family channel count"));
    }
    let required = if family == 0 {
        19
    } else {
        21 + usize::from(channels)
    };
    if packet_bytes < required || prefix.len() < required {
        return Err(error(Kind::Invalid, "OpusHead mapping extent"));
    }
    if version == 1 && packet_bytes != required {
        return Err(error(Kind::Invalid, "OpusHead version1 extent"));
    }
    let (streams, coupled) = if family == 0 {
        (1, channels - 1)
    } else {
        (prefix[19], prefix[20])
    };
    let decoded = u16::from(streams) + u16::from(coupled);
    if streams == 0 || coupled > streams || decoded > 255 {
        return Err(error(Kind::Invalid, "Opus encoded stream counts"));
    }
    let mut mapping = [255; 8];
    for (i, dst) in mapping[..usize::from(channels)].iter_mut().enumerate() {
        *dst = if family == 0 { i as u8 } else { prefix[21 + i] };
        if *dst != 255 && u16::from(*dst) >= decoded {
            return Err(error(Kind::Invalid, "Opus channel mapping index"));
        }
    }
    Ok(Header {
        version,
        channels,
        family,
        streams,
        coupled,
        mapping,
        pre_skip: u16::from_le_bytes(prefix[10..12].try_into().unwrap()),
        gain: i16::from_le_bytes(prefix[16..18].try_into().unwrap()),
        packet_bytes: packet_bytes as u32,
    })
}
pub fn page_extent(header: &[u8]) -> Result<usize> {
    if header.len() < 27 {
        return Err(error(Kind::Invalid, "Ogg ID page fixed header"));
    }
    if &header[..6] != b"OggS\0\x02" || header[6..14] != [0; 8] || header[18..22] != [0; 4] {
        return Err(error(Kind::Invalid, "Ogg ID origin fields"));
    }
    let count = usize::from(header[26]);
    if count == 0 || header.len() < 27 + count {
        return Err(error(Kind::Invalid, "Ogg ID lacing extent"));
    }
    let laces = &header[27..27 + count];
    if laces[count - 1] == 255 || laces[..count - 1].iter().any(|&x| x != 255) {
        return Err(error(
            Kind::Invalid,
            "Opus ID must complete alone on first page",
        ));
    }
    Ok(27 + count + laces.iter().map(|&x| usize::from(x)).sum::<usize>())
}
pub fn crc_byte(crc: u32, byte: u8) -> u32 {
    let mut crc = crc ^ (u32::from(byte) << 24);
    for _ in 0..8 {
        crc = (crc << 1) ^ if crc & 0x80000000 != 0 { 0x04c11db7 } else { 0 };
    }
    crc
}
/// Native preflight streams one original ID page with fixed control/prefix only.
pub struct FirstPage {
    header: [u8; 282],
    prefix: [u8; 29],
    used: usize,
    header_len: usize,
    extent: Option<usize>,
    crc: u32,
    parsed: Option<Header>,
}
impl Default for FirstPage {
    fn default() -> Self {
        Self {
            header: [0; 282],
            prefix: [0; 29],
            used: 0,
            header_len: 27,
            extent: None,
            crc: 0,
            parsed: None,
        }
    }
}
impl FirstPage {
    pub fn needed(&self) -> usize {
        self.extent
            .unwrap_or(self.header_len)
            .saturating_sub(self.used)
    }
    pub fn feed(&mut self, bytes: &[u8]) -> Result<()> {
        if self.parsed.is_some() || bytes.len() > self.needed() {
            return Err(error(Kind::Invalid, "Opus preflight coverage"));
        }
        for &byte in bytes {
            let at = self.used;
            if at < self.header_len {
                self.header[at] = byte;
            } else if at - self.header_len < self.prefix.len() {
                self.prefix[at - self.header_len] = byte;
            }
            self.crc = crc_byte(self.crc, if (22..26).contains(&at) { 0 } else { byte });
            self.used += 1;
            if self.used == 27 {
                self.header_len = 27 + usize::from(self.header[26]);
            }
            if self.used == self.header_len && self.extent.is_none() {
                self.extent = Some(page_extent(&self.header[..self.header_len])?);
            }
        }
        if self.extent == Some(self.used) {
            if self.crc != u32::from_le_bytes(self.header[22..26].try_into().unwrap()) {
                return Err(error(Kind::Invalid, "Ogg ID page CRC"));
            }
            let payload = self.used - self.header_len;
            self.parsed = Some(parse(&self.prefix[..payload.min(29)], payload)?);
        }
        Ok(())
    }
    pub fn finish(&self) -> Result<Header> {
        self.parsed
            .ok_or_else(|| error(Kind::Invalid, "Incomplete Opus ID page"))
    }
}
// Host capture validates retained coverage; the native owner uses FirstPage
// directly so that no second complete-page allocation is needed.
#[allow(dead_code)]
pub fn validate_page(page: &[u8]) -> Result<Header> {
    let mut p = FirstPage::default();
    let mut at = 0;
    while at < page.len() {
        let n = p.needed().min(page.len() - at);
        if n == 0 {
            return Err(error(Kind::Invalid, "Extra ID page bytes"));
        }
        p.feed(&page[at..at + n])?;
        at += n;
    }
    p.finish()
}

/// Reservation is consumed once per accepted native packet; send-EAGAIN retains
/// the original packet/reservation. A coupled decoder charges two channels.
#[derive(Default)]
pub struct Work {
    used: u32,
}
impl Work {
    pub fn reset(&mut self) {
        self.used = 0;
    }
    pub fn reserve(&mut self, header: Header) -> Result<()> {
        let next = self
            .used
            .checked_add(header.decoded_channels())
            .ok_or_else(|| error(Kind::Limit, "Opus encoded work overflow"))?;
        if next > CHANNEL_STEPS {
            return Err(error(Kind::Limit, "Opus encoded-stream operation work"));
        }
        self.used = next;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../dev/tests/r15-support/ffmpeg_opus_header_20261102.rs"]
mod tests;
