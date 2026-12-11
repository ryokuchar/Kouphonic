use super::*;

// Deliberately walk Unicode scalar boundaries rather than caching find results.
// This oracle expresses the leftmost/longest policy independently of the matcher.
fn reference<'a>(text: &'a str, delimiters: &[String]) -> Vec<&'a str> {
    let mut rest = text;
    let mut matched = false;
    let mut pieces = Vec::new();
    loop {
        let next = rest.char_indices().find_map(|(at, _)| {
            delimiters
                .iter()
                .filter(|d| rest[at..].starts_with(d.as_str()))
                .map(String::len)
                .max()
                .map(|len| (at, len))
        });
        let piece = if let Some((at, len)) = next {
            matched = true;
            let piece = rest[..at].trim();
            rest = &rest[at + len..];
            piece
        } else if matched {
            rest.trim()
        } else {
            rest
        };
        if !piece.trim().is_empty() {
            pieces.push(piece);
        }
        if next.is_none() {
            return pieces;
        }
    }
}

#[test]
fn delimiter_review_overlaps_unicode_and_literal_spaces() {
    let mut delimiters: Vec<String> = ["a", "ab", "bc", "🌸", "🌸雪", " / ", ";"]
        .map(str::to_owned)
        .to_vec();
    validate_delimiters(&delimiters).unwrap();
    for _ in 0..delimiters.len() {
        // bc starts inside the consumed ab. Its cached match must be retired.
        assert_eq!(
            fragments("  LeftabC🌸雪Right / End; ; Tail  ", &delimiters).collect::<Vec<_>>(),
            ["Left", "C", "Right", "End", "T", "il"]
        );
        assert_eq!(fragments("abcbc", &delimiters).collect::<Vec<_>>(), ["c"]);
        assert_eq!(
            fragments(" / Literal/Spaces / ", &delimiters).collect::<Vec<_>>(),
            ["Liter", "l/Sp", "ces"]
        );
        delimiters.rotate_left(1);
    }
    let exact = ["é".into(), "🌸雪".into()];
    assert_eq!(
        fragments("  e\u{301}é雪🌸雪尾  ", &exact).collect::<Vec<_>>(),
        ["e\u{301}", "雪", "尾"]
    );
    assert_eq!(
        fragments("  e\u{301}  ", &exact).collect::<Vec<_>>(),
        ["  e\u{301}  "]
    );
    assert_eq!(fragments("  A;B  ", &[]).collect::<Vec<_>>(), ["  A;B  "]);
}

#[test]
fn delimiter_review_matches_independent_scalar_oracle() {
    let chunks = ["a", "b", ";", "雪", "🌸", " ", "e\u{301}"];
    let policies: Vec<Vec<String>> = [
        vec![],
        vec![";"],
        vec!["a", "ab", "ba"],
        vec!["ab", "b", "a"],
        vec!["🌸雪", "🌸", "雪🌸", "雪"],
        vec![" e\u{301}", "e\u{301}", "é", " ;"],
        vec!["a;", ";a", "雪 ", "🌸e\u{301}", "absent"],
    ]
    .into_iter()
    .map(|p| p.into_iter().map(str::to_owned).collect())
    .collect();
    for p in &policies {
        validate_delimiters(p).unwrap();
    }
    // Every sequence of up to five chunks, including overlaps, blanks and UTF-8.
    for len in 0..=5u32 {
        for mut code in 0..chunks.len().pow(len) {
            let mut text = String::new();
            for _ in 0..len {
                text.push_str(chunks[code % chunks.len()]);
                code /= chunks.len();
            }
            for p in &policies {
                assert_eq!(
                    fragments(&text, p).collect::<Vec<_>>(),
                    reference(&text, p),
                    "text={text:?}, delimiters={p:?}"
                );
            }
        }
    }
}

#[test]
fn delimiter_review_maximum_policy_and_dense_values() {
    let mut delimiters: Vec<String> = (0..MAX_DELIMITERS - 2)
        .map(|n| format!("absent-{n}雪"))
        .collect();
    delimiters.extend([";".into(), "🌸雪".into()]);
    validate_delimiters(&delimiters).unwrap();
    for text in [
        ";".repeat(4096),
        "雪;".repeat(1024),
        "a;".repeat(2040) + "🌸雪tail",
        "🌸雪;".repeat(512),
        " 雪 ".repeat(800),
    ] {
        let expected = reference(&text, &delimiters);
        assert_eq!(fragments(&text, &delimiters).collect::<Vec<_>>(), expected);
        delimiters.reverse();
        assert_eq!(fragments(&text, &delimiters).collect::<Vec<_>>(), expected);
    }
}
