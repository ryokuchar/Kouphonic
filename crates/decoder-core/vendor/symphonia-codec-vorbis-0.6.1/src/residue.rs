// Symphonia
// Copyright (c) 2019-2026 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::full_resource as memory;
use std::alloc::Layout;
use std::cmp::min;
use std::convert::TryInto;
use std::io;

use symphonia_core::errors::{Error, Result, decode_error};
use symphonia_core::io::{BitReaderRtl, ReadBitsRtl};

use super::DspChannel;
use super::codebook::VorbisCodebook;
use super::common::*;

#[derive(Debug, Default)]
struct ResidueVqClass {
    books: [u8; 8],
    is_used: u8,
}

impl ResidueVqClass {
    #[inline(always)]
    fn is_used(&self, pass: usize) -> bool {
        debug_assert!(pass < 8);
        self.is_used & (1 << pass) != 0
    }
}

#[derive(Debug)]
struct ResidueSetup {
    /// The residue format.
    residue_type: u16,
    /// The residue's starting offset.
    residue_begin: u32,
    /// The residue's ending offset.
    residue_end: u32,
    /// Residue partition size (max. value 2^24).
    residue_partition_size: u32,
    /// Residue classifications (max. value 64).
    residue_classifications: u8,
    /// Codebook for reading partition classifications.
    residue_classbook: u8,
    /// Codebooks for each partition classification.
    residue_vq_class: Vec<ResidueVqClass>,
    /// The maximum pass.
    residue_max_pass: usize,
}

#[derive(Debug)]
pub struct Residue {
    pub(crate) resource_index: usize,
    setup: ResidueSetup,
    /// Classifications vector.
    part_classes: Vec<u8>,
    /// Vector to read interleaved format 2 residuals.
    type2_buf: Vec<f32>,
}

impl Residue {
    pub fn try_read<B: ReadBitsRtl>(
        bs: &mut B,
        residue_type: u16,
        max_codebook: u16,
    ) -> Result<Self> {
        let setup = Self::read_setup(bs, residue_type, max_codebook)?;

        Ok(Residue {
            resource_index: 0,
            setup,
            part_classes: Default::default(),
            type2_buf: Default::default(),
        })
    }

    fn read_setup<B: ReadBitsRtl>(
        bs: &mut B,
        residue_type: u16,
        max_codebook: u16,
    ) -> Result<ResidueSetup> {
        let residue_begin = bs.read_bits_leq32(24)?;
        let residue_end = bs.read_bits_leq32(24)?;
        let residue_partition_size = bs.read_bits_leq32(24)? + 1;
        let residue_classifications = bs.read_bits_leq32(6)? as u8 + 1;
        let residue_classbook = bs.read_bits_leq32(8)? as u8;

        if u16::from(residue_classbook) >= max_codebook {
            return decode_error("vorbis: invalid codebook for residue classbook");
        }

        if residue_end < residue_begin {
            return decode_error("vorbis: invalid residue begin and end");
        }

        let mut residue_vq_books =
            memory::vector::<ResidueVqClass>(usize::from(residue_classifications))?;

        for _ in 0..residue_classifications {
            let low_bits = bs.read_bits_leq32(3)? as u8;

            let high_bits = if bs.read_bool()? {
                bs.read_bits_leq32(5)? as u8
            } else {
                0
            };

            let is_used = (high_bits << 3) | low_bits;

            residue_vq_books.push(ResidueVqClass {
                is_used,
                books: [0; 8],
            });
        }

        let mut residue_max_pass = 0;

        for vq_books in &mut residue_vq_books {
            // For each set of residue codebooks, if the codebook is used, read the codebook
            // number.
            for (j, book) in vq_books.books.iter_mut().enumerate() {
                // Is a codebook used?
                let is_codebook_used = vq_books.is_used & (1 << j) != 0;

                if is_codebook_used {
                    // Read the codebook number.
                    *book = bs.read_bits_leq32(8)? as u8;

                    // Zero is a legal index; the index must exist in this stream.
                    if u16::from(*book) >= max_codebook {
                        return decode_error("vorbis: invalid codebook for residue");
                    }

                    residue_max_pass = residue_max_pass.max(j);
                }
            }
        }

        let residue = ResidueSetup {
            residue_type,
            residue_begin,
            residue_end,
            residue_partition_size,
            residue_classifications,
            residue_classbook,
            residue_vq_class: residue_vq_books,
            residue_max_pass,
        };

        Ok(residue)
    }

