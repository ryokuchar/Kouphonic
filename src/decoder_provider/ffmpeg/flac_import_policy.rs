//! Historical FLAC constructor/import binding, separate from frozen policy1008.
//! Uses the same admitted native graph and allocation geometry. It grants only
//! native FLAC; it never supplies Opus header gain or processing authority.
//! Historical policy1008 sources/expected hashes are preserved unchanged.
use crate::eq_contract::RuntimePolicyIdentity;
use std::sync::OnceLock;
const POLICY:RuntimePolicyIdentity=RuntimePolicyIdentity{
 policy_revision:std::num::NonZeroU32::new(1009).unwrap(),
 runtime_set_sha256:[0x02,0x06,0x8A,0x92,0x59,0x62,0x50,0xC2,0x8F,0x85,0x9C,0xE4,0xC2,0x72,0x99,0x40,0x00,0x83,0x08,0xB0,0xAA,0x03,0x80,0x1C,0xA9,0xE5,0x2D,0x7A,0xCF,0x75,0x30,0x66],
 decoder_policy_sha256:[0xEF,0x61,0x8B,0x76,0x9D,0xEC,0xCE,0xEA,0xE2,0xEB,0x51,0xE0,0x2A,0xB6,0x36,0xC4,0xBE,0x3F,0xD3,0xE4,0x6B,0x6F,0xEC,0xD9,0x94,0x15,0x68,0x10,0xB7,0x45,0x8B,0xE3],
};
const SOURCES:&[(&[u8],&str)]=&[
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/decode.rs"),"3E94A5F3EB991FFED56230623420FEB9FBBC4A3FB7D1DB0D24E2E229201F50EA"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_c6.rs"),"5E6D224BA02C58C4F6B6B60D0FB1B21AEF9F395736B3393FF66AA2CAF8439CF3"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_authority.rs"),"1CD44B3978E95FF05BC86F7E472BADA617ABEA56EA45A7C57125B32575D52B07"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_lazy.rs"),"5660263DD3956C3A45B4743E0DF9CF6A623FE257991C0D94D09F50FE3A840CC0"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/source_publication.rs"),"EAC06DA6A53D32112284A294B246B83CE3B0604FE21A57B5B1E983C998B7B8C0"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/external_lifecycle.rs"),"F1CB2D3B111012AC9B89DB092BF675E93EB42139C1D775CEE72A50BB52D33F84"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/opus_header.rs"),"D088A7BD33BE5B197FCCB9A4073F9E3811C96D5DA5021E2B4BAD60E05869BE0B"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/opus_state.rs"),"0BFEA473A900AAC06E6F5B5ED2F08E2A29E95CFDB1956A15C62451E04334A6CE"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/codec_root.rs"),"3BBAC0E05C76BDC0E2A8B71AF371F508E16691DC3C16BF8799AA6EB26CEFB1DC"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/ogg.rs"),"0EDE13024748C30953690FEFA00D192C669C0B7B21DF48702C8A37088BCF778F"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/original_profile.rs"),"9374A46BCC66DA1FFB90CD48246191C22AB10058A8EC017CEC5DFA32AB346B03"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/mp4_presentation.rs"),"2047CD863A2B0B58070C806577C9FD6A7C67824B2F7CD1222848AE71CE2F61C5"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/integrity.rs"),"A61950D6B59950AAA2FBB820EFE1931410D3A2AFA7B194C4448C9DA949D5DC6A"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/admission.rs"),"A2573532A6EF15EE15738E04D23338759964DF628B2BB3DE24EF208EADCEF23F"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/metadata_budget.rs"),"7C80F5443BF194BB60946C88FC3FCB393373F78B76DE432F4EA343872DD82A60"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/native_heap.rs"),"380EF76D540FA14B0A0AED51F65303EA85C38A3EE9819077D67EB738000288E2"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/native_heap_abi.rs"),"767B66062696B9C7F58A1D1502BB0C916002EC50DE32279849321C51C6359796"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/backing.rs"),"7EAD8DB1C7A9B0239EF504E48A8B00D77A09AB94894112667CFCAEF18B544DC5"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/aac_tx.rs"),"1BD0AD0D91EBB1CB96BEF17695A8CA112A3FC1088BE2F785307B09A816369508"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/aac_tx/protocol.rs"),"B1FEE98E45631A95762E5D858AC97AB8AEE7F1ECA0A405A676E5C427F7F3D457"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/aac_tx/abi.rs"),"FCFCC37A44F50E2F1805DFEEC99C6CDA1DC471ECC24756FBE18BABF4285FB47F"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/aac_tx/model.rs"),"4D3BF5C83C91D65AFC540EC1D46700D6720E03A41825133DF6B5F3F49A5F925C"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/windows.rs"),"29BFAF647921A319C80225BBBDB565423A8CAE691E8D153852E996F447D8CF66"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/lib.rs"),"486B25064045C295AFDE314EBD3637BBF31CFF22BFE622E2A76616B87DA5D32E"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/startup_scratch.rs"),"9D66B7D822FF5BC0EAD74BEB4A2ADD0760434C79EB2AF51BDBC73D5C6DFCFE61"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/runtime_limits.rs"),"BC19AB46E1D97109E9D98FD076978B94B76A03E5A6AF75FD421C3A135D9FFB20"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/lib.rs"),"9679A434C3C518ABA98CED4192A64259FE946252858928238BA720F190495863"),
(include_bytes!("../../../native/optional-ffmpeg/abi/src/lib.rs"),"85AE94C480DC7CA628EBC8455D24B36A474D049EE5EF8FDB9EA7E0D33BCB2DC9"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/source_boundary.rs"),"4B847B2F0718E0FC0C0A113B919FC77A8E6CC0127EC3DF5CE5CEC7E9ABA70EBF"),
(include_bytes!("../../decoder_provider.rs"),"49CF33B9AFE066CF40062D86431B7804AB1659B2190EB0458138CC901FB0F13E"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/lifecycle.rs"),"7D1CF342FCEDBC16E9479B9FBE236D6B26F870D343050FF409FEC23C1511AAA1"),
(include_bytes!("../ffmpeg.rs"),"DA51878EC34A39D445A13FF8226B8E1CCCB1D46EF0704E64613BF90CC0656AF2"),
(include_bytes!("../header_gain.rs"),"4D7B0625D80ADC1B6C872F6BA6A1C611F7E66FD3E10FE16CF5530357D7BEBDEA"),
(include_bytes!("../native_geometry.rs"),"B16070EDCFFD4C30E948DECE00B0AFECE2367AD1D9632FB79E244BC765CBD1DA"),
(include_bytes!("../native_reservation.rs"),"3B3D6DA1E8B7E0F3C02D645CA8482102AFD2F0A70BB421FDB86847D726E55F02"),
(include_bytes!("../native_components.rs"),"14940A22D03B5903B864BE79453E43A4F2AC50B2304E47FB1ECC1D76AAC6FCDA"),
(include_bytes!("../../metadata/loudness/resolve.rs"),"727B63AF6F3D285F5A4B066CAC3A765A0ED092FFCF15BAB5A2B1B3576D6914F9"),
(include_bytes!("../../application/eq/general.rs"),"4C231D909F0A351CC68B9F863EDFC226DB5106F80C5882A815529899CC211D16"),
(include_bytes!("../../application.rs"),"DA9DC93F1872DBC74376A57760837C756D72AA9E4872227ADE44F2639D718B7E"),
(include_bytes!("../../application/queues.rs"),"993C1E726B75E811F8CEEE08CD77EEDBB302149564FA5C70E9CC48DCA2226D3D"),
(include_bytes!("../../playback/active.rs"),"406E8685878902A82CDFF0482037077779BFCA53EEFE1311683684EB6CCC09B3"),
(include_bytes!("../../playback/session/probe.rs"),"7A8C76D45A09E8C814D0870A9876A1CB960E64B52FC5A497A2EE4E64389F4DDA"),
(include_bytes!("../../playback/session/source.rs"),"CFF79B8F2BBA616371F8A147125C9A5447BAD0B908D95AF7A28081D455D28745"),
(include_bytes!("../../application/eq/admission.rs"),"37400D92F13F532C6299B70F69CA6A9AB597533760480AC3E3F8F3887AD32D6E"),
(include_bytes!("../../application/eq/general_source.rs"),"0BA91D1E7A7E5F28CF4FFE271527569C7607B2B9273EF312A518CB648F089AC4"),
(include_bytes!("../../application/eq/accounting.rs"),"462862CD60DF95EF2BFB68E2D12DF39C232DF3205B9ADB566F72DF54AE92595B"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/shared_c_budget.rs"),"B5365C46F755538A154FA8DF2B2887F487E08C6A32C6664B1D4E8AF4543B247B"),
(include_bytes!("../../../native/optional-ffmpeg/c-heap/kp_heap.c"),"F4B24889D2132F63B319E85D4F4A66860F24E89C501704B09B7DB2AAC6CF9D71"),
(include_bytes!("../../../native/optional-ffmpeg/c-heap/kp_heap.h"),"A66B7DEA50DDE9EF17060ED8AC9921151168C624177AFE0FB672657E7F07E225"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/storage_policy.rs"),"D5B95394CBCDEFD0E224EC0768DA6AEB99F5015045AEC3C31932F3AFAAE40532"),
(include_bytes!("../source_resources.rs"),"A123D1A8FB59F741289BAAED9745C95973DC59C66AE3A6023C625DE1806854B9"),
(include_bytes!("../../application/playback_resource_accounting.rs"),"676C92D624BDA95C966F45883AA475B7626ADC8CB250528BAE1F01979CE92F15"),
(include_bytes!("../../platform/output_events.rs"),"74D3DDCE8E2E46A84C5292C5AF471B92985A14F8B126ED1293007F249A3CF91B"),
(include_bytes!("../../platform/output_events_controls.rs"),"07154AB664BC18442846E58433DE6AEEA5B9E7588A22ABA082B668AD5E7558D5"),
(include_bytes!("../../playback/session/native.rs"),"E2CF65AF3A1614ADD4EB5E4F239D39BB6A4CC945E99145F583B52BDC025B7321"),
(include_bytes!("../../playback/app_engine.rs"),"1990EABE64A382A3BBA7DA07B5D8A593423BAE36FC447CE116B7D368C1D3A50F"),
(include_bytes!("../../../Cargo.toml"),"E10A37B9CD4FB156ABEC220FC5E3952A144D7B079CE87B006E9FE12877E2F950"),
(include_bytes!("../../fallible_storage.rs"),"CC779544AC4EC888072477A850ED84B5FAD4C47C7247E7E77938DD69CE370398"),
(include_bytes!("../../lib.rs"),"13F49CA2D8BB87B92650595AF1945559DF1DDD808EAAA7F94E95B30D22A02D44"),
(include_bytes!("../../../dev/scripts/build-application-opus-avheap.py"),"8AD293A6F7F80A8B14F7A99E8B4AF1284BC2258E4B55F880641424F912BE4BCB"),
(include_bytes!("../../../dev/scripts/application-working.ps1"),"9C472D1488C607B11B26FD4632C431A637A9474DFCAFBF25BE992935D239044C"),
(include_bytes!("../../../dev/scripts/stage-application-working.py"),"CF078C5CCDE7A00F82253665C75666EBE45984BAB0288C1DA4902036CAD4950A"),
(include_bytes!("../../../native/optional-ffmpeg/abi/kouphonic_ffmpeg.h"),"1511609B8647545C42078BCC4C632BD5A3CFF98E37878602BA7ECF0DE9473CBB"),
(include_bytes!("../../../dev/tests/opus_rfc_decode.c"),"D2A4C572064AE888C7BD359F7B9C79A980ECE3320F33C239D8857D6076605919"),
(include_bytes!("../../../dev/scripts/application-opus-conformance.py"),"0F7036C0602000538874422830E7238F910AE41B656E837224967D64358F8D0B"),
(include_bytes!("../../../dev/scripts/application-opus-cohort-inputs.py"),"B762ADF85F70D94D89077D102025C7F7FDBFFC8909967F835C55F6A8E7A73B1A"),
(include_bytes!("../../../dev/tests/opus_multichannel_pcm.c"),"E9A2A3CDEAC881BEDE9A326E0BDBD0AC90A34EDF8DEF6F770A12609D54D7EC03"),
(include_bytes!("../../../dev/scripts/application-opus-multichannel-inputs.py"),"A49898988C9656D0A02BD9997BF09C7E9704CB59DE693721114BF877E60F4EA3"),
(include_bytes!("../../../dev/scripts/bind-application-opus-multichannel-policy.py"),"2DF5B4FF6B107CBE3388E7A91C9E793869DD3DF5926003FB03F7D6DC3C92B743"),
(include_bytes!("../../../dev/tests/opus_headers_pcm.c"),"857D667D6F1982084774A7250AAF2B9E5111E05C5C4C5EAA876A67A1A70F9D74"),
(include_bytes!("../../../dev/scripts/application-opus-header-inputs.py"),"5CE38E03881A1096155FED1BC2532D578AFF2FC4396B1811116BCD539538DDFC"),
(include_bytes!("../../../dev/scripts/bind-application-opus-header-policy.py"),"AF87082977EE8A4FEF3D5BA46BC29145A219B894E09F96FD3A9AE394253E8768"),
(include_bytes!("../../../Cargo.lock"),"D6F3E20032A5EDA16B9575ACA06B8B48C6C85F910E92A8249AD4544911070EDF")];
fn sources_match(sources: &[(&[u8], &str)]) -> bool {
    sources.iter().all(|(bytes, expected)| kouphonic_ffmpeg_host::hash(bytes).is_ok_and(|h| h == *expected))
}
static CHECKED: OnceLock<bool> = OnceLock::new();
pub(crate) fn identity() -> Option<RuntimePolicyIdentity> {
    (*CHECKED.get_or_init(||
        kouphonic_ffmpeg_host::hash(include_bytes!("../../../native/optional-ffmpeg/host/src/source-set.json"))
            .is_ok_and(|h| h == "02068A92596250C28F859CE4C2729940008308B0AA03801CA9E52D7ACF753066")
        && sources_match(SOURCES)
    )).then_some(POLICY)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flac_import_binding_is_current_without_rewriting_policy1008() {
        assert_eq!(POLICY.policy_revision.get(), 1009);
        assert!(identity().is_none());
        assert!(super::super::playback_profile_policy::identity().is_none());
        assert!(include_str!("playback_profile_policy.rs").contains("new(1008)"));
    }
    #[test]
    fn flac_import_binding_rejects_source_drift() {
        let expected = kouphonic_ffmpeg_host::hash(b"bound source").unwrap();
        assert!(sources_match(&[(b"bound source", &expected)]));
        assert!(!sources_match(&[(b"changed source", &expected)]));
    }
    #[test]
    fn flac_import_binding_does_not_admit_other_optional_families() {
        use kouphonic_ffmpeg_abi as abi;
        assert_eq!(super::super::admitted_codecs(false, false), abi::CAP_AAC);
        assert_eq!(super::super::admitted_codecs(false, true), abi::CAP_AAC | abi::CAP_FLAC);
        assert_eq!(super::super::admitted_codecs(true, true), super::super::ACCEPTED_MASK);
    }
    #[test]
    #[cfg(not(feature="native-owner-hooks"))]
    fn flac_import_binding_checks_observed_facts_without_granting_header_policy() {
        use kouphonic_ffmpeg_abi as abi;
        use super::super::{OptionalRuntime, OptionalFacts};
        // Scalar fact admission only: no fake API, loader or source credential.
        let mut runtime = OptionalRuntime::unavailable("scalar control");
        let r = std::sync::Arc::get_mut(&mut runtime).unwrap();
        r.capabilities.production_codecs = super::super::ACCEPTED_MASK;
        r.admitted_codecs = super::super::admitted_codecs(false, true);
        assert!(r.header_policy.is_none());
        assert_eq!(r.allocation_policy(), identity());
        assert_eq!(r.production_mask(), abi::CAP_AAC | abi::CAP_FLAC);
        let mut info = abi::StreamInfo {
            container: abi::FLAC, codec: abi::CODEC_FLAC, stream_count: 1,
            timebase_num: 1, timebase_den: 48000, ..Default::default()
        };
        let spec = abi::Spec {
            sample_rate: 48000, channels: 2, speaker_mask: 3,
            representation: abi::I32, valid_bits: 24, ..Default::default()
        };
        assert!(OptionalFacts::from_abi(info, spec, r).is_ok());
        info.container = abi::MP4; info.codec = abi::CODEC_ALAC;
        assert_eq!(OptionalFacts::from_abi(info, spec, r).unwrap_err().fault,
            crate::playback::typed_transport::SourceFault::Unsupported);
        info.container = abi::FLAC; info.codec = abi::CODEC_FLAC;
        r.admitted_codecs = abi::CAP_AAC;
        assert_eq!(OptionalFacts::from_abi(info, spec, r).unwrap_err().fault,
            crate::playback::typed_transport::SourceFault::Unsupported);
    }

}
