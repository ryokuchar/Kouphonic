//! Synthetic original-owner controls for Information links and sidebar visits.
use super::*;

fn close(view: MainWindow, app: Rc<Application>, c: Rc<Coordinator>) {
    // Match the existing shown-window control: detach the software window's
    // renderer before asserting the original owner's final budget release.
    view.hide().unwrap();
    super::close(view, app, c);
}

fn fixture(name: &str) -> (Sandbox, MainWindow, Rc<Application>, Rc<Coordinator>) {
    let sandbox = Sandbox::new(name);
    let music = crate::import::tests::music(&sandbox);
    crate::import::tests::tagged_wav(&music.join("one.wav"), "Alpha 日本語");
    let app = Rc::new(Application::start_at(sandbox.paths.clone()).unwrap());
    until(|| app.snapshot().is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready()));
    app.try_command(Command::Import(music)).unwrap();
    until(|| app.snapshot().is_some_and(|s| s.import.finished() && s.count == 1));
    let view = crate::ui::tests::isolated_component();
    view.window().set_size(slint::PhysicalSize::new(1280, 800));
    view.set_ready(true);
    let c = Coordinator::attach(&view, app.clone(), Rc::new(ContinuousModel::new()));
    view.show().unwrap();
    until(|| {
        pump(&view, &app, &c);
        c.fields.rows.handle(0).is_some() && !view.get_group_scope().is_empty()
    });
    (sandbox, view, app, c)
}

#[test]
fn information_navigation_cached_sidebar_action_cannot_leave_modal() {
    let (_sandbox, view, app, c) = fixture("information-sidebar-modal");
    let scope = view.get_group_scope();
    let display = view.get_group_display();
    let serials = c.serials.get();
    view.set_information_popup(true);
    assert!(view.get_table_modal_blocked());
    view.invoke_group_field("2".into(), scope, display);
    assert_eq!(view.get_section(), 0, "A cached sidebar action must respect the modal");
    assert_eq!(c.serials.get(), serials);
    view.set_information_popup(false);
    close(view, app, c);
}

#[test]
fn information_navigation_disabled_current_sidebar_field_returns_to_songs() {
    disable_current_sidebar_field(false);
}

#[test]
fn information_navigation_sidebar_save_keeps_settings_open() {
    disable_current_sidebar_field(true);
}

fn disable_current_sidebar_field(settings_open: bool) {
    let (_sandbox, view, app, c) = fixture("information-sidebar-disabled");
    view.invoke_group_field("2".into(), view.get_group_scope(), view.get_group_display());
    until(|| {
        pump(&view, &app, &c);
        view.get_section() == 5 && !view.get_group_loading() && view.get_group_values().row_count() > 0
    });
    let group = view.get_group_values().row_data(0).unwrap();
    let open = || view.invoke_group_opened(group.token, view.get_group_scope(), view.get_group_display());
    if settings_open {
        open();
    } else {
        app.with_collection_snapshot_held(open);
    }
    until(|| {
        pump(&view, &app, &c);
        view.get_group_tracks() && c.fields.rows.handle(0).is_some()
    });
    if settings_open {
        view.invoke_navigate(2);
    }
    let editor = crate::ui::field_settings_binding::register(&view, &app);
    crate::ui::field_settings_binding::present(&view, &snapshot(&app), &editor);
    view.invoke_field_visibility("2".into(), false, false, view.get_field_revision());
    until(|| {
        let s = snapshot(&app);
        crate::ui::field_settings_binding::present(&view, &s, &editor);
        c.present(&view, &s);
        s.fields.actions_current() && !view.get_field_busy()
            && s.fields.registry.as_ref().is_some_and(|r| !r.field(FieldId::ARTIST).unwrap().sidebar)
    });
    assert_eq!(c.fields.field.get(), None, "A hidden sidebar category cannot remain selected");
    assert!(!view.get_group_tracks());
    assert!(c.fields.query.borrow().group().is_none());
    assert_eq!(view.get_section(), if settings_open { 2 } else { 0 });
    close(view, app, c);
}