    pub fn read_residue(
        &mut self,
        bs: &mut BitReaderRtl<'_>,
        bs_exp: u8,
        codebooks: &[VorbisCodebook],
        residue_channels: &BitSet256,
        channels: &mut [DspChannel],
    ) -> Result<()> {
        let result = if self.setup.residue_type == 2 {
            self.read_residue_inner_type_2(bs, bs_exp, codebooks, residue_channels, channels)
        } else {
            self.read_residue_inner_type_0_1(bs, bs_exp, codebooks, residue_channels, channels)
        };

        // Read the residue, and ignore end-of-bitstream errors which are legal.
        match result {
            Ok(_) => (),
            // An end-of-bitstream error is classified under ErrorKind::Other. This condition
            // should not be treated as an error.
            Err(Error::IoError(ref e)) if e.kind() == io::ErrorKind::Other => (),
            Err(e) => return Err(e),
        };

        // For format 2, the residue vectors for all channels are interleaved together into one
        // large vector. This vector is in the scratch-pad buffer and can now be de-interleaved
        // into the channel buffers.
        if self.setup.residue_type == 2 {
            self.deinterleave_2(residue_channels, channels);
        }

        Ok(())
    }

    /// Deinterleave samples from the type 2 format buffer into channel buffers.
    fn deinterleave_2(&mut self, residue_channels: &BitSet256, channels: &mut [DspChannel]) {
        match residue_channels.count() {
            0 => (),
            2 => {
                // Two channel deinterleave.
                let (ch0, ch1) = {
                    let mut iter = residue_channels.iter();

                    // Get indicies of first two channels in the residue.
                    let ch0 = iter.next().expect("residue_channels.count() == 2");
                    let ch1 = iter.next().expect("residue_channels.count() == 2");

                    // Get references to the channels.
                    let (a, b) = channels.split_at_mut(ch1);

                    (&mut a[ch0], &mut b[0])
                };

                // Deinterleave.
                for ((buf, chan0), chan1) in self
                    .type2_buf
                    .chunks_exact(2)
                    .zip(ch0.residue.iter_mut())
                    .zip(ch1.residue.iter_mut())
                {
                    *chan0 = buf[0];
                    *chan1 = buf[1];
                }
            }
            stride => {
                // Generic deinterleave.
                for (i, ch) in residue_channels.iter().enumerate() {
                    let channel = &mut channels[ch];

                    let iter = self.type2_buf.chunks_exact(stride).map(|c| c[i]);

                    for (o, i) in channel.residue.iter_mut().zip(iter) {
                        *o = i;
                    }
                }
            }
        }
    }

    fn read_residue_inner_type_2(
        &mut self,
        bs: &mut BitReaderRtl<'_>,
        bs_exp: u8,
        codebooks: &[VorbisCodebook],
        residue_channels: &BitSet256,
        channels: &mut [DspChannel],
    ) -> Result<()> {
        let class_book = &codebooks[self.setup.residue_classbook as usize];

        // The actual length of the entire residue vector for a channel (formats 0 and 1), or all
        // interleaved channels (format 2).
        let full_residue_len = ((1 << bs_exp) >> 1) * residue_channels.count();

        // The range of the residue vector being decoded.
        let limit_residue_begin = min(self.setup.residue_begin as usize, full_residue_len);
        let limit_residue_end = min(self.setup.residue_end as usize, full_residue_len);

        // Length of the decoded part of the residue vector.
        let residue_len = limit_residue_end - limit_residue_begin;

        // Number of partitions per classword.
        let parts_per_classword = class_book.dimensions();

        // Number of partitions to read.
        let parts_to_read = residue_len / self.setup.residue_partition_size as usize;

        // Reserve partition classification space.
        self.prepare_partition_classes(parts_to_read)?;

        // Reserve the type 2 interleave buffer storage, and zero all samples.
        self.prepare_type_2_format_buffer(full_residue_len)?;

        // If all channels are marked do-not-decode then exit immediately.
        let has_channel_to_decode = residue_channels
            .iter()
            .fold(false, |val, ch| val | !channels[ch].do_not_decode);

        if !has_channel_to_decode {
            return Ok(());
        }

        if parts_to_read == 0 {
            return Ok(());
        }
        if parts_per_classword == 0 {
            return decode_error("vorbis: active residue classbook has zero dimensions");
        }
        let part_size = self.setup.residue_partition_size as usize;

        // Residues may be encoded in up-to 8 passes. Fewer passes may be encoded by prematurely
        // "ending" the packet. This means that an end-of-bitstream error is actually NOT an error.
        for pass in 0..self.setup.residue_max_pass + 1 {
            // Iterate over the partitions in batches grouped by classword.
            for part_first in (0..parts_to_read).step_by(parts_per_classword as usize) {
                memory::work(1)?;
                // The class assignments for each partition in the classword group are only
                // encoded in the first pass.
                if pass == 0 {
                    let code = class_book.read_scalar(bs)?;

                    decode_classes(
                        code,
                        parts_per_classword,
                        self.setup.residue_classifications as u32,
                        &mut self.part_classes[part_first..parts_to_read],
                    )?;
                }

                // The last partition in this batch of partitions, being careful not to exceed the
                // total number of partitions.
                let part_last = min(parts_to_read, part_first + parts_per_classword as usize);

                // Iterate over all partitions belonging to the current classword group.
                for part in part_first..part_last {
                    let vq_class = &self.setup.residue_vq_class[self.part_classes[part] as usize];

                    if vq_class.is_used(pass) {
                        let vq_book = &codebooks[vq_class.books[pass] as usize];

                        let part_start = limit_residue_begin + part_size * part;

                        // Residue type 2 is implemented in term of type 1.
                        read_residue_partition_format1(
                            bs,
                            vq_book,
                            &mut self.type2_buf[part_start..part_start + part_size],
                        )?;
                    }
                }
                // End of partition batch iteration.
            }
            // End of pass iteration.
        }

        Ok(())
    }

