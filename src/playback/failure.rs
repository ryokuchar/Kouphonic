/// Fixed-size diagnostic categories; no private paths/native text are retained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PlaybackFailure {
    Unsupported = 1,
    InvalidInput,
    Storage,
    Limit,
    Native,
    NativeVersion,
    Exhausted,
    FormatMismatch,
    Transport,
    WorkerPanicked,
}
