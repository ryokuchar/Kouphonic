// GPL-3.0-only. Real composed input and original artwork/SQL owners, no desktop.
use super::*;
struct OriginalPreparationBlocker<'a> {
    app:&'a Application,
    intent:Option<crate::application::PreparationIntent>,
}
impl Drop for OriginalPreparationBlocker<'_>{
    fn drop(&mut self){
        if let Some(intent)=self.intent.take(){
            // This guard owns an unsubmitted original grant, including unwind.
            // Return it through the same producer; never clear its reservation.
            let _=self.app.finish_retired_queue_preparation(intent);
        }
    }
}

// Destination capture moved from left click to right click. Keep the original
// delayed-result/geometry tests on genuine physical input through that route.
fn controlled_header_pointer(view: &MainWindow, rect: crate::ui::CardRect, down: bool) {
    use slint::platform::PointerEventButton;
    pointer_button(view,rect,down,PointerEventButton::Right);
}
fn pointer_button(view:&MainWindow,rect:crate::ui::CardRect,down:bool,button:slint::platform::PointerEventButton){
    let position=slint::LogicalPosition::new(rect.x+rect.width/2.,rect.y+rect.height/2.);
    view.window().dispatch_event(WindowEvent::PointerMoved {position});
    view.window().dispatch_event(if down {
        WindowEvent::PointerPressed {position,button}
    }else{
        WindowEvent::PointerReleased {position,button}
    });
}
fn controlled_header_click(view: &MainWindow,rect:crate::ui::CardRect){
    controlled_header_pointer(view,rect.clone(),true);
    controlled_header_pointer(view,rect,false);
}

fn generated_art_wav(path: &std::path::Path, index: u32) {
    use image::{ExtendedColorType, ImageEncoder};
    crate::import::tests::tagged_wav(path, &format!("Generated {index:03}"));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &[index as u8, 23, 71, 255].repeat(32 * 32),
            32,
            32,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    let mut picture = b"\0image/png\0\x03\0".to_vec();
    picture.extend(png);
    let mut frame = b"APIC".to_vec();
    frame.extend((picture.len() as u32).to_be_bytes());
    frame.extend([0, 0]);
    frame.extend(picture);
    let n = frame.len() as u32;
    let mut id3 = b"ID3\x03\0\0".to_vec();
    id3.extend([
        (n >> 21) as u8 & 127,
        (n >> 14) as u8 & 127,
        (n >> 7) as u8 & 127,
        n as u8 & 127,
    ]);
    id3.extend(frame);
    let mut bytes = std::fs::read(path).unwrap();
    bytes.extend(b"id3 ");
    bytes.extend((id3.len() as u32).to_le_bytes());
    bytes.extend(&id3);
    if id3.len() % 2 != 0 {
        bytes.push(0);
    }
    let n = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&n.to_le_bytes());
    std::fs::write(path, bytes).unwrap();
}
fn image_count(owner: &Coordinator) -> usize {
    owner
        .table
        .visible
        .borrow()
        .iter()
        .filter(|row| {
            owner
                .table
                .cells
                .row_data(row.index)
                .unwrap()
                .artwork
                .size()
                .width
                > 0
        })
        .count()
}
fn present(owner: &Coordinator, view: &MainWindow, window: &MinimalSoftwareWindow) {
    // The legacy turn() helper explicitly retires all input before updating its
    // old model. Service the actual retained controller through held gestures.
    // snapshot() is deliberately nonblocking; publication contention is not
    // absence or a fixture panic. Wait for one real snapshot under this test's
    // existing bounded progress guard, then present that exact observation.
    let mut snapshot = None;
    wait(|| { snapshot = owner.app.snapshot(); snapshot.is_some() });
    owner.present(view, &snapshot.unwrap());
    render(window);
    std::thread::yield_now();
}
#[track_caller]
fn wait(mut test: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !test() {
        assert!(
            Instant::now() < deadline,
            "composed artwork input did not settle"
        );
        std::thread::yield_now();
    }
}
fn quiesce(owner: &Coordinator, view: &MainWindow, window: &MinimalSoftwareWindow) {
    wait(|| {
        present(owner, view, window);
        owner.pending.borrow().is_empty() && settled_checks(owner)
    });
    // A changed page updates its revision observation on the following turn.
    for _ in 0..4 {
        present(owner, view, window);
    }
    assert!(owner.pending.borrow().is_empty());
}
fn row_rect(view: &MainWindow, index: usize, cover: bool) -> crate::ui::CardRect {
    crate::ui::CardRect {
        x: view.get_song_viewport_x()
            + view.get_song_row_height()
            + if cover {
                8.
            } else {
                view.get_song_row_height() + 30.
            },
        y: view.get_song_viewport_y()
            + view.get_song_scroll_y()
            + view.get_song_row_height() * index as f32,
        width: 4.,
        height: view.get_song_row_height(),
    }
}
fn require_capture(
    owner: &Coordinator,
    view: &MainWindow,
    window: &MinimalSoftwareWindow,
    track: TrackId,
) {
    wait(|| {
        present(owner, view, window);
        view.get_destination_picker_open() && view.get_picker_source_ready()
    });
    assert_eq!(
        owner.table.actions.borrow().menu().unwrap().kind,
        crate::worker::collections::selection::CaptureKind::SingleRow(track)
    );
    assert!(view.get_song_menu_capture().is_empty());
    view.invoke_picker_dismissed(view.get_picker_session());
    wait(|| {
        present(owner, view, window);
        !view.get_collection_modal() && owner.table.actions.borrow().menu().is_none()
    });
}

