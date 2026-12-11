// Symphonia
// Copyright (c) 2019-2026 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

#![warn(rust_2018_idioms)]
#![forbid(unsafe_code)]
// The following lints are allowed in all Symphonia crates. Please see clippy.toml for their
// justification.
#![allow(clippy::comparison_chain)]
#![allow(clippy::excessive_precision)]
#![allow(clippy::identity_op)]
#![allow(clippy::manual_range_contains)]
// Disable to better express the specification.
#![allow(clippy::collapsible_else_if)]

use symphonia_core::audio::{
    AsGenericAudioBufferRef, AudioBuffer, AudioMut, AudioSpec, GenericAudioBufferRef,
};
use symphonia_core::codecs::CodecInfo;
use symphonia_core::codecs::audio::well_known::CODEC_ID_VORBIS;
use symphonia_core::codecs::audio::{AudioCodecParameters, AudioDecoderOptions};
use symphonia_core::codecs::audio::{AudioDecoder, FinalizeResult};
use symphonia_core::codecs::registry::{RegisterableAudioDecoder, SupportedAudioCodec};
use symphonia_core::dsp::mdct::Imdct;
use symphonia_core::errors::{Result, decode_error, unsupported_error};
use symphonia_core::io::{BitReaderRtl, BufReader, FiniteBitStream, ReadBitsRtl, ReadBytes};
use symphonia_core::packet::PacketRef;
use symphonia_core::support_audio_codec;

use symphonia_common::xiph::audio::vorbis::*;

use log::{debug, warn};

mod codebook;
mod common;
mod dsp;
mod floor;
pub mod full_resource;
mod residue;
pub mod resource;
mod window;

use codebook::VorbisCodebook;
use common::*;
use dsp::*;
use floor::*;
use residue::*;
use window::Windows;

/// Vorbis decoder.
pub struct VorbisDecoder {
    /// Decoder options.
    opts: AudioDecoderOptions,
    /// Codec paramters.
    params: AudioCodecParameters,
    /// Identity header.
    ident: IdentHeader,
    /// Codebooks (max. 256).
    codebooks: Vec<VorbisCodebook>,
    /// Floors (max. 64).
    floors: Vec<FloorNode>,
    /// Residues (max. 64).
    residues: Vec<Residue>,
    /// Modes (max. 64).
    modes: Vec<Mode>,
    /// Mappings (max. 64).
    mappings: Vec<Mapping>,
    /// DSP.
    dsp: Dsp,
    /// Output buffer.
    buf: AudioBuffer<f32>,
    resource_owner: Option<full_resource::Runtime>,
}

fn read_extradata(buf: &[u8]) -> Result<(IdentHeader, Setup)> {
    let is_xiph_laced = !buf.is_empty() && buf[0] == XIPH_LACED_LEADING_HEADER;
    if is_xiph_laced {
        let (pkt_ident, pkt_setup) = unpack_xiph_laced_extradata(buf)?;
        let ident = read_ident_header(&mut BufReader::new(pkt_ident))?;
        let setup = read_setup(&mut BufReader::new(pkt_setup), &ident)?;
        Ok((ident, setup))
    } else {
        let mut reader = BufReader::new(buf);
        let ident = read_ident_header(&mut reader)?;
        let setup = read_setup(&mut reader, &ident)?;
        Ok((ident, setup))
    }
}

