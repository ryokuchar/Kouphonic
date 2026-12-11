// GPL-3.0-only. Whole quote correspondence; no native initialization or binding.
use super::*;
#[test]fn format_default_whole_quotes_add_only_fixed_child_and_measured_static(){
 for kind in [Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(kind,h,OwnerGeometry::s1_mov_stream_private_r1()).unwrap();let _b=b.reserve_using(kind,h,OwnerGeometry::s1_format_default_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes+=200+152;expected.adapter_format_default_grant_bytes_v1=Some(3);assert_eq!(expected,b.snapshot().unwrap().quote);}
println!("FORMAT_DEFAULT_QUOTES alternatives5=true child3_new_not_duplicate_transfer=true measured_static_delta352=true metadata_aggregate_unadopted=true");
}
application_reservation_tests! {
#[test]fn format_default_current_geometry_reports_distinct_child_grant(){
 let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
 let token=Reservation::reserve(Kind::Flac,HostLayout{callback_box_bytes:123,source_owned_path_bytes:456},OwnerGeometry::s1_format_default_r1()).unwrap();let q=GLOBAL.snapshot().unwrap().quote;assert_eq!(q.adapter_format_default_grant_bytes_v1,Some(3));assert_eq!(q.adapter_format_root_grant_bytes,Some(632));assert_eq!(q.adapter_format_packet_grant_bytes_v1,Some(208));assert_eq!(q.adapter_process_static_bytes,110152);
 let r=super::super::ffmpeg::resource_accounting();assert_eq!(r["active"]["adapter_format_default_child_grant_bytes"],3);assert_eq!(r["active"]["adapter_process_static_bytes"],110152);drop(token);
}
}
