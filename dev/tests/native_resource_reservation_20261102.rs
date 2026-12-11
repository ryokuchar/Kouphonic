//! Exact source module controls; no native/source/device permission constructor.
// Tests of the application's shared ledger run in the library crate.
macro_rules! application_reservation_tests {
    ($($item:item)*) => {};
}

#[allow(dead_code, reason = "The library suite exercises the shared ledger and additional historical geometries")]
#[path = "../../src/decoder_provider/native_reservation.rs"]
mod reservation;
