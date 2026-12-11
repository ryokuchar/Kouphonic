//! GPL-3.0-only. Compiled About notices and guarded default-browser handoff.
use super::{MainWindow, OssRow};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{cell::Cell, rc::Rc};

struct Notice {
    title: &'static str,
    text: &'static str,
}
struct Entry {
    name: &'static str,
    version: &'static str,
    expression: &'static str,
    selected: &'static str,
    scope: &'static str,
    texts: &'static [Notice],
}
include!("oss_catalog.rs");

fn body(entry: &Entry) -> String {
    let mut result = format!(
        "{} {}\nLicense expression: {}\n",
        entry.name, entry.version, entry.expression
    );
    if !entry.selected.is_empty() {
        result.push_str(&format!("Selected option: {}\n", entry.selected));
    }
    result.push_str(entry.scope);
    result.push('\n');
    for notice in entry.texts {
        result.push_str(&format!("\n--- {} ---\n\n", notice.title));
        result.push_str(notice.text);
    }
    result
}

pub(super) fn attach_repository_action(
    view: &MainWindow,
    open: impl Fn(&slint::Window) -> Result<(), String> + 'static,
) {
    view.set_github_configured(true);
    let weak = view.as_weak();
    view.on_github_requested(move || {
        let Some(view) = weak.upgrade() else { return; };
        // Fence direct/cached requests using the actual control's complete scope
        // and modal availability, as well as the Slint click-entry guard.
        if !view.get_github_available() { return; }
        view.set_github_error(open(view.window()).err().unwrap_or_default().into());
    });
}

pub(super) fn attach(view: &MainWindow) {
    view.set_application_version(env!("CARGO_PKG_VERSION").into());
    if kouphonic::window::project_repository_url().is_some() {
        attach_repository_action(view, kouphonic::window::open_project_repository);
    }
    let loaded = Rc::new(Cell::new(false));
    let retained = loaded.clone();
    let weak = view.as_weak();
    view.on_about_retired(move || {
        retained.set(false);
        if let Some(view) = weak.upgrade() {
            // Immutable source data remains compiled in; drop the projected row
            // model and its repeater owners once Settings has been left.
            view.set_oss_rows(ModelRc::default());
        }
    });
    let weak = view.as_weak();
    view.on_about_requested(move || {
        let Some(view) = weak.upgrade() else { return; };
        if view.get_section() != 2 || view.get_settings_category() != 5 || view.get_closing() {
            return;
        }
        if loaded.replace(true) { return; }
        view.set_oss_rows(ModelRc::from(Rc::new(VecModel::from(ENTRIES.iter().map(|entry| OssRow {
            name: format!("{} {}",entry.name,entry.version).into(),
            license: if entry.selected.is_empty() { entry.expression.into() }
                else { format!("{} (selected)",entry.selected).into() },
        }).collect::<Vec<_>>()))));
        let runtime = kouphonic::playback::runtime::get();
        view.set_oss_native_status(if cfg!(any(feature = "legacy-diagnostics", feature = "native-final-verification", feature = "external-lifecycle-verification")) {
            "This diagnostic build can include dependencies outside the standard Windows inventory. Retained native source notices do not establish binary/source correspondence.".into()
        } else if runtime.available() && runtime.set_id() != NATIVE_SET_ID {
            "The active native graph differs from this source notice inventory. Native source correspondence is unverified.".into()
        } else if runtime.available() {
            format!("Optional native runtime: {}. Its retained source notices are included; complete binary/source correspondence review remains open.",runtime.set_id()).into()
        } else { "Optional native runtime is unavailable in this session. Retained FFmpeg and Opus source notices are included separately.".into() });
    });
    let weak = view.as_weak();
    view.on_application_license_requested(move || {
        let Some(view) = weak.upgrade() else { return; };
        if view.get_section() != 2 || view.get_settings_category() != 5
            || !view.get_ready() || view.get_closing() || view.get_license_open() || view.get_collection_recovery_visible()
        {
            return;
        }
        view.set_license_application(true);
        view.set_license_title("Kouphonic — GPL-3.0-only".into());
        view.set_license_text(include_str!("../../LICENSE").into());
        view.set_license_open(true);
    });
    let weak = view.as_weak();
    view.on_oss_requested(move |index| {
        let Some(entry) = usize::try_from(index)
            .ok()
            .and_then(|index| ENTRIES.get(index))
        else {
            return;
        };
        let Some(view) = weak.upgrade() else {
            return;
        };
        if view.get_section() != 2
            || view.get_settings_category() != 5
            || view.get_closing()
            || view.get_license_open() || view.get_collection_recovery_visible()
        {
            return;
        }
        view.set_license_application(false);
        view.set_license_title(format!("{} {}", entry.name, entry.version).into());
        view.set_license_text(body(entry).into());
        view.set_license_open(true);
    });
}
