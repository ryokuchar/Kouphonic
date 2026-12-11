// GPL-3.0-only. Whole source-geometry quotes; no native start.
use super::*;
#[test]fn format_url_whole_quotes_add_only_exact_child_and_static(){for k in[Kind::Flac,Kind::Mp4,Kind::Adts,Kind::WavPack,Kind::Ogg]{let a=Gate::new();let b=Gate::new();let h=HostLayout{callback_box_bytes:123,source_owned_path_bytes:456};let _a=a.reserve_using(k,h,OwnerGeometry::s1_format_default_r1()).unwrap();let _b=b.reserve_using(k,h,OwnerGeometry::s1_format_url_r1()).unwrap();let mut expected=a.snapshot().unwrap().quote;expected.adapter_process_static_bytes+=352;expected.adapter_format_url_grant_bytes_v1=Some(1);assert_eq!(b.snapshot().unwrap().quote,expected);}}
application_reservation_tests! {
    #[test]
    fn format_url_public_quote_has_separate_one_byte_grant() {
        let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let token = Reservation::reserve(
            Kind::Flac,
            HostLayout { callback_box_bytes: 123, source_owned_path_bytes: 456 },
            OwnerGeometry::s1_format_url_r1(),
        ).unwrap();
        let quote = GLOBAL.snapshot().unwrap().quote;
        assert_eq!(quote.adapter_process_static_bytes, 110504);
        assert_eq!(quote.adapter_format_url_grant_bytes_v1, Some(1));
        assert_eq!(quote.adapter_format_default_grant_bytes_v1, Some(3));
        let report = super::super::ffmpeg::resource_accounting();
        assert_eq!(report["active"]["adapter_format_url_child_grant_bytes"], 1);
        drop(token);
    }
}