impl VorbisDecoder {
    /// Construct the same selected codec using a borrowed authenticated plan.
    /// The allocator callback is supplied by the original Rust owner so the
    /// selected upstream crate retains its forbid(unsafe_code) guarantee.
    pub fn try_new_admitted(
        prepared: full_resource::Prepared<'_>,
        opts: &AudioDecoderOptions,
        canceled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        budget: full_resource::Budget,
        allocate: impl FnOnce(Self) -> Option<Box<Self>>,
    ) -> std::result::Result<(Box<Self>, full_resource::Receipt), resource::ConstructionError> {
        use full_resource::{Phase, Scope};
        let quote = prepared.quote();
        let scope = Scope::constructor(&prepared, canceled.clone(), budget)?;
        let made = (|| -> Result<Box<Self>> {
            let books = resource::construct_books(
                prepared.setup,
                resource::BookBudget::RequestedBytes(quote.books().peak_backing_bytes()),
                || canceled.load(std::sync::atomic::Ordering::Acquire),
            )
            .map_err(full_resource::bridge_quote_error)?;
            let end = books.quote().end_of_books_bit();
            let (books, _) = books.into_parts();
            let mut observer = full_resource::Current;
            let mut bits =
                symphonia_core::io::ObservedBitReaderRtl::new(&prepared.setup[7..], &mut observer);
            bits.ignore_bits((end - 56) as u32)?;
            let setup = read_setup_tail(&mut bits, &prepared.ident, books)?;
            let decoder = Self::from_setup(prepared.params, opts, prepared.ident, setup)?;
            full_resource::phase(Phase::Box)?;
            full_resource::request(std::alloc::Layout::new::<Self>())?;
            allocate(decoder)
                .ok_or_else(|| full_resource::allocation_failure(std::alloc::Layout::new::<Self>()))
        })();
        match made {
            Ok(mut decoder) => {
                if let Err(error) = full_resource::complete_constructor() {
                    let fault = full_resource::current_failure();
                    drop(decoder);
                    drop(scope);
                    return Err(match fault {
                        Some(q) => q.into(),
                        None => error.into(),
                    });
                }
                let owner = scope.finish();
                let receipt = owner.receipt();
                decoder.resource_owner = Some(owner);
                Ok((decoder, receipt))
            }
            Err(error) => {
                let fault = full_resource::current_failure();
                drop(scope);
                Err(match fault {
                    Some(q) => q.into(),
                    None => error.into(),
                })
            }
        }
    }
    pub fn try_new(params: &AudioCodecParameters, opts: &AudioDecoderOptions) -> Result<Self> {
        // This decoder only supports Vorbis.
        if params.codec != CODEC_ID_VORBIS {
            return unsupported_error("vorbis: invalid codec");
        }

        // Get the extra data (mandatory).
        let extra_data = match params.extra_data.as_ref() {
            Some(buf) => buf,
            _ => return unsupported_error("vorbis: missing extra data"),
        };

        // The extra data contains the identification and setup headers.
        let (ident, setup) = read_extradata(extra_data)?;
        Self::from_setup(params, opts, ident, setup)
    }

    /// Use the bounded, fallible book constructor for the same Vorbis decoder.
    /// The returned receipt covers codebooks only, not surrounding codec/DSP
    /// owners or carrier/source admission. No fallback factory is attempted.
    pub fn try_new_with_codebook_budget(
        params: &AudioCodecParameters,
        opts: &AudioDecoderOptions,
        budget: resource::BookBudget,
        mut canceled: impl FnMut() -> bool,
    ) -> std::result::Result<(Self, resource::BookConstructionReceipt), resource::ConstructionError>
    {
        if params.codec != CODEC_ID_VORBIS {
            return Err(resource::ConstructionError::Backend(
                symphonia_core::errors::Error::Unsupported("vorbis: invalid codec"),
            ));
        }
        let extra = params
            .extra_data
            .as_deref()
            .ok_or(resource::ConstructionError::Backend(
                symphonia_core::errors::Error::Unsupported("vorbis: missing extra data"),
            ))?;
        let (ident, setup_bytes) = if extra.first() == Some(&XIPH_LACED_LEADING_HEADER) {
            let (ident, setup) = unpack_xiph_laced_extradata(extra)?;
            (read_ident_header(&mut BufReader::new(ident))?, setup)
        } else {
            let mut reader = BufReader::new(extra);
            let ident = read_ident_header(&mut reader)?;
            (ident, reader.read_buf_bytes_available_ref())
        };
        let books = resource::construct_books(setup_bytes, budget, &mut canceled)?;
        if canceled() {
            return Err(resource::ConstructionError::canceled());
        }
        let end = books.quote().end_of_books_bit();
        let (books, receipt) = books.into_parts();
        let mut bs = BitReaderRtl::new(&setup_bytes[7..]);
        bs.ignore_bits((end - 56) as u32)?;
        let setup = read_setup_tail(&mut bs, &ident, books)?;
        if canceled() {
            return Err(resource::ConstructionError::canceled());
        }
        let decoder = Self::from_setup(params, opts, ident, setup)?;
        if canceled() {
            return Err(resource::ConstructionError::canceled());
        }
        Ok((decoder, receipt))
    }

