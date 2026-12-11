//! Authenticate the actual first native constructor without reopening it.
//! Existing carrier parsing and component owners retain admission authority.
use super::*;

impl Decoder {
    pub(super) fn reqopt_c6_single_validate(&mut self) -> Result<usize> {
        use sys::{AVCodecID::*, AVSampleFormat::*};
        let codec_id = match (self.info.container, self.info.codec, self.info.profile) {
            (MP4 | ADTS, CODEC_AAC_LC, 1) => AV_CODEC_ID_AAC,
            (MP4, CODEC_ALAC, 0) => AV_CODEC_ID_ALAC,
            (FLAC, CODEC_FLAC, 0) => AV_CODEC_ID_FLAC,
            (WAVPACK, CODEC_WAVPACK, 0) => AV_CODEC_ID_WAVPACK,
            _ => return Err(Fault::new(UNSUPPORTED, "Original constructor profile unqualified")),
        };
        if self.info.stream_count == 0 || self.info.stream_count > 32
            || self.info.stream_index >= self.info.stream_count || self.info.default_audio_count > 1
            || self.spec.size != size_of::<Spec>() as u32
            || self.spec.channels == 0 || self.spec.channels > if self.info.codec == CODEC_WAVPACK {18} else {8}
            || self.spec.speaker_mask.count_ones() != self.spec.channels
            || self.opus_header.is_some()
        {
            return Err(Fault::new(INVALID, "Original selected source tuple changed"));
        }
        let format = self.input.as_mut().ok_or(Fault::new(POISONED, "Original input absent"))?.as_mut_ptr();
        let codec = unsafe { self.codec.as_ref().ok_or(Fault::new(POISONED, "Original codec absent"))?.as_ptr() };
        unsafe {
            if format.is_null() || codec.is_null() || (*format).pb != self.avio.as_ptr()
                || (*format).nb_streams != self.info.stream_count || (*format).streams.is_null()
            { return Err(Fault::new(POISONED, "Original Format/codec ownership changed")); }
            let stream = *(*format).streams.add(self.info.stream_index as usize);
            if stream.is_null() || (*stream).codecpar.is_null() {
                return Err(Fault::new(INVALID, "Original selected descriptor absent"));
            }
            let p = (*stream).codecpar;
            if (*p).codec_id != codec_id || (*codec).codec_id != codec_id || (*codec).codec.is_null()
                || (*(*codec).codec).id != codec_id
                || (*codec).codec_type != sys::AVMediaType::AVMEDIA_TYPE_AUDIO
                || (*codec).active_thread_type != 0
                || (*codec).sample_rate != self.spec.sample_rate as i32
                || (*codec).ch_layout.order != sys::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE
                || (*codec).ch_layout.nb_channels != self.spec.channels as i32
                || (*codec).ch_layout.u.mask != self.spec.speaker_mask
                || (*stream).time_base.num != self.info.timebase_num as i32
                || (*stream).time_base.den != self.info.timebase_den as i32
            { return Err(Fault::new(INVALID, "Original native codec/source facts changed")); }
            let sample = (*codec).sample_fmt;
            // Matched WavPack selects its format only after validating the first
            // complete packet group. Authenticate the untouched deferred state;
            // allocation_facts and validate_native_frame gate every actual frame.
            let deferred_wv=self.info.codec==CODEC_WAVPACK&&sample==AV_SAMPLE_FMT_NONE
                &&self.position==0&&self.offset==0&&!self.pending&&!self.eof&&!self.drain
                &&self.frame.samples()==0;
            let scalar = deferred_wv || match self.spec.representation {
                F32 => self.spec.valid_bits == 32 && matches!(sample, AV_SAMPLE_FMT_FLT | AV_SAMPLE_FMT_FLTP),
                I32 => match sample {
                    AV_SAMPLE_FMT_U8 | AV_SAMPLE_FMT_U8P => self.spec.valid_bits <= 8,
                    AV_SAMPLE_FMT_S16 | AV_SAMPLE_FMT_S16P => self.spec.valid_bits <= 16,
                    AV_SAMPLE_FMT_S32 | AV_SAMPLE_FMT_S32P => self.spec.valid_bits <= 32,
                    _ => false,
                },
                _ => false,
            };
            if !scalar { return Err(Fault::new(INVALID, "Original native sample representation changed")); }
            match self.info.codec {
                CODEC_AAC_LC => {
                    if (*p).profile != 1 || (*codec).profile != 1 || sample != AV_SAMPLE_FMT_FLTP
                        || self.spec.representation != F32 || self.spec.valid_bits != 32
                    { return Err(Fault::new(UNSUPPORTED, "Original AAC profile changed")); }
                    if self.info.container == MP4 {
                        let expected = self.aac_configuration.ok_or(Fault::new(INVALID, "Original AAC configuration absent"))?;
                        for (data, length) in [((*p).extradata, (*p).extradata_size), ((*codec).extradata, (*codec).extradata_size)] {
                            if data.is_null() || !(2..=256*1024).contains(&length)
                                || crate::aac_configuration::parse(std::slice::from_raw_parts(data, length as usize))? != expected
                            { return Err(Fault::new(INVALID, "Original AAC configuration changed")); }
                        }
                        if expected.rate != self.spec.sample_rate || expected.channels != self.spec.channels || expected.mask != self.spec.speaker_mask {
                            return Err(Fault::new(INVALID, "Original AAC tuple changed"));
                        }
                    } else {
                        let framing = self.io.adts.as_ref().and_then(|f|f.configuration()).ok_or(Fault::new(INVALID, "Original ADTS configuration absent"))?;
                        if self.adts_origin.is_none() || framing.rate() != self.spec.sample_rate
                            || framing.channels() != self.spec.channels || framing.speaker_mask() != self.spec.speaker_mask
                        { return Err(Fault::new(INVALID, "Original ADTS tuple changed")); }
                    }
                }
                CODEC_ALAC => {
                    let plan = self.alac_presentation.ok_or(Fault::new(INVALID, "Original ALAC presentation absent"))?;
                    if self.spec.representation != I32 || !matches!(self.spec.valid_bits,16|20|24|32)
                        || plan.facts.rate != self.spec.sample_rate || plan.facts.channels != self.spec.channels
                        || plan.facts.valid_bits != self.spec.valid_bits || plan.facts.mask != self.spec.speaker_mask
                        || (*codec).bits_per_raw_sample != self.spec.valid_bits as i32
                    { return Err(Fault::new(INVALID, "Original ALAC tuple changed")); }
                    for (data,length) in [((*p).extradata,(*p).extradata_size),((*codec).extradata,(*codec).extradata_size)] {
                        if data.is_null() || !(36..=256*1024).contains(&length)
                            || !plan.matches_source((*stream).id,std::slice::from_raw_parts(data,length as usize))
                        { return Err(Fault::new(INVALID, "Original ALAC cookie changed")); }
                    }
                }
                CODEC_FLAC => {
                    if self.spec.representation != I32 || (*p).extradata_size != 34 || (*p).extradata.is_null()
                        || (*codec).extradata_size != 34 || (*codec).extradata.is_null()
                        || (*codec).bits_per_raw_sample != self.spec.valid_bits as i32
                    { return Err(Fault::new(INVALID, "Original FLAC STREAMINFO absent")); }
                    let header = std::slice::from_raw_parts((*p).extradata,34);
                    let value = u64::from_be_bytes(header[10..18].try_into().unwrap());
                    if header != std::slice::from_raw_parts((*codec).extradata,34)
                        || (value>>44) as u32 != self.spec.sample_rate
                        || ((value>>41)&7) as u32+1 != self.spec.channels
                        || ((value>>36)&31) as u32+1 != self.spec.valid_bits
                        || !self.integrity.as_ref().is_some_and(|i|i.matches_streaminfo(header[18..34].try_into().unwrap(),self.spec.valid_bits))
                    { return Err(Fault::new(INVALID, "Original FLAC STREAMINFO changed")); }
                }
                CODEC_WAVPACK => {
                    let original = self.wavpack_source.ok_or(Fault::new(INVALID, "Original WavPack header absent"))?;
                    if original.bits != self.spec.valid_bits || original.float != (self.spec.representation == F32)
                        || (*codec).bits_per_raw_sample != self.spec.valid_bits as i32
                    { return Err(Fault::new(INVALID, "Original WavPack precision changed")); }
                }
                _ => unreachable!(),
            }
        }
        self.io.check()?;
        Ok(format as usize)
    }
}
