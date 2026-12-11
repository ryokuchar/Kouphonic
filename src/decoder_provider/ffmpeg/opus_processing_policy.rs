//! Processing and fresh-anchor application applied-once identity for the actual working source graph.
//! Only canonical stereo/pre-skip120/gain0 or +/-6 is admitted. No independent resource or DSP permit.
use crate::eq_contract::RuntimePolicyIdentity;
#[cfg(feature="external-lifecycle-verification")]
use std::sync::OnceLock;
const POLICY:RuntimePolicyIdentity=RuntimePolicyIdentity{
 policy_revision:std::num::NonZeroU32::new(1003).unwrap(),
 runtime_set_sha256:[0x8B,0xDB,0xDB,0x83,0x06,0x2D,0xD9,0x5B,0x37,0xDF,0x6D,0x33,0xDC,0x33,0x53,0x14,0xFD,0x86,0x13,0xDB,0xCC,0x6E,0x4A,0x1C,0xC6,0x56,0xD5,0x6D,0x26,0xF7,0xFB,0x26],
 decoder_policy_sha256:[0x23,0x8B,0x52,0x78,0xFF,0xF8,0x38,0xFE,0xBB,0x3F,0xEF,0x97,0xE2,0xAC,0x25,0xC8,0x12,0x8F,0x1C,0x1D,0xAE,0x7B,0xFF,0xD1,0xDA,0xEF,0xED,0xD3,0xC2,0x81,0x92,0xBD],
};
#[cfg(feature="external-lifecycle-verification")]
const SOURCES:&[(&[u8],&str)]=&[
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/decode.rs"),"6EDC8B5F807229A681158EE6CFFEACFBFCA27936B329037A04F8F387FA971972"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_c6.rs"),"AB5A938B3B6420470B4EB01382695B63626891788E8191516487F2410203F158"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_authority.rs"),"1CD44B3978E95FF05BC86F7E472BADA617ABEA56EA45A7C57125B32575D52B07"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_lazy.rs"),"5660263DD3956C3A45B4743E0DF9CF6A623FE257991C0D94D09F50FE3A840CC0"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/source_publication.rs"),"91BF069ABB404E6AEE43071D7C8DBDE15FE38E7A4163FD6AA8DC4FEA23F377AE"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/external_lifecycle.rs"),"212128250616C1F5D819C0597DFF1ABC3F91FBCE1D08065484459763FA973645"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/opus_header.rs"),"D088A7BD33BE5B197FCCB9A4073F9E3811C96D5DA5021E2B4BAD60E05869BE0B"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/opus_state.rs"),"7F9B172F4F1452097F25DFA12E832AF2A5E960229C75DAB88A6DB151E6E1DB09"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/codec_root.rs"),"866AE230B7F940908FE316103DAD8D395401B12A1B5E605D580CF5F2585160D0"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/ogg.rs"),"0EDE13024748C30953690FEFA00D192C669C0B7B21DF48702C8A37088BCF778F"),
(include_bytes!("../../decoder_provider.rs"),"BB487622438D0B482AD2928CB66FDE07942220A761DF93BC5F7737E6C78024BB"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/lifecycle.rs"),"61F766C0843A8F7FF2290255890236EFB6774A3E1092903A1B3755083169F0A9"),
(include_bytes!("../ffmpeg.rs"),"5E7FFDF5630255606D90E061E56F6A1A61D87A45B66447B7D55D1544C312F997"),
(include_bytes!("../header_gain.rs"),"5C2C32C29D3C442EC7B83B8DB4E9F977A1FEDC2E19B58952BD81EDC4B152C1F1"),
(include_bytes!("../../metadata/loudness/resolve.rs"),"727B63AF6F3D285F5A4B066CAC3A765A0ED092FFCF15BAB5A2B1B3576D6914F9"),
(include_bytes!("../../application/eq/general.rs"),"4C231D909F0A351CC68B9F863EDFC226DB5106F80C5882A815529899CC211D16"),
(include_bytes!("../../application.rs"),"22ECC96A48D999264342969A53822D9E3F7A7289817D63FDF24C0852A6220C30"),
(include_bytes!("../../application/queues.rs"),"993C1E726B75E811F8CEEE08CD77EEDBB302149564FA5C70E9CC48DCA2226D3D"),
(include_bytes!("../../playback/active.rs"),"276E03449E1496B16B9857C6B18BD0CF37BE0DD995BD6414D2DE2FD7E879DA61"),
(include_bytes!("../../playback/session/probe.rs"),"B5B4B75ED2AA600DF7C29F00E656E7F1B57ACE11B5AA7CFDFA836995D17E1AD0"),
(include_bytes!("../../playback/session/source.rs"),"8BC77D23117B9F6413C658DB1DAAC583728963FB994633B46DD18429B3492C13"),
(include_bytes!("../../application/eq/admission.rs"),"37400D92F13F532C6299B70F69CA6A9AB597533760480AC3E3F8F3887AD32D6E"),
(include_bytes!("../../application/eq/general_source.rs"),"0BA91D1E7A7E5F28CF4FFE271527569C7607B2B9273EF312A518CB648F089AC4"),
(include_bytes!("../../application/eq/accounting.rs"),"AD0FD381CF916A1140576EF08790D99BFCF5A499155D08E69DC038ED44F24DA9")];
#[cfg(feature="external-lifecycle-verification")]
static CHECKED:OnceLock<bool>=OnceLock::new();
#[cfg(feature="external-lifecycle-verification")]
pub(crate) fn identity()->Option<RuntimePolicyIdentity>{
 (*CHECKED.get_or_init(||kouphonic_ffmpeg_host::hash(include_bytes!("../../../native/optional-ffmpeg/host/src/source-set.json")).is_ok_and(|h|h=="8BDBDB83062DD95B37DF6D33DC335314FD8613DBCC6E4A1CC656D56D26F7FB26")&&SOURCES.iter().all(|(bytes,expected)|kouphonic_ffmpeg_host::hash(bytes).is_ok_and(|h|h==*expected)))).then_some(POLICY)
}
pub(crate) fn accepts(policy:RuntimePolicyIdentity,version:u8,family:u8,packet_bytes:u32,channels:u8,pre_skip:u16,gain:i16)->bool{
 policy==POLICY&&version==1&&family==0&&packet_bytes==19&&channels==2&&pre_skip==120&&matches!(gain,-1536|0|1536)
}
