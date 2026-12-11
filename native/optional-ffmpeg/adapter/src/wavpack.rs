//! Complete original WavPack packet groups before native send; no allocation.
use crate::decode::Fault;
use kouphonic_ffmpeg_abi::{INVALID, LIMIT, UNSUPPORTED};
type Result<T> = std::result::Result<T, Fault>;

pub const MAX_NATIVE_FRAMES: usize = 150_000;
pub const MAX_OUTPUT_FRAMES: usize = 65_536;
/// Matched demux returns these packets although its parser describes them as
/// ignorable. They carry no decoded samples and never enter the native codec.
pub fn control_packet(packet: &[u8]) -> Result<bool> {
    let first = packet
        .get(..32)
        .ok_or_else(|| Fault::new(INVALID, "WV short control header"))?;
    if u32::from_le_bytes(first[20..24].try_into().unwrap()) != 0 {
        return Ok(false);
    }
    let mut at = 0usize;
    while at < packet.len() {
        let h = packet
            .get(at..at.saturating_add(32))
            .ok_or_else(|| Fault::new(INVALID, "WV control header extent"))?;
        if &h[..4] != b"wvpk"
            || !(0x402..=0x410).contains(&u16::from_le_bytes(h[8..10].try_into().unwrap()))
            || u32::from_le_bytes(h[20..24].try_into().unwrap()) != 0
        {
            return Err(Fault::new(INVALID, "WV mixed control/audio packet"));
        }
        let size = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
        at = at
            .checked_add(size)
            .and_then(|n| n.checked_add(8))
            .filter(|n| size >= 24 && *n <= packet.len())
            .ok_or_else(|| Fault::new(INVALID, "WV control physical extent"))?;
    }
    Ok(true)
}
/// Original physical header authority, never replaced by a later block's zero
/// or unknown total. Header bytes also bind reconstruction to this incarnation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceFacts {
    header: [u8; 32],
    pub total: Option<u64>,
    pub float: bool,
    pub bits: u32,
    pub version: u16,
}
pub fn source_header(header: [u8; 32], length: u64) -> Result<SourceFacts> {
    let word = |at| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    if &header[..4] != b"wvpk"
        || u64::from(word(4)) + 8 > length
        || word(4) < 24
        || word(16) != 0
        || word(24) & 0x800 == 0
    {
        return Err(Fault::new(INVALID, "WV original header/extent/origin"));
    }
    let flags = word(24);
    if word(20) == 0 {
        return Err(Fault::new(UNSUPPORTED, "WV leading zero-audio bootstrap"));
    }
    if flags & (8 | 0x80000000) != 0 {
        return Err(Fault::new(UNSUPPORTED, "WV hybrid/correction/DSD profile"));
    }
    let version = u16::from_le_bytes(header[8..10].try_into().unwrap());
    if !(0x402..=0x410).contains(&version) {
        return Err(Fault::new(UNSUPPORTED, "WV original version"));
    }
    if word(20) as usize > MAX_NATIVE_FRAMES {
        return Err(Fault::new(LIMIT, "WV native sample allocation bound"));
    }
    let total = (word(12) != u32::MAX).then(|| u64::from(word(12)));
    if total.is_some_and(|n| n < u64::from(word(20))) {
        return Err(Fault::new(INVALID, "WV original count exceeds total"));
    }
    let bits = ((flags & 3) + 1) * 8;
    let float = flags & 128 != 0;
    if float && bits != 32 {
        return Err(Fault::new(INVALID, "WV Float32 stored width"));
    }
    Ok(SourceFacts {
        header,
        total,
        float,
        bits,
        version,
    })
}
pub fn packet_for_source(
    packet: &[u8],
    source: SourceFacts,
    position: u64,
    channels: u32,
    rate: u32,
) -> Result<Packet> {
    if position == 0 && packet.get(..32) != Some(source.header.as_slice()) {
        return Err(Fault::new(INVALID, "WV original first header changed"));
    }
    packet_impl(
        packet,
        source.total,
        position,
        source.bits,
        channels,
        source.version,
        rate,
        source.float,
    )
}

