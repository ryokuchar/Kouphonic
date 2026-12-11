//! Serial codec acquisition/retirement. Instrumentation exists only in lib tests.
use crate::Result;
use symphonia::core::codecs::audio::AudioDecoder;

pub(crate) fn retire(slot: &mut Option<Box<dyn AudioDecoder>>) {
    drop(slot.take());
}
pub(crate) fn acquire(
    make: impl FnOnce() -> Result<Box<dyn AudioDecoder>>,
) -> Result<Box<dyn AudioDecoder>> {
    #[cfg(test)]
    tests::before_make()?;
    let decoder = make()?;
    #[cfg(test)]
    let decoder = tests::wrap(decoder);
    Ok(decoder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use std::{cell::RefCell, io, path::PathBuf};
    use symphonia::core::{
        audio::GenericAudioBufferRef,
        codecs::{
            CodecInfo,
            audio::{AudioCodecParameters, FinalizeResult},
        },
        packet::PacketRef,
    };
    #[derive(Default)]
    struct Watch {
        enabled: bool,
        live: usize,
        high: usize,
        attempts: usize,
        created: usize,
        fail_next: bool,
    }
    thread_local! { static WATCH: RefCell<Watch> = RefCell::new(Watch::default()); }
    pub(super) fn before_make() -> Result<()> {
        WATCH.with(|w| {
            let mut w = w.borrow_mut();
            if w.enabled {
                assert_eq!(
                    w.live, 0,
                    "predecessor must be destroyed before factory entry"
                );
                w.attempts += 1;
                if std::mem::take(&mut w.fail_next) {
                    return Err(Error::Unsupported("injected codec construction failure"));
                }
            }
            Ok(())
        })
    }
    pub(super) fn wrap(inner: Box<dyn AudioDecoder>) -> Box<dyn AudioDecoder> {
        let tracked = WATCH.with(|w| {
            let mut w = w.borrow_mut();
            if !w.enabled {
                return false;
            }
            w.live += 1;
            w.created += 1;
            w.high = w.high.max(w.live);
            true
        });
        if tracked {
            Box::new(Tracked(Some(inner)))
        } else {
            inner
        }
    }
    struct Tracked(Option<Box<dyn AudioDecoder>>);
    impl Drop for Tracked {
        fn drop(&mut self) {
            drop(self.0.take());
            WATCH.with(|w| {
                let mut w = w.borrow_mut();
                w.live -= 1;
            });
        }
    }
    impl AudioDecoder for Tracked {
        fn codec_info(&self) -> &CodecInfo {
            self.0.as_ref().unwrap().codec_info()
        }
        fn codec_params(&self) -> &AudioCodecParameters {
            self.0.as_ref().unwrap().codec_params()
        }
        fn reset(&mut self) {
            self.0.as_mut().unwrap().reset();
        }
        fn decode_ref(
            &mut self,
            packet: &PacketRef<'_>,
        ) -> symphonia::core::errors::Result<GenericAudioBufferRef<'_>> {
            self.0.as_mut().unwrap().decode_ref(packet)
        }
        fn last_decoded(&self) -> GenericAudioBufferRef<'_> {
            self.0.as_ref().unwrap().last_decoded()
        }
        fn finalize(&mut self) -> FinalizeResult {
            self.0.as_mut().unwrap().finalize()
        }
    }
    struct Source(Vec<u8>);
    impl AdmittedSource for Source {
        fn identity(&self) -> SourceIdentity {
            SourceIdentity {
                object_key: b"owner-regression".to_vec(),
                size: self.0.len() as u64,
                modification_ns: 1,
            }
        }
        fn byte_len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_exact_at(&mut self, at: u64, dst: &mut [u8], c: &Cancellation) -> io::Result<()> {
            c.check()?;
            dst.copy_from_slice(&self.0[at as usize..at as usize + dst.len()]);
            Ok(())
        }
    }
    #[test]
    fn real_seek_owners_retire_before_factory_and_failure() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../dev/artifacts");
        for (folder, name) in [
            (
                "decoder-symphonia-expansion-20261018-r1/fixtures-r2",
                "mp3-cbr.mp3",
            ),
            (
                "decoder-symphonia-expansion-20261018-r1/fixtures-r2",
                "vorbis-stereo.ogg",
            ),
            (
                "decoder-symphonia-expansion-20261018-r1/fixtures-r2",
                "aiff-AIFF-32.aif",
            ),
            (
                "decoder-symphonia-foundation-20261018-r1/fixtures",
                "wave-32-2.bin",
            ),
        ] {
            WATCH.with(|w| {
                *w.borrow_mut() = Watch {
                    enabled: true,
                    ..Watch::default()
                }
            });
            let segment = Segment {
                source_generation: 1,
                decode_generation: 1,
                track_segment: 2,
                handoff_ticket: None,
            };
            // Explicit caller-admitted recovery input; never recreate/overwrite
            // an archived original path or silently substitute generated bytes.
            let fixture = if name == "wave-32-2.bin" {
                std::env::var_os("KOUPHONIC_DECODER_OWNER_WAVE_FIXTURE")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| root.join(folder).join(name))
            } else {
                root.join(folder).join(name)
            };
            let mut d = Decoder::open(
                Box::new(Source(std::fs::read(fixture).unwrap())),
                Cancellation::default(),
                segment,
            )
            .unwrap();
            for target in [0, 1152, 1] {
                let old = d.segment();
                d.seek(old, target, old.decode_generation + 1).unwrap();
                WATCH.with(|w| assert_eq!(w.borrow().live, 1));
            }
            let mut dst = vec![0.; d.spec().channels];
            d.read_precision(d.segment(), Precision::ForceF64, Output::F64(&mut dst))
                .unwrap();
            let old_position = d.position();
            let old_segment = d.segment();
            WATCH.with(|w| w.borrow_mut().fail_next = true);
            assert!(matches!(
                d.seek(old_segment, 0, old_segment.decode_generation + 1),
                Err(Error::Unsupported("injected codec construction failure"))
            ));
            assert_eq!(d.position(), old_position);
            assert_eq!(d.segment(), old_segment);
            assert!(matches!(
                d.read_precision(old_segment, Precision::ForceF64, Output::F64(&mut dst)),
                Err(Error::Failed)
            ));
            WATCH.with(|w| {
                let w = w.borrow();
                assert_eq!(w.live, 0);
                assert_eq!(w.high, 1);
                assert_eq!(w.created, 4);
                assert_eq!(w.attempts, 5);
                println!(
                    "OWNER {name} attempts={} created={} high={} live_after_failure={}",
                    w.attempts, w.created, w.high, w.live
                );
            });
            drop(d);
            WATCH.with(|w| w.borrow_mut().enabled = false);
        }
    }
}
