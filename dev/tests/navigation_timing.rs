//! Local recorder owners only; no environment mutation, desktop or Application.
use super::*;
#[test]
fn navigation_timing_watermark_preserves_concurrent_append_and_coherent_marker() {
    let trace=Trace::new(Instant::now());
    trace.record(Kind::Input,1,[1;4]);
    struct Producer<'a>{trace:&'a Trace,once:bool,out:Vec<u8>}
    impl Write for Producer<'_>{fn write(&mut self,b:&[u8])->io::Result<usize>{if !self.once{self.once=true;self.trace.record(Kind::Input,2,[2;4]);self.trace.marker(Some(Marker{visit:2,publication:3,scope:4,display:5}));self.trace.after_rendering();}self.out.extend_from_slice(b);Ok(b.len())}fn flush(&mut self)->io::Result<()>{Ok(())}}
    let mut out=Producer{trace:&trace,once:false,out:Vec::new()};
    trace.export(&mut out).unwrap();
    let ring=trace.ring.lock().unwrap();
    assert_eq!(ring.len,3);
    assert_eq!(ring.rows[ring.start].request,2);
    assert_eq!(ring.rows[(ring.start+2)%CAPACITY].values,[2,3,4,5]);
    drop(ring);
    let mut second=Vec::new();trace.export(&mut second).unwrap();
    assert_eq!(trace.ring.lock().unwrap().len,0);
    assert_eq!(trace.losses(),[0;10]);
    assert!(out.out.len()<=EXPORT_BYTES as usize && second.len()<=EXPORT_BYTES as usize);
}
#[test]
fn navigation_timing_partial_failed_write_is_charged_and_retires_nothing() {
    let trace=Trace::new(Instant::now());trace.record(Kind::Input,1,[0;4]);
    struct Partial{accepted:usize}
    impl Write for Partial{fn write(&mut self,_:&[u8])->io::Result<usize>{if self.accepted==0{self.accepted=1;Ok(1)}else{Err(io::Error::other("Generated partial write"))}}fn flush(&mut self)->io::Result<()>{Ok(())}}
    let mut writer=Partial{accepted:0};
    assert!(trace.export(&mut writer).is_err());
    assert!(trace.charged.load(Ordering::Acquire)>writer.accepted as u64);
    assert_eq!(trace.ring.lock().unwrap().len,1);
    assert_eq!(trace.losses()[7],1);
    let mut good=Vec::new();trace.export(&mut good).unwrap();
    assert_eq!(trace.ring.lock().unwrap().len,0);
    for _ in 2..32 {trace.export(&mut good).unwrap();}
    assert!(trace.export(&mut good).is_err());
    assert!(trace.charged.load(Ordering::Acquire)<=SESSION_BYTES);
}
#[test]
fn navigation_timing_contention_overwrite_overflow_are_observable() {
    let trace=Trace::new(Instant::now());
    {let ring=trace.ring.lock().unwrap();trace.record(Kind::Input,1,[0;4]);assert_eq!(ring.sequence,0);}
    assert_eq!(trace.losses()[0],1);
    for n in 0..=CAPACITY {trace.record(Kind::Input,n as u64,[0;4]);}
    assert_eq!(trace.losses()[2],1);
    {let mut ring=trace.ring.lock().unwrap();ring.sequence=u64::MAX;}
    trace.record(Kind::Input,999,[0;4]);
    assert_eq!(trace.losses()[3],1);assert!(trace.frozen.load(Ordering::Acquire));
}
#[test]
fn navigation_timing_marker_reads_are_thread_safe_complete_tuples() {
    let trace=std::sync::Arc::new(Trace::new(Instant::now()));
    std::thread::scope(|scope| {
        let other=trace.clone();scope.spawn(move ||for n in 1..1000 {other.marker(Some(Marker{visit:n,publication:n,scope:n,display:n}));});
        for _ in 0..1000 {trace.after_rendering();}
    });
    let ring=trace.ring.lock().unwrap();
    for n in 0..ring.len {let r=ring.rows[(ring.start+n)%CAPACITY];if r.kind==Kind::AfterRenderingObservedAfterPublication as u64 {assert!(r.values.iter().all(|v|*v==r.values[0]));}}
    // Contention/overwrites in this adversarial schedule censor measurements.
    assert!(trace.losses()[0]+trace.losses()[2]>0);
}
