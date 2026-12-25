//! Pure deterministic state machine for sidebar chat row hover marquee.

use std::time::SystemTime;

use tessari_chat_types::ChatId;

/// Hover dwell duration in milliseconds before marquee and popover intent triggers.
pub const MARQUEE_DWELL_MS: f32 = 300.0;
/// Steady marquee scroll speed in pixels per millisecond (40 px per second).
pub const MARQUEE_SPEED_PX_PER_MS: f32 = 0.04;
/// End hold duration in milliseconds once the title reaches its overflow bound.
pub const MARQUEE_END_HOLD_MS: f32 = 600.0;
/// Pure tick step in milliseconds used by unit tests and simulation.
pub const MARQUEE_TICK_MS: f32 = 16.0;
/// Real timer interval in milliseconds for the GPUI background timer.
pub const MARQUEE_TICK_DURATION_MS: u64 = 16;
/// Estimated average glyph advance in pixels at `text_sm` used for overflow estimate.
pub const ESTIMATED_CHAR_ADVANCE_PX: f32 = 8.0;

/// Lifecycle phase of the hover marquee state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarqueePhase {
    /// No row hovered or static offset resting state.
    Idle,
    /// Pointer resting before scroll starts.
    Dwell,
    /// Scrolling toward the overflow bound.
    Scrolling,
    /// Holding at the overflow bound for the end hold interval.
    EndHold,
}

/// Pure ephemeral hover and marquee state; never persisted to storage.
#[derive(Debug, Clone, PartialEq)]
pub struct MarqueeState {
    hovered: Option<ChatId>,
    reduced_motion: bool,
    focus_static: bool,
    generation: u64,
    dwell_ms: f32,
    scroll_ms: f32,
    hold_ms: f32,
    offset_px: f32,
    overflow_px: f32,
    phase: MarqueePhase,
}

impl Default for MarqueeState {
    fn default() -> Self {
        Self {
            hovered: None,
            reduced_motion: false,
            focus_static: false,
            generation: 0,
            dwell_ms: 0.0,
            scroll_ms: 0.0,
            hold_ms: 0.0,
            offset_px: 0.0,
            overflow_px: 0.0,
            phase: MarqueePhase::Idle,
        }
    }
}

fn clean_overflow(overflow_px: f32) -> f32 {
    if overflow_px.is_finite() {
        overflow_px.max(0.0)
    } else {
        0.0
    }
}

impl MarqueeState {
    /// Creates an idle state machine with no row hovered.
    pub fn new() -> Self {
        Self::default()
    }

