//! Actual replacement, lost ACK and original-owner readback through root callbacks.
//! External file changes below are fixture setup, never product recovery writes.
use super::*;
use crate::{test_support::Sandbox, ui::TestEditor};
use std::{rc::Rc, time::Instant};

fn wait(mut predicate: impl FnMut() -> bool) {
    let began = Instant::now();
    while !predicate() {
        assert!(began.elapsed() < Duration::from_secs(15));
        thread::yield_now();
    }
}
struct Fixture {
    owner: Box<Owner>,
    app: Rc<Application>,
    editor: TestEditor,
    old: Vec<u8>,
    candidate: Vec<u8>,
    third: Vec<u8>,
    proof: crate::application::FieldActionProof,
    // Release original owner/installation handles before sandbox retirement.
    sandbox: Sandbox,
}
impl Fixture {
    fn uncertain(popup: bool) -> Self {
        let sandbox = Sandbox::new("fields-actual-uncertain");
        let mut owner = Box::new(super::super::tests::owner(&sandbox));
        owner.view.presentation_ready = true;
        let previous = owner.current_settings(owner.view.metadata.saved.as_ref().clone());
        settings::save_settings_owned(&sandbox.paths, &previous, &owner.installation).unwrap();
        let old = std::fs::read(sandbox.paths.settings_path()).unwrap();
        wait(|| {
            owner.metadata_save_tick();
            owner.view.fields.actions_current()
        });
        owner.publish();
        let proof = owner.view.fields.action_proof().unwrap();
        let app = Rc::new(Application {
            shared: owner.shared.clone(),
            owner: std::sync::Mutex::new((None, false)),
        });
        let editor = TestEditor::new(&app, &owner.view);
        if popup {
            editor
                .view
                .invoke_field_open("2".into(), editor.view.get_field_revision());
            editor
                .view
                .invoke_field_name_edited("Retained uncertain artist".into());
            editor.view.invoke_field_commit();
        } else {
            editor.view.invoke_field_visibility(
                "2".into(),
                true,
                false,
                editor.view.get_field_revision(),
            );
        }
        let request = editor.request().unwrap();
        owner.metadata_save_tick();
        // Join the real original writer after its actual replacement, discard
        // only the ACK, then make its real recovery readback unclassifiable.
        let writer = owner.settings_writer.writer.as_mut().unwrap();
        writer.jobs.take();
        writer.owner.take().unwrap().join().unwrap();
        assert!(matches!(
            writer.results.try_recv().unwrap().outcome,
            settings::ConfirmedSave::Durable
        ));
        let candidate = std::fs::read(sandbox.paths.settings_path()).unwrap();
        let mut third_document = previous;
        third_document.volume_percent = (third_document.volume_percent + 17) % 100;
        settings::save_settings_owned(&sandbox.paths, &third_document, &owner.installation)
            .unwrap();
        let third = std::fs::read(sandbox.paths.settings_path()).unwrap();
        assert_ne!(third, old);
        assert_ne!(third, candidate);
        let basis = writer.inflight.as_ref().unwrap().previous.clone();
        wait(|| {
            owner.metadata_save_tick();
            matches!(
                owner.settings_writer.transaction,
                SaveTransaction::Uncertain(_)
            )
        });
        let retained = owner
            .settings_writer
            .transaction
            .retained_attempt()
            .unwrap();
        assert!(Arc::ptr_eq(&basis, &retained.previous));
        assert_eq!(retained.owner, WriteOwner::Metadata(request.request_id));
        assert_eq!(
            retained.settings.metadata.registry().unwrap(),
            request.draft
        );
        editor.present(&owner.view);
        let mut fixture = Self {
            sandbox,
            owner,
            app,
            editor,
            old,
            candidate,
            third,
            proof,
        };
        fixture.assert_unresolved();
        fixture
    }
    fn assert_unresolved(&mut self) {
        let before = self.editor.request().unwrap();
        assert_eq!(self.owner.view.metadata.save_request, before.request_id);
        assert!(self.owner.view.metadata.save_pending && self.owner.view.metadata.save_uncertain);
        assert!(!self.owner.view.metadata.save_durable);
        assert!(self.editor.view.get_field_busy() && self.editor.view.get_field_readback());
        assert!(self.editor.view.get_field_message().contains("unresolved"));
        assert!(!self.editor.view.get_field_message().contains("Saved"));
        assert_eq!(self.editor.saved(), before.baseline);
        assert_eq!(
            self.owner.view.fields.registry.as_deref().unwrap(),
            &before.baseline
        );
        assert_eq!(
            self.app.try_readback_metadata(before.request_id + 999),
            Err(CommandAdmission::Invalid)
        );
        assert_eq!(
            self.app.try_save_fields_with_proof(
                before.draft.clone(),
                before.baseline.clone(),
                before.request_id + 1000,
                self.proof
            ),
            Err(CommandAdmission::Full)
        );
        self.editor.view.invoke_field_commit();
        self.editor.view.invoke_field_cancel();
        self.editor.present(&self.owner.view);
        let after = self.editor.request().unwrap();
        assert_eq!(after.request_id, before.request_id);
        assert_eq!(after.draft, before.draft);
        assert_eq!(after.baseline, before.baseline);
        if self.editor.view.get_field_popup() {
            assert_eq!(self.editor.popup_baseline().unwrap(), before.baseline);
            assert_eq!(
                self.editor.view.get_field_name(),
                "Retained uncertain artist"
            );
        }
        assert_eq!(
            std::fs::read(self.sandbox.paths.settings_path()).unwrap(),
            self.third
        );
    }
    fn readback(&mut self) {
        let request = self.editor.request().unwrap();
        let writer = self.owner.settings_writer.writer.as_ref().unwrap();
        let previous_worker = writer.owner.as_ref().unwrap();
        let reuse_worker = !previous_worker.is_finished();
        let previous_worker = previous_worker.thread().id();
        // A replacement would panic at actual pre-write capture. Readback must
        // keep this same healthy original worker and original attempt basis.
        writer.stop_before_replace.store(true, Ordering::Release);
        let basis = self
            .owner
            .settings_writer
            .transaction
            .retained_attempt()
            .unwrap()
            .previous
            .clone();
        let gate = self.owner.shared.metadata_write_gate.clone();
        let hold = gate.arm();
        self.editor.view.invoke_field_retry_save();
        assert!(!self.editor.view.get_field_readback());
        assert_eq!(
            self.app.try_readback_metadata(request.request_id),
            Err(CommandAdmission::Invalid)
        );
        self.owner.metadata_save_tick();
        wait(|| gate.reached.load(Ordering::Acquire));
        let writer = self.owner.settings_writer.writer.as_ref().unwrap();
        writer.stop_before_replace.store(true, Ordering::Release);
        let worker = writer.owner.as_ref().unwrap().thread().id();
        assert_eq!(worker == previous_worker, reuse_worker);
        self.editor.present(&self.owner.view);
        assert!(self.owner.view.metadata.save_uncertain && self.owner.view.metadata.save_pending);
        assert!(self.owner.view.metadata.save_readback_pending);
        assert!(self.editor.view.get_field_busy() && !self.editor.view.get_field_readback());
        let attempt = self
            .owner
            .settings_writer
            .transaction
            .retained_attempt()
            .unwrap();
        assert!(Arc::ptr_eq(&basis, &attempt.previous));
        assert_eq!(attempt.owner, WriteOwner::Metadata(request.request_id));
        drop(hold);
        wait(|| {
            self.owner.metadata_save_tick();
            !self.owner.view.metadata.save_readback_pending
        });
        assert_eq!(
            self.owner
                .settings_writer
                .writer
                .as_ref()
                .unwrap()
                .owner
                .as_ref()
                .unwrap()
                .thread()
                .id(),
            worker
        );
        if !self.owner.view.metadata.save_pending {
            // Storage resolution retires the original Save; current field
            // actions also require their separate exact SQL mirror/route ACK.
            wait(|| {
                self.owner.metadata_save_tick();
                self.owner.view.fields.actions_current()
            });
            self.owner.publish();
        }
        self.editor.present(&self.owner.view);
    }
    fn close(mut self, unresolved: bool) {
        self.editor.view.set_closing(true);
        let bytes = std::fs::read(self.sandbox.paths.settings_path()).unwrap();
        let request = self.editor.request();
        self.app.request_close();
        if let Some(request) = &request {
            assert_eq!(
                self.app.try_readback_metadata(request.request_id),
                Err(CommandAdmission::Closed)
            );
        }
        self.owner.run();
        self.editor.present(&self.owner.view);
        assert_eq!(self.owner.view.shutdown_error.is_some(), unresolved);
        if unresolved {
            assert!(
                self.owner
                    .view
                    .shutdown_error
                    .as_ref()
                    .unwrap()
                    .contains("unresolved")
            );
            let after = self.editor.request().unwrap();
            let before = request.unwrap();
            assert_eq!(after.request_id, before.request_id);
            assert_eq!(after.draft, before.draft);
            assert_eq!(after.baseline, before.baseline);
            assert!(self.editor.view.get_field_busy());
            assert!(!self.editor.view.get_field_message().contains("Saved"));
            assert_eq!(
                std::fs::read(self.sandbox.paths.settings_path()).unwrap(),
                bytes
            );
        }
    }
}
#[test]
fn field_save_actual_uncertain_readback_durable_settles_original_editor_and_mirror() {
    on_main_stack(durable);
}
fn on_main_stack(action: fn()) {
    // This opt0 generated-root fixture may explicitly use the common debug
    // root-test allowance. Absence retains the actual production reservation;
    // an overridden run is not evidence for the production/main-thread stack.
    let reserve = std::env::var("KOUPHONIC_FIELD_ROOT_TEST_STACK_BYTES")
        .map(|value| value.parse::<usize>().expect("Explicit field-root test stack bytes"))
        .unwrap_or_else(|_| env!("KOUPHONIC_MAIN_STACK_RESERVE_BYTES").parse().unwrap());
    assert!((2 * 1024 * 1024..=16 * 1024 * 1024).contains(&reserve));
    thread::Builder::new()
        .name("fields-uncertain-root".into())
        .stack_size(reserve)
        .spawn(action)
        .unwrap()
        .join()
        .unwrap();
}
fn durable() {
    let mut f = Fixture::uncertain(true);
    let request = f.editor.request().unwrap();
    let stamp = f.owner.view.fields.stamp;
    // An unsuccessful read-only check remains uncertain and preserves bytes.
    f.readback();
    f.assert_unresolved();
    assert_eq!(f.owner.view.fields.stamp, stamp);
    std::fs::write(f.sandbox.paths.settings_path(), &f.candidate).unwrap();
    f.readback();
    assert_eq!(f.owner.view.metadata.save_request, request.request_id);
    assert!(f.owner.view.metadata.save_durable && !f.owner.view.metadata.save_pending);
    assert!(!f.owner.view.metadata.save_uncertain);
    assert!(f.editor.request().is_none());
    assert!(!f.editor.view.get_field_popup() && !f.editor.view.get_field_busy());
    assert_eq!(f.editor.saved(), request.draft);
    wait(|| {
        f.owner.metadata_save_tick();
        f.editor.present(&f.owner.view);
        f.owner.view.fields.ready()
    });
    assert_eq!(
        f.owner.view.fields.registry.as_deref().unwrap(),
        &request.draft
    );
    assert_ne!(f.owner.view.fields.stamp, stamp);
    assert_eq!(f.editor.view.get_field_message(), "Saved");
    assert_eq!(
        std::fs::read(f.sandbox.paths.settings_path()).unwrap(),
        f.candidate
    );
    f.close(false);
}
#[test]
fn field_save_previous_bytes_after_successful_replacement_remain_uncertain() {
    on_main_stack(acknowledged_prior_conflict);
}
fn acknowledged_prior_conflict() {
    let mut f = Fixture::uncertain(true);
    let request = f.editor.request().unwrap();
    let stamp = f.owner.view.fields.stamp;
    // A retained readback owner may already have stopped after uncertainty.
    // Explicit retry must join it before a read-only successor can resolve the
    // same complete attempt. Never create a concurrent replacement owner.
    let writer = f.owner.settings_writer.writer.as_mut().unwrap();
    writer.jobs.take();
    wait(|| writer.owner.as_ref().unwrap().is_finished());
    std::fs::write(f.sandbox.paths.settings_path(), &f.old).unwrap();
    f.readback();
    assert_eq!(f.owner.view.metadata.save_request, request.request_id);
    assert!(f.owner.view.metadata.save_pending && f.owner.view.metadata.save_uncertain);
    assert!(!f.owner.view.metadata.save_durable);
    assert_eq!(f.editor.request().unwrap().request_id, request.request_id);
    assert!(f.editor.view.get_field_popup() && f.editor.view.get_field_busy());
    assert_eq!(f.editor.view.get_field_name(), "Retained uncertain artist");
    assert_eq!(f.editor.popup_baseline().unwrap(), request.baseline);
    assert_eq!(f.editor.saved(), request.baseline);
    assert_eq!(f.owner.view.fields.stamp, stamp);
    assert_eq!(
        f.owner.view.fields.registry.as_deref().unwrap(),
        &request.baseline
    );
    assert!(f.editor.view.get_field_message().contains("unresolved"));
    assert_eq!(
        std::fs::read(f.sandbox.paths.settings_path()).unwrap(),
        f.old
    );
    f.close(true);
}
#[test]
fn field_save_actual_uncertain_close_preserves_original_list_request_and_file() {
    on_main_stack(unresolved_close);
}
fn unresolved_close() {
    let mut f = Fixture::uncertain(false);
    assert!(!f.editor.view.get_field_popup());
    let stamp = f.owner.view.fields.stamp;
    f.readback();
    f.assert_unresolved();
    assert_eq!(f.owner.view.fields.stamp, stamp);
    f.close(true);
}