#[test]
fn interaction_repeat_mirror_preserves_original_table_text_artwork_checks_focus_and_anchor() {
    use std::sync::atomic::Ordering;
    let sb = crate::test_support::Sandbox::new("repeat-table-artwork-identity");
    let music = crate::import::tests::music(&sb);
    for index in 0..4 {
        generated_art_wav(&music.join(format!("{index:03}.wav")), index);
    }
    composed_root_with_start(
        &sb,
        |sb| {
            let app = Application::start_at(sb.paths.clone()).unwrap();
            wait(|| app.snapshot().is_some_and(|s|
                s.state == ApplicationState::Ready && s.fields.actions_current()));
            app.try_command(crate::application::Command::Import(music)).unwrap();
            wait(|| app.snapshot().is_some_and(|s|
                s.import.finished() && s.import.committed == 4));
            app
        },
        |owner, view, _model, window| {
            wait(|| {
                present(owner, view, window);
                owner.table.visible.borrow().len() == 4 && image_count(owner) == 4
                    && settled_checks(owner) && owner.app.snapshot().unwrap().fields.actions_current()
            });
            table_input(owner, view, 0, 0, false);
            wait(|| {
                present(owner, view, window);
                owner.checked.get() == 1 && settled_checks(owner)
            });
            view.invoke_restore_interaction_control(0, 0, 2);
            quiesce(owner, view, window);
            assert!(view.get_song_list_focused());
            let scope = owner.table.live.get();
            let incarnation = owner.table.incarnation.get();
            let rows = owner.table.visible.borrow().clone();
            let text = rows.iter().map(|r| owner.fields.rows.row_data(r.index).unwrap()).collect::<Vec<_>>();
            let handles = rows.iter().map(|r| owner.fields.rows.handle(r.index as u64).unwrap()).collect::<Vec<_>>();
            let cells = rows.iter().map(|r| owner.table.cells.row_data(r.index).unwrap()).collect::<Vec<_>>();
            let anchor = view.get_song_scroll_y();
            let focus = (view.get_song_list_focused(), view.get_song_accessible_focus_slot());
            let assert_preserved = || {
                assert_eq!(owner.table.live.get(), scope);
                assert_eq!(owner.table.incarnation.get(), incarnation);
                assert_eq!(owner.checked.get(), 1);
                assert_eq!(view.get_song_scroll_y(), anchor);
                assert_eq!((view.get_song_list_focused(), view.get_song_accessible_focus_slot()), focus);
                assert_eq!(owner.fields.rows.row_count(), 4);
                for ((row, old), handle) in rows.iter().zip(&text).zip(&handles) {
                    assert_eq!(owner.fields.rows.handle(row.index as u64), Some(*handle));
                    let current = owner.fields.rows.row_data(row.index).unwrap();
                    assert!(std::ptr::eq(current.values.as_any(), old.values.as_any()),
                        "Repeat must retain the actual field text model and its page lease");
                    assert_eq!(current.accessible_name, old.accessible_name);
                }
                for (row, old) in rows.iter().zip(&cells) {
                    let current = owner.table.cells.row_data(row.index).unwrap();
                    assert_eq!(current.checked, old.checked);
                    assert!(current.artwork == old.artwork, "Repeat must retain the actual loaded image owner");
                    assert!(current.artwork.size().width > 0);
                }
            };
            for mode in [crate::settings::RepeatMode::Queue, crate::settings::RepeatMode::One, crate::settings::RepeatMode::Off] {
                let before = owner.app.snapshot().unwrap();
                let mut draft = before.queues.preferences.clone();
                assert_ne!(draft.repeat_mode, mode);
                draft.repeat_mode = mode;
                let gate = owner.app.test_field_mirror_gate().unwrap();
                let hold = gate.arm();
                owner.app.try_queue_command(crate::application::QueueCommand::Preferences {
                    expected_revision: draft.revision, draft,
                }).unwrap();
                wait(|| {
                    present(owner, view, window);
                    assert_preserved();
                    gate.reached.load(Ordering::Acquire)
                        && !owner.app.snapshot().unwrap().fields.actions_current()
                });
                assert!(owner.app.snapshot().unwrap().fields.semantic_ready());
                drop(hold);
                wait(|| {
                    present(owner, view, window);
                    assert_preserved();
                    owner.app.snapshot().is_some_and(|s|
                        s.fields.actions_current() && s.queues.preferences.repeat_mode == mode
                            && s.queues.preferences.revision != before.queues.preferences.revision)
                });
                println!("REPEAT_TABLE_IDENTITY mode={mode:?} text_models={} images={} checked=1 focus={focus:?} anchor={anchor}", text.len(), cells.len());
            }
        },
    );
}

