//! Bounded text for measuring Details without retaining a page projection.
use slint::{ModelRc, SharedString, VecModel};

const MAX_LINES: usize = 12;
const MAX_CHARS: usize = 160;

pub(super) fn sample(text: &str) -> ModelRc<SharedString> {
    // Favor substantive, distinct lines anywhere on the page. This is an
    // inexpensive selection heuristic: Slint measures the selected lines.
    let mut lines: Vec<(usize, &str)> = Vec::with_capacity(MAX_LINES);
    for line in text.lines().map(str::trim_end).filter(|line| !line.is_empty()) {
        let length = line.chars().take(MAX_CHARS).count();
        let index = lines.partition_point(|(rank, _)| *rank >= length);
        if index == MAX_LINES {
            continue;
        }
        let end = line
            .char_indices()
            .nth(MAX_CHARS)
            .map_or(line.len(), |(end, _)| end);
        let prefix = &line[..end];
        if lines.iter().any(|(_, existing)| *existing == prefix) {
            continue;
        }
        if lines.len() == MAX_LINES {
            lines.pop();
        }
        lines.insert(index, (length, prefix));
    }
    let sample = lines
        .into_iter()
        .map(|(_, line)| SharedString::from(line))
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(sample))
}