fn information_reply(view: &MainWindow, app: &Application, c: &Coordinator) -> (ApplicationSnapshot, ValueVisit) {
    use kouphonic::{library_fields::information::{Budget, Information, Value}, metadata::artwork::{DisplayTarget, SourceObservation}};
    let mut s = snapshot(app);
    let target = Arc::new(DisplayTarget {
        track: TrackId::new(1).unwrap(), database: s.database_generation, incarnation: 7,
        source: SourceObservation { object_key: vec![1], size: 128, mtime_ns: 1 },
    });
    s.metadata.information = Some(Arc::new(Information {
        admission: Budget::default().reserve().unwrap(), track: target.track, revision: 3,
        database: target.database, source: target.source.clone(),
        roles: s.fields.registry.as_ref().unwrap().information_roles(),
        values: vec![Value::project(FieldId::COMPOSER, 0, "First composer"),
            Value::project(FieldId::COMPOSER, 1, "Second composer 音楽")],
    }));
    s.artwork_target = Some(target);
    let visit = ValueVisit {
        track: TrackId::new(1).unwrap(), field: FieldId::COMPOSER, ordinal: 1,
        database: s.database_generation, registry: s.fields.stamp.unwrap(),
        proof: s.fields.action_proof().unwrap(), visit: c.keyboard_navigation.get(),
        information: true, row: -1, projection: None, target_incarnation: Some(7),
        information_revision: Some((3, view.get_information_visit())),
    };
    assert!(view.get_metadata_card_visible());
    crate::ui::information_ui::project(view, &s).unwrap();
    let value = view.get_information_rows().row_data(4).unwrap().values.row_data(1).unwrap();
    assert_eq!(value.text, "Second composer 音楽");
    assert_eq!(value.ordinal, visit.ordinal as i32);
    assert_eq!(value.field, "11");
    assert!(value.linked);
    (s, visit)
}

#[test]
fn information_navigation_late_reply_requires_current_source_and_roles() {
    let (_sandbox, view, app, c) = fixture("information-link-reply-source");
    for change in 0..9 {
        let (mut s, visit) = information_reply(&view, &app, &c);
        let info = Arc::get_mut(s.metadata.information.as_mut().unwrap()).unwrap();
        match change {
            0 => info.source.mtime_ns += 1,
            1 => info.roles.fields[7] = None,
            2 => { info.values.pop(); },
            3 => info.revision += 1,
            4 => { Arc::get_mut(s.artwork_target.as_mut().unwrap()).unwrap().incarnation += 1; },
            5 => view.set_information_visit(view.get_information_visit() + 1),
            6 => view.set_section(2),
            7 => view.hide().unwrap(),
            _ => s.fields.phase = kouphonic::application::FieldApplyPhase::Applying,
        }
        c.accept_value_group(&view, visit, Some(1), Some(&s));
        assert!(!view.get_group_tracks(), "Stale Information reply case {change} must not navigate");
        view.set_section(0);
        view.show().unwrap();
    }
    close(view, app, c);
}

#[test]
fn information_navigation_current_second_value_reply_opens_its_category() {
    let (_sandbox, view, app, c) = fixture("information-link-current-second-value");
    let (s, visit) = information_reply(&view, &app, &c);
    c.accept_value_group(&view, visit, Some(1), Some(&s));
    assert!(view.get_group_tracks());
    assert_eq!(view.get_group_field_token(), "11");
    assert_eq!(c.fields.query.borrow().group(), Some(GroupId::new(1).unwrap()));
    close(view, app, c);
}

#[test]
fn playback_ui_review_dock_artist_reply_uses_sidebar_role_and_current_target() {
    let (_sandbox,view,app,c)=fixture("dock-artist-navigation");
    let (mut s,mut visit)=information_reply(&view,&app,&c);
    let info=Arc::get_mut(s.metadata.information.as_mut().unwrap()).unwrap();
    info.values.extend([
        kouphonic::library_fields::information::Value::project(FieldId::ARTIST,0,"First"),
        kouphonic::library_fields::information::Value::project(FieldId::ARTIST,1,"Second"),
    ]);
    visit.field=FieldId::ARTIST;visit.ordinal=1;visit.row=-2;
    crate::ui::information_ui::project(&view,&s).unwrap();
    let value=view.get_playing_artist_values().row_data(1).unwrap();
    assert_eq!(value.ordinal,1);assert_eq!(value.field,"2");assert!(value.linked);
    let mut stale=visit;stale.target_incarnation=Some(6);
    c.accept_value_group(&view,stale,Some(1),Some(&s));assert!(!view.get_group_tracks());
    let mut wrong_role=visit;wrong_role.field=FieldId::COMPOSER;
    c.accept_value_group(&view,wrong_role,Some(1),Some(&s));assert!(!view.get_group_tracks());
    c.accept_value_group(&view,visit,Some(1),Some(&s));
    assert!(view.get_group_tracks());assert_eq!(view.get_group_field_token(),"2");
    assert_eq!(c.fields.query.borrow().group(),Some(GroupId::new(1).unwrap()));
    close(view,app,c);
}
