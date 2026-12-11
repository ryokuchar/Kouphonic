//! Plain UI/control descriptions. Native ownership uses typed_audio; this
//! module contains no loader, COM, codec, converter or device work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputMode {
    Shared,
    Exclusive,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndpointPolicy {
    Default,
    Pinned(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeFormat {
    pub rate: u32,
    pub channels: u16,
    pub container_bits: u16,
    pub valid_bits: u16,
    pub channel_mask: u32,
    pub float: bool,
}
#[derive(Clone, Debug)]
pub struct OpenRequest {
    pub mode: OutputMode,
    pub endpoint: EndpointPolicy,
    pub exclusive_format: Option<NativeFormat>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeError {
    Windows(i32),
    UnsupportedFormat,
    InvalidFormat,
    InvalidBuffer,
    CompetingSessions(u32),
    DeviceLost,
    WaitFailed,
    StopAndReset { stop: i32, reset: i32 },
}
impl std::fmt::Display for NativeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WASAPI {self:?}")
    }
}
impl std::error::Error for NativeError {}
