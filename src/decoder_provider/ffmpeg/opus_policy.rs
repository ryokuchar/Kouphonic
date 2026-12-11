//! Qualification-only applied-once identity for the actual working source graph.
//! Normal application Opus admission remains gated. No resource or DSP permit.
use crate::eq_contract::RuntimePolicyIdentity;
#[cfg(feature="external-lifecycle-verification")]
use std::sync::OnceLock;
const POLICY:RuntimePolicyIdentity=RuntimePolicyIdentity{
 policy_revision:std::num::NonZeroU32::new(1001).unwrap(),
 runtime_set_sha256:[0xE6,0xA0,0x02,0x23,0xC9,0x50,0xFD,0x2D,0xB8,0x5D,0xFC,0xFA,0x8B,0xDC,0x42,0x87,0x41,0xB4,0xDF,0x73,0x32,0x11,0x88,0x97,0xB5,0xA5,0x86,0xC5,0xC3,0x30,0x6D,0x25],
 decoder_policy_sha256:[0xD7,0xFB,0xE4,0x3E,0x67,0x8B,0x52,0x6A,0x08,0x70,0x3C,0x56,0xBE,0xBE,0x8D,0x07,0xE9,0x32,0xB0,0xFC,0xEB,0x25,0x25,0xEA,0x4A,0x18,0x9C,0x01,0x61,0x26,0x0A,0x2F],
};
#[cfg(feature="external-lifecycle-verification")]
const SOURCES:&[(&[u8],&str)]=&[
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/decode.rs"),"A840426D8D50A00E322F9A766B07EA11936978C1B285C3C3BDB51CAF11DDD12A"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_c6.rs"),"AB5A938B3B6420470B4EB01382695B63626891788E8191516487F2410203F158"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_authority.rs"),"1CD44B3978E95FF05BC86F7E472BADA617ABEA56EA45A7C57125B32575D52B07"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/reqopt_lazy.rs"),"5660263DD3956C3A45B4743E0DF9CF6A623FE257991C0D94D09F50FE3A840CC0"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/source_publication.rs"),"91BF069ABB404E6AEE43071D7C8DBDE15FE38E7A4163FD6AA8DC4FEA23F377AE"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/external_lifecycle.rs"),"212128250616C1F5D819C0597DFF1ABC3F91FBCE1D08065484459763FA973645"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/opus_header.rs"),"D088A7BD33BE5B197FCCB9A4073F9E3811C96D5DA5021E2B4BAD60E05869BE0B"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/opus_state.rs"),"7F9B172F4F1452097F25DFA12E832AF2A5E960229C75DAB88A6DB151E6E1DB09"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/codec_root.rs"),"866AE230B7F940908FE316103DAD8D395401B12A1B5E605D580CF5F2585160D0"),
(include_bytes!("../../../native/optional-ffmpeg/adapter/src/ogg.rs"),"0EDE13024748C30953690FEFA00D192C669C0B7B21DF48702C8A37088BCF778F"),
(include_bytes!("../../../native/optional-ffmpeg/host/src/lifecycle.rs"),"61F766C0843A8F7FF2290255890236EFB6774A3E1092903A1B3755083169F0A9"),
(include_bytes!("../ffmpeg.rs"),"FBABC6DE136B73BF00AA228EA3DA45419F02295EEB9521922BB333112E748574"),
(include_bytes!("../header_gain.rs"),"7E43A5FDC9C644C65FAAEAB48BBDDB0AA0A804E998FBF2C87671579131CFE5F6"),
(include_bytes!("../../metadata/loudness/resolve.rs"),"727B63AF6F3D285F5A4B066CAC3A765A0ED092FFCF15BAB5A2B1B3576D6914F9")];
#[cfg(feature="external-lifecycle-verification")]
static CHECKED:OnceLock<bool>=OnceLock::new();
#[cfg(feature="external-lifecycle-verification")]
pub(crate) fn identity()->Option<RuntimePolicyIdentity>{
 (*CHECKED.get_or_init(||kouphonic_ffmpeg_host::hash(include_bytes!("../../../native/optional-ffmpeg/host/src/source-set.json")).is_ok_and(|h|h=="E6A00223C950FD2DB85DFCFA8BDC428741B4DF7332118897B5A586C5C3306D25")&&SOURCES.iter().all(|(bytes,expected)|kouphonic_ffmpeg_host::hash(bytes).is_ok_and(|h|h==*expected)))).then_some(POLICY)
}
pub(crate) fn accepts(policy:RuntimePolicyIdentity,version:u8,family:u8,packet_bytes:u32,channels:u8,gain:i16)->bool{
 policy==POLICY&&version==1&&family==0&&packet_bytes==19&&channels==2&&matches!(gain,-1536|0|1536)
}
