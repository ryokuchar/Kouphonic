// Keep this diagnostic in the same crate as the private Application controls.
#![recursion_limit = "512"]
#![cfg_attr(
    windows,
    allow(
        dead_code,
        unused_imports,
        reason = "The custom main uses the application's test configuration without running the libtest cases"
    )
)]

#[cfg(windows)]
extern crate self as kouphonic;

include!("../../src/crate_modules.rs");

#[cfg(windows)]
#[path = "support/eq_composition_main.rs"]
mod diagnostic;

fn main() {
    #[cfg(windows)]
    diagnostic::run();
    #[cfg(not(windows))]
    {
        eprintln!("The original-startup EQ diagnostics require Windows.");
        std::process::exit(2);
    }
}
