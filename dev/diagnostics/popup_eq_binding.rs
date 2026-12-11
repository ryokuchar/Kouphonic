// GPL-3.0-only. Isolated software-only production EQ binding diagnostic.
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc};
#[allow(dead_code, reason = "This fixture exercises editor gestures without the application coordinator")]
#[path = "../../src/ui/eq_binding.rs"]
mod eq_binding;
#[path = "../../src/ui/eq_editor.rs"]
mod eq_editor;
#[allow(dead_code, reason = "This fixture supplies no live gain publication")]
#[path = "../../src/ui/eq_gain_ui.rs"]
mod eq_gain_ui;
#[allow(dead_code, reason = "This fixture supplies no application graph response")]
#[path = "../../src/ui/eq_graph.rs"]
mod eq_graph;
#[allow(dead_code, reason = "This fixture supplies no graph preview worker response")]
#[path = "../../src/ui/eq_graph_ui.rs"]
mod eq_graph_ui;
#[path = "../../src/ui/eq_graph_worker.rs"]
mod eq_graph_worker;
#[path = "../../src/ui/eq_popup_motion.rs"]
mod eq_popup_motion;
#[path = "../../src/ui/eq_preview.rs"]
mod eq_preview;
slint::slint! {export { MainWindow, EqPointRow, EqScalarView, EqGraphTick, PopupPolicy } from "../../src/main_window.slint";}

mod notifications {
    pub enum Owner {
        EqualizerEdit,
    }
    #[derive(Debug)]
    pub enum Severity {
        Info,
        Error,
    }
}
mod notification_root {
    use super::{MainWindow, notifications::{Owner, Severity}};

    // This isolated editor diagnostic reports notices to its console.
    pub(super) fn setting_result(_: &MainWindow, _: Owner, severity: Severity, text: &str) {
        eprintln!("{severity:?}: {text}");
    }
}

fn main() {
    // The generated Debug Slint root exceeds the default Windows main stack.
    std::thread::Builder::new()
        .name("popup-eq-binding".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(run)
        .expect("Start the software window diagnostic")
        .join()
        .unwrap_or_else(|error| std::panic::resume_unwind(error));
}

fn run() {
    use kouphonic::eq_contract::*;
    use slint::Model;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    struct Software;
    impl slint::platform::Platform for Software {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer))
        }
    }
    slint::platform::set_platform(Box::new(Software)).unwrap();
    let v = MainWindow::new().unwrap();
    v.set_ready(true);
    v.window().set_size(slint::PhysicalSize::new(900, 820));
    v.show().unwrap();
    let ops = Rc::new(RefCell::new(Vec::new()));
    let calls = ops.clone();
    let binding = eq_binding::Binding::attach(&v, OperationToken::new(1).unwrap(), move |op| {
        calls.borrow_mut().push(op);
        eq_editor::Admission::Accepted
    });
    let saved = EqDocument::default();
    let profile = saved.active_profile().unwrap();
    let expected_preamp = profile.preamp_without_db.get() + 0.1;
    binding.publish(
        eq_editor::EditorViewModel {
            saved,
            dsp: None,
            applied: None,
            deferred: None,
            effective_status: String::new(),
        },
        None,
    );
    v.invoke_eq_open();
    let token = v.invoke_eq_begin("".into(), 0);
    v.invoke_eq_edit(token, "7.25".into());
    assert_eq!(v.get_eq_scalars().row_data(0).unwrap().text, "7.25");
    // A focus loss remains text-only; no persistence callback.
    let token = v.invoke_eq_begin("".into(), 0);
    v.invoke_eq_finish(token, true);
    assert!(ops.borrow().is_empty());
    let gesture = v.invoke_eq_begin("".into(), 6);
    assert!(!gesture.is_empty());
    v.invoke_eq_increment(gesture.clone(), 1);
    v.invoke_eq_finish(gesture, false);
    assert_eq!(ops.borrow().len(), 1);
    let operations = ops.borrow();
    assert!(
        matches!(operations[0].action, ProfileAction::SetPreamp {
            branch: PreampBranch::WithoutGain,
            value,
            ..
        } if (value.get() - expected_preamp).abs() < 1e-12),
        "Unexpected gesture action: {:?}",
        operations[0].action
    );
    drop(operations);
    assert_eq!(v.get_eq_scalars().row_data(0).unwrap().text, "0");
    v.invoke_eq_close();
    assert!(v.get_eq_pending());
    assert!(v.get_eq_visible());
    v.hide().unwrap();
    drop(binding);
    drop(v);
    println!(
        "PASS: production EqPanel/EqBinding text blur, separate gesture, exact one operation, and original pending Close owner"
    );
}
