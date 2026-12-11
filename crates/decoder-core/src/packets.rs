//! Symphonia RIFF demux plus bounded RF64 / wider positioned WAVE packets.
//! Both packet sources use the same pinned Symphonia PCM decoder.
use crate::{source::View, *};
use std::io::{Read as _, Seek, SeekFrom};
use symphonia::core::{
    audio::{Channels, Position},
    codecs::audio::{AudioCodecParameters, well_known::*},
    formats::{FormatReader, SeekMode, SeekTo},
    packet::Packet,
    units::{Duration, Timestamp},
};

pub(crate) enum PacketSource {
    Symphonia(Box<dyn FormatReader>),
    Pcm {
        view: View,
        frame: u64,
        total: u64,
        align: usize,
    },
}
impl PacketSource {
    pub fn next(&mut self) -> Result<Option<Packet>> {
        match self {
            Self::Symphonia(format) => format.next_packet().map_err(Error::Backend),
            Self::Pcm {
                view,
                frame,
                total,
                align,
            } => {
                let n = (*total - *frame).min(1152);
                if n == 0 {
                    return Ok(None);
                }
                let mut bytes = vec![0; n as usize * *align];
                view.read_exact(&mut bytes).map_err(Error::Io)?;
                let packet = Packet::new(
                    0,
                    Timestamp::new(*frame as i64),
                    Duration::new(n),
                    bytes.into_boxed_slice(),
                );
                *frame += n;
                Ok(Some(packet))
            }
        }
    }
    pub fn seek(&mut self, frame: u64) -> Result<u64> {
        match self {
            Self::Symphonia(format) => {
                let seek = format
                    .seek(
                        SeekMode::Accurate,
                        SeekTo::Timestamp {
                            ts: Timestamp::new(frame as i64),
                            track_id: 0,
                        },
                    )
                    .map_err(Error::Backend)?;
                if seek.track_id != 0
                    || seek.actual_ts.get() < 0
                    || seek.actual_ts.get() as u64 > frame
                {
                    return Err(Error::Invalid("inexact seek anchor"));
                }
                Ok(seek.actual_ts.get() as u64)
            }
            Self::Pcm {
                view,
                frame: position,
                total,
                align,
            } => {
                if frame > *total {
                    return Err(Error::SeekOutOfRange);
                }
                let offset = frame
                    .checked_mul(*align as u64)
                    .and_then(|n| n.checked_add(view.header.len() as u64))
                    .ok_or(Error::Limit("PCM seek offset"))?;
                view.seek(SeekFrom::Start(offset)).map_err(Error::Io)?;
                *position = frame;
                Ok(frame)
            }
        }
    }
}
pub(crate) fn pcm(
    mut view: View,
    spec: &StreamSpec,
) -> Result<(PacketSource, AudioCodecParameters)> {
    let (codec, bits) = match spec.native {
        NativeEncoding::Integer {
            container_bits: 8, ..
        } => (CODEC_ID_PCM_U8, 8),
        NativeEncoding::Integer {
            container_bits: 16, ..
        } => (CODEC_ID_PCM_S16LE, 16),
        NativeEncoding::Integer {
            container_bits: 24, ..
        } => (CODEC_ID_PCM_S24LE, 24),
        NativeEncoding::Integer {
            container_bits: 32, ..
        } => (CODEC_ID_PCM_S32LE, 32),
        NativeEncoding::F32 => (CODEC_ID_PCM_F32LE, 32),
        NativeEncoding::F64 => (CODEC_ID_PCM_F64LE, 64),
        _ => return Err(Error::Unsupported("bounded PCM profile")),
    };
    let mut params = AudioCodecParameters::new();
    params
        .for_codec(codec)
        .with_sample_rate(spec.sample_rate)
        .with_bits_per_sample(bits)
        .with_bits_per_coded_sample(bits)
        .with_channels(Channels::Positioned(
            Position::from_bits(u64::from(spec.channel_mask))
                .ok_or(Error::Unsupported("positioned PCM channel mask"))?,
        ))
        .with_max_frames_per_packet(1152)
        .with_frames_per_block(1);
    let align = bits as usize / 8 * spec.channels;
    view.seek(SeekFrom::Start(view.header.len() as u64))
        .map_err(Error::Io)?;
    Ok((
        PacketSource::Pcm {
            view,
            frame: 0,
            total: spec
                .declared_frames
                .ok_or(Error::Invalid("PCM sample count"))?,
            align,
        },
        params,
    ))
}
