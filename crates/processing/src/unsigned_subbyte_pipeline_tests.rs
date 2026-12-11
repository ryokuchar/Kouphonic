use super::*;

#[test]
fn p_unsigned_subbyte_actual_pipeline_native_float_force64_seek_split_and_eof() {
    for valid in 1..=8 {
        for alignment in [pcm::Alignment::Left, pcm::Alignment::Right] {
            for force in [false, true] {
                for float in [false, true] {
                    let spec = pcm::IntegerSpec::new(8, valid, false, alignment).unwrap();
                    let layout = pcm::Conventional::Mono.layout();
                    let mut c = config(pcm::NativeSample::Integer(spec), 7350, layout);
                    c.source.exact_presentation_total = Some(256);
                    c.lossless_integer_decoder = true;
                    c.slot_frames = 17;
                    c.precision = if force {
                        pcm::PrecisionPolicy::ForceF64
                    } else {
                        pcm::PrecisionPolicy::Adaptive
                    };
                    let plan = if float {
                        Plan::for_processing(c)
                    } else {
                        Plan::new(c)
                    }
                    .unwrap();
                    let mut worker = Pipeline::new(plan).unwrap();
                    for seek in [0, 73] {
                        if seek != 0 {
                            c.identity.output_epoch += 1;
                            worker.reset_seek(c.identity, seek).unwrap();
                        }
                        let mut pool =
                            BlockPool::new(worker.publication_pool_plan().unwrap()).unwrap();
                        let mut values = Vec::new();
                        let rep = worker.conversion_facts().unwrap().representation();
                        let drain =
                            |worker: &mut Pipeline, pool: &mut BlockPool, values: &mut Vec<f64>| {
                                while worker.pending_frames() > 0 {
                                    let token = pool.checkout(rep).unwrap();
                                    let meta = worker.publish(pool, &token).unwrap().unwrap();
                                    assert_eq!(meta.output_span.start, seek + values.len() as u64);
                                    match pool
                                        .prepared(&token, c.identity)
                                        .unwrap()
                                        .samples()
                                        .unwrap()
                                    {
                                        pcm::PreparedView::I32 { pcm: p, valid_bits } => {
                                            assert_eq!(valid_bits, valid);
                                            let mut v = vec![0; meta.frames];
                                            p.copy_interleaved(&mut v).unwrap();
                                            values.extend(
                                                v.into_iter().map(|x| f64::from(x) / 2147483648.0),
                                            );
                                        }
                                        pcm::PreparedView::F32(p) => {
                                            let mut v = vec![0.0; meta.frames];
                                            p.copy_interleaved(&mut v).unwrap();
                                            values.extend(v.into_iter().map(f64::from));
                                        }
                                        pcm::PreparedView::F64(p) => {
                                            let mut v = vec![0.0; meta.frames];
                                            p.copy_interleaved(&mut v).unwrap();
                                            values.extend(v);
                                        }
                                    };
                                    pool.recycle(&token).unwrap();
                                }
                            };
                        for start in (seek as usize..256).step_by(13) {
                            let end = (start + 13).min(256);
                            let input: Vec<_> =
                                (start..end).map(|x| spec.normalize(x as u32)).collect();
                            worker
                                .push(Input {
                                    samples: SuppliedSamples::I32(pcm::Samples::Interleaved(
                                        &input,
                                    )),
                                    frames: input.len(),
                                    source_start: start as u64,
                                    spec: c.source,
                                    identity: c.identity,
                                })
                                .unwrap();
                            drain(&mut worker, &mut pool, &mut values);
                        }
                        while worker.completion().unwrap().is_none() {
                            worker.finish_after_verified_eof(c.identity, 256).unwrap();
                            drain(&mut worker, &mut pool, &mut values);
                        }
                        assert_eq!(values.len(), 256 - seek as usize);
                        for (&x, raw) in values.iter().zip(seek..256) {
                            let code = match alignment {
                                pcm::Alignment::Left => raw / (1u64 << (8 - valid)),
                                pcm::Alignment::Right => raw % (1u64 << valid),
                            };
                            let expected = (code as i64 - (1i64 << (valid - 1))) as f64
                                / (1u64 << (valid - 1)) as f64;
                            assert_eq!(x.to_bits(), expected.to_bits());
                        }
                    }
                }
            }
        }
    }
}
