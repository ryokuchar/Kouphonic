//! Anchored application applied-once identity for the actual working source graph.
//! Only canonical stereo/pre-skip120/gain0 or +/-6 is admitted. No resource or DSP permit.
use crate::eq_contract::RuntimePolicyIdentity;
#[cfg(feature="external-lifecycle-verification")]
use std::sync::OnceLock;
const POLICY:RuntimePolicyIdentity=RuntimePolicyIdentity{
 policy_revision:std::num::NonZeroU32::new(1002).unwrap(),
 runtime_set_sha256:[0x8B,0xDB,0xDB,0x83,0x06,0x2D,0xD9,0x5B,0x37,0xDF,0x6D,0x33,0xDC,0x33,0x53,0x14,0xFD,0x86,0x13,0xDB,0xCC,0x6E,0x4A,0x1C,0xC6,0x56,0xD5,0x6D,0x26,0xF7,0xFB,0x26],
 decoder_policy_sha256:[0xB4,0xA5,0x32,0x71,0xA9,0x96,0x1F,0x9A,0xCB,0x68,0x65,0x99,0x18,0x12,0xAD,0xE9,0xA8,0x56,0x78,0xC3,0xE3,0xA2,0xB3,0x81,0x13,0xA6,0xF7,0x2A,0x28,0x26,0x59,0xB4],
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
(include_bytes!("../../decoder_provider.rs"),"9374EB8D31B6A2E70E9DB21060F1B05B714E3E88DDA43E22F892C87BD14C36EE"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/lifecycle.rs"),"61F766C0843A8F7FF2290255890236EFB6774A3E1092903A1B3755083169F0A9"),
(include_bytes!("../ffmpeg.rs"),"165DD90FEB1A7076B85ADBC97575584300C5C37FFE66A92EBCECB181C298732D"),
(include_bytes!("../header_gain.rs"),"DCB03AE566976B6DC968F16B0C52526B5455B07115E1F99F72E2E63884503F8C"),
(include_bytes!("../../metadata/loudness/resolve.rs"),"727B63AF6F3D285F5A4B066CAC3A765A0ED092FFCF15BAB5A2B1B3576D6914F9"),
(include_bytes!("../../application/eq/general.rs"),"28F1D6C99A25287996185636A1F8A8511A59FFFE826AA22F3E02609FED0C0D06")];
#[cfg(feature="external-lifecycle-verification")]
static CHECKED:OnceLock<bool>=OnceLock::new();
#[cfg(feature="external-lifecycle-verification")]
pub(crate) fn identity()->Option<RuntimePolicyIdentity>{
 (*CHECKED.get_or_init(||kouphonic_ffmpeg_host::hash(include_bytes!("../../../native/optional-ffmpeg/host/src/source-set.json")).is_ok_and(|h|h=="8BDBDB83062DD95B37DF6D33DC335314FD8613DBCC6E4A1CC656D56D26F7FB26")&&SOURCES.iter().all(|(bytes,expected)|kouphonic_ffmpeg_host::hash(bytes).is_ok_and(|h|h==*expected)))).then_some(POLICY)
}
pub(crate) fn accepts(policy:RuntimePolicyIdentity,version:u8,family:u8,packet_bytes:u32,channels:u8,pre_skip:u16,gain:i16)->bool{
 policy==POLICY&&version==1&&family==0&&packet_bytes==19&&channels==2&&pre_skip==120&&matches!(gain,-1536|0|1536)
}
