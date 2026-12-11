//! GPL-3.0-only. Synthetic controls for the production owner; no endpoint opens.

use super::*;
use std::cell::Cell;
struct Signal;
impl t::Wake for Signal {
    fn wake(&self) -> t::Result<()> {
        Ok(())
    }
}
impl super::super::Signal for Signal {
    fn wait(&self, _: u32) -> t::Result<bool> {
        panic!("Synthetic setup cannot wait")
    }
}
fn cancel() -> Cancellation {
    Cancellation::new(
        1,
        Signals {
            decoder: Arc::new(Signal),
            output: Arc::new(Signal),
        },
    )
}
#[test]
fn notification_during_support_stops_before_initialization_and_preserves_identity() {
    let cancel = cancel();
    let changed = Cell::new(false);
    let control = OpeningControl {
        policy: policy::Control::new(cancel.flag()),
        cancel: &cancel,
        current: || {
            if changed.get() {
                Err(t::Error::DeviceChanged)
            } else {
                Ok(())
            }
        },
    };
    struct Query<'a> {
        key: policy::EndpointKey,
        changed: &'a Cell<bool>,
        probes: usize,
    }
    impl policy::FormatQuery for Query<'_> {
        fn endpoint(&self) -> &policy::EndpointKey {
            &self.key
        }
        fn exclusive_support(
            &mut self,
            _: &policy::WireFormat,
        ) -> std::result::Result<policy::Support, policy::Fault> {
            self.probes += 1;
            self.changed.set(true);
            Ok(policy::Support::Supported)
        }
    }
    let key = policy::EndpointKey {
        id: "selected 曲".into(),
        generation: 7,
    };
    let mut query = Query {
        key: key.clone(),
        changed: &changed,
        probes: 0,
    };
    let mut search = policy::Search::new(
        key,
        policy::Source {
            rate: 48000,
            layout: pcm::Conventional::Stereo.layout(),
            native: pcm::NativeSample::F32,
        },
        policy::Preferences::default(),
        policy::Budget::default(),
    )
    .unwrap();
    let failed = control
        .result(search.next_supported(&mut query, &control))
        .unwrap_err();
    assert!(matches!(
        failed.primary,
        Fault::Transport(t::Error::DeviceChanged)
    ));
    assert_eq!(query.probes, 1);
    assert!(
        control
            .result(search.initialization_candidate(&query.key, &control))
            .is_err()
    );
}
#[test]
fn explicit_cancel_takes_precedence_and_native_failures_remain_native() {
    let cancel = cancel();
    let control = OpeningControl {
        policy: policy::Control::new(cancel.flag()),
        cancel: &cancel,
        current: || Err(t::Error::DeviceChanged),
    };
    let native = policy::Error::Native(policy::Fault::Com(-77));
    assert!(matches!(
        control.result::<()>(Err(native)).unwrap_err().primary,
        Fault::Policy(policy::Error::Native(policy::Fault::Com(-77)))
    ));
    cancel.request().unwrap();
    assert_eq!(control.check(), Err(t::Error::Canceled));
    let canceled = policy::Error::Canceled {
        cursor: None,
        probes: 0,
    };
    assert!(matches!(
        control.result::<()>(Err(canceled)).unwrap_err().primary,
        Fault::Policy(policy::Error::Canceled {
            cursor: None,
            probes: 0
        })
    ));
}