    fn from_setup(
        params: &AudioCodecParameters,
        opts: &AudioDecoderOptions,
        ident: IdentHeader,
        setup: Setup,
    ) -> Result<Self> {
        use full_resource::{Current, Phase, phase};
        phase(Phase::Windows)?;
        let windows = Windows::new(1 << ident.bs0_exp, 1 << ident.bs1_exp)?;
        phase(Phase::Channels)?;
        let mut dsp_channels = full_resource::vector(usize::from(ident.n_channels))?;
        for _ in 0..ident.n_channels {
            dsp_channels.push(DspChannel::new(ident.bs0_exp, ident.bs1_exp)?);
        }
        let channels = match vorbis_channels_to_channels(ident.n_channels) {
            Some(c) => c,
            None => return unsupported_error("vorbis: unknown channel map"),
        };
        let spec = AudioSpec::new(ident.sample_rate, channels);
        phase(Phase::ShortImdct)?;
        let imdct_short = Imdct::try_new_observed((1 << ident.bs0_exp) >> 1, &mut Current)?;
        phase(Phase::LongImdct)?;
        let imdct_long = Imdct::try_new_observed((1 << ident.bs1_exp) >> 1, &mut Current)?;
        symphonia_core::dsp::fft::warm_fft_tables(
            (1 << ident.bs1_exp) >> 2,
            &mut full_resource::Process,
        )?;
        phase(Phase::Params)?;
        let params = clone_parameters(params)?;
        phase(Phase::Output)?;
        let buf = AudioBuffer::try_new_observed(spec, 1 << ident.bs1_exp, &mut Current)?;
        let dsp = Dsp {
            windows,
            channels: dsp_channels,
            imdct_short,
            imdct_long,
            prev_block_flag: None,
        };
        Ok(VorbisDecoder {
            opts: *opts,
            params,
            ident,
            codebooks: setup.codebooks,
            floors: setup.floors,
            residues: setup.residues,
            modes: setup.modes,
            mappings: setup.mappings,
            dsp,
            buf,
            resource_owner: None,
        })
    }

