//! Cancellation at each authority boundary on an already initialized source.
use super::*;
use std::{cell::Cell, rc::Rc};

struct CancelAuthority {
    remaining: Rc<Cell<usize>>,
    control: Rc<std::cell::RefCell<Option<Arc<transport::Control>>>>,
}
impl bridge::Authority for CancelAuthority {
    fn validate(&mut self, _: &transport::worker::Segment) -> bridge::Result<()> {
        let remaining = self.remaining.get();
        if remaining != 0 {
            self.remaining.set(remaining - 1);
            if remaining == 1 {
                self.control.borrow().as_ref().unwrap().request(6).unwrap();
            }
        }
        Ok(())
    }
}
struct CountSink(usize);
impl ChunkConsumer for CountSink {
    fn push(&mut self, _: processing::Input<'_>) -> transport::Result<()> {
        self.0 += 1;
        Ok(())
    }
}

fn cancellation_boundary(boundary: usize) {
    let f = Fixture::new();
    let (bytes, _) = wav(1, 32, 1537);
    let remaining = Rc::new(Cell::new(0));
    let control = Rc::new(std::cell::RefCell::new(None));
    let mut provider = bridge::DecoderProvider::new(CancelAuthority {
        remaining: remaining.clone(),
        control: control.clone(),
    });
    let inspected =
        bridge::inspect(f.put("cancel-boundary.wav", &bytes), Default::default()).unwrap();
    let d = decision(inspected.spec().unwrap());
    let segment = provider.register(inspected, stamp(), d).unwrap();
    let (cancel, owner) = cancellation(&segment);
    *control.borrow_mut() = Some(owner);
    let mut source = provider.open(&segment, cancel).unwrap();
    let mut sink = CountSink(0);
    assert_eq!(
        source.consume(fence(&segment), &mut sink),
        Ok(ReadStatus::Chunk)
    );
    assert_eq!(sink.0, 1);
    sink.0 = 0;
    remaining.set(boundary);
    assert_eq!(
        source.consume(fence(&segment), &mut sink),
        Err(ReadFailure::Source(transport::SourceFault::Canceled)),
        "boundary {boundary}"
    );
    assert_eq!(sink.0, usize::from(boundary == 3), "boundary {boundary}");
    assert_eq!(
        provider.diagnostic(segment.identity).unwrap().cause,
        bridge::Cause::Canceled
    );
    assert!(provider.completion(segment.identity).is_none());
    assert!(source.consume(fence(&segment), &mut sink).is_err());
    assert_eq!(sink.0, usize::from(boundary == 3));
    source.retire().unwrap();
    drop(source);
    provider.unregister(segment.identity).unwrap();
}

#[test]
fn authority_cancellation_fences_entry() {
    cancellation_boundary(1);
}
#[test]
fn authority_cancellation_fences_delivery() {
    cancellation_boundary(2);
}
#[test]
fn authority_cancellation_fences_success() {
    cancellation_boundary(3);
}
