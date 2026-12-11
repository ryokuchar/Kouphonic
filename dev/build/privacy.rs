use std::{env, fs, path::PathBuf};

const REPOSITORY_ENV: &str = "KOUPHONIC_PUBLIC_REPOSITORY_URL";
const LOCAL_RESOURCE_MODES: &[&str] = &[
    "SLINT_EMBED_TEXTURES",
    "DEP_MCU_BOARD_SUPPORT_MCU_EMBED_TEXTURES",
    "SLINT_LIVE_PREVIEW",
];

pub(super) fn configure() {
    for key in [REPOSITORY_ENV, "SLINT_EMBED_RESOURCES"]
        .into_iter()
        .chain(LOCAL_RESOURCE_MODES.iter().copied())
    {
        println!("cargo:rerun-if-env-changed={key}");
    }
    assert!(
        env::var_os("SLINT_EMBED_RESOURCES").is_none_or(|value| value == "true"),
        "Kouphonic embeds its UI assets. Set SLINT_EMBED_RESOURCES=true or leave it unset."
    );
    for key in LOCAL_RESOURCE_MODES {
        assert!(env::var_os(key).is_none(), "Remove {key} from the Kouphonic build environment.");
    }

    // Cargo has already applied its [env] configuration here. Write only the
    // validated value to rustc's input, with no second lookup of the raw value.
    let repository = env::var(REPOSITORY_ENV).ok().filter(|url| is_repository_url(url));
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    // Preserve the separator in the image so the binary scan can verify the
    // approved URL without exempting adjacent bytes.
    let source = match repository {
        Some(url) => format!("Some(c{url:?})\n"),
        None => "None\n".to_owned(),
    };
    fs::write(output.join("public_repository.rs"), source)
        .expect("write validated publication configuration");
}

fn is_repository_url(url: &str) -> bool {
    let Some((owner, repository)) = url
        .strip_prefix("https://github.com/")
        .and_then(|path| path.split_once('/'))
    else {
        return false;
    };
    !owner.is_empty()
        && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !repository.is_empty()
        && !matches!(repository, "." | "..")
        && repository.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && ![owner, repository].into_iter().flat_map(|part| part.split('.')).any(is_token)
}

fn is_token(segment: &str) -> bool {
    const PREFIXES: &[(&str, usize)] = &[
        ("ghp_", 24), ("gho_", 24), ("ghu_", 24), ("ghs_", 24), ("ghr_", 24),
        ("github_pat_", 35), ("akia", 16), ("asia", 16), ("sk-", 20),
        ("xoxa-", 20), ("xoxb-", 20), ("xoxp-", 20), ("xoxr-", 20), ("xoxs-", 20),
        ("glpat-", 16), ("aiza", 35), ("hf_", 28), ("npm_", 30), ("pypi-", 40),
    ];
    PREFIXES.iter().any(|(prefix, min)| {
        segment.len() >= prefix.len() + min && segment[..prefix.len()].eq_ignore_ascii_case(prefix)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_plain_public_repository_urls() {
        assert!(is_repository_url("https://github.com/example-org/kouphonic"));
        for url in [
            "",
            "http://github.com/example-org/kouphonic",
            "https://github.com@example.org/example-org/kouphonic",
            "https://github.com/example-org/kouphonic?token=example",
            "https://github.com/example-org/kouphonic/releases",
            "https://github.com/example-org/..",
        ] {
            assert!(!is_repository_url(url));
        }
        for (prefix, min) in [("ghp_", 24), ("GITHUB_PAT_", 35), ("sk-", 20)] {
            let token = format!("{prefix}{}", "A".repeat(min));
            assert!(!is_repository_url(&format!("https://github.com/example-org/{token}")));
            assert!(!is_repository_url(&format!("https://github.com/example-org/demo.{token}")));
        }
    }
}
