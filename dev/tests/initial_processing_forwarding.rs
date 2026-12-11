//! Checked immutable startup captures on the actual facade; no file/endpoint IO.
use super::*;
use crate::{eq_contract as c, pcm, playback, settings};
#[path = "support/application_live_output.rs"]
mod output;

struct NoSource;
impl crate::decoder_provider::Authority for NoSource {
    fn validate(
        &mut self,
        _: &playback::typed_transport::worker::Segment,
    ) -> crate::decoder_provider::Result<()> {
        panic!("capture-only control must not validate or open a source")
    }
}
fn intent(document: &c::EqDocument, revision: u64) -> c::ProcessingIntent {
    c::ProcessingIntent::capture(document, c::DspRevision::new(revision).unwrap()).unwrap()
}

#[test]
fn t_initial_capture_refuses_float_without_intent_and_keeps_neutral_dry_barrier() {
    let settings = AudioSettings::default();
    let malformed = ProcessingCapture {
        settings,
        output: None,
        dsp: None,
        requires_initial_float: true,
    };
    assert!(matches!(
        malformed.initial_setup(),
        Err(DeviceControlError::StaleDspIntent)
    ));
    let mut neutral = c::EqDocument::default();
    let mut profile = neutral.active_profile().unwrap().clone();
    profile.rg_mode = c::ReplayGainMode::Disabled;
    profile.preamp_without_db = c::PreampDb::new(0.0).unwrap();
    neutral.profiles = c::BoundedVec::new(vec![profile]).unwrap();
    let dry_intent = intent(&neutral, 1);
    assert!(dry_intent.is_source_independent_passthrough(neutral.active_profile().unwrap()));
    let captured = ProcessingCapture {
        settings,
        output: None,
        dsp: Some(dry_intent),
        requires_initial_float: false,
    }
    .initial_setup()
    .unwrap()
    .unwrap();
    assert_eq!(captured.intent(), dry_intent);
    assert!(!captured.requires_initial_float());
    // Some remains Some: the genuine dry initial barrier is not erased.
    let none = ProcessingCapture {
        settings,
        output: None,
        dsp: None,
        requires_initial_float: false,
    }
    .initial_setup()
    .unwrap();
    assert_eq!(none, None);
}

#[test]
fn t_actual_facade_same_intent_cannot_rebind_startup_representation_choice() {
    let mut engine = s::engine::Engine::<output::Factory>::spawn_with_hooks(
        || {
            (
                s::source::Owner::new(
                    NoSource,
                    crate::decoder_provider::OptionalRuntime::unavailable("capture-only control"),
                ),
                |_: s::engine::Admission<'_>| Ok(()),
            )
        },
        output::signals().decoder,
    )
    .unwrap();
    let mut player = DevicePlayback::with_output_factory(
        engine.handle(),
        EndpointPolicy::Default,
        Box::new(|_, _| panic!("startup capture must not acquire output")),
    )
    .unwrap();
    let original_document = c::EqDocument::default();
    let original = intent(&original_document, 1);
    assert!(
        !original.is_source_independent_passthrough(original_document.active_profile().unwrap())
    );
    player.capture_initial_dsp_intent(original, true).unwrap();
    let held = player.state.lock().unwrap().initial_dsp_setup.unwrap();
    assert_eq!(held.intent(), original);
    assert!(held.requires_initial_float());
    assert!(matches!(
        player.capture_initial_dsp_intent(original, false),
        Err(DeviceControlError::StaleDspIntent)
    ));
    assert_eq!(player.state.lock().unwrap().initial_dsp_setup, Some(held));
    let bypassed_document = original_document
        .apply_document_action(&c::ProcessingDocumentAction::SetBypassed(true))
        .unwrap();
    let bypassed = intent(&bypassed_document, 2);
    assert!(matches!(
        player.capture_initial_dsp_intent(bypassed, true),
        Err(DeviceControlError::StaleDspIntent)
    ));
    assert_eq!(player.state.lock().unwrap().initial_dsp_setup, Some(held));
    player.capture_initial_dsp_intent(bypassed, false).unwrap();
    assert!(matches!(
        player.capture_initial_dsp_intent(original, true),
        Err(DeviceControlError::StaleDspIntent)
    ));
    let retained = player.state.lock().unwrap().initial_dsp_setup.unwrap();
    assert_eq!(retained.intent(), bypassed);
    assert!(!retained.requires_initial_float());
    player.request_close();
    assert!(player.workers_finished());
    assert!(engine.join());
}