    fn read_residue_inner_type_0_1(
        &mut self,
        bs: &mut BitReaderRtl<'_>,
        bs_exp: u8,
        codebooks: &[VorbisCodebook],
        residue_channels: &BitSet256,
        channels: &mut [DspChannel],
    ) -> Result<()> {
        let class_book = &codebooks[self.setup.residue_classbook as usize];

        // The actual length of the entire residue vector for a channel (formats 0 and 1), or all
        // interleaved channels (format 2).
        let full_residue_len = (1 << bs_exp) >> 1;

        // The range of the residue vector being decoded.
        let limit_residue_begin = min(self.setup.residue_begin as usize, full_residue_len);
        let limit_residue_end = min(self.setup.residue_end as usize, full_residue_len);

        // Length of the decoded part of the residue vector.
        let residue_len = limit_residue_end - limit_residue_begin;

        // Number of partitions per classword.
        let parts_per_classword = class_book.dimensions();

        // Number of partitions to read.
        let parts_to_read = residue_len / self.setup.residue_partition_size as usize;

        // Reserve partition classification space.
        self.prepare_partition_classes(parts_to_read * residue_channels.count())?;

        let mut has_channel_to_decode = false;

        for ch in residue_channels.iter() {
            // Record if the channel needs to be decoded.
            has_channel_to_decode |= !channels[ch].do_not_decode;

            // Zero the channel residue buffer.
            channels[ch].residue[..full_residue_len].fill(0.0);
        }

        // If all channels are marked do-not-decode then exit immediately.
        if !has_channel_to_decode {
            return Ok(());
        }

        if parts_to_read == 0 {
            return Ok(());
        }
        if parts_per_classword == 0 {
            return decode_error("vorbis: active residue classbook has zero dimensions");
        }
        let part_size = self.setup.residue_partition_size as usize;

        // Residues may be encoded in up-to 8 passes. Fewer passes may be encoded by prematurely
        // "ending" the packet. This means that an end-of-bitstream error is actually NOT an error.
        for pass in 0..self.setup.residue_max_pass + 1 {
            // Iterate over the partitions in batches grouped by classword.
            for part_first in (0..parts_to_read).step_by(parts_per_classword as usize) {
                memory::work(1)?;
                // The class assignments for each partition in the classword group are only
                // encoded in the first pass.
                if pass == 0 {
                    for (i, ch) in residue_channels.iter().enumerate() {
                        let channel = &channels[ch];

                        // If the channel is marked do-not-decode then advance to the next
                        // channel.
                        if channel.do_not_decode {
                            continue;
                        }

                        let code = class_book.read_scalar(bs)?;

                        decode_classes(
                            code,
                            parts_per_classword,
                            self.setup.residue_classifications as u32,
                            &mut self.part_classes
                                [part_first + i * parts_to_read..(i + 1) * parts_to_read],
                        )?;
                    }
                }

                // The last partition in this batch of partitions, being careful not to exceed the
                // total number of partitions.
                let part_last = min(parts_to_read, part_first + parts_per_classword as usize);

                // Iterate over all partitions belonging to the current classword group.
                for part in part_first..part_last {
                    // Iterate over each channel vector in the partition.
                    for (i, ch) in residue_channels.iter().enumerate() {
                        let channel = &mut channels[ch];

                        // If the channel is marked do-not-decode, then advance to the next channel.
                        if channel.do_not_decode {
                            continue;
                        }

                        let class_idx = self.part_classes[part + parts_to_read * i] as usize;
                        let vq_class = &self.setup.residue_vq_class[class_idx];

                        if vq_class.is_used(pass) {
                            let vq_book = &codebooks[vq_class.books[pass] as usize];

                            let part_start = limit_residue_begin + part_size * part;

                            match self.setup.residue_type {
                                0 => read_residue_partition_format0(
                                    bs,
                                    vq_book,
                                    &mut channel.residue[part_start..part_start + part_size],
                                ),
                                1 => read_residue_partition_format1(
                                    bs,
                                    vq_book,
                                    &mut channel.residue[part_start..part_start + part_size],
                                ),
                                _ => unreachable!(),
                            }?;
                        }
                    }
                }
                // End of partition batch iteration.
            }
            // End of pass iteration.
        }

        Ok(())
    }

