fn main() {
    println!("cargo:rerun-if-changed=data_probe.c");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo:rerun-if-env-changed=FFMPEG_MATCHED_SOURCE");
    println!("cargo:rerun-if-changed={}/libavformat/avformat_internal.h", std::env::var("FFMPEG_MATCHED_SOURCE").unwrap());
    println!(
        "cargo:rerun-if-changed={}/libavformat/avio_internal.h",
        std::env::var("FFMPEG_MATCHED_SOURCE").unwrap()
    );
    assert_eq!(std::env::var("TARGET").unwrap(), "x86_64-pc-windows-msvc");
    cc::Build::new()
        .file("data_probe.c")
        .include(std::path::Path::new(&std::env::var("FFMPEG_DIR").unwrap()).join("include"))
        .include(
            std::env::var("FFMPEG_MATCHED_SOURCE").expect("Exact matched FFmpeg source required"),
        )
        .static_crt(true)
        .warnings_into_errors(true)
        .compile("kouphonic_ffmpeg_data_probe");
}