    fn decode_inner(&mut self, packet: &PacketRef<'_>) -> Result<()> {
        let mut bs = BitReaderRtl::new(packet.data);

        // Section 4.3.1 - Packet Type, Mode, and Window Decode

        // First bit must be 0 to indicate audio packet.
        if bs.read_bool()? {
            return decode_error("vorbis: not an audio packet");
        }

        let num_modes = self.modes.len() - 1;

        let mode_number = bs.read_bits_leq32(common::ilog(num_modes as u32))? as usize;

        if mode_number >= self.modes.len() {
            return decode_error("vorbis: invalid packet mode number");
        }

        let mode = &self.modes[mode_number];
        let mapping = &self.mappings[usize::from(mode.mapping)];

        let (bs_exp, imdct) = if mode.block_flag {
            // This packet (block) uses a long window. Do not use the window flags since they may
            // be wrong.
            let _prev_window_flag = bs.read_bool()?;
            let _next_window_flag = bs.read_bool()?;

            (self.ident.bs1_exp, &mut self.dsp.imdct_long)
        } else {
            // This packet (block) uses a short window.
            (self.ident.bs0_exp, &mut self.dsp.imdct_short)
        };

        // Block, and half-block size
        let n = 1 << bs_exp;
        let n2 = n >> 1;

        // Section 4.3.2 - Floor Curve Decode

        // Read the floors from the packet. There is one floor per audio channel. Each mapping will
        // have one multiplex (submap number) per audio channel. Therefore, iterate over all
        // muxes in the mapping, and read the floor.
        for (&submap_num, ch) in mapping.multiplex.iter().zip(&mut self.dsp.channels) {
            let submap = &mapping.submaps[submap_num as usize];
            let floor = &mut self.floors[submap.floor as usize];

            // Read the floor from the bitstream.
            floor.read_channel(&mut bs, &self.codebooks)?;

            ch.do_not_decode = floor.is_unused();

            if !ch.do_not_decode {
                // Since the same floor can be used by multiple channels and thus overwrite the
                // data just read from the bitstream, synthesize the floor curve for this channel
                // now and save it for audio synthesis later.
                floor.synthesis(bs_exp, &mut ch.floor)?;
            } else {
                // If the channel is unused, zero the floor vector.
                ch.floor[..n2].fill(0.0);
            }
        }

        // Section 4.3.3 - Non-zero Vector Propagate

        // If within a pair of coupled channels, one channel has an unused floor (do_not_decode
        // is true for that channel), but the other channel is used, then both channels must have
        // do_not_decode unset.
        for couple in &mapping.couplings {
            let magnitude_ch_idx = usize::from(couple.magnitude_ch);
            let angle_ch_idx = usize::from(couple.angle_ch);

            if self.dsp.channels[magnitude_ch_idx].do_not_decode
                != self.dsp.channels[angle_ch_idx].do_not_decode
            {
                self.dsp.channels[magnitude_ch_idx].do_not_decode = false;
                self.dsp.channels[angle_ch_idx].do_not_decode = false;
            }
        }

        // Section 4.3.4 - Residue Decode

        for (submap_idx, submap) in mapping.submaps.iter().enumerate() {
            let mut residue_channels: BitSet256 = Default::default();

            // Find the channels using this submap.
            for (c, &ch_submap_idx) in mapping.multiplex.iter().enumerate() {
                if submap_idx == usize::from(ch_submap_idx) {
                    residue_channels.set(c)
                }
            }

            let residue = &mut self.residues[submap.residue as usize];

            residue.read_residue(
                &mut bs,
                bs_exp,
                &self.codebooks,
                &residue_channels,
                &mut self.dsp.channels,
            )?;
        }

        // Section 4.3.5 - Inverse Coupling

        for coupling in mapping.couplings.iter().rev() {
            debug_assert!(coupling.magnitude_ch != coupling.angle_ch);

            // Get mutable reference to each channel in the pair.
            let (magnitude_ch, angle_ch) = if coupling.magnitude_ch < coupling.angle_ch {
                // Magnitude channel index < angle channel index.
                let (a, b) = self.dsp.channels.split_at_mut(coupling.angle_ch as usize);
                (&mut a[coupling.magnitude_ch as usize], &mut b[0])
            } else {
                // Angle channel index < magnitude channel index.
                let (a, b) = self
                    .dsp
                    .channels
                    .split_at_mut(coupling.magnitude_ch as usize);
                (&mut b[0], &mut a[coupling.angle_ch as usize])
            };

            for (m, a) in magnitude_ch.residue[..n2]
                .iter_mut()
                .zip(&mut angle_ch.residue[..n2])
            {
                let (new_m, new_a) = if *m > 0.0 {
                    if *a > 0.0 {
                        (*m, *m - *a)
                    } else {
                        (*m + *a, *m)
                    }
                } else {
                    if *a > 0.0 {
                        (*m, *m + *a)
                    } else {
                        (*m - *a, *m)
                    }
                };

                *m = new_m;
                *a = new_a;
            }
        }

        // Section 4.3.6 - Dot Product

        for channel in self.dsp.channels.iter_mut() {
            // If the channel is marked as do not decode, the floor vector is all 0. Therefore the
            // dot product will be 0.
            if channel.do_not_decode {
                continue;
            }

            for (f, r) in channel.floor[..n2]
                .iter_mut()
                .zip(&mut channel.residue[..n2])
            {
                *f *= *r;
            }
        }

        // Combined Section 4.3.7 and 4.3.8 - Inverse MDCT and Overlap-add (Synthesis)
        self.buf.clear();

        // Calculate the output length and reserve space in the output buffer. If there was no
        // previous packet, then use the current block size so the rendered length is half the
        // current block size.
        let prev_block_flag = self.dsp.prev_block_flag.unwrap_or(mode.block_flag);

        let prev_block_n = 1
            << if prev_block_flag {
                self.ident.bs1_exp
            } else {
                self.ident.bs0_exp
            };

        self.buf.render_uninit(Some((prev_block_n + n) / 4));

        // Render all the audio channels.
        for (i, channel) in self.dsp.channels.iter_mut().enumerate() {
            let ch_idx = map_vorbis_channel(self.ident.n_channels, i);
            let plane = match self.buf.plane_mut(ch_idx) {
                Some(p) => p,
                None => return decode_error("vorbis: missing audio plane"),
            };
            channel.synth(
                mode.block_flag,
                prev_block_flag,
                &self.dsp.windows,
                imdct,
                plane,
            );
        }

        // Trim gaps.
        if self.opts.gapless {
            if self.dsp.prev_block_flag.is_none() {
                // The first packet after a decoder reset is silenced when trimming gaps.
                self.buf.clear();
            } else {
                self.buf.trim(
                    packet.trim_start.get() as usize,
                    packet.trim_end.get() as usize,
                );
            }
        }

        // Update the previous block flag.
        self.dsp.prev_block_flag = Some(mode.block_flag);

        Ok(())
    }
}

impl AudioDecoder for VorbisDecoder {
    fn reset(&mut self) {
        self.dsp.reset();
    }

    fn codec_info(&self) -> &CodecInfo {
        // Only one codec is supported.
        &Self::supported_codecs()
            .first()
            .expect("at least one codec registered")
            .info
    }

