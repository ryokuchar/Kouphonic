// SPDX-License-Identifier: GPL-3.0-only
use super::*;
#[test]
fn d08_audio_only_actual_native_f32_force_f64_unknown_trim_and_full_suffix_eof() {
    let mut cases = 0;
    let mut legs = 0;
    for row in include_str!("fixtures/decoder-regressions/mp3-crc/audio-only.tsv").lines() {
        let c=row.split('\t').collect::<Vec<_>>();let total=c[3].parse::<u64>().unwrap();let ch=c[4].parse::<usize>().unwrap();
        let bytes=Arc::new(std::fs::read(corpus().join(c[1])).unwrap());
        let oracle=std::fs::read(corpus().join(c[2])).unwrap().chunks_exact(4).map(|b|f32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>();
        assert_eq!(oracle.len(),total as usize*ch);
        for f64 in [false,true] {
            let mut d=Decoder::open(source(&bytes),Cancellation::default(),segment()).unwrap();
            assert_eq!(d.spec().trim,Trim::Unknown);assert_eq!(d.spec().declared_frames,None);assert_eq!(d.spec().native,NativeEncoding::F32);
            full_suffix(&mut d,&oracle,0,f64,c[0]);legs+=1;
            for target in [0,1,total/2,total-1,total] {let old=d.segment();d.seek(old,target,old.decode_generation+1).unwrap();full_suffix(&mut d,&oracle,target,f64,c[0]);legs+=1;}
        }
        let mut d=Decoder::open(source(&bytes),Cancellation::default(),segment()).unwrap();let mut at=0;
        loop {
            match d.with_native(d.segment(),257,|i| {
                assert_eq!(i.chunk.start_frame,at as u64);let NativePcm::F32(p)=i.samples else {panic!("actual native F32 required")};assert_eq!(p.len(),ch);
                for n in 0..i.chunk.frames {for c in 0..ch {assert!((p[c][n]-oracle[(at+n)*ch+c]).abs()<=4e-5);}}
                i.chunk.frames
            }).unwrap() {
                NativeRead::Chunk{value,..}=>at+=value,
                NativeRead::End(e)=>{assert_eq!(at,total as usize);assert_eq!(e.observed_frames,total);break;}
            }
        }
        legs+=1;cases+=1;
    }
    assert_eq!((cases, legs), (27, 351));
    println!(
        "D08_AUDIO_ONLY real_producers={cases} F32_F64_native_borrow_full_or_suffix_EOF_legs={legs} trim_unknown_preserved=true"
    );
}
#[test]
fn d08_every_standard_physical_frame_missing_last_byte_is_rejected() {
    let mut cases = 0;
    for row in include_str!("fixtures/decoder-regressions/mp3-crc/physical-frames.tsv").lines() {
        let c=row.split('\t').collect::<Vec<_>>();let offset=c[1].parse::<usize>().unwrap();let length=c[2].parse::<usize>().unwrap();let mut bytes=std::fs::read(corpus().join(c[0])).unwrap();bytes.truncate(offset+length-1);
        let result = complete_framing(bytes);
        // A damaged physical frame can also make a preceding Xing count
        // impossible before the parser reaches the truncated payload.
        assert!(
            matches!(result, Err(Error::Invalid(
                "truncated encoded extent" | "MP3 declared frame count"
            ))),
            "{} frame {offset}: {result:?}",
            c[0]
        );
        cases += 1;
    }
    assert_eq!(cases, 1935);
    println!(
        "D08_PHYSICAL standard_frames={cases} complete_prefix_with_missing_payload_byte_rejected=true freeformat_excluded=true"
    );
}