#[test]
fn artwork_image_publication_preserves_composed_title_and_cover_gestures() {
    let sb = crate::test_support::Sandbox::new("artwork-image-only-gestures");
    let music = crate::import::tests::music(&sb);
    for index in 0..132 {
        generated_art_wav(&music.join(format!("{index:03}.wav")), index);
    }
    composed_root_with_start(
        &sb,
        |sb| {
            let app = Application::start_at(sb.paths.clone()).unwrap();
            wait(|| {
                app.snapshot()
                    .is_some_and(|s| s.state == ApplicationState::Ready && s.fields.ready())
            });
            app.try_command(crate::application::Command::Import(music))
                .unwrap();
            wait(|| {
                app.snapshot()
                    .is_some_and(|s| s.import.finished() && s.import.committed == 132)
            });
            app
        },
        |owner, view, model, window| {
            for (scrolled, cover, double) in [
                (false,false,false),(false,true,false),(true,false,false),(true,true,false),
                (false,false,true),(false,true,true),(true,false,true),(true,true,true),
            ] {
                owner.art.borrow_mut().hold_presentation_for_test(true);
                view.invoke_scroll_songs(if scrolled {100. * view.get_song_row_height()}else{0.});
                until(owner, view, model, window, || {
                    owner.table.visible.borrow().first().is_some_and(|r|
                        if scrolled {r.index>=99}else{r.index==0})
                });
                until(owner, view, model, window, || {
                    settled_checks(owner) && owner.table.visible.borrow().len() >= 3
                });
                owner
                    .art
                    .borrow_mut()
                    .retire_presentation(view, &owner.table);
                owner
                    .art
                    .borrow_mut()
                    .demand(view, &owner.table, view.get_song_row_height().ceil() as u32)
                    .unwrap();
                wait(|| owner.art.borrow().viewport_retry_probe().2);
                quiesce(owner, view, window);
                let rows = owner.table.visible.borrow().clone();
                let row = if scrolled {
                    rows[rows.len() - 3]
                } else {
                    rows[0]
                };
                let rect = row_rect(view, row.index, cover);
                let before = view.get_table_display();
                assert_eq!(image_count(owner), 0);
                assert!(!view.get_collection_modal());
                assert!(owner.table.actions.borrow().menu().is_none());
                let blocker=double.then(||OriginalPreparationBlocker{
                    app:&owner.app,
                    intent:Some(owner.app.begin_queue_preparation(crate::application::PreparedDestination::CreateQueue).unwrap()),
                });
                if double {
                    use slint::platform::PointerEventButton::Left;
                    pointer_button(view,rect.clone(),true,Left);
                    pointer_button(view,rect.clone(),false,Left);
                    assert!(owner.interaction_close_ready());
                    assert!(!view.get_destination_picker_open());
                    pointer_button(view,rect.clone(),true,Left);
                }else{
                    controlled_header_pointer(view, rect.clone(), true);
                }
                owner.art.borrow_mut().hold_presentation_for_test(false);
                wait(|| {
                    present(owner, view, window);
                    image_count(owner) > 0
                });
                owner.art.borrow_mut().hold_presentation_for_test(true);
                let pixels = image_count(owner);
                assert!(
                    pixels < rows.len(),
                    "additional thumbnails remain outstanding"
                );
                assert_eq!(view.get_table_display(), before);
                assert_eq!(
                    owner
                        .table
                        .cells
                        .row_data(row.index)
                        .unwrap()
                        .artwork
                        .size()
                        .width
                        > 0,
                    !scrolled,
                    "initial completion is same-row; scrolled completion is another row"
                );
                if let Some(mut blocker)=blocker {
                    pointer_button(view,rect,false,slint::platform::PointerEventButton::Left);
                    assert!(!owner.interaction_close_ready(),"The second physical release must produce the double-click action");
                    let mut exact=false;
                    wait(||{
                        present(owner,view,window);
                        if let Some(menu)=owner.table.actions.borrow().retained_menu_for_test(){
                            assert_eq!(menu.kind,crate::worker::collections::selection::CaptureKind::SingleRow(row.track));
                            exact=true;
                        }
                        owner.interaction_close_ready() && owner.table.actions.borrow().capture_drained()
                    });
                    assert!(exact,"Observe the original exact row capture before its retirement");
                    assert!(owner.action.borrow().is_none());
                    assert!(owner.error_message().is_some_and(|m|m.contains("not admitted")));
                    assert!(!view.get_destination_picker_open());
                    assert!(view.get_song_menu_capture().is_empty());
                    let intent=blocker.intent.take().unwrap();
                    let ticket=intent.ticket();
                    assert_eq!(owner.app.finish_retired_queue_preparation(intent).unwrap(),ticket);
                    wait(||owner.app.snapshot().is_some_and(|s|s.queues.acknowledgment.is_some_and(|a|a.ticket==ticket)));
                }else{
                    controlled_header_pointer(view, rect, false);
                    require_capture(owner, view, window, row.track);
                }
                println!(
                    "ARTWORK_REPAIRED scrolled={scrolled} cover={cover} double={double} row={} exact_track={} images={pixels}/{} unchanged_display={before}",
                    row.index,
                    row.track.get(),
                    rows.len()
                );
            }
            // Image clearing/equal/stale publication also preserves a real gesture.
            quiesce(owner, view, window);
            owner.art.borrow_mut().hold_presentation_for_test(false);
            wait(|| {
                present(owner, view, window);
                image_count(owner) > 0
            });
            owner.art.borrow_mut().hold_presentation_for_test(true);
            quiesce(owner, view, window);
            let row = owner
                .table
                .visible
                .borrow()
                .iter()
                .find(|row| {
                    owner
                        .table
                        .cells
                        .row_data(row.index)
                        .unwrap()
                        .artwork
                        .size()
                        .width
                        > 0
                })
                .copied()
                .expect("current visible decoded image");
            let image = owner.table.cells.row_data(row.index).unwrap().artwork;
            assert!(image.size().width > 0);
            let scope = owner.table.live.get().unwrap();
            let stamp = crate::metadata::artwork::DemandStamp {
                track_id: row.track,
                library_revision: scope.library_revision,
                content_revision: scope.content_revision(),
                table_scope: scope.token.table_scope(),
                demand_epoch: 0,
            };
            let stale = crate::metadata::artwork::DemandStamp {
                table_scope: stamp.table_scope + 1,
                ..stamp
            };
            let display = view.get_table_display();
            let rect = row_rect(view, row.index, true);
            controlled_header_pointer(view, rect.clone(), true);
            assert!(owner.table.publish_artwork(view, stamp, image.clone()));
            assert!(!owner.table.publish_artwork(view, stale, image.clone()));
            owner.table.clear_artwork(view, stale);
            assert_eq!(
                owner.table.cells.row_data(row.index).unwrap().artwork,
                image
            );
            owner.table.clear_artwork(view, stamp);
            assert_eq!(image_count(owner), 0);
            assert!(owner.table.publish_artwork(view, stamp, image));
            owner.table.clear_all_artwork(view);
            assert_eq!(image_count(owner), 0);
            assert_eq!(view.get_table_display(), display);
            render(window);
            controlled_header_pointer(view, rect, false);
            require_capture(owner, view, window, row.track);
            println!(
                "ARTWORK_REPAIRED clear_equal_stale_exact_track={} unchanged_display={display}",
                row.track.get()
            );
            owner.art.borrow_mut().hold_presentation_for_test(false);
        },
    );
}