    fn codec_params(&self) -> &AudioCodecParameters {
        &self.params
    }

    fn decode_ref(&mut self, packet: &PacketRef<'_>) -> Result<GenericAudioBufferRef<'_>> {
        let result = if let Some(owner) = self.resource_owner.take() {
            let bound = owner
                .packet_work_bound(packet.data.len())
                .map_err(full_resource::bridge_quote_error)?;
            let scope = full_resource::Scope::packet(owner, bound)
                .map_err(full_resource::bridge_quote_error)?;
            let result = self.decode_inner(packet);
            self.resource_owner = Some(scope.finish());
            result
        } else {
            self.decode_inner(packet)
        };
        if let Err(e) = result {
            self.buf.clear();
            Err(e)
        } else {
            Ok(self.buf.as_generic_audio_buffer_ref())
        }
    }

    fn finalize(&mut self) -> FinalizeResult {
        Default::default()
    }

    fn last_decoded(&self) -> GenericAudioBufferRef<'_> {
        self.buf.as_generic_audio_buffer_ref()
    }
}

impl RegisterableAudioDecoder for VorbisDecoder {
    fn try_registry_new(
        params: &AudioCodecParameters,
        opts: &AudioDecoderOptions,
    ) -> Result<Box<dyn AudioDecoder>>
    where
        Self: Sized,
    {
        Ok(Box::new(VorbisDecoder::try_new(params, opts)?))
    }

    fn supported_codecs() -> &'static [SupportedAudioCodec] {
        &[support_audio_codec!(CODEC_ID_VORBIS, "vorbis", "Vorbis")]
    }
}

#[derive(Debug)]
struct IdentHeader {
    n_channels: u8,
    sample_rate: u32,
    bs0_exp: u8,
    bs1_exp: u8,
}

/// The packet type for an identification header.
const VORBIS_PACKET_TYPE_IDENTIFICATION: u8 = 1;
/// The packet type for a setup header.
const VORBIS_PACKET_TYPE_SETUP: u8 = 5;

/// The common header packet signature.
const VORBIS_HEADER_PACKET_SIGNATURE: &[u8] = b"vorbis";

/// The Vorbis version supported by this mapper.
const VORBIS_VERSION: u32 = 0;

/// The minimum block size (64) expressed as a power-of-2 exponent.
const VORBIS_BLOCKSIZE_MIN: u8 = 6;
/// The maximum block size (8192) expressed as a power-of-2 exponent.
const VORBIS_BLOCKSIZE_MAX: u8 = 13;

fn read_ident_header<B: ReadBytes>(reader: &mut B) -> Result<IdentHeader> {
    // The packet type must be an identification header.
    let packet_type = reader.read_u8()?;

    if packet_type != VORBIS_PACKET_TYPE_IDENTIFICATION {
        return decode_error("vorbis: invalid packet type for identification header");
    }

    // Next, the header packet signature must be correct.
    let mut packet_sig_buf = [0; 6];
    reader.read_buf_exact(&mut packet_sig_buf)?;

    if packet_sig_buf != VORBIS_HEADER_PACKET_SIGNATURE {
        return decode_error("vorbis: invalid header signature");
    }

    // Next, the Vorbis version must be 0.
    let version = reader.read_u32()?;

    if version != VORBIS_VERSION {
        return unsupported_error("vorbis: only vorbis 1 is supported");
    }

    // Next, the number of channels and sample rate must be non-zero.
    let n_channels = reader.read_u8()?;

    if n_channels == 0 {
        return decode_error("vorbis: number of channels cannot be 0");
    }

    // This is a Symphonia limitation.
    if n_channels > 32 {
        return unsupported_error("vorbis: only a maximum of 32 channels are supported");
    }

    let sample_rate = reader.read_u32()?;

    if sample_rate == 0 {
        return decode_error("vorbis: sample rate cannot be 0");
    }

    // Read the bitrate range.
    let _bitrate_max = reader.read_u32()?;
    let _bitrate_nom = reader.read_u32()?;
    let _bitrate_min = reader.read_u32()?;

    // Next, blocksize_0 and blocksize_1 are packed into a single byte.
    let block_sizes = reader.read_u8()?;

    let bs0_exp = (block_sizes & 0x0f) >> 0;
    let bs1_exp = (block_sizes & 0xf0) >> 4;

    // The block sizes must not exceed the bounds.
    if bs0_exp < VORBIS_BLOCKSIZE_MIN || bs0_exp > VORBIS_BLOCKSIZE_MAX {
        return decode_error("vorbis: blocksize_0 out-of-bounds");
    }

    if bs1_exp < VORBIS_BLOCKSIZE_MIN || bs1_exp > VORBIS_BLOCKSIZE_MAX {
        return decode_error("vorbis: blocksize_1 out-of-bounds");
    }

    // Blocksize_0 must be >= blocksize_1
    if bs0_exp > bs1_exp {
        return decode_error("vorbis: blocksize_0 exceeds blocksize_1");
    }

    // Framing flag must be set.
    if reader.read_u8()? != 0x1 {
        return decode_error("vorbis: ident header framing flag unset");
    }

    Ok(IdentHeader {
        n_channels,
        sample_rate,
        bs0_exp,
        bs1_exp,
    })
}