    /// Ensures enough storage for `len` partition classes.
    #[inline]
    fn prepare_partition_classes(&mut self, len: usize) -> Result<()> {
        memory::grow(&mut self.part_classes, len, 0, self.resource_index, false)
    }
    fn prepare_type_2_format_buffer(&mut self, len: usize) -> Result<()> {
        memory::grow(&mut self.type2_buf, len, 0.0, self.resource_index, true)?;
        for chunk in self.type2_buf[..len].chunks_mut(256) {
            memory::work(chunk.len() as u64)?;
            chunk.fill(0.0);
        }
        Ok(())
    }
}

fn decode_classes(
    mut val: u32,
    parts_per_classword: u16,
    classifications: u32,
    out: &mut [u8],
) -> Result<()> {
    let parts_per_classword = usize::from(parts_per_classword);

    // The number of partitions that need a class assignment.
    let num_parts = out.len();

    // If the number of partitions per classword is greater than the number of partitions that need
    // a class assignment, then the excess classes must be dropped because class assignments are
    // assigned in reverse order.
    let skip = if parts_per_classword > num_parts {
        let skip = parts_per_classword - num_parts;

        for _ in 0..skip {
            memory::work(1)?;
            // Once zero, all further divisions remain zero. Classifications1
            // leaves val unchanged. Neither requires65535 redundant divisions.
            if val == 0 || classifications == 1 {
                break;
            }
            val /= classifications;
        }

        skip
    } else {
        0
    };

    for out in out[..parts_per_classword - skip].iter_mut().rev() {
        memory::work(1)?;
        *out = (val % classifications) as u8;
        val /= classifications;
    }
    Ok(())
}

fn read_residue_partition_format0(
    bs: &mut BitReaderRtl<'_>,
    codebook: &VorbisCodebook,
    out: &mut [f32],
) -> Result<()> {
    if codebook.dimensions() == 0 {
        return decode_error("vorbis: active residue VQ has zero dimensions");
    }
    let step = out.len() / codebook.dimensions() as usize;

    for i in 0..step {
        memory::work(1)?;
        let vq = codebook.read_vq(bs)?;

        for (o, &v) in out[i..].iter_mut().step_by(step).zip(vq) {
            *o += v;
        }
    }

    Ok(())
}

#[inline(always)]
fn read_residue_partition_format1(
    bs: &mut BitReaderRtl<'_>,
    codebook: &VorbisCodebook,
    out: &mut [f32],
) -> Result<()> {
    let dim = codebook.dimensions() as usize;
    if dim == 0 {
        return decode_error("vorbis: active residue VQ has zero dimensions");
    }

    // For small dimensions it is too expensive to use iterator loops. Special case small sizes
    // to improve performance.
    match dim {
        2 => {
            for out in out.chunks_exact_mut(2) {
                memory::work(2)?;
                let vq = codebook.read_vq(bs)?;

                // Amortize the cost of the bounds check.
                let v: [f32; 2] = vq.try_into().expect("vq has exactly dim=2 elements");

                out[0] += v[0];
                out[1] += v[1];
            }
        }
        4 => {
            for out in out.chunks_exact_mut(4) {
                memory::work(4)?;
                let vq = codebook.read_vq(bs)?;

                let v: [f32; 4] = vq.try_into().expect("vq has exactly dim=4 elements");

                out[0] += v[0];
                out[1] += v[1];
                out[2] += v[2];
                out[3] += v[3];
            }
        }
        _ => {
            for out in out.chunks_exact_mut(dim) {
                memory::work(dim as u64)?;
                let vq = codebook.read_vq(bs)?;

                for (o, &v) in out.iter_mut().zip(vq) {
                    *o += v;
                }
            }
        }
    }

    Ok(())
}