#[test]
fn artwork_repair_keeps_real_authority_invalidations() {
    let sb = crate::test_support::Sandbox::new("artwork-real-authority-negatives");
    let db = crate::database::Database::open(sb.paths.clone()).unwrap();
    crate::database::tests::seed(&db, 4).unwrap();
    db.close().unwrap();
    composed_root(&sb, |owner, view, model, window| {
        until(owner, view, model, window, || {
            settled_checks(owner) && owner.table.visible.borrow().len() >= 3
        });
        quiesce(owner, view, window);
        let row = owner.table.visible.borrow()[0];
        let rect = row_rect(view, row.index, false);
        controlled_header_pointer(view, rect.clone(), true);
        view.invoke_scroll_songs_x(10.);
        assert!(
            view.get_song_scroll_x() < 0.,
            "the geometry control actually pans content"
        );
        present(owner, view, window);
        controlled_header_pointer(view, rect, false);
        for _ in 0..4 {
            present(owner, view, window);
        }
        assert!(
            !view.get_collection_modal(),
            "physical geometry invalidates held input"
        );
        view.invoke_scroll_songs_x(0.);
        quiesce(owner, view, window);
        let rect = row_rect(view, row.index, false);
        controlled_header_pointer(view, rect.clone(), true);
        let mut replacements = owner.table.visible.borrow().clone();
        replacements.swap(0, 1);
        for (index, r) in replacements.iter_mut().enumerate() {
            r.index = index;
        }
        owner.table.publish_visible(view, 4, &replacements).unwrap();
        render(window);
        controlled_header_pointer(view, rect, false);
        assert!(
            !view.get_collection_modal(),
            "recycled identity invalidates held input"
        );
        let original = owner
            .table
            .visible
            .borrow()
            .iter()
            .find(|r| r.track == row.track)
            .copied()
            .unwrap();
        let rect = row_rect(view, original.index, false);
        controlled_header_pointer(view, rect.clone(), true);
        owner
            .table
            .publish_check(view, row.track, !original.checked.unwrap());
        render(window);
        controlled_header_pointer(view, rect, false);
        assert!(
            !view.get_collection_modal(),
            "changed checkbox authority still retires held input"
        );
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready()
        });
        view.invoke_navigate(0);
        until(owner, view, model, window, || {
            settled_checks(owner) && owner.table.visible.borrow().len() >= 3
        });
        quiesce(owner, view, window);
        let row = owner.table.visible.borrow()[0];
        let rect = row_rect(view, row.index, false);
        controlled_header_pointer(view, rect.clone(), true);
        view.invoke_navigate(1);
        until(owner, view, model, window, || {
            view.get_playlist_selection_ready()
        });
        view.invoke_navigate(0);
        until(owner, view, model, window, || {
            settled_checks(owner) && owner.table.visible.borrow().len() >= 3
        });
        quiesce(owner, view, window);
        controlled_header_pointer(view, rect, false);
        assert!(
            !view.get_collection_modal(),
            "navigation cannot revive a held gesture"
        );
        let row = owner.table.visible.borrow()[0];
        let rect = row_rect(view, row.index, false);
        controlled_header_click(view, rect);
        require_capture(owner, view, window, row.track);
        println!(
            "ARTWORK_REPAIRED geometry_identity_check_navigation_rejected fresh_exact_track={}",
            row.track.get()
        );
    });
}
