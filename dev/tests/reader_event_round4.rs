//! Real generated file/pipe operations; no audio endpoint or private media.
use super::*;
use crate::metadata::tests::provider_pcm;
use std::{
    cell::Cell,
    io::{self, Write},
    os::windows::io::{AsRawHandle, FromRawHandle},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

thread_local! {
    static EVENTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}
pub(super) fn event_created() {
    EVENTS.with(|v| {
        let (a, b) = v.get();
        v.set((a + 1, b));
    });
}
pub(super) fn event_closed() {
    EVENTS.with(|v| {
        let (a, b) = v.get();
        v.set((a, b + 1));
    });
}
fn counts() -> (usize, usize) {
    EVENTS.with(Cell::get)
}

#[test]
fn serial_event_repeated_offsets_eof_error_and_reader_transfer() {
    let sandbox = crate::test_support::Sandbox::new("reader-event-round4");
    let path = sandbox.paths.root().join("generated.bin");
    let expected: Vec<u8> = (0..4096).map(|n| (n * 37 % 251) as u8).collect();
    std::fs::write(&path, &expected).unwrap();
    let cancel = AtomicBool::new(false);
    let before = counts();
    let mut reader = Reader::open(&path, &cancel).unwrap();
    let event = reader.operation.event;
    for offset in (0..4000).step_by(31) {
        let mut bytes = [0; 31];
        reader.read(offset as u64, &mut bytes).unwrap();
        assert_eq!(&bytes, &expected[offset..offset + 31]);
    }
    assert!(matches!(
        reader.read(4095, &mut [0; 2]),
        Err(MetadataError::Invalid("truncated header"))
    ));
    let (file, mut operation) = reader.into_parts();
    assert_eq!(operation.event, event);
    operation.read_at(&file, 123, &mut [], &cancel).unwrap();
    let mut tail = [0; 8];
    assert!(matches!(
        operation.read_at(&file, 4092, &mut tail, &cancel),
        Err(MetadataError::Invalid("short header read"))
    ));
    assert!(operation.read_at(&file, 4096, &mut tail, &cancel).is_err());
    let mut bytes = [0; 16];
    operation.read_at(&file, 17, &mut bytes, &cancel).unwrap();
    assert_eq!(&bytes, &expected[17..33]);
    cancel.store(true, Ordering::Release);
    let issued = operation.issued;
    assert!(matches!(
        operation.read_at(&file, 0, &mut bytes, &cancel),
        Err(MetadataError::Canceled)
    ));
    assert_eq!(operation.issued, issued);
    cancel.store(false, Ordering::Release);
    operation.read_at(&file, 32, &mut bytes, &cancel).unwrap();
    assert_eq!(&bytes, &expected[32..48]);
    println!(
        "serial event: issued={}, inline={}, pending={}, timeout polls={}; events created=1",
        operation.issued, operation.inline, operation.pending, operation.timeouts
    );
    drop(operation);
    drop(file);
    let after = counts();
    assert_eq!((after.0 - before.0, after.1 - before.1), (1, 1));
}

#[test]
fn one_reader_event_spans_admission_reads_and_drop_with_independent_provider_pcm() {
    let sandbox = crate::test_support::Sandbox::new("decoder-event-round4");
    let path = sandbox.paths.root().join("generated-impulses.wav");
    std::fs::write(&path, crate::test_support::extensible_wav::pcm16(2, 3)).unwrap();
    let before = counts();
    let cancel = AtomicBool::new(false);
    let mut reader = Reader::open(&path, &cancel).unwrap();
    let projection = crate::metadata::admission::admit_playback(&mut reader, &cancel).unwrap();
    assert_eq!((projection.channels, projection.duration_frames), (2, 256));
    let event = reader.operation.event;
    let (file, mut operation) = reader.into_parts();
    assert_eq!(operation.event, event);
    let mut physical = [0; 4];
    operation
        .read_at(
            &file,
            projection.audio_offset + 8 * 4,
            &mut physical,
            &cancel,
        )
        .unwrap();
    assert_eq!(physical, [0, 0x40, 0, 0]);
    operation
        .read_at(
            &file,
            projection.audio_offset + 24 * 4,
            &mut physical,
            &cancel,
        )
        .unwrap();
    assert_eq!(physical, [0, 0, 0, 0xe0]);
    assert!(
        operation
            .read_at(
                &file,
                projection.audio_offset + projection.audio_len,
                &mut physical,
                &cancel
            )
            .is_err()
    );
    // The current provider owns a different I/O primitive. Its PCM/seek proof
    // below is independent; these counters instrument metadata Reader only.
    let mut decoder = provider_pcm::Decoder::open(&path, Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!(decoder.format().channels, 2);
    assert_eq!(decoder.format().total_frames, 256);
    assert!(decoder.total_frames_known());
    let mut output = [f32::NAN; 512];
    assert_eq!(decoder.read(&mut output).unwrap(), 256);
    for frame in 0..256 {
        assert_eq!(output[frame * 2], if frame == 8 { 0.5 } else { 0.0 });
        assert_eq!(output[frame * 2 + 1], if frame == 24 { -0.25 } else { 0.0 });
    }
    assert_eq!(decoder.read(&mut output).unwrap(), 0);
    assert_eq!(decoder.position(), 256);
    assert!(decoder.work().read_calls > 0);
    decoder.seek_frame(8).unwrap();
    assert!(decoder.read(&mut output).unwrap() > 0);
    assert_eq!(output[0], 0.5);
    assert_eq!(output[1], 0.0);
    let during = counts();
    assert_eq!((during.0 - before.0, during.1 - before.1), (1, 0));
    drop(decoder);
    assert_eq!(counts(), during);
    drop(operation);
    drop(file);
    let after = counts();
    assert_eq!((after.0 - before.0, after.1 - before.1), (1, 1));
    println!(
        "metadata Reader admission/read/EOF/drop: one event; independent current-provider PCM/seek impulses unchanged"
    );
}

fn pipe() -> (File, File) {
    use windows_sys::Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
        },
        System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
            PIPE_WAIT,
        },
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name: Vec<u16> = format!(
        r"\\.\pipe\kouphonic-round4-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();
    let server = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            4096,
            0,
            std::ptr::null(),
        )
    };
    assert_ne!(
        server,
        INVALID_HANDLE_VALUE,
        "{}",
        io::Error::last_os_error()
    );
    let server = unsafe { File::from_raw_handle(server) };
    let client = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(
        client,
        INVALID_HANDLE_VALUE,
        "{}",
        io::Error::last_os_error()
    );
    let client = unsafe { File::from_raw_handle(client) };
    let connected = unsafe { ConnectNamedPipe(server.as_raw_handle(), std::ptr::null_mut()) };
    assert!(
        connected != 0
            || io::Error::last_os_error().raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32)
    );
    (server, client)
}
fn pending(worker: &thread::JoinHandle<()>) {
    let start = Instant::now();
    loop {
        let mut pending = 0;
        assert_ne!(
            unsafe {
                windows_sys::Win32::System::Threading::GetThreadIOPendingFlag(
                    worker.as_raw_handle(),
                    &mut pending,
                )
            },
            0
        );
        if pending != 0 {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "pipe read never pending"
        );
        thread::yield_now();
    }
}

