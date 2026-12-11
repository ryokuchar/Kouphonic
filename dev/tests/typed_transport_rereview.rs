// GPL-3.0-only. Focused same-reviewer EOF publication controls.
include!("typed_transport_retirement.rs");

#[test]
fn rereview_terminal_end_arriving_during_full_tail_clock_observation() {
    let a = segment(1, 128, pcm::NativeSample::F64, 48000, tuple(pcm::Encoding::Float64));
    let (writer, mut render, control) = t::transport(&a.decision,
        t::Fence { epoch: 1, device: 1, session: 1, settings: 7 }, 128, 128).unwrap();
    let (etx, erx) = std::sync::mpsc::sync_channel(1);
    let (ertx, errx) = std::sync::mpsc::sync_channel(1);
    let (rtx, rrx) = std::sync::mpsc::sync_channel(1);
    let (rrtx, rrrx) = std::sync::mpsc::sync_channel(1);
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::sync_channel(1);
    let producer = std::thread::spawn(move || {
        let mut w = Worker::new(EofOrderFactory {
            inner: Factory { log: Arc::new(Mutex::new(Vec::new())), error: None,
                stale: Arc::new(AtomicBool::new(false)) },
            eof_entered: etx, eof_release: Some(errx),
            retire_entered: rtx, retire_release: Some(rrrx),
        }, writer);
        w.start(a, None).unwrap();
        let time = Time::new();
        let mut result = Err(t::Error::Invariant);
        for _ in 0..100 {
            match w.pump(&time) {
                Ok(p @ Progress::ProducedEnd(_)) => { result = Ok(p); break; }
                Err(e) => { result = Err(e); break; }
                _ => {}
            }
        }
        done_tx.send(result).unwrap();
        stop_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        w.retire().unwrap();
    });
    let at_eof = erx.recv_timeout(Duration::from_secs(5)).is_ok();
    let mut fake = Fake::default();
    let written = render.service(&mut fake, 128, unity());
    fake.ticks = 129;
    // observe() drains End and computes terminal=false, THEN this clock call
    // lets the worker publish End before entering retirement. The full PCM
    // slot was already eligible before the EOF read, so the late second drain
    // in service_inner() cannot protect this poll/clock classification.
    let mut device = ObserveOrderDevice { inner: fake, release: Some(ertx), entered: rrx };
    let cursor = render.poll(&mut device);
    let underruns = render.underruns;
    let _ = rrtx.send(());
    let outcome = done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    control.request(2).unwrap();
    let paused = render.quiesce(&mut device);
    stop_tx.send(()).unwrap();
    producer.join().unwrap();
    assert!(at_eof);
    assert_eq!(written, Ok(128));
    assert!(outcome.is_ok());
    assert!(paused.is_ok());
    println!("full_tail_end_during_clock: cursor={cursor:?} underruns={underruns}");
    assert!(cursor.is_ok(), "terminal End published before clock classification must be observed");
    assert!(cursor.unwrap().ended);
    assert_eq!(underruns, 0);
}