    /// Begins hover on `chat_id` with estimated `overflow_px`; returns new timer generation.
    pub fn enter(&mut self, chat_id: ChatId, overflow_px: f32) -> u64 {
        let overflow = clean_overflow(overflow_px);
        if self.hovered == Some(chat_id) {
            self.overflow_px = overflow;
            return self.generation;
        }
        self.hovered = Some(chat_id);
        self.overflow_px = overflow;
        self.dwell_ms = 0.0;
        self.scroll_ms = 0.0;
        self.hold_ms = 0.0;
        self.offset_px = 0.0;
        self.phase = if self.reduced_motion || self.focus_static {
            MarqueePhase::Idle
        } else {
            MarqueePhase::Dwell
        };
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// Ends hover only when `chat_id` is the currently hovered row; returns generation.
    pub fn leave(&mut self, chat_id: ChatId) -> u64 {
        if self.hovered != Some(chat_id) {
            return self.generation;
        }
        self.hovered = None;
        self.dwell_ms = 0.0;
        self.scroll_ms = 0.0;
        self.hold_ms = 0.0;
        self.offset_px = 0.0;
        self.overflow_px = 0.0;
        self.phase = MarqueePhase::Idle;
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// Toggles reduced-motion static fallback (text offset stays zero).
    pub fn set_reduced_motion(&mut self, enabled: bool) {
        self.reduced_motion = enabled;
        if enabled {
            self.offset_px = 0.0;
            self.phase = MarqueePhase::Idle;
        } else if self.hovered.is_some() {
            self.phase = MarqueePhase::Dwell;
            self.dwell_ms = self.dwell_ms.min(MARQUEE_DWELL_MS);
        }
    }

    /// Toggles keyboard-focus static fallback (text offset stays zero).
    pub fn set_focus_static(&mut self, enabled: bool) {
        self.focus_static = enabled;
        if enabled {
            self.offset_px = 0.0;
            self.phase = MarqueePhase::Idle;
        } else if self.hovered.is_some() {
            self.phase = MarqueePhase::Dwell;
        }
    }

    /// Advances the pure state machine by `delta_ms` milliseconds for `overflow_px` width.
    pub fn tick(&mut self, delta_ms: f32, overflow_px: f32) {
        self.overflow_px = clean_overflow(overflow_px);
        if !delta_ms.is_finite() || delta_ms <= 0.0 {
            return;
        }
        if self.hovered.is_none() {
            self.offset_px = 0.0;
            self.phase = MarqueePhase::Idle;
            return;
        }
        let to_dwell = (MARQUEE_DWELL_MS - self.dwell_ms).max(0.0);
        let used = delta_ms.min(to_dwell);
        self.dwell_ms += used;
        let rem = (delta_ms - used).max(0.0);

        if self.reduced_motion || self.focus_static || self.overflow_px <= 0.0 {
            self.offset_px = 0.0;
            self.phase = MarqueePhase::Idle;
            return;
        }
        if rem <= 0.0 {
            self.phase = MarqueePhase::Dwell;
            return;
        }

        self.scroll_ms = (self.scroll_ms + rem).min(1.0e9);
        let target = self.scroll_ms * MARQUEE_SPEED_PX_PER_MS;
        if target >= self.overflow_px {
            self.offset_px = self.overflow_px;
            let travel_ms = self.overflow_px / MARQUEE_SPEED_PX_PER_MS;
            self.hold_ms = (self.scroll_ms - travel_ms).clamp(0.0, MARQUEE_END_HOLD_MS);
            self.phase = MarqueePhase::EndHold;
        } else {
            self.offset_px = target;
            self.hold_ms = 0.0;
            self.phase = MarqueePhase::Scrolling;
        }
    }

    /// Currently hovered chat id, if any.
    pub fn hovered(&self) -> Option<ChatId> {
        self.hovered
    }

    /// Current horizontal scroll offset in pixels (non-negative, clamped to overflow).
    pub fn offset_px(&self) -> f32 {
        self.offset_px
    }

    /// Current marquee lifecycle phase.
    pub fn phase(&self) -> MarqueePhase {
        self.phase
    }

    /// Last recorded overflow width in pixels.
    pub fn overflow_px(&self) -> f32 {
        self.overflow_px
    }

    /// Monotonic generation token invalidating stale timer loops.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the adjacent context popover should be visible for the hovered row.
    pub fn popover_visible(&self) -> bool {
        self.hovered.is_some()
            && (self.reduced_motion || self.focus_static || self.dwell_ms >= MARQUEE_DWELL_MS)
    }

    /// Whether the timer loop can stop without changing state or popover visibility further.
    pub fn timer_settled(&self) -> bool {
        if self.hovered.is_none() || self.reduced_motion || self.focus_static {
            return true;
        }
        if self.overflow_px <= 0.0 {
            return self.dwell_ms >= MARQUEE_DWELL_MS;
        }
        self.phase == MarqueePhase::EndHold && self.hold_ms >= MARQUEE_END_HOLD_MS
    }
}

/// Estimates horizontal overflow in pixels of `title` inside an `available_px` slot.
pub fn estimated_overflow_px(title: &str, available_px: f32) -> f32 {
    let count = u16::try_from(title.chars().count()).unwrap_or(u16::MAX);
    let text_width = f32::from(count) * ESTIMATED_CHAR_ADVANCE_PX;
    let avail = if available_px.is_finite() {
        available_px.max(0.0)
    } else {
        0.0
    };
    (text_width - avail).max(0.0)
}

/// Formats a deterministic non-color compact relative age from `updated_at` to `now`.
pub fn relative_age_label(now: SystemTime, updated_at: SystemTime) -> String {
    let secs = match now.duration_since(updated_at) {
        Ok(d) => d.as_secs(),
        Err(_) => 0,
    };
    if secs < 60 {
        "now".to_string()
    } else if secs < 3_600 {
        format!("{}m", secs.div_euclid(60))
    } else if secs < 86_400 {
        format!("{}h", secs.div_euclid(3_600))
    } else {
        format!("{}d", secs.div_euclid(86_400))
    }
}
