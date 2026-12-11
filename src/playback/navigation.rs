//! Frozen query/live membership seam. Resolving a returned ID to a checked
//! source path belongs on the library owner; no all-track list is retained.
use crate::{
    query::{Anchor, Navigation, Query},
    worker::{Admission, LibraryResult, LibraryWorker},
};

pub struct NavigationSeam {
    query: Query,
    anchor: Anchor,
    pending: Option<(u64, u64)>,
    last_request_id: u64,
}
#[derive(Debug, PartialEq, Eq)]
pub enum NavigationAdmission {
    Library(Admission),
    RequestIdReused,
}
#[derive(Debug, PartialEq, Eq)]
pub enum NavigationDecision {
    Ignored,
    Retry,
    Neighbor(Anchor),
    Boundary,
    Failed,
}
impl NavigationSeam {
    pub fn new(query: Query, anchor: Anchor) -> Self {
        Self {
            query,
            anchor,
            pending: None,
            last_request_id: 0,
        }
    }
    pub fn submit(
        &mut self,
        library: &LibraryWorker,
        direction: Navigation,
        request_id: u64,
        playback_generation: u64,
    ) -> Result<(), NavigationAdmission> {
        if request_id <= self.last_request_id {
            return Err(NavigationAdmission::RequestIdReused);
        }
        library
            .try_neighbor(&self.query, &self.anchor, direction, request_id)
            .map_err(NavigationAdmission::Library)?;
        self.last_request_id = request_id;
        self.pending = Some((request_id, playback_generation));
        Ok(())
    }
    /// Caller supplies its current published DB revision. Retirement or a later
    /// revision demands an explicit bounded retry with the same frozen anchor.
    pub fn accept(
        &mut self,
        result: &LibraryResult,
        playback_generation: u64,
        db_revision: u64,
    ) -> NavigationDecision {
        let Some((request, epoch)) = self.pending else {
            return NavigationDecision::Ignored;
        };
        if epoch != playback_generation {
            self.pending = None;
            return NavigationDecision::Ignored;
        }
        let decision = match result {
            LibraryResult::Neighbor {
                request_id,
                db_generation,
                anchor,
            } if *request_id == request => {
                if *db_generation != db_revision {
                    return NavigationDecision::Retry;
                }
                match anchor {
                    Some(anchor) => NavigationDecision::Neighbor(anchor.clone()),
                    None => NavigationDecision::Boundary,
                }
            }
            LibraryResult::NavigationRetired { request_id, .. } if *request_id == request => {
                return NavigationDecision::Retry;
            }
            LibraryResult::Failure {
                request_id: Some(id),
                db_generation,
                ..
            } if *id == request => {
                if *db_generation != db_revision {
                    return NavigationDecision::Retry;
                }
                NavigationDecision::Failed
            }
            _ => return NavigationDecision::Ignored,
        };
        self.pending = None;
        decision
    }
    pub fn retire(&mut self) {
        self.pending = None;
    }
    /// Advance only after the caller has resolved/accepted this source identity.
    /// The filter/order remains frozen; IDs and request counters remain bounded.
    pub fn advance(&mut self, anchor: Anchor) {
        self.anchor = anchor;
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{Direction, TrackId};
    fn seam() -> NavigationSeam {
        let mut seam = NavigationSeam::new(
            Query::new("", Direction::Ascending).unwrap(),
            Anchor::new("a", TrackId::new(1).unwrap()).unwrap(),
        );
        seam.pending = Some((7, 3));
        seam
    }
    #[test]
    fn revision_retirement_and_session_replacement() {
        let result = LibraryResult::NavigationRetired {
            request_id: 7,
            db_generation: 1,
            current_db_generation: 2,
        };
        let mut seam = seam();
        assert_eq!(seam.accept(&result, 3, 2), NavigationDecision::Retry);
        assert_eq!(seam.accept(&result, 4, 2), NavigationDecision::Ignored);
        assert!(seam.pending.is_none());
    }
    #[test]
    fn stale_neighbor_retries_without_anchor_change() {
        let result = LibraryResult::Neighbor {
            request_id: 7,
            db_generation: 1,
            anchor: Some(Anchor::new("b", TrackId::new(2).unwrap()).unwrap()),
        };
        let mut seam = seam();
        assert_eq!(seam.accept(&result, 3, 2), NavigationDecision::Retry);
        assert_eq!(seam.anchor.sort_key(), "a");
        assert!(matches!(
            seam.accept(&result, 3, 1),
            NavigationDecision::Neighbor(_)
        ));
        assert_eq!(seam.accept(&result, 3, 1), NavigationDecision::Ignored);
    }
    #[test]
    fn live_worker_superseded_navigation_and_reused_ids_are_retired() {
        let sandbox = crate::test_support::Sandbox::new("playback-navigation");
        let library = LibraryWorker::start(sandbox.paths.clone()).unwrap();
        let mut seam = seam();
        seam.retire();
        seam.submit(&library, Navigation::Next, 7, 3).unwrap();
        seam.submit(&library, Navigation::Previous, 8, 3).unwrap();
        assert_eq!(
            seam.submit(&library, Navigation::Next, 7, 3),
            Err(NavigationAdmission::RequestIdReused)
        );
        let start = std::time::Instant::now();
        let mut observations = 0;
        while observations < 2 {
            if let Some(result) = library.try_result() {
                if let LibraryResult::Neighbor {
                    request_id,
                    db_generation,
                    ..
                } = &result
                {
                    let decision = seam.accept(&result, 3, *db_generation);
                    if *request_id == 7 {
                        assert_eq!(decision, NavigationDecision::Ignored);
                    } else {
                        assert_eq!(decision, NavigationDecision::Boundary);
                    }
                    observations += 1;
                }
            } else {
                assert!(start.elapsed() < std::time::Duration::from_secs(5));
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        seam.retire();
        assert_eq!(
            seam.submit(&library, Navigation::Next, 8, 3),
            Err(NavigationAdmission::RequestIdReused)
        );
        seam.advance(Anchor::new("new", TrackId::new(2).unwrap()).unwrap());
        assert_eq!(seam.query.search(), "");
        assert_eq!(seam.last_request_id, 8);
        library.shutdown().unwrap();
    }
}
