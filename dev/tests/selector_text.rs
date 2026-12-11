use super::*;

fn original_editor_line(selector: &NativeSelector) -> String {
    let q = |s: &str| serde_json::to_string(s).unwrap();
    match selector {
        NativeSelector::Text { key } => q(key),
        NativeSelector::Id3UserText { description } => format!("TXXX:{}", q(description)),
        NativeSelector::Mp4Freeform { mean, name } => format!("freeform:{}:{}", q(mean), q(name)),
        NativeSelector::Component { index, identity } => format!("{index}:{}", original_editor_line(identity)),
        NativeSelector::Literal { identity } => format!("literal:{}", original_editor_line(identity)),
        NativeSelector::Genre { identity } => format!("genre:{}", original_editor_line(identity)),
    }
}

fn check(value: &str) {
    for selector in [
        NativeSelector::Text { key: value.into() },
        NativeSelector::Id3UserText {
            description: value.into(),
        },
        NativeSelector::Mp4Freeform {
            mean: value.into(),
            name: value.chars().rev().collect(),
        },
        NativeSelector::component(4096, value),
        NativeSelector::Literal { identity: Box::new(NativeSelector::Text { key: value.into() }) },
        NativeSelector::Genre { identity: Box::new(NativeSelector::Text { key: "gnre".into() }) },
    ] {
        let expected = original_editor_line(&selector);
        assert_eq!(selector.editor_line_len(), expected.len());
        assert_eq!(selector.editor_line(), expected);
    }
}

#[test]
fn text_internals_selector_spelling_and_byte_count_match_existing_json() {
    for value in [
        "",
        " : \"演奏者\" ",
        "\\\n\r\t\0\u{8}\u{c}",
        "é/e\u{301}/🎵/\u{2028}/\u{2029}",
    ] {
        check(value);
    }
    // Every ASCII control, quotation mark and backslash, plus adjacent literals.
    check(&(0..=127).map(char::from).collect::<String>());
    check(&"演奏者🎵".repeat(32));
}

#[test]
fn text_internals_selector_spelling_preserves_every_unicode_scalar() {
    // Batch scalars to include adjacent UTF-8 sequences without giant test inputs.
    let mut value = String::new();
    for scalar in (0..=0x10ffff).filter_map(char::from_u32) {
        value.push(scalar);
        if value.len() >= 128 {
            check(&value);
            value.clear();
        }
    }
    check(&value);
}
