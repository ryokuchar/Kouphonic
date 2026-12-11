fn main() {
    // Match the ordinary application's reviewed original-main stack reserve.
    // Does not change production or worker stack settings.
    println!("cargo:rustc-link-arg-bin=application_native_smoke=/STACK:4194304");
    println!("cargo:rustc-link-arg-examples=/STACK:4194304");
}
