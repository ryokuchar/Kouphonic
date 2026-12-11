//! Setup converter controls; no native endpoint or ordinary source admission.
use super::*;
fn decision() -> Decision {
    let tuple = super::super::output_policy::Tuple::new(48000, 3,
        pcm::Encoding::Float32, super::super::output_policy::HeaderForm::Extensible).unwrap();
    super::super::output_policy::shared_decision(
        super::super::output_policy::EndpointKey { id: "setup converter control".into(), generation: 1 },
        super::super::output_policy::Source { rate: 48000, layout: tuple.layout(), native: pcm::NativeSample::F64 },
        super::super::output_policy::Preferences::default(), tuple.wire()).unwrap()
}
fn fence() -> Fence { Fence { epoch: 1, device: 1, session: 1, settings: 1 } }
#[test]
fn setup_converter_refusal_and_unwind_destroy_unescaped_original_transport() {
    for panic in [false, true] {
        let mut witness = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            transport_map(&decision(), fence(), 128, 512, |renderer| {
                witness = Some(renderer.control.clone());
                if panic { panic!("injected setup converter panic"); }
                Err::<(), _>(Error::Capacity)
            })
        }));
        if panic { assert!(result.is_err()); }
        else { assert!(matches!(result, Ok(Err(Error::Capacity)))); }
        assert_eq!(Arc::strong_count(witness.as_ref().unwrap()), 1,
            "original Writer/Renderer/control temporaries all destroyed before return/unwind");
    }
    let mut called = false;
    let result = transport_map(&decision(), fence(), 0, 512, |_| {
        called = true;
        Ok(())
    });
    assert!(matches!(result, Err(Error::Stale)));
    assert!(!called, "original geometry refusal precedes converter");
    println!("SETUP_CONVERTER error_and_unwind_original_control_strong=1 invalid_geometry_converter_calls=0");
}
#[test]
fn public_raw_transport_preserves_original_control_and_release_path() {
    let (writer, renderer, control) = transport(&decision(), fence(), 128, 512).unwrap();
    assert_eq!(Arc::strong_count(&control), 3);
    drop(writer);
    assert_eq!(Arc::strong_count(&control), 2);
    drop(renderer);
    assert_eq!(Arc::strong_count(&control), 1);
}