// Kouphonic 2026 regression additions. Licensed under MPL-2.0 as this file.
#[cfg(test)]
mod kouphonic_regression {
    use super::*;
    fn residue() -> Residue {
        Residue {
            resource_index: 0,
            setup: ResidueSetup {
                residue_type: 2,
                residue_begin: 0,
                residue_end: 8,
                residue_partition_size: 1,
                residue_classifications: 1,
                residue_classbook: 0,
                residue_vq_class: Vec::new(),
                residue_max_pass: 0,
            },
            part_classes: Vec::new(),
            type2_buf: vec![11.0, 21.0, 12.0, 22.0, 13.0, 23.0, 14.0, 24.0],
        }
    }
    #[test]
    fn type2_nonzero_channel_indices_and_empty_submap() {
        let mut r = residue();
        let mut channels: Vec<_> = (0..4).map(|_| DspChannel::new(6, 6).unwrap()).collect();
        for ch in &mut channels {
            ch.residue.fill(-97.0);
        }
        let mut set = BitSet256::default();
        set.set(1);
        set.set(3);
        r.deinterleave_2(&set, &mut channels);
        assert_eq!(&channels[1].residue[..4], &[11.0, 12.0, 13.0, 14.0]);
        assert_eq!(&channels[3].residue[..4], &[21.0, 22.0, 23.0, 24.0]);
        assert!(channels[0].residue.iter().all(|v| *v == -97.0));
        assert!(channels[2].residue.iter().all(|v| *v == -97.0));
        r.deinterleave_2(&BitSet256::default(), &mut channels);
        assert_eq!(&channels[1].residue[..4], &[11.0, 12.0, 13.0, 14.0]);
    }
    fn packed(fields: &[(u32, usize)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut bit = 0;
        for &(value, width) in fields {
            for i in 0..width {
                if bit / 8 == out.len() {
                    out.push(0);
                }
                out[bit / 8] |= (((value >> i) & 1) as u8) << (bit % 8);
                bit += 1;
            }
        }
        out.extend_from_slice(&[0; 16]);
        out
    }
    #[test]
    fn classword_partial_tail_preserves_channels_and_reused_capacity() {
        // A complete 128-entry seven-bit scalar codebook, dimensions four.
        let mut fields = vec![(0x564342, 24), (4, 16), (128, 24), (0, 1), (0, 1)];
        fields.extend(std::iter::repeat_n((6, 5), 128));
        fields.push((0, 4));
        let data = packed(&fields);
        let books = [VorbisCodebook::read(&mut BitReaderRtl::new(&data)).unwrap()];
        let mut r = residue();
        r.setup.residue_type = 1;
        r.setup.residue_end = 5;
        r.setup.residue_classifications = 3;
        r.setup.residue_vq_class = (0..3).map(|_| ResidueVqClass::default()).collect();
        r.part_classes = vec![99; 20];
        let mut channels: Vec<_> = (0..2).map(|_| DspChannel::new(6, 6).unwrap()).collect();
        let mut set = BitSet256::default();
        set.set(0);
        set.set(1);
        // First channel's words are 65 = base-three [2,1,0,2]; second
        // channel's words are zero. The fifth partition is a partial word.
        // 65 is bit-palindromic, so canonical LSB Huffman wire order is 65.
        let encoded = packed(&[(65, 7), (0, 7), (65, 7), (0, 7)]);
        r.read_residue_inner_type_0_1(
            &mut BitReaderRtl::new(&encoded),
            6,
            &books,
            &set,
            &mut channels,
        )
        .unwrap();
        assert_eq!(&r.part_classes[..10], &[2, 1, 0, 2, 2, 0, 0, 0, 0, 0]);
        assert!(r.part_classes[10..].iter().all(|v| *v == 99));
        // A previously larger type-2 allocation cannot enlarge this tail.
        r.setup.residue_type = 2;
        r.setup.residue_end = 3;
        r.part_classes.fill(99);
        let mut mono = BitSet256::default();
        mono.set(0);
        let encoded = packed(&[(65, 7)]);
        r.read_residue_inner_type_2(
            &mut BitReaderRtl::new(&encoded),
            6,
            &books,
            &mono,
            &mut channels,
        )
        .unwrap();
        assert_eq!(&r.part_classes[..3], &[2, 1, 0]);
        assert!(r.part_classes[3..].iter().all(|v| *v == 99));
    }
}

pub(crate) fn class_layout(n: usize) -> Layout {
    Layout::array::<ResidueVqClass>(n).expect("bounded residue classes")
}