/// Authenticate facts which the matched codec uses before allocating its output
/// frame. Post-decode StreamSpec checks occur too late to bound that allocation.
/// Metadata borrows the original packet; no copied tables or persistent state.
pub fn allocation_facts(packet: &[u8], channels: u32, mask: u64, rate: u32) -> Result<()> {
    if !(1..=18).contains(&channels) || mask.count_ones() != channels {
        return Err(Fault::new(INVALID, "WV selected allocation facts"));
    }
    let mut at = 0usize;
    while at < packet.len() {
        let header = packet
            .get(at..at.saturating_add(32))
            .filter(|h| &h[..4] == b"wvpk")
            .ok_or_else(|| Fault::new(INVALID, "WV allocation block header"))?;
        let size = u32::from_le_bytes(header[4..8].try_into().unwrap());
        let end = at
            .checked_add(size as usize)
            .and_then(|n| n.checked_add(8))
            .filter(|n| *n >= at + 32 && *n <= packet.len())
            .ok_or_else(|| Fault::new(INVALID, "WV allocation block extent"))?;
        let flags = u32::from_le_bytes(header[24..28].try_into().unwrap());
        let mut cursor = at + 32;
        let mut channel_info = None;
        let mut custom_rate = None;
        while cursor < end {
            let prefix = packet
                .get(cursor..cursor.saturating_add(2))
                .filter(|_| cursor + 2 <= end)
                .ok_or_else(|| Fault::new(INVALID, "WV metadata header"))?;
            let id = prefix[0];
            let mut words = usize::from(prefix[1]);
            cursor += 2;
            if id & 0x80 != 0 {
                let extension = packet
                    .get(cursor..cursor.saturating_add(2))
                    .filter(|_| cursor + 2 <= end)
                    .ok_or_else(|| Fault::new(INVALID, "WV metadata long header"))?;
                words |= usize::from(u16::from_le_bytes(extension.try_into().unwrap())) << 8;
                cursor += 2;
            }
            let physical = words
                .checked_mul(2)
                .ok_or_else(|| Fault::new(LIMIT, "WV metadata extent overflow"))?;
            let logical = physical
                .checked_sub(usize::from(id & 0x40 != 0))
                .ok_or_else(|| Fault::new(INVALID, "WV odd zero metadata"))?;
            let next = cursor
                .checked_add(physical)
                .filter(|n| *n <= end)
                .ok_or_else(|| Fault::new(INVALID, "WV metadata physical extent"))?;
            let data = &packet[cursor..cursor + logical];
            match id & 0x3f {
                13 => {
                    if !(2..=7).contains(&data.len()) {
                        return Err(Fault::new(INVALID, "WV channel metadata size"));
                    }
                    let (count, bytes) = if data.len() <= 5 {
                        (u32::from(data[0]), &data[1..])
                    } else {
                        (
                            u32::from(data[0]) + (u32::from(data[2] & 15) << 8) + 1,
                            &data[3..],
                        )
                    };
                    let mut native_mask = 0u64;
                    for (i, byte) in bytes.iter().enumerate() {
                        native_mask |= u64::from(*byte) << (i * 8);
                    }
                    // The codec overwrites these facts for repeated metadata;
                    // only the final values drive its output allocation.
                    channel_info = Some((count, native_mask));
                }
                0x27 => {
                    if data.len() != 3 {
                        return Err(Fault::new(INVALID, "WV custom-rate metadata size"));
                    }
                    custom_rate = Some(
                        u32::from(data[0]) | (u32::from(data[1]) << 8) | (u32::from(data[2]) << 16),
                    );
                }
                _ => {}
            }
            cursor = next;
        }
        // The first substream alone installs the output frame configuration.
        // Later substreams share that frame; their physical metadata is still
        // checked above before any native substream context is constructed.
        if at == 0 {
            if flags & 0x1800 != 0x1800 {
                let (count, native_mask) = channel_info
                    .ok_or_else(|| Fault::new(INVALID, "WV missing group channel metadata"))?;
                let actual = if native_mask != 0 {
                    native_mask.count_ones()
                } else {
                    count
                };
                if actual != channels
                    || count != 0 && count != actual
                    || native_mask != 0 && native_mask != mask
                {
                    return Err(Fault::new(INVALID, "WV allocation channel facts changed"));
                }
            } else if (if flags & 4 != 0 { 1 } else { 2 }) != channels {
                return Err(Fault::new(INVALID, "WV allocation mono/stereo changed"));
            }
            if (flags >> 23) & 15 == 15 && custom_rate != Some(rate) {
                return Err(Fault::new(INVALID, "WV allocation custom rate changed"));
            }
        }
        at = end;
    }
    if at == 0 {
        return Err(Fault::new(INVALID, "WV empty allocation packet"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub struct Packet {
    pub start: u64,
    pub frames: u32,
}

#[cfg(test)]
pub fn packet(
    packet: &[u8],
    total: u64,
    position: u64,
    bits: u32,
    channels: u32,
    version: u16,
    rate: u32,
) -> Result<Packet> {
    packet_impl(
        packet,
        Some(total),
        position,
        bits,
        channels,
        version,
        rate,
        false,
    )
}
#[allow(clippy::too_many_arguments)]
fn packet_impl(
    packet: &[u8],
    total: Option<u64>,
    position: u64,
    bits: u32,
    channels: u32,
    version: u16,
    rate: u32,
    float: bool,
) -> Result<Packet> {
    if packet.is_empty() || channels == 0 || channels > 18 {
        return Err(Fault::new(INVALID, "WV packet/channel extent"));
    }
    let mut at = 0usize;
    let mut outputs = 0u32;
    let mut frames = None;
    while at < packet.len() {
        let header = packet
            .get(
                at..at
                    .checked_add(32)
                    .ok_or_else(|| Fault::new(LIMIT, "WV extent overflow"))?,
            )
            .ok_or_else(|| Fault::new(INVALID, "Short WV packet"))?;
        if &header[..4] != b"wvpk" {
            return Err(Fault::new(INVALID, "WV block signature"));
        }
        let word = |offset| u32::from_le_bytes(header[offset..offset + 4].try_into().unwrap());
        let flags = word(24);
        let size = usize::try_from(word(4))
            .ok()
            .and_then(|n| n.checked_add(8))
            .filter(|n| *n >= 32)
            .ok_or_else(|| Fault::new(INVALID, "WV block size"))?;
        let end = at
            .checked_add(size)
            .filter(|n| *n <= packet.len())
            .ok_or_else(|| Fault::new(INVALID, "Truncated WV block"))?;
        if flags & (8 | 0x80000000) != 0 {
            return Err(Fault::new(UNSUPPORTED, "WV hybrid/correction/DSD profile"));
        }
        if (flags & 128 != 0) != float {
            return Err(Fault::new(UNSUPPORTED, "WV original scalar changed"));
        }
        // The matched WV demux admits each block's compatible version. Do
        // not invent a constant-version rule absent from that source grammar.
        let block_version = u16::from_le_bytes(header[8..10].try_into().unwrap());
        if !(0x402..=0x410).contains(&version) || !(0x402..=0x410).contains(&block_version) {
            return Err(Fault::new(
                UNSUPPORTED,
                "WV version outside matched decoder",
            ));
        }
        if (flags & 0x800 != 0) != (at == 0) || (flags & 0x1000 != 0) != (end == packet.len()) {
            return Err(Fault::new(INVALID, "WV complete INITIAL/FINAL group"));
        }
        let count = word(20);
        if count == 0
            || frames.is_some_and(|expected| expected != count)
            || u64::from(word(16)) != position
            || (word(12) != 0 && word(12) != u32::MAX)
                && total.is_some_and(|total| u64::from(word(12)) != total)
            || total.is_none()
                && word(12) != 0
                && word(12) != u32::MAX
                && position
                    .checked_add(u64::from(count))
                    .is_none_or(|n| n > u64::from(word(12)))
            || (flags & 3) * 8 + 8 != bits
        {
            return Err(Fault::new(INVALID, "WV block timeline/precision"));
        }
        if count as usize > MAX_NATIVE_FRAMES {
            return Err(Fault::new(LIMIT, "WV native sample allocation bound"));
        }
        if position
            .checked_add(u64::from(count))
            .is_none_or(|end| total.is_some_and(|total| end > total))
        {
            return Err(Fault::new(INVALID, "WV samples exceed source total"));
        }
        let index = ((flags >> 23) & 15) as usize;
        let rates = [
            6000, 8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200,
            96000, 192000,
        ];
        // Existing WV demux validates original custom-rate metadata.
        if index != 15 && rates[index] != rate {
            return Err(Fault::new(INVALID, "WV block sample rate changed"));
        }
        frames = Some(count);
        // FALSE_STEREO compresses fewer planes but still represents two
        // output channels whenever MONO is clear.
        outputs = outputs
            .checked_add(if flags & 4 != 0 { 1 } else { 2 })
            .filter(|n| *n <= channels)
            .ok_or_else(|| Fault::new(INVALID, "WV group channel sum"))?;
        at = end;
    }
    if outputs != channels {
        return Err(Fault::new(INVALID, "WV incomplete channel group"));
    }
    Ok(Packet {
        start: position,
        frames: frames.ok_or_else(|| Fault::new(INVALID, "WV empty group"))?,
    })
}