struct Setup {
    codebooks: Vec<VorbisCodebook>,
    floors: Vec<FloorNode>,
    residues: Vec<Residue>,
    mappings: Vec<Mapping>,
    modes: Vec<Mode>,
}

fn read_setup(reader: &mut BufReader<'_>, ident: &IdentHeader) -> Result<Setup> {
    // The packet type must be an setup header.
    let packet_type = reader.read_u8()?;

    if packet_type != VORBIS_PACKET_TYPE_SETUP {
        return decode_error("vorbis: invalid packet type for setup header");
    }

    // Next, the setup packet signature must be correct.
    let mut packet_sig_buf = [0; 6];
    reader.read_buf_exact(&mut packet_sig_buf)?;

    if packet_sig_buf != VORBIS_HEADER_PACKET_SIGNATURE {
        return decode_error("vorbis: invalid setup header signature");
    }

    // The remaining portion of the setup header packet is read bitwise.
    let mut bs = BitReaderRtl::new(reader.read_buf_bytes_available_ref());

    // Read codebooks.
    let codebooks = read_codebooks(&mut bs)?;

    read_setup_tail(&mut bs, ident, codebooks)
}

fn read_setup_tail<B: ReadBitsRtl + FiniteBitStream>(
    bs: &mut B,
    ident: &IdentHeader,
    codebooks: Vec<VorbisCodebook>,
) -> Result<Setup> {
    // Read time-domain transforms (placeholders in Vorbis 1).
    read_time_domain_transforms(bs)?;

    // Read floors.
    full_resource::phase(full_resource::Phase::Floors)?;
    let floors = read_floors(bs, ident.bs0_exp, ident.bs1_exp, codebooks.len() as u16)?;

    // Read residues.
    full_resource::phase(full_resource::Phase::Residues)?;
    let residues = read_residues(bs, codebooks.len() as u16)?;

    // Read channel mappings.
    full_resource::phase(full_resource::Phase::Mappings)?;
    let mappings = read_mappings(
        bs,
        ident.n_channels,
        floors.len() as u8,
        residues.len() as u8,
    )?;

    // Read modes.
    full_resource::phase(full_resource::Phase::Modes)?;
    let modes = read_modes(bs, mappings.len() as u8)?;

    // Framing flag must be set.
    if !bs.read_bool()? {
        return decode_error("vorbis: setup header framing flag unset");
    }

    if bs.bits_left() > 0 {
        debug!("vorbis: leftover bits in setup head extra data");
    }

    Ok(Setup {
        codebooks,
        floors,
        residues,
        mappings,
        modes,
    })
}

fn read_codebooks(bs: &mut BitReaderRtl<'_>) -> Result<Vec<VorbisCodebook>> {
    let count = bs.read_bits_leq32(8)? + 1;
    (0..count).map(|_| VorbisCodebook::read(bs)).collect()
}

fn read_time_domain_transforms<B: ReadBitsRtl>(bs: &mut B) -> Result<()> {
    let count = bs.read_bits_leq32(6)? + 1;

    for _ in 0..count {
        // All these values are placeholders and must be 0.
        if bs.read_bits_leq32(16)? != 0 {
            return decode_error("vorbis: invalid time domain tranform");
        }
    }

    Ok(())
}

fn read_floors<B: ReadBitsRtl>(
    bs: &mut B,
    bs0_exp: u8,
    bs1_exp: u8,
    max_codebook: u16,
) -> Result<Vec<FloorNode>> {
    let count = bs.read_bits_leq32(6)? + 1;
    let mut out = full_resource::vector(count as usize)?;
    for _ in 0..count {
        out.push(read_floor(bs, bs0_exp, bs1_exp, max_codebook)?);
    }
    Ok(out)
}

