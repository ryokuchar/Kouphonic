//! Exact integer-scaled oracle; no floating-point ordering assumptions.
use super::*;

fn scaled(canonical: &str, scale: usize) -> i128 {
    let negative = canonical.starts_with('-');
    let magnitude = canonical.trim_start_matches('-');
    let (integer, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    assert!(fraction.len() <= scale);
    let coefficient: i128 = format!("{integer}{fraction}{}", "0".repeat(scale - fraction.len())).parse().unwrap();
    if negative { -coefficient } else { coefficient }
}

#[test]
fn deep_review_decimal_sort_keys_match_independent_scaled_integer_order() {
    let mut state = 0x54d1_a5b3_129f_7e01u64;
    let mut values = Vec::new();
    for _ in 0..10_000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let coefficient = (state % 2_000_000_000_000_000_001) as i128 - 1_000_000_000_000_000_000;
        let scale = (state.rotate_left(17) % 13) as usize;
        let digits = format!("{:0width$}", coefficient.abs(), width = scale + 1);
        let (integer, fraction) = digits.split_at(digits.len() - scale);
        let original = format!(" {}000{integer}.{fraction}00 ", if coefficient < 0 { '-' } else { '+' });
        let expected = coefficient * 10i128.pow((12 - scale) as u32);
        let canonical = extract(&original, None).unwrap().unwrap();
        assert_eq!(scaled(&canonical, 12), expected, "{original}");
        let key = sort_key(&canonical).unwrap();
        let alias = extract(&format!("{canonical}{}", if canonical.contains('.') { "000" } else { ".000" }), None).unwrap().unwrap();
        assert_eq!(key, sort_key(&alias).unwrap());
        values.push((expected, key));
    }
    values.sort_by_key(|v| v.0);
    for adjacent in values.windows(2) {
        assert_eq!(adjacent[0].0.cmp(&adjacent[1].0), adjacent[0].1.cmp(&adjacent[1].1));
    }
}

#[test]
fn deep_review_decimal_maximum_precision_keeps_signed_order() {
    let positive = [
        format!("0.{}1", "0".repeat(4092)),
        "0.1".into(),
        format!("0.{}", "9".repeat(4093)),
        "1".into(),
        format!("1.{}1", "0".repeat(4091)),
        "10".into(),
        "9".repeat(4095),
    ];
    let mut ordered: Vec<_> = positive.iter().rev().map(|s| format!("-{s}")).collect();
    ordered.push("0".into());
    ordered.extend(positive);
    for pair in ordered.windows(2) { assert!(sort_key(&pair[0]).unwrap() < sort_key(&pair[1]).unwrap()); }
}
