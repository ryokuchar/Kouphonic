// GPL-3.0-only. Actual S8 presenter over generated component properties, no native window.
use super::*;
#[test]
fn terminal_discovery_s8_mirrors_pending_input_and_clears_on_corrected_input(){
    let view=super::super::tests::isolated_component();
    let root=std::env::current_exe().unwrap().parent().unwrap().join(format!("terminal-presenter-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&root).unwrap();std::fs::write(root.join("Kouphonic.exe"),b"generated isolated app root").unwrap();
    let app=Application::start_at(kouphonic::storage::AppPaths::from_executable(&root.join("Kouphonic.exe")).unwrap()).unwrap();
    let end=std::time::Instant::now()+Duration::from_secs(15);let mut snapshot=loop{if let Some(s)=app.snapshot(){if s.state==ApplicationState::Ready{break s}}assert!(std::time::Instant::now()<end);std::thread::yield_now();};
    let editor=Rc::new(RefCell::new(Editor::default()));
    snapshot.metadata.details_pending=true;snapshot.metadata.details_message="Select a track to inspect its selected metadata.".into();
    present(&view,&snapshot,&editor,&app);
    snapshot.state=ApplicationState::Error;snapshot.library_failure=Some("Library unavailable. Generated terminal failure.".into());snapshot.error=snapshot.library_failure.clone();
    for _ in 0..16{present(&view,&snapshot,&editor,&app);}
    assert!(view.get_metadata_details_pending());assert_eq!(view.get_metadata_details_message().as_str(),"Select a track to inspect its selected metadata.");
    // Keep the rich-page cache identity None on both sides. S8 must still
    // propagate terminal pending/message changes if the owner supplies them.
    snapshot.metadata.details_pending=false;snapshot.metadata.details_message="Library unavailable. Metadata request retired.".into();
    present(&view,&snapshot,&editor,&app);assert!(!view.get_metadata_details_pending());assert!(view.get_metadata_details_message().contains("Library unavailable"));
    println!("S8 erroneous_owner_input_preserved_on_error=true corrected_pending_message_propagates_with_same_page_cache_identity=true native_window=false");
    app.request_close();let end=std::time::Instant::now()+Duration::from_secs(15);while app.snapshot().is_none_or(|s|s.state!=ApplicationState::Closed){assert!(std::time::Instant::now()<end);std::thread::yield_now();}
    app.join().unwrap();drop(view);drop(editor);
    let resolved=std::fs::canonicalize(&root).unwrap();let base=std::fs::canonicalize(std::env::current_exe().unwrap().parent().unwrap()).unwrap();assert!(resolved.starts_with(&base)&&resolved!=base);std::fs::remove_dir_all(resolved).unwrap();
}
