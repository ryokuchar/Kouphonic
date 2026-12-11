//! Conservative native build-marker admission shared by native consumers.
const DECODER_MARKERS: &[&[u8]] = &[
    b"-DKOUPHONIC_FLAC_GUARDFIX=1",
    b"-DKOUPHONIC_FLAC_FIFO_LIMIT=16777216",
    b"-DKOUPHONIC_FLAC_NUMBER36=1",
];

pub(crate) fn decoder_configuration(configuration: &[u8]) -> bool {
    DECODER_MARKERS
        .iter()
        .all(|marker| has_exact_definition(configuration, marker))
}

pub(crate) fn conversion_configuration(configuration: &[u8]) -> bool {
    has_exact_definition(configuration, DECODER_MARKERS[1])
}

pub(crate) fn has_exact_definition(configuration: &[u8], marker: &[u8]) -> bool {
    let Some(expected) = marker.strip_prefix(b"-D") else {
        return false;
    };
    let name = expected.split(|byte| *byte == b'=').next().unwrap();
    // This is admission of FFmpeg's recorded command, not a shell evaluator.
    // Quotes may surround an option/name/value or extra-cflags. Whitespace in
    // the cflags envelope separates options; whitespace inside a quoted atom
    // must remain part of its value, never manufacture an exact numeric token.
    // Numeric markers require one explicit exact value; aliases/default values
    // and every duplicate/undefinition fail even if compiler ordering wins.
    let mut normalized = Vec::with_capacity(configuration.len());
    let mut outer_quote = None;
    let mut atom_quote = None;
    let mut token_start = 0;
    let mut bytes = configuration.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte == 0 {
            return false;
        }
        if matches!(byte, b'\'' | b'"') {
            if let Some(quote) = atom_quote {
                if byte != quote {
                    return false;
                }
                atom_quote = None;
            } else if outer_quote == Some(byte) {
                outer_quote = None;
            } else if outer_quote.is_none() && &normalized[token_start..] == b"--extra-cflags=" {
                outer_quote = Some(byte);
            } else {
                atom_quote = Some(byte);
            }
            continue;
        }
        if byte == b'\\' && bytes.peek().is_some_and(|b| matches!(b, b'\'' | b'"')) {
            // Escaped quotes can survive a shell as macro string literals.
            // Without the shell/compiler parsing context, do not flatten them
            // into an apparently numeric identity marker.
            return false;
        }
        if byte.is_ascii_whitespace() && atom_quote.is_some() {
            // NUL is rejected in the input and reserved here as an atom-space
            // sentinel: it cannot match a required numeric payload.
            normalized.push(0);
        } else {
            normalized.push(byte);
            if byte.is_ascii_whitespace() {
                token_start = normalized.len();
            }
        }
    }
    if outer_quote.is_some() || atom_quote.is_some() {
        return false;
    }
    let mut tokens = normalized
        .split(u8::is_ascii_whitespace)
        .filter(|token| !token.is_empty())
        .map(|token| token.strip_prefix(b"--extra-cflags=").unwrap_or(token));
    let mut found = false;
    while let Some(token) = tokens.next() {
        let (definition, payload) = if let Some(payload) = token
            .strip_prefix(b"-D")
            .or_else(|| token.strip_prefix(b"/D"))
            .or_else(|| token.strip_prefix(b"--define-macro="))
        {
            (true, payload)
        } else if let Some(payload) = token
            .strip_prefix(b"-U")
            .or_else(|| token.strip_prefix(b"/U"))
            .or_else(|| token.strip_prefix(b"--undefine-macro="))
        {
            (false, payload)
        } else if token == b"--define-macro" || token == b"--undefine-macro" {
            (token == b"--define-macro", &b""[..])
        } else {
            continue;
        };
        let payload = if payload.is_empty() {
            let Some(payload) = tokens.next() else {
                return false;
            };
            if payload.starts_with(b"-") || payload.starts_with(b"/") {
                return false;
            }
            payload
        } else {
            payload
        };
        let start = payload
            .iter()
            .position(|byte| *byte != 0)
            .unwrap_or(payload.len());
        let payload = &payload[start..];
        // Read the ASCII identifier, rather than trusting a particular value
        // separator. '#', function-like forms and malformed punctuation after
        // this name also cannot conceal a declaration/undefinition conflict.
        let length = payload
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
            .count();
        if &payload[..length] == name {
            if found || !definition || payload != expected {
                return false;
            }
            found = true;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_native_boundaries_require_exact_unique_marker_tokens() {
        let valid = "-DKOUPHONIC_FLAC_GUARDFIX=1 -DKOUPHONIC_FLAC_FIFO_LIMIT=16777216 -DKOUPHONIC_FLAC_NUMBER36=1";
        for quoted in [
            valid.to_string(),
            format!("--extra-cflags='{valid} -O2'"),
            format!("--extra-cflags=\"{valid}\""),
        ] {
            assert!(decoder_configuration(quoted.as_bytes()));
            assert!(conversion_configuration(quoted.as_bytes()));
        }
        for marker in DECODER_MARKERS {
            let marker = std::str::from_utf8(marker).unwrap();
            let (name, value) = marker.split_once('=').unwrap();
            for invalid in [
                format!("{marker}0"),
                format!("{marker}suffix"),
                format!("{name}LONG={value}"),
                format!("prefix{marker}"),
                format!("{marker} {marker}"),
                format!("{marker} {marker}0"),
                format!("{marker}0 {marker}"),
            ] {
                let configuration = valid.replace(marker, &invalid);
                assert!(
                    !decoder_configuration(configuration.as_bytes()),
                    "{configuration}"
                );
                if marker.contains("FIFO_LIMIT") {
                    assert!(
                        !conversion_configuration(configuration.as_bytes()),
                        "{configuration}"
                    );
                }
            }
        }
    }

    #[test]
    fn compiler_definition_forms_and_quoted_conflicts_are_admitted_conservatively() {
        let valid = DECODER_MARKERS
            .iter()
            .map(|m| std::str::from_utf8(m).unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        for marker in DECODER_MARKERS {
            let marker = std::str::from_utf8(marker).unwrap();
            let payload = &marker[2..];
            let (name, value) = payload.split_once('=').unwrap();
            for spelling in [
                format!("-D {payload}"),
                format!("/D{payload}"),
                format!("/D {payload}"),
                format!("/D\"{payload}\""),
                format!("-D '{payload}'"),
                format!("-D{name}=\"{value}\""),
                format!("--define-macro={payload}"),
            ] {
                let config = valid.replace(marker, &spelling);
                assert!(decoder_configuration(config.as_bytes()), "{config}");
                assert!(conversion_configuration(config.as_bytes()), "{config}");
            }
            for conflict in [
                format!("/U{name}"),
                format!("/U \"{name}\""),
                format!("-U{name}"),
                format!("-U '{name}'"),
                format!("/D{name}={value}0"),
                format!("/D {name}={value}0"),
                format!("-D {name}={value}0"),
                format!("/D{name}#{value}0"),
                format!("-D{name}(x)={value}"),
                format!("-D{name}"),
                format!("--undefine-macro={name}"),
                format!("--define-macro {payload}"),
                format!("-D{payload}"),
                format!("/D{name}=\\\"{value}0\\\""),
            ] {
                for config in [
                    format!("{valid} {conflict}"),
                    format!("{conflict} {valid}"),
                    format!("--extra-cflags='{valid} {conflict}'"),
                ] {
                    assert!(!decoder_configuration(config.as_bytes()), "{config}");
                    if name.contains("FIFO_LIMIT") {
                        assert!(!conversion_configuration(config.as_bytes()), "{config}");
                    }
                }
            }
            for near_name in [
                format!("/U{name}_OTHER"),
                format!("-U {name}0"),
                format!("/D{name}0={value}0"),
            ] {
                assert!(decoder_configuration(
                    format!("{valid} {near_name}").as_bytes()
                ));
            }
        }
    }

    #[test]
    fn malformed_option_or_unbalanced_quote_cannot_hide_undefinition() {
        let valid = "-DKOUPHONIC_FLAC_GUARDFIX=1 -DKOUPHONIC_FLAC_FIFO_LIMIT=16777216 -DKOUPHONIC_FLAC_NUMBER36=1";
        for tail in ["-D", "-D -UKOUPHONIC_FLAC_FIFO_LIMIT", "/U", "\"", "'"] {
            assert!(!decoder_configuration(format!("{valid} {tail}").as_bytes()));
            assert!(!conversion_configuration(
                format!("{valid} {tail}").as_bytes()
            ));
        }
        for value in ["1", "16777216"] {
            let config = valid.replace(&format!("={value}"), &format!("=\\\"{value}\\\""));
            assert!(!decoder_configuration(config.as_bytes()), "{config}");
            assert!(!conversion_configuration(config.as_bytes()), "{config}");
        }
        let fifo = "-DKOUPHONIC_FLAC_FIFO_LIMIT=16777216";
        for spelling in [
            "\"-DKOUPHONIC_FLAC_FIFO_LIMIT=16777216 trailing\"",
            "/D\"KOUPHONIC_FLAC_FIFO_LIMIT=16777216 trailing\"",
            "-D \"KOUPHONIC_FLAC_FIFO_LIMIT=16777216 trailing\"",
        ] {
            let config = valid.replace(fifo, spelling);
            assert!(!decoder_configuration(config.as_bytes()), "{config}");
            assert!(!conversion_configuration(config.as_bytes()), "{config}");
        }
        for spelling in [
            "/UKOUPHONIC_FLAC_FIFO_LIMIT,junk",
            "-U KOUPHONIC_FLAC_FIFO_LIMIT/junk",
        ] {
            let config = format!("{valid} {spelling}");
            assert!(!decoder_configuration(config.as_bytes()), "{config}");
            assert!(!conversion_configuration(config.as_bytes()), "{config}");
        }
    }
}
