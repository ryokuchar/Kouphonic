//! Bounded lyric panel adapter. Callbacks return intents; no UI/SQL/file/audio owner is created.
use super::{
    parser::Document,
    state::{Clock, FollowState, Mode, PositionAck, PositionBasis, Transport},
};
use crate::lyrics_contract::{CueAction, DocumentIdentity, MAX_CUES, MAX_ROWS};
use std::sync::Arc;

pub const MAX_WINDOW_ROWS: usize = 112;
pub const MAX_VIEWPORT_HEIGHT: f64 = 96.0 * MIN_ROW;
pub const MAX_LAYOUT_HEIGHT: f64 = 1_048_576.0;
const OVERSCAN: usize = 8;
const MIN_ROW: f64 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preferences {
    pub current_size: f64,
    pub other_size: f64,
    pub active_opacity: u8,
    pub inactive_opacity: u8,
    pub follow_seconds: u8,
    pub motion_speed: u8,
    pub motion_allowed: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        let fonts = crate::settings::FontSettings::default();
        let lyrics = crate::settings::LyricPreferences::default();
        Self {
            current_size: f64::from(fonts.current_lyric),
            other_size: f64::from(fonts.other_lyrics),
            active_opacity: lyrics.active_opacity,
            inactive_opacity: lyrics.inactive_opacity,
            follow_seconds: lyrics.follow_inactivity_seconds,
            motion_speed: 0,
            motion_allowed: true,
        }
    }
}
impl Preferences {
    pub fn valid(self) -> bool {
        self.current_size.is_finite()
            && self.other_size.is_finite()
            && (12.0..=64.0).contains(&self.current_size)
            && (12.0..=64.0).contains(&self.other_size)
            && self.current_size > self.other_size
            && (10..=100).contains(&self.active_opacity)
            && (10..=100).contains(&self.inactive_opacity)
            && (1..=30).contains(&self.follow_seconds)
            && self.motion_speed <= 3
    }
    pub fn duration_ms(self, base: u64) -> u64 {
        if !self.motion_allowed || self.motion_speed == 3 {
            0
        } else {
            match self.motion_speed {
                1 => base * 7 / 10,
                2 => base * 45 / 100,
                _ => base,
            }
        }
    }
    fn opacity(self, active: bool) -> f64 {
        let percent = if active { self.active_opacity } else { self.inactive_opacity };
        f64::from(percent) / 100.0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Empty,
    Loading,
    Ready,
    Unavailable,
    GeometryLimit,
}
impl Status {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "No lyrics available.",
            Self::Loading => "Loading lyrics…",
            Self::Ready => "",
            Self::Unavailable => "Lyrics could not be read.",
            Self::GeometryLimit => "Lyrics cannot be laid out at this size.",
        }
    }
}
#[derive(Clone, Copy, Debug)]
struct Line {
    row: u32,
    /// Index in the time-sorted cue vector, not the source occurrence ID.
    cue: Option<u32>,
    group: Option<usize>,
}
#[derive(Debug)]
pub struct VisibleLine {
    pub index: usize,
    pub text: String,
    pub token: String,
    pub y: f64,
    pub height: f64,
    pub active: bool,
    pub seekable: bool,
    pub paint_size: f64,
    pub paint_weight: i32,
    pub paint_width: f64,
    pub paint_opacity: f64,
    pub paint_ready: bool,
    pub probe_size: f64,
    pub probe_weight: i32,
    pub geometry_key: String,
}
#[derive(Debug)]
pub struct Projection {
    pub rows: Vec<VisibleLine>,
    pub status: Status,
    pub message: &'static str,
    pub qualified: bool,
    pub synchronized: bool,
    pub seeking: bool,
    pub scroll_y: f64,
    pub content_height: f64,
    pub total_rows: usize,
    pub viewport_height: f64,
    pub preferences: Preferences,
    pub layout_token: String,
}
impl Projection {
    pub fn retained_capacity_bytes(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<VisibleLine>()
            + self
                .rows
                .iter()
                .map(|r| r.text.capacity() + r.token.capacity() + r.geometry_key.capacity())
                .sum::<usize>()
            + self.layout_token.capacity()
    }
}
#[derive(Clone, Copy, Debug)]
struct Animation {
    from: f64,
    to: f64,
    start: u64,
    duration: u64,
    manual: bool,
}
#[derive(Clone, Copy, Debug)]
struct Probe {
    sample: u64,
    size: f64,
    weight: i32,
    width: f64,
}
#[derive(Clone, Copy, Debug)]
struct RowStyle {
    size: f64,
    weight: i32,
    width: f64,
    ready: bool,
    target: f64,
    target_weight: i32,
    motion: Option<Animation>,
    opacity: f64,
    opacity_motion: Option<Animation>,
    probe: Option<Probe>,
}
impl RowStyle {
    fn opacity_at(self, now: u64) -> f64 {
        self.opacity_motion
            .map_or(self.opacity, |motion| motion.sample(now))
    }
}
impl Default for RowStyle {
    fn default() -> Self {
        let preferences = Preferences::default();
        Self {
            size: preferences.other_size,
            weight: 400,
            width: 1.0,
            ready: false,
            target: preferences.other_size,
            target_weight: 400,
            motion: None,
            opacity: preferences.opacity(false),
            opacity_motion: None,
            probe: None,
        }
    }
}
impl Animation {
    fn sample(self, now: u64) -> f64 {
        let t =
            (now.saturating_sub(self.start) as f64 / self.duration.max(1) as f64).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * (1.0 - (1.0 - t).powi(3))
    }
}
/// Scalar publication identity; measured row geometry explicitly invalidates it.
#[derive(Clone, Copy, PartialEq)]
struct ProjectionStamp {
    identity: Option<DocumentIdentity>,
    transport: Option<(Option<Transport>, Mode)>,
    active_group: Option<usize>,
    basis: Option<PositionBasis>,
    deadline: Option<u64>,
    status: Status,
    qualified: bool,
    actionable: bool,
    visible: bool,
    preferences: Preferences,
    layout_epoch: u64,
    width: f64,
    height: f64,
    scroll: f64,
    geometry_sample: u64,
    style_sample_time: u64,
}
pub struct Presenter {
    identity: Option<DocumentIdentity>,
    document: Option<Arc<Document>>,
    follow: Option<FollowState>,
    status: Status,
    qualified: bool,
    actionable: bool,
    visible: bool,
    preferences: Preferences,
    lines: Vec<Line>,
    heights: Vec<f64>,
    styles: Vec<RowStyle>,
    // Only the live window needs its exact pending font probes during a hide.
    // Scalar heights/offsets retain the browsing anchor for all other rows.
    suspended_styles: Vec<RowStyle>,
    suspended_start: usize,
    layout_dirty: bool,
    geometry_active: Option<usize>,
    geometry_preferences: Preferences,
    geometry_sample: u64,
    style_deadline: Option<u64>,
    style_sample_time: u64,
    next_style_frame: Option<u64>,
    offsets: Vec<f64>,
    width: f64,
    height: f64,
    scroll: f64,
    animation: Option<Animation>,
    published: Vec<(String, CueAction)>,
    layout_epoch: u64,
    projected: Option<ProjectionStamp>,
}
impl Default for Presenter {
    fn default() -> Self {
        Self {
            identity: None,
            document: None,
            follow: None,
            status: Status::Empty,
            qualified: false,
            actionable: false,
            visible: true,
            preferences: Preferences::default(),
            lines: Vec::new(),
            heights: Vec::new(),
            styles: Vec::new(),
            suspended_styles: Vec::new(),
            suspended_start: 0,
            layout_dirty: false,
            geometry_active: None,
            geometry_preferences: Preferences::default(),
            geometry_sample: 0,
            style_deadline: None,
            style_sample_time: 0,
            next_style_frame: None,
            offsets: vec![0.0],
            width: 400.0,
            height: 400.0,
            scroll: 0.0,
            animation: None,
            published: Vec::new(),
            layout_epoch: 1,
            projected: None,
        }
    }
}
impl Presenter {
    /// Retire old actions before asynchronous I/O. The completion must echo this exact incarnation.
    pub fn begin_document(&mut self, identity: DocumentIdentity) -> bool {
        if !identity.valid() || self.identity == Some(identity) {
            return false;
        }
        self.clear(Status::Loading);
        self.identity = Some(identity);
        self.follow = Some(FollowState::new(identity));
        true
    }
    pub fn clear(&mut self, status: Status) {
        self.invalidate_projection();
        self.identity = None;
        self.document = None;
        self.follow = None;
        self.status = status;
        self.qualified = false;
        self.lines = Vec::new();
        self.heights = Vec::new();
        self.styles = Vec::new();
        self.suspended_styles = Vec::new();
        self.suspended_start = 0;
        self.layout_dirty = false;
        self.geometry_active = None;
        self.geometry_preferences = Preferences::default();
        self.style_deadline = None;
        self.next_style_frame = None;
        self.offsets = vec![0.0];
        self.published = Vec::new();
        self.animation = None;
        self.scroll = 0.0;
        self.actionable = false;
    }
    pub fn fail_document(&mut self, identity: DocumentIdentity) -> bool {
        if self.identity != Some(identity) || self.document.is_some() {
            return false;
        }
        self.status = Status::Unavailable;
        true
    }
    pub fn publish_document(
        &mut self,
        identity: DocumentIdentity,
        doc: Arc<Document>,
        qualified: bool,
    ) -> bool {
        if self.identity != Some(identity)
            || self.document.is_some()
            || doc.rows.len() > MAX_ROWS
            || doc.cues.len() > MAX_CUES
        {
            return false;
        }
        self.qualified = qualified;
        self.status = if doc.eligible {
            Status::Ready
        } else {
            Status::Empty
        };
        self.lines = display_lines(&doc);
        if self.visible {
            self.styles.resize(
                self.lines.len(),
                RowStyle {
                    target: self.preferences.other_size,
                    opacity: self.preferences.opacity(false),
                    ..RowStyle::default()
                },
            );
        }
        self.document = Some(doc);
        self.relayout();
        true
    }
    pub fn set_actionable(&mut self, enabled: bool) {
        if self.actionable != enabled {
            self.invalidate_projection();
        }
        self.actionable = enabled;
        if !enabled {
            self.published.clear();
        }
    }
    pub fn admit_transport(&mut self, transport: Transport, mode: Mode) -> bool {
        self.follow
            .as_mut()
            .is_some_and(|s| s.admit_transport(transport, mode))
    }
    pub fn observe_clock(&mut self, clock: Clock) -> bool {
        match (&mut self.follow, &self.document) {
            (Some(s), Some(d)) => s.observe_clock(d, clock),
            _ => false,
        }
    }
    pub fn observe_ack(&mut self, ack: PositionAck) -> bool {
        match (&mut self.follow, &self.document) {
            (Some(s), Some(d)) => s.observe_ack(d, ack),
            _ => false,
        }
    }
    pub fn set_preferences(&mut self, p: Preferences, now: u64) -> bool {
        if !p.valid() {
            return false;
        }
        if self.preferences == p {
            return true;
        }
        self.sample(now);
        self.preferences = p;
        self.synchronize_styles(now);
        if self.preferences.duration_ms(180) == 0 {
            if let Some(animation) = self.animation.take() {
                self.scroll = animation.to.clamp(0.0, self.max_scroll());
            }
        } else {
            self.rebase_animation(0.0, now);
        }
        self.recenter(now);
        true
    }
    pub fn set_visible(&mut self, visible: bool, now: u64) {
        if self.visible == visible {
            return;
        }
        self.invalidate_projection();
        self.sample(now);
        self.visible = visible;
        if !visible {
            self.animation = None;
            self.published = Vec::new();
            let (start, end) = self.window();
            self.suspended_start = start;
            self.suspended_styles = self.styles.get(start..end).unwrap_or_default().to_vec();
            self.styles = Vec::new();
        } else {
            let active = self.follow.as_ref().and_then(|s| s.active_group);
            self.styles = self
                .lines
                .iter()
                .map(|line| {
                    let is_active = active.is_some() && line.group == active;
                    RowStyle {
                        target: if is_active {
                            self.preferences.current_size
                        } else {
                            self.preferences.other_size
                        },
                        target_weight: if is_active { 600 } else { 400 },
                        opacity: self.preferences.opacity(is_active),
                        ..RowStyle::default()
                    }
                })
                .collect();
            let end = self.suspended_start + self.suspended_styles.len();
            if let Some(window) = self.styles.get_mut(self.suspended_start..end) {
                window.copy_from_slice(&self.suspended_styles);
            }
            self.suspended_styles = Vec::new();
            if self.layout_dirty {
                let anchor = self.layout_anchor();
                self.relayout();
                self.restore_layout_anchor(anchor);
            }
            self.advance(now);
            self.recenter(now);
        }
    }
    pub fn resize(&mut self, width: f64, height: f64, now: u64) -> bool {
        if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
            return false;
        }
        self.sample(now);
        let width = width.min(16384.0);
        let height = height.min(MAX_VIEWPORT_HEIGHT);
        let changed = self.width != width || self.height != height;
        if changed {
            let anchor = self.layout_anchor();
            let previous = self.scroll;
            self.width = width;
            self.height = height;
            if self.visible {
                self.relayout();
            } else {
                self.layout_dirty = true;
            }
            self.restore_layout_anchor(anchor);
            self.rebase_animation(self.scroll - previous, now);
            self.recenter(now);
        }
        true
    }
    fn estimate(&self, line: Line) -> f64 {
        let text = &self.document.as_ref().unwrap().rows[line.row as usize].text;
        let active = self.follow.as_ref().and_then(|s| s.active_group);
        let font = if active.is_some() && line.group == active {
            self.preferences.current_size
        } else {
            self.preferences.other_size
        };
        let columns = ((self.width - 24.0).max(1.0) / (font * 0.6))
            .floor()
            .max(1.0);
        ((text.chars().count() as f64 / columns).ceil().max(1.0) * font * 1.55 + 12.0).max(MIN_ROW)
    }
    fn relayout(&mut self) {
        self.layout_dirty = false;
        let Some(epoch) = self.layout_epoch.checked_add(1) else {
            self.status = Status::GeometryLimit;
            return;
        };
        self.layout_epoch = epoch;
        self.heights.resize(self.lines.len(), 0.0);
        for i in 0..self.lines.len() {
            if !self.styles.get(i).is_some_and(|style| style.ready) {
                self.heights[i] = self.estimate(self.lines[i]);
            }
        }
        for style in &mut self.styles {
            style.probe = None;
        }
        self.rebuild_offsets();
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }
    // A style change requests new font-engine geometry. Until that exact sample
    // arrives, paint retains its committed font, wrap width and row allocation.
    fn synchronize_styles(&mut self, now: u64) {
        if !self.visible {
            return;
        }
        let active = self.follow.as_ref().and_then(|s| s.active_group);
        let p = self.preferences;
        let old = self.geometry_preferences;
        if self.geometry_active == active
            && old.current_size == p.current_size
            && old.other_size == p.other_size
            && old.active_opacity == p.active_opacity
            && old.inactive_opacity == p.inactive_opacity
            && old.motion_allowed == p.motion_allowed
            && old.motion_speed == p.motion_speed
        {
            return;
        }
        let anchor = self.layout_anchor();
        let previous = self.scroll;
        self.geometry_active = active;
        self.geometry_preferences = p;
        let Some(epoch) = self.layout_epoch.checked_add(1) else {
            self.status = Status::GeometryLimit;
            return;
        };
        self.layout_epoch = epoch;
        self.invalidate_projection();
        self.style_deadline = None;
        let duration = p.duration_ms(300);
        let synchronized = self.document.as_ref().is_some_and(|doc| doc.synchronized);
        for (i, style) in self.styles.iter_mut().enumerate() {
            let is_active = active.is_some() && self.lines[i].group == active;
            let target = if is_active {
                p.current_size
            } else {
                p.other_size
            };
            let weight = if is_active { 600 } else { 400 };
            if style.target != target
                || style.target_weight != weight
                || (duration == 0 && style.motion.is_some())
            {
                style.motion = if style.ready && duration > 0 && (style.size - target).abs() > 0.01
                {
                    Some(Animation {
                        from: style.size,
                        to: target,
                        start: now,
                        duration,
                        manual: false,
                    })
                } else {
                    None
                };
                style.target = target;
                style.target_weight = weight;
            }
            // Opacity belongs to the cue row, whose Slint delegate can change
            // as the virtual window scrolls during the same transition.
            let opacity = p.opacity(is_active);
            if synchronized
                && (style.opacity != opacity || (duration == 0 && style.opacity_motion.is_some()))
            {
                let from = style.opacity_at(now);
                style.opacity_motion = (style.ready && duration > 0 && from != opacity)
                    .then_some(Animation {
                        from,
                        to: opacity,
                        start: now,
                        duration,
                        manual: false,
                    });
                style.opacity = opacity;
            }
            style.probe = None;
            for motion in [style.motion, style.opacity_motion].into_iter().flatten() {
                let end = motion.start.saturating_add(motion.duration);
                if end > now {
                    self.style_deadline = Some(self.style_deadline.map_or(end, |old| old.max(end)));
                }
            }
        }
        if self.heights.len() == self.lines.len() {
            for i in 0..self.lines.len() {
                if !self.styles[i].ready {
                    self.heights[i] = self.estimate(self.lines[i]);
                }
            }
            if self.rebuild_offsets() {
                self.restore_layout_anchor(anchor);
                self.rebase_animation(self.scroll - previous, now);
            }
        }
        self.style_sample_time = now;
        self.next_style_frame = self.style_deadline.map(|_| now);
    }
    fn prepare_probes(&mut self, now: u64) {
        if !self.visible || self.status != Status::Ready {
            return;
        }
        // A 1ms measurement service commits the pending sample; it cannot
        // create another animation sample before the original finite frame.
        if self.next_style_frame.is_some_and(|frame| now >= frame) {
            self.style_sample_time = now;
            self.next_style_frame = self
                .style_deadline
                .map(|end| now.saturating_add(16).min(end));
        }
        let (first, end) = self.window();
        for style in &mut self.styles[first..end] {
            let size = style.motion.map_or(style.target, |m| {
                m.sample(self.style_sample_time.max(m.start))
            });
            // The renderer receives f32; measure and paint the same exact size.
            let size = f64::from(size as f32);
            let width = f64::from((self.width - 24.0).max(1.0) as f32);
            let weight = style.target_weight;
            if style
                .probe
                .is_some_and(|q| q.size == size && q.weight == weight && q.width == width)
            {
                continue;
            }
            let Some(sample) = self.geometry_sample.checked_add(1) else {
                self.status = Status::GeometryLimit;
                return;
            };
            self.geometry_sample = sample;
            style.probe = Some(Probe {
                sample,
                size,
                weight,
                width,
            });
        }
    }
    fn geometry_key(&self, index: usize, probe: Probe) -> String {
        format!("g:{}:{}:{}", self.layout_token(), index, probe.sample)
    }
    /// Validate before a bounded binding queue coalesces by row index. A stale
    /// report must never evict the current row's only pending measurement.
    pub fn is_current_geometry(&self, key: &str, index: usize) -> bool {
        if !self.visible || self.status != Status::Ready {
            return false;
        }
        let (start, end) = self.window();
        (start..end).contains(&index)
            && self.styles[index]
                .probe
                .is_some_and(|probe| key == self.geometry_key(index, probe))
    }
    /// Admit a response to an exact retained probe even after suspension. This
    /// only admits bounded queued data; applying it still requires visible,
    /// current layout in measure_batch. A resident delegate need not emit twice.
    pub fn retains_geometry_report(&self, key: &str, index: usize) -> bool {
        if self.visible {
            return self.is_current_geometry(key, index);
        }
        self.status == Status::Ready
            && index
                .checked_sub(self.suspended_start)
                .and_then(|at| self.suspended_styles.get(at))
                .and_then(|style| style.probe)
                .is_some_and(|probe| key == self.geometry_key(index, probe))
    }
    fn rebuild_offsets(&mut self) -> bool {
        self.offsets.clear();
        self.offsets.push(0.0);
        let mut total = 0.0;
        for height in &self.heights {
            total += height;
            if !total.is_finite() || total > MAX_LAYOUT_HEIGHT {
                self.status = Status::GeometryLimit;
                self.published.clear();
                self.animation = None;
                return false;
            }
            self.offsets.push(total);
        }
        if self.status == Status::GeometryLimit {
            self.status = if self.document.as_ref().is_some_and(|d| d.eligible) {
                Status::Ready
            } else {
                Status::Empty
            };
        }
        true
    }
    // Replacing width estimates must preserve a displayed point, not its old
    // document offset. Follow keeps the active line's center; manual browsing
    // keeps the leading visible line and its exact relative position.
    fn layout_anchor(&self) -> Option<(usize, f64, f64)> {
        if self.lines.is_empty() || self.offsets.len() != self.lines.len() + 1 {
            return None;
        }
        let active = self
            .follow
            .as_ref()
            .filter(|s| s.deadline_ms().is_none())
            .and_then(|s| s.active_group)
            .and_then(|group| self.lines.iter().position(|line| line.group == Some(group)))
            .filter(|i| {
                self.offsets[*i] + self.heights[*i] >= self.scroll
                    && self.offsets[*i] <= self.scroll + self.height
            });
        let index = active.unwrap_or_else(|| {
            self.offsets
                .partition_point(|y| *y <= self.scroll)
                .saturating_sub(1)
                .min(self.lines.len() - 1)
        });
        let fraction = if active.is_some() { 0.5 } else { 0.0 };
        Some((
            index,
            fraction,
            self.scroll - self.offsets[index] - self.heights[index] * fraction,
        ))
    }
    fn restore_layout_anchor(&mut self, anchor: Option<(usize, f64, f64)>) {
        if let Some((index, fraction, relative)) = anchor
            && let (Some(offset), Some(height)) = (self.offsets.get(index), self.heights.get(index))
        {
            self.scroll = (offset + height * fraction + relative).clamp(0.0, self.max_scroll());
        }
    }
    /// Font-engine measurements for only the bounded live window. Reject stale/nonlive reports.
    pub fn measure(&mut self, layout_token: &str, index: usize, height: f64, now: u64) -> bool {
        self.measure_batch(&[(layout_token.to_owned(), index, height)], now) > 0
    }
    /// One bounded live-window batch; font sample and allocation commit together.
    pub fn measure_batch(&mut self, reports: &[(String, usize, f64)], now: u64) -> usize {
        self.advance(now);
        if !self.visible || self.status != Status::Ready {
            return 0;
        }
        let (start, end) = self.window();
        let anchor = self.layout_anchor();
        let previous = self.scroll;
        let mut accepted = 0;
        for (key, index, height) in reports.iter().take(MAX_WINDOW_ROWS) {
            if !(start..end).contains(index) || !height.is_finite() {
                continue;
            }
            let Some(probe) = self.styles[*index].probe else {
                continue;
            };
            if *key != self.geometry_key(*index, probe) {
                continue;
            }
            if !(MIN_ROW..=65536.0).contains(height) {
                self.status = Status::GeometryLimit;
                self.published.clear();
                self.animation = None;
                return 0;
            }
            let style = &mut self.styles[*index];
            if style.ready
                && style.size == probe.size
                && style.weight == probe.weight
                && style.width == probe.width
                && (self.heights[*index] - height).abs() < 0.5
            {
                continue;
            }
            style.size = probe.size;
            style.weight = probe.weight;
            style.width = probe.width;
            style.ready = true;
            self.heights[*index] = *height;
            accepted += 1;
        }
        if accepted == 0 {
            return 0;
        }
        self.invalidate_projection();
        if !self.rebuild_offsets() {
            return 0;
        }
        self.restore_layout_anchor(anchor);
        self.rebase_animation(self.scroll - previous, now);
        self.recenter(now);
        accepted
    }
    fn max_scroll(&self) -> f64 {
        (self.offsets.last().copied().unwrap_or(0.0) - self.height).max(0.0)
    }
    fn sample(&mut self, now: u64) {
        if let Some(animation) = self.animation {
            self.scroll = animation.sample(now).clamp(0.0, self.max_scroll());
            if now.saturating_sub(animation.start) >= animation.duration {
                self.animation = None;
            }
        }
    }
    fn rebase_animation(&mut self, shift: f64, now: u64) {
        if let Some(animation) = self.animation.take() {
            let to = (animation.to + shift).clamp(0.0, self.max_scroll());
            let duration = animation
                .start
                .saturating_add(animation.duration)
                .saturating_sub(now);
            if duration == 0 || (to - self.scroll).abs() < 0.1 {
                self.scroll = to;
            } else {
                self.animation = Some(Animation {
                    from: self.scroll,
                    to,
                    start: now,
                    duration,
                    manual: animation.manual,
                });
            }
        }
    }
    fn center_group(&mut self, group: usize, now: u64) {
        if self.status != Status::Ready {
            return;
        }
        let first = self.lines.iter().position(|line| line.group == Some(group));
        let last = self
            .lines
            .iter()
            .rposition(|line| line.group == Some(group));
        if let (Some(first), Some(last)) = (first, last) {
            self.sample(now);
            let target = ((self.offsets[first] + self.offsets[last + 1] - self.height) / 2.0)
                .clamp(0.0, self.max_scroll());
            let duration = if self.visible {
                self.preferences.duration_ms(420)
            } else {
                0
            };
            if self
                .animation
                .is_some_and(|animation| !animation.manual && (animation.to - target).abs() < 0.1)
            {
                return;
            }
            if duration == 0 || (target - self.scroll).abs() < 0.1 {
                self.scroll = target;
                self.animation = None;
            } else {
                self.animation = Some(Animation {
                    from: self.scroll,
                    to: target,
                    start: now,
                    duration,
                    manual: false,
                });
            }
        }
    }
    fn recenter(&mut self, now: u64) {
        let deadline = self
            .animation
            .filter(|a| !a.manual)
            .map(|a| a.start.saturating_add(a.duration));
        if self
            .follow
            .as_ref()
            .is_some_and(|s| s.deadline_ms().is_none())
            && let Some(group) = self.follow.as_ref().and_then(|s| s.active_group)
        {
            self.center_group(group, now);
            if let (Some(deadline), Some(animation)) = (deadline, &mut self.animation) {
                animation.duration = deadline.saturating_sub(now);
                if animation.duration == 0 {
                    self.scroll = animation.to;
                    self.animation = None;
                }
            }
        }
    }
    pub fn manual_to(&mut self, position: f64, now: u64) -> bool {
        if !position.is_finite() || self.status != Status::Ready {
            return false;
        }
        if self.document.as_ref().is_some_and(|d| d.synchronized)
            && let Some(s) = &mut self.follow
            && !s.manual_scroll(now, self.preferences.follow_seconds)
        {
            return false;
        }
        self.sample(now);
        self.animation = None;
        self.scroll = position.clamp(0.0, self.max_scroll());
        true
    }
    pub fn manual_by(&mut self, delta: f64, now: u64) -> bool {
        if !delta.is_finite() {
            return false;
        }
        self.sample(now);
        let from = self.scroll;
        // Accumulate unfinished travel only in the same manual direction. A
        // reversal responds from the displayed position, never an old target.
        let base = self
            .animation
            .filter(|a| a.manual && (a.to - from) * delta > 0.0)
            .map_or(from, |a| a.to);
        if !self.manual_to(base + delta, now) {
            return false;
        }
        let to = self.scroll;
        let duration = if self.visible {
            self.preferences.duration_ms(180)
        } else {
            0
        };
        if duration > 0 && (to - from).abs() >= 0.1 {
            self.scroll = from;
            self.animation = Some(Animation {
                from,
                to,
                start: now,
                duration,
                manual: true,
            });
        }
        true
    }
    /// Minimal keyboard/AX focus reveal. A visible click neither scrolls nor re-arms follow.
    pub fn reveal(&mut self, index: usize, now: u64) -> bool {
        if self.status != Status::Ready || index >= self.lines.len() {
            return false;
        }
        let top = self.offsets[index];
        let bottom = self.offsets[index + 1];
        if top < self.scroll {
            self.manual_to(top, now)
        } else if bottom > self.scroll + self.height {
            self.manual_to((bottom - self.height).min(top), now)
        } else {
            false
        }
    }
    pub fn advance(&mut self, now: u64) {
        self.sample(now);
        self.synchronize_styles(now);
        if self.style_deadline.is_some_and(|end| now >= end) {
            self.style_deadline = None;
        }
        if self.visible
            && let Some(group) = self.follow.as_mut().and_then(|s| s.take_center(now))
        {
            self.center_group(group, now);
        }
    }
    /// One-shot wake only while a finite scroll or follow deadline exists. Hidden/settled states return None.
    pub fn next_wake_ms(&self, now: u64) -> Option<u64> {
        if !self.visible {
            return None;
        }
        let scroll_frame = self.animation.map(|a| {
            now.saturating_add(16)
                .min(a.start.saturating_add(a.duration))
        });
        let style_frame = self.next_style_frame;
        let frame = match (scroll_frame, style_frame) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        match (frame, self.follow.as_ref().and_then(|s| s.deadline_ms())) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
    fn window(&self) -> (usize, usize) {
        if self.status != Status::Ready || self.lines.is_empty() {
            return (0, 0);
        }
        let first = self
            .offsets
            .partition_point(|y| *y <= self.scroll)
            .saturating_sub(1)
            .saturating_sub(OVERSCAN);
        let end = self
            .offsets
            .partition_point(|y| *y < self.scroll + self.height)
            .saturating_add(OVERSCAN)
            .min(self.lines.len())
            .min(first + MAX_WINDOW_ROWS);
        (first.min(end), end)
    }
    /// External status text can change without changing document/layout identity.
    pub fn invalidate_projection(&mut self) {
        self.projected = None;
    }
    fn projection_stamp(&self) -> ProjectionStamp {
        ProjectionStamp {
            identity: self.identity,
            transport: self
                .follow
                .as_ref()
                .map(FollowState::presentation_transport),
            active_group: self.follow.as_ref().and_then(|s| s.active_group),
            basis: self.follow.as_ref().and_then(|s| s.basis),
            deadline: self.follow.as_ref().and_then(FollowState::deadline_ms),
            status: self.status,
            qualified: self.qualified,
            actionable: self.actionable,
            visible: self.visible,
            preferences: self.preferences,
            layout_epoch: self.layout_epoch,
            width: self.width,
            height: self.height,
            scroll: self.scroll,
            geometry_sample: self.geometry_sample,
            style_sample_time: self.style_sample_time,
        }
    }
    /// Consume finite movement/deadlines first. Equal state keeps the current rows
    /// and immutable action tokens; callers must still schedule next_wake_ms.
    pub fn project_if_changed(&mut self, now: u64) -> Option<Projection> {
        self.advance(now);
        self.prepare_probes(now);
        if self.projected == Some(self.projection_stamp()) {
            return None;
        }
        Some(self.project(now))
    }
    pub fn project(&mut self, now: u64) -> Projection {
        self.advance(now);
        self.prepare_probes(now);
        self.published.clear();
        let (start, end) = if self.visible { self.window() } else { (0, 0) };
        let mut rows = Vec::with_capacity(end - start);
        let active = self.follow.as_ref().and_then(|s| s.active_group);
        if let Some(doc) = &self.document {
            for index in start..end {
                let line = self.lines[index];
                let style = self.styles[index];
                let probe = style.probe.expect("visible geometry probe");
                let action = if self.actionable {
                    line.cue
                        .and_then(|cue| self.follow.as_ref()?.action_at(doc, cue as usize))
                } else {
                    None
                };
                let token = action
                    .map(|a| {
                        format!(
                            "{}:{}:{}:{}:{}",
                            a.document.track.get(),
                            a.document.source_session,
                            a.document.incarnation,
                            a.generation,
                            a.cue_id
                        )
                    })
                    .unwrap_or_default();
                if let Some(action) = action {
                    self.published.push((token.clone(), action));
                }
                rows.push(VisibleLine {
                    index,
                    text: doc.rows[line.row as usize].text.clone(),
                    token,
                    y: self.offsets[index],
                    height: self.heights[index],
                    active: active.is_some() && line.group == active,
                    seekable: action.is_some(),
                    paint_size: style.size,
                    paint_weight: style.weight,
                    paint_width: style.width,
                    paint_opacity: if doc.synchronized {
                        style.opacity_at(self.style_sample_time)
                    } else {
                        0.84
                    },
                    paint_ready: style.ready,
                    probe_size: probe.size,
                    probe_weight: probe.weight,
                    geometry_key: self.geometry_key(index, probe),
                });
            }
        }
        self.projected = Some(self.projection_stamp());
        Projection {
            rows,
            status: self.status,
            message: self.status.message(),
            qualified: self.qualified,
            synchronized: self.document.as_ref().is_some_and(|d| d.synchronized),
            seeking: self.follow.as_ref().is_some_and(|s| s.seeking()),
            scroll_y: self.scroll,
            content_height: self.offsets.last().copied().unwrap_or(0.0),
            total_rows: self.lines.len(),
            viewport_height: self.height,
            preferences: self.preferences,
            layout_token: self.layout_token(),
        }
    }
    /// Resolve only currently published immutable tokens; never mint fresh authority for an old callback.
    pub fn activate(&self, token: &str) -> Option<CueAction> {
        if !self.visible || !self.actionable || token.is_empty() {
            return None;
        }
        let action = self.published.iter().find(|(key, _)| key == token)?.1;
        self.follow
            .as_ref()?
            .validate_action(self.document.as_ref()?, action)
            .then_some(action)
    }
    pub fn retained_capacity_bytes(&self) -> usize {
        self.lines.capacity() * std::mem::size_of::<Line>()
            + (self.heights.capacity() + self.offsets.capacity()) * std::mem::size_of::<f64>()
            + (self.styles.capacity() + self.suspended_styles.capacity())
                * std::mem::size_of::<RowStyle>()
            + self.published.capacity() * std::mem::size_of::<(String, CueAction)>()
            + self
                .published
                .iter()
                .map(|(s, _)| s.capacity())
                .sum::<usize>()
    }
    fn layout_token(&self) -> String {
        self.identity
            .map(|id| {
                format!(
                    "{}:{}:{}:{}",
                    id.track.get(),
                    id.source_session,
                    id.incarnation,
                    self.layout_epoch
                )
            })
            .unwrap_or_default()
    }
}
fn display_lines(doc: &Document) -> Vec<Line> {
    if !doc.synchronized {
        return (0..doc.rows.len())
            .map(|row| Line {
                row: row as u32,
                cue: None,
                group: None,
            })
            .collect();
    }
    let mut timed = vec![false; doc.rows.len()];
    for cue in &doc.cues {
        timed[cue.row as usize] = true;
    }
    let untimed = timed.iter().filter(|timed| !**timed).count();
    let mut out = Vec::with_capacity(doc.cues.len() + untimed);
    let mut emitted = vec![false; doc.rows.len()];
    for (group_index, group) in doc.groups.iter().enumerate() {
        let start = group.first_cue as usize;
        let end = start + group.cue_count as usize;
        for (index, cue) in doc.cues[start..end].iter().enumerate() {
            let row = cue.row as usize;
            if !emitted[row] {
                let first = timed[..row]
                    .iter()
                    .rposition(|timed| *timed)
                    .map_or(0, |previous| previous + 1);
                for row in first..row {
                    out.push(Line {
                        row: row as u32,
                        cue: None,
                        group: None,
                    });
                }
                emitted[row] = true;
            }
            out.push(Line {
                row: cue.row,
                cue: Some((start + index) as u32),
                group: Some(group_index),
            });
        }
    }
    let first = timed
        .iter()
        .rposition(|timed| *timed)
        .map_or(0, |last| last + 1);
    for row in first..doc.rows.len() {
        out.push(Line {
            row: row as u32,
            cue: None,
            group: None,
        });
    }
    out
}

#[cfg(test)]
#[path = "../../dev/tests/lyrics_backend.rs"]
mod backend_tests;
