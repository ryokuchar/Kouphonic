// GPL-3.0-only. Minimal mixed-segment counterexample control for F1 rereview.
include!("typed_transport_clock_boundary.rs");

struct SuccessorEndFactory {
    inner: Factory,
    eof_entered: std::sync::mpsc::SyncSender<()>,
    eof_release: Option<std::sync::mpsc::Receiver<()>>,
    retire_entered: std::sync::mpsc::SyncSender<()>,
    retire_release: Option<std::sync::mpsc::Receiver<()>>,
}
impl Provider for SuccessorEndFactory {
    fn validate(&mut self, s: &Segment) -> Result<(), t::SourceFault> { self.inner.validate(s) }
    fn pin(&mut self, s: &Segment) -> Result<Box<dyn t::worker::Lease>, t::SourceFault> {
        self.inner.pin(s)
    }
    fn open(&mut self, s: &Segment, c: t::Cancellation) -> Result<Box<dyn Source>, t::SourceFault> {
        let source = self.inner.open(s, c)?;
        if s.identity.segment != 2 { return Ok(source); }
        Ok(Box::new(EofOrderSource {
            inner: source, eof_entered: self.eof_entered.clone(),
            eof_release: self.eof_release.take().unwrap(),
            retire_entered: self.retire_entered.clone(),
            retire_release: self.retire_release.take().unwrap(), once: false,
        }))
    }
}

#[test]
fn protocol_review_successor_end_inside_cross_segment_write_requires_complete_coverage() {
    for submit_remaining in [false, true] {
        let a = segment(1, 577, pcm::NativeSample::F32, 48000, tuple(pcm::Encoding::Float64));
        let b = segment(2, 384, pcm::NativeSample::F64, 48000, tuple(pcm::Encoding::Float64));
        let (writer, mut render, control) = t::transport(&a.decision,
            t::Fence { epoch: 1, device: 1, session: 1, settings: 7 },128,192).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let worker_log = log.clone();
        let (etx, erx) = std::sync::mpsc::sync_channel(1);
        let (ertx, errx) = std::sync::mpsc::sync_channel(1);
        let (rtx, rrx) = std::sync::mpsc::sync_channel(1);
        let (rrtx, rrrx) = std::sync::mpsc::sync_channel(1);
        let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
        let (stop_tx, stop_rx) = std::sync::mpsc::sync_channel(1);
        let producer = std::thread::spawn(move || {
            let mut w = Worker::new(SuccessorEndFactory {
                inner: Factory { log: worker_log, error: None,
                    stale: Arc::new(AtomicBool::new(false)) },
                eof_entered: etx, eof_release: Some(errx),
                retire_entered: rtx, retire_release: Some(rrrx),
            }, writer);
            w.start(a,None).unwrap();
            w.next(b).unwrap();
            let time = Time::new();
            let mut result = Err(t::Error::Invariant);
            for _ in 0..200 {
                match w.pump(&time) {
                    Ok(p @ Progress::ProducedEnd(id)) if id.segment == 2 => { result=Ok(p); break; }
                    Err(e) => { result=Err(e); break; }
                    _ => {}
                }
            }
            done_tx.send(result).unwrap();
            stop_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            w.retire().unwrap();
        });
        let at_eof = erx.recv_timeout(Duration::from_secs(5)).is_ok();
        let mut fake = Fake::default();
        let mut writes = Vec::new();
        for i in 0..4 {
            fake.ticks = i*128;
            writes.push(render.service(&mut fake,128,unity()));
        }
        fake.ticks = 512;
        // This write contains A's 65-frame suffix and B's 127-frame prefix.
        // End(B) becomes known during the call while Source(B) stays retained.
        let mut device = BoundaryDevice { inner: fake, call: Some(BoundaryCall::Write),
            release: Some(ertx), entered: rrx };
        let crossing = render.service(&mut device,192,unity());
        let before = render.timeline().cursor();
        if submit_remaining {
            device.inner.ticks = 704;
            writes.push(render.service(&mut device,192,unity()));
            device.inner.ticks = 896;
            writes.push(render.service(&mut device,65,unity()));
            device.inner.ticks = 962;
        } else {
            device.inner.ticks = 705;
        }
        let cursor = render.poll(&mut device);
        let underruns = render.underruns;
        let submitted = render.timeline().submitted();
        let boundary = render.boundary();
        let while_held = log.lock().unwrap().clone();
        let content: Vec<f64> = device.inner.bytes.as_chunks::<8>().0.iter()
            .map(|b| f64::from_le_bytes(*b)).collect();
        rrtx.send(()).unwrap();
        let outcome = done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        control.request(2).unwrap();
        let paused = render.quiesce(&mut device);
        stop_tx.send(()).unwrap();
        producer.join().unwrap();
        assert!(at_eof);
        assert_eq!(crossing,Ok(192));
        assert_eq!(before.identity.unwrap().segment,1);
        assert_eq!(before.source_frame,512);
        assert!(!before.ended);
        assert!(outcome.is_ok() && paused.is_ok());
        assert!(!while_held.iter().any(|s| s == "drop2" || s == "unpin2"));
        assert_eq!(boundary.unwrap().interruption,None);
        for (i, frame) in content.as_chunks::<2>().0.iter().enumerate() {
            let (id,pos) = if i < 577 { (1,i) } else { (2,i-577) };
            assert_eq!(frame,&[value(id,pos as u64,0),value(id,pos as u64,1)]);
        }
        if submit_remaining {
            assert!(writes.iter().all(Result::is_ok));
            let cursor = cursor.unwrap();
            assert_eq!(cursor.identity.unwrap().segment,2);
            assert_eq!(cursor.source_frame,384);
            assert!(cursor.ended);
            assert_eq!(submitted,961);
            assert_eq!(underruns,0);
        } else {
            assert_eq!(writes,vec![Ok(128);4]);
            assert_eq!(cursor,Err(t::Error::Underrun));
            assert_eq!(submitted,704);
            assert_eq!(underruns,1);
        }
        println!("cross_segment_end_in_write complete={submit_remaining}: submitted={submitted}, underruns={underruns}");
    }
}