#[test]
fn serial_event_pending_cancel_wait_failure_reuse_and_teardown() {
    let (server, mut client) = pipe();
    client.write_all(&[1, 2, 3, 4]).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let before = counts();
        let mut op = ReadOperation::new().unwrap();
        let mut bytes = [0; 4];
        op.read_at(&server, 0, &mut bytes, &flag).unwrap();
        assert_eq!(bytes, [1, 2, 3, 4]);
        tx.send(1).unwrap();
        assert!(matches!(
            op.read_at(&server, 0, &mut bytes, &flag),
            Err(MetadataError::Canceled)
        ));
        assert!(op.timeouts > 0, "real timeout branch was not exercised");
        flag.store(false, Ordering::Release);
        tx.send(2).unwrap();
        op.read_at(&server, 0, &mut bytes, &flag).unwrap();
        assert_eq!(bytes, [5, 6, 7, 8]);
        op.fail_next_wait = true;
        tx.send(3).unwrap();
        assert!(matches!(
            op.read_at(&server, 0, &mut bytes, &flag),
            Err(MetadataError::Io(_))
        ));
        tx.send(4).unwrap();
        op.read_at(&server, 0, &mut bytes, &flag).unwrap();
        assert_eq!(bytes, [9, 10, 11, 12]);
        tx.send(5).unwrap();
        assert!(op.read_at(&server, 0, &mut bytes, &flag).is_err());
        println!(
            "pipe event: issued={}, inline={}, pending={}, timeout polls={}; events created=1; cancellation/wait-failure actual completion precedes reuse",
            op.issued, op.inline, op.pending, op.timeouts
        );
        drop(op);
        drop(server);
        let after = counts();
        assert_eq!((after.0 - before.0, after.1 - before.1), (1, 1));
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    pending(&worker);
    thread::sleep(Duration::from_millis(35));
    cancel.store(true, Ordering::Release);
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
    pending(&worker);
    client.write_all(&[5, 6, 7, 8]).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 3);
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 4);
    pending(&worker);
    client.write_all(&[9, 10, 11, 12]).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), 5);
    drop(client);
    worker.join().unwrap();
}
