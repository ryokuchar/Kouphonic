#[path = "dev/build/privacy.rs"]
mod privacy;

fn main() {
    println!("cargo:rerun-if-changed=dev/build/privacy.rs");
    privacy::configure();
    println!("cargo::rustc-check-cfg=cfg(s8_measure)");
    // Never silently advertise this source inventory for a changed dependency
    // declaration, lock or active native graph. Regeneration is an explicit audit.
    for (source, binding) in [
        ("Cargo.toml", "assets/licenses/binding-cargo.toml"),
        ("Cargo.lock", "assets/licenses/binding-cargo.lock"),
        (
            "native/optional-ffmpeg/host/src/source-set.json",
            "assets/licenses/binding-native.json",
        ),
    ] {
        println!("cargo:rerun-if-changed={source}");
        println!("cargo:rerun-if-changed={binding}");
        assert!(
            std::fs::read(source).expect("notice source binding")
                == std::fs::read(binding).expect("notice inventory binding"),
            "OSS source inventory is stale for {source}; review and regenerate its bindings"
        );
    }
    // Slint 1.18.1 constructs InnerMainWindow by value before VRc::new.
    // The current composed Debug window overflows a controlled 2-MiB thread;
    // construction, software rendering and original-owner drop pass at 4 MiB.
    // Reserve that bound on the original UI thread with demand commitment;
    // worker stacks are unchanged. This is not a process-memory measurement.
    // See dev/validation/information-card-20261108/README.md.
    const MAIN_STACK_RESERVE_BYTES: usize = 4 * 1024 * 1024;
    println!("cargo:rustc-env=KOUPHONIC_MAIN_STACK_RESERVE_BYTES={MAIN_STACK_RESERVE_BYTES}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-arg-bin=Kouphonic=/STACK:{MAIN_STACK_RESERVE_BYTES}");
        application_icon_resource();
    }
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_PORTABLE");
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LEGACY_DIAGNOSTICS");
    if std::env::var_os("CARGO_FEATURE_PORTABLE").is_none() {
        return;
    }
    assert!(
        std::env::var_os("CARGO_FEATURE_LEGACY_DIAGNOSTICS").is_none(),
        "portable uses the optional host and cannot enable eager legacy-diagnostics imports; build historical diagnostics separately"
    );
    assert_eq!(
        std::env::var("TARGET").unwrap(),
        "x86_64-pc-windows-msvc",
        "portable supports only Windows x64 MSVC"
    );
    assert!(
        std::env::var("CARGO_CFG_TARGET_FEATURE")
            .unwrap_or_default()
            .split(',')
            .any(|feature| feature == "crt-static"),
        "portable requires -C target-feature=+crt-static"
    );
    // Native admission belongs exclusively to the original-main optional host.
    // This image has no direct FFmpeg import libraries or delay-load shim.
}

fn application_icon_resource() {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=assets/icons/app-icon.rc");
    println!("cargo:rerun-if-changed=assets/icons/app-icon-grad.ico");
    println!("cargo:rerun-if-env-changed=RC");
    let target = env::var("TARGET").expect("Cargo target");
    assert!(
        target.ends_with("-msvc"),
        "Windows icon resources require the supported MSVC toolchain"
    );
    // Respect an explicit resource compiler; otherwise reuse cc's selected MSVC
    // environment, including its matching Windows SDK. No fixed SDK path/version.
    let rc = env::var_os("RC").unwrap_or_else(|| {
        let tool = cc::windows_registry::find_tool(&target, "link.exe")
            .expect("Windows application icon requires the MSVC tools and Windows SDK");
        tool.env()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
            .and_then(|(_, paths)| {
                env::split_paths(paths)
                    .map(|path| path.join("rc.exe"))
                    .find(|path| path.is_file())
            })
            .map(PathBuf::into_os_string)
            .unwrap_or_else(|| "rc.exe".into())
    });
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"))
        .join("kouphonic-icon.res");
    let version = env::var("CARGO_PKG_VERSION").expect("Cargo package version");
    let [major, minor, patch] = ["MAJOR", "MINOR", "PATCH"].map(|part| {
        env::var(format!("CARGO_PKG_VERSION_{part}"))
            .expect("Cargo version component")
            .parse::<u16>()
            .expect("Windows version components must fit in 16 bits")
    });
    let status = Command::new(rc)
        .args(["/nologo", "/d"])
        .arg(format!("KOUPHONIC_VERSION={major},{minor},{patch},0"))
        .arg("/d")
        .arg(format!("KOUPHONIC_VERSION_STRING=\"{version}\""))
        .arg("/fo")
        .arg(&output)
        .arg("assets/icons/app-icon.rc")
        .status()
        .expect("run Windows SDK resource compiler (RC may select its path)");
    assert!(
        status.success(),
        "Windows application icon resource compilation failed: {status}"
    );
    // Only the actual application gets this resource; diagnostics retain their
    // own identities and the established explicit Cargo targets stay unchanged.
    println!("cargo:rustc-link-arg-bin=Kouphonic={}", output.display());
}
