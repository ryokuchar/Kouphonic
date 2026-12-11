// GPL-3.0-only. Append to the original private Playlist controller test module.
#[test]
fn checkbox_r3_playlist_burst_same_different_and_all_barrier() {
    let mut f = Fixture::new("checkbox-playlist-burst", 3);
    let mut selection = Selection::new();
    selection.replace_scope(f.catalog, 1, 1);
    selection.set_page(&f.ids).unwrap();
    f.ready(&mut selection);
    selection.click(f.ids[0], true).unwrap();
    let (local, request) = selection.next().unwrap();
    selection.click(f.ids[0], false).unwrap();
    selection.click(f.ids[1], true).unwrap();
    assert_eq!(selection.page_checks()[0].checked, Some(false));
    assert_eq!(selection.page_checks()[1].checked, Some(true));
    f.call(request, |response| {
        let c::Response::PlaylistsSelection(response) = response else {
            panic!()
        };
        selection.accept(local, response).unwrap();
    });
    assert_eq!(
        selection.page_checks()[0].checked,
        Some(false),
        "old ACK cannot overwrite the intended inverse"
    );
    selection.select_all(false).unwrap();
    selection.click(f.ids[2], true).unwrap();
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 1);
    assert_eq!(
        selection
            .page_checks()
            .iter()
            .map(|r| r.checked)
            .collect::<Vec<_>>(),
        vec![Some(false), Some(false), Some(true)]
    );
    selection.leave();
    f.ready(&mut selection);
    assert!(selection.close_ready());
}

#[test]
fn checkbox_r3_playlist_capacity_refuses_before_overlay_change() {
    let mut f = Fixture::new("checkbox-playlist-capacity", 2);
    let mut selection = Selection::new();
    selection.replace_scope(f.catalog, 1, 1);
    selection.set_page(&f.ids).unwrap();
    f.ready(&mut selection);
    for index in 0..256 {
        selection
            .click(f.ids[index % 2], (index / 2) % 2 == 0)
            .unwrap();
    }
    let before = selection.page_checks().to_vec();
    assert!(selection.click(f.ids[0], true).is_err());
    assert_eq!(selection.page_checks(), before);
    assert_eq!(selection.clicks.len(), 256);
    f.ready(&mut selection);
    assert_eq!(selection.checked_count(), 0);
    selection.leave();
    f.ready(&mut selection);
    assert!(selection.close_ready());
}

#[test]
fn checkbox_r3_playlist_close_cancels_original_all_without_later_points() {
    let mut f = Fixture::new("checkbox-playlist-close-all", 2);
    let mut selection = Selection::new();
    selection.replace_scope(f.catalog, 1, 1);
    selection.set_page(&f.ids).unwrap();
    f.ready(&mut selection);
    selection.select_all(true).unwrap();
    let (local, request) = selection.next().unwrap();
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    selection.click(f.ids[0], false).unwrap();
    selection.seal_close();
    let (local, request) = selection.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::CancelAll { .. })
    ));
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    let (local, request) = selection.next().unwrap();
    assert!(matches!(
        request,
        c::Request::PlaylistsSelection(p::Request::RetireAll { .. })
    ));
    f.call(request, |r| {
        let c::Response::PlaylistsSelection(r) = r else {
            panic!()
        };
        selection.accept(local, r).unwrap();
    });
    assert!(selection.next().is_none());
    assert_eq!(selection.checked_count(), 0);
    selection.leave();
    f.ready(&mut selection);
    assert!(selection.close_ready());
}