fn read_floor<B: ReadBitsRtl>(
    bs: &mut B,
    bs0_exp: u8,
    bs1_exp: u8,
    max_codebook: u16,
) -> Result<FloorNode> {
    let floor_type = bs.read_bits_leq32(16)?;

    match floor_type {
        0 => Floor0::try_read(bs, bs0_exp, bs1_exp, max_codebook),
        1 => Floor1::try_read(bs, max_codebook),
        _ => decode_error("vorbis: invalid floor type"),
    }
}

fn read_residues<B: ReadBitsRtl>(bs: &mut B, max_codebook: u16) -> Result<Vec<Residue>> {
    let count = bs.read_bits_leq32(6)? + 1;
    let mut out = full_resource::vector(count as usize)?;
    for index in 0..count {
        let mut r = read_residue(bs, max_codebook)?;
        r.resource_index = index as usize;
        out.push(r);
    }
    Ok(out)
}

fn read_residue<B: ReadBitsRtl>(bs: &mut B, max_codebook: u16) -> Result<Residue> {
    let residue_type = bs.read_bits_leq32(16)? as u16;

    match residue_type {
        0..=2 => Residue::try_read(bs, residue_type, max_codebook),
        _ => decode_error("vorbis: invalid residue type"),
    }
}

fn read_mappings<B: ReadBitsRtl>(
    bs: &mut B,
    audio_channels: u8,
    max_floor: u8,
    max_residue: u8,
) -> Result<Vec<Mapping>> {
    let count = bs.read_bits_leq32(6)? + 1;
    let mut out = full_resource::vector(count as usize)?;
    for _ in 0..count {
        out.push(read_mapping(bs, audio_channels, max_floor, max_residue)?);
    }
    Ok(out)
}

fn read_mapping<B: ReadBitsRtl>(
    bs: &mut B,
    audio_channels: u8,
    max_floor: u8,
    max_residue: u8,
) -> Result<Mapping> {
    let mapping_type = bs.read_bits_leq32(16)?;

    match mapping_type {
        0 => read_mapping_type0(bs, audio_channels, max_floor, max_residue),
        _ => decode_error("vorbis: invalid mapping type"),
    }
}

fn read_modes<B: ReadBitsRtl>(bs: &mut B, max_mapping: u8) -> Result<Vec<Mode>> {
    let count = bs.read_bits_leq32(6)? + 1;
    let mut out = full_resource::vector(count as usize)?;
    for _ in 0..count {
        out.push(read_mode(bs, max_mapping)?);
    }
    Ok(out)
}

#[derive(Debug)]
struct ChannelCouple {
    magnitude_ch: u8,
    angle_ch: u8,
}

#[derive(Debug)]
struct SubMap {
    floor: u8,
    residue: u8,
}

#[derive(Debug)]
struct Mapping {
    couplings: Vec<ChannelCouple>,
    multiplex: Vec<u8>,
    submaps: Vec<SubMap>,
}

fn read_mapping_type0<B: ReadBitsRtl>(
    bs: &mut B,
    audio_channels: u8,
    max_floor: u8,
    max_residue: u8,
) -> Result<Mapping> {
    let num_submaps = if bs.read_bool()? {
        bs.read_bits_leq32(4)? as u8 + 1
    } else {
        1
    };

    let mut couplings = Vec::new();

    if bs.read_bool()? {
        // Number of channel couplings (up-to 256).
        let coupling_steps = bs.read_bits_leq32(8)? as u16 + 1;

        // Reserve space.
        couplings = full_resource::vector(usize::from(coupling_steps))?;

        // The maximum channel number.
        let max_ch = audio_channels - 1;

        // The number of bits to read for the magnitude and angle channel numbers. Never exceeds 8.
        let coupling_bits = ilog(u32::from(max_ch));
        debug_assert!(coupling_bits <= 8);

        // Read each channel coupling.
        for _ in 0..coupling_steps {
            let magnitude_ch = bs.read_bits_leq32(coupling_bits)? as u8;
            let angle_ch = bs.read_bits_leq32(coupling_bits)? as u8;

            // Ensure the channels to be coupled are not the same, and that neither channel number
            // exceeds the maximum channel in the stream.
            if magnitude_ch == angle_ch || magnitude_ch > max_ch || angle_ch > max_ch {
                return decode_error("vorbis: invalid channel coupling");
            }

            couplings.push(ChannelCouple {
                magnitude_ch,
                angle_ch,
            });
        }
    }

    if bs.read_bits_leq32(2)? != 0 {
        return decode_error("vorbis: reserved mapping bits non-zero");
    }

    let mut multiplex = full_resource::vector(usize::from(audio_channels))?;

    // If the number of submaps is > 1 read the multiplex numbers from the bitstream, otherwise
    // they're all 0.
    if num_submaps > 1 {
        for _ in 0..audio_channels {
            let mux = bs.read_bits_leq32(4)? as u8;

            if mux >= num_submaps {
                return decode_error("vorbis: invalid channel multiplex");
            }

            multiplex.push(mux);
        }
    } else {
        multiplex.resize(usize::from(audio_channels), 0);
    }

    let mut submaps = full_resource::vector(usize::from(num_submaps))?;

    for _ in 0..num_submaps {
        // Unused.
        let _ = bs.read_bits_leq32(8)?;

        // The floor to use.
        let floor = bs.read_bits_leq32(8)? as u8;

        if floor >= max_floor {
            return decode_error("vorbis: invalid floor for mapping");
        }

        // The residue to use.
        let residue = bs.read_bits_leq32(8)? as u8;

        if residue >= max_residue {
            return decode_error("vorbis: invalid residue for mapping");
        }

        submaps.push(SubMap { floor, residue });
    }

    let mapping = Mapping {
        couplings,
        multiplex,
        submaps,
    };

    Ok(mapping)
}

