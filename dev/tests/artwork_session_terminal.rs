//! GPL-3.0-only. Unchanged feature terminal controls, canonical library identity.
use super::super::library_intent::table_artwork::{AuthorityResult, SourceAuthority};
use super::*;
struct NoSource;
impl SourceAuthority for NoSource {
    fn resolve(
        &mut self,
        _: kouphonic::metadata::artwork::DemandStamp,
        _: &kouphonic::worker::artwork_authority::Cancellation,
    ) -> AuthorityResult {
        AuthorityResult::Unavailable
    }
}
fn session(failures: u8) -> Session {
    Session {
        worker: Some(ArtworkWorker::start(NoSource).unwrap()),
        cleanup_spawn_failures: failures,
        ..Default::default()
    }
}
fn joined(session: &mut Session) {
    let start = std::time::Instant::now();
    while !session.poll_join().unwrap() {
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
        std::thread::yield_now();
    }
    assert!(session.shutdown.is_some());
    assert!(!session.can_retry_cleanup());
    assert!(session.finish_renderer_retirement());
}
#[test]
fn cleanup_spawn_failure_retains_original_and_repeated_close_is_edge_bounded() {
    let mut s = session(2);
    assert!(s.begin_close().is_err());
    assert!(s.worker.is_some());
    assert!(s.can_retry_cleanup());
    assert!(!s.poll_join().unwrap());
    assert_eq!(
        s.terminal_wakeup(TerminalWake::Closing),
        TerminalDisposition::PreservedFailure
    );
    for _ in 0..20 {
        s.begin_close().unwrap();
        s.terminal_wakeup(TerminalWake::Closing);
        assert!(!s.poll_join().unwrap());
        assert!(s.worker.is_some());
    }
    s.terminal_wakeup(TerminalWake::OwnerProgress(1));
    joined(&mut s);
    s.begin_close().unwrap();
    assert!(s.poll_join().unwrap());
    assert!(s.cleanup_error().is_some()); // Original failure evidence retained.
}
#[test]
fn cleanup_permanent_spawn_failure_is_preserved_until_explicit_retry() {
    let mut s = session(3);
    assert!(s.begin_close().is_err());
    s.terminal_wakeup(TerminalWake::Closing);
    assert_eq!(
        s.terminal_wakeup(TerminalWake::OwnerProgress(1)),
        TerminalDisposition::PreservedFailure
    );
    assert!(!s.finish_renderer_retirement());
    assert!(!s.poll_join().unwrap());
    s.terminal_wakeup(TerminalWake::OwnerProgress(2));
    assert!(s.worker.is_some());
    s.terminal_wakeup(TerminalWake::SqlUnavailable);
    assert!(s.can_retry_cleanup());
    s.terminal_wakeup(TerminalWake::Retry(1));
    joined(&mut s);
}