#[derive(Debug)]
struct Mode {
    block_flag: bool,
    mapping: u8,
}

fn read_mode<B: ReadBitsRtl>(bs: &mut B, max_mapping: u8) -> Result<Mode> {
    let block_flag = bs.read_bool()?;
    let window_type = bs.read_bits_leq32(16)? as u16;
    let transform_type = bs.read_bits_leq32(16)? as u16;
    let mapping = bs.read_bits_leq32(8)? as u8;

    // Only window type 0 is allowed in Vorbis 1 (section 4.2.4).
    if window_type != 0 {
        return decode_error("vorbis: invalid window type for mode");
    }

    // Only transform type 0 is allowed in Vorbis 1 (section 4.2.4).
    if transform_type != 0 {
        return decode_error("vorbis: invalid transform type for mode");
    }

    // Mapping number must be exist.
    if mapping >= max_mapping {
        return decode_error("vorbis: invalid mode mapping");
    }

    let mode = Mode {
        block_flag,
        mapping,
    };

    Ok(mode)
}

/// Map a Vorbis channel index to an audio buffer channel index given the channel map implied by the
/// total number of channels.
///
/// See channel map as defined in section 4.3.9 of the Vorbis I specification.
fn map_vorbis_channel(num_channels: u8, ch: usize) -> usize {
    // This pre-condition should always be true.
    assert!(ch < usize::from(num_channels));

    let mapped_ch: u8 = match num_channels {
        1 => [0][ch],                      // FL
        2 => [0, 1][ch],                   // FL, FR
        3 => [0, 2, 1][ch],                // FL, FC, FR
        4 => [0, 1, 2, 3][ch],             // FL, FR, RL, RR
        5 => [0, 2, 1, 3, 4][ch],          // FL, FC, FR, RL, RR
        6 => [0, 2, 1, 4, 5, 3][ch],       // FL, FC, FR, RL, RR, LFE
        7 => [0, 2, 1, 5, 6, 4, 3][ch],    // FL, FC, FR, SL, SR, RC, LFE
        8 => [0, 2, 1, 6, 7, 4, 5, 3][ch], // FL, FC, FR, SL, SR, RL, RR, LFE
        _ => return ch,
    };

    usize::from(mapped_ch)
}

fn clone_parameters(p: &AudioCodecParameters) -> Result<AudioCodecParameters> {
    let extra_data = if let Some(bytes) = p.extra_data.as_deref() {
        let mut copy = full_resource::vector(bytes.len())?;
        for chunk in bytes.chunks(256) {
            full_resource::work(chunk.len() as u64)?;
            copy.extend_from_slice(chunk);
        }
        Some(copy.into_boxed_slice())
    } else {
        None
    };
    Ok(AudioCodecParameters {
        codec: p.codec,
        profile: p.profile,
        sample_rate: p.sample_rate,
        sample_format: p.sample_format,
        bits_per_sample: p.bits_per_sample,
        bits_per_coded_sample: p.bits_per_coded_sample,
        channels: p.channels.clone(),
        max_frames_per_packet: p.max_frames_per_packet,
        verification_check: p.verification_check,
        frames_per_block: p.frames_per_block,
        extra_data,
    })
}
