//! Modular bottom-right stacking toast system (`ToastStack`, `ToastSpec`, `ToastManager`).
//! Reuses the beveled translucent card, left accent bar, progress/usage bar, and smoothstep
//! slide/fade animation originated by `MusicToast` so multiple notifications stack cleanly upwards.

use crate::features::ui::draw::pack_color;
use crate::features::ui::widgets::{Rect, UiCanvas};

pub const TOAST_WIDTH: i32 = 280;
pub const TOAST_HEIGHT: i32 = 50;
pub const TOAST_MARGIN: i32 = 14;
pub const TOAST_GAP: i32 = 8;

/// Pure visual specification for a single bottom-right toast card.
#[derive(Clone, Debug)]
pub struct ToastSpec<'a> {
    pub header: &'a str,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub right_label: Option<&'a str>,
    pub accent_color: u32,
    pub progress: Option<f32>,
    pub alpha: f32,
}

/// Layout cursor that stacks toast cards upwards from the bottom-right corner of the viewport.
#[derive(Copy, Clone, Debug)]
pub struct ToastStack {
    next_bottom_y: i32,
    drawn_count: usize,
}

impl ToastStack {
    pub fn new(height: usize) -> Self {
        Self {
            next_bottom_y: height as i32 - TOAST_MARGIN,
            drawn_count: 0,
        }
    }

    #[inline]
    pub fn drawn_count(&self) -> usize {
        self.drawn_count
    }

    #[inline]
    pub fn next_top_y(&self) -> i32 {
        self.next_bottom_y - TOAST_HEIGHT
    }

    /// Draws `spec` at the next available slot above previously drawn toasts.
    /// Returns `true` if drawn, or `false` if skipped (offscreen, invisible, or viewport too small).
    pub fn draw_card(
        &mut self,
        buffer: &mut [u32],
        width: usize,
        height: usize,
        spec: &ToastSpec<'_>,
    ) -> bool {
        if spec.alpha <= 0.001 || width < 300 || height < 100 {
            return false;
        }
        let base_y = self.next_bottom_y - TOAST_HEIGHT;
        if base_y < TOAST_MARGIN {
            return false;
        }
        draw_toast_card_at(buffer, width, height, base_y, spec);
        self.next_bottom_y = base_y - TOAST_GAP;
        self.drawn_count += 1;
        true
    }
}

/// Computes smoothstep alpha (`0.0..=1.0`) for a timed toast given remaining time, total duration,
/// and fade-in / fade-out windows in seconds.
pub fn toast_smoothstep_alpha(
    timer: f32,
    duration: f32,
    fade_in_sec: f32,
    fade_out_sec: f32,
) -> f32 {
    if timer <= 0.0 || duration <= 0.0 {
        return 0.0;
    }
    let elapsed = (duration - timer).max(0.0);
    let linear = if fade_in_sec > 0.0 && elapsed < fade_in_sec {
        (elapsed / fade_in_sec).clamp(0.0, 1.0)
    } else if fade_out_sec > 0.0 && timer < fade_out_sec {
        (timer / fade_out_sec).clamp(0.0, 1.0)
    } else {
        1.0
    };
    linear * linear * (3.0 - 2.0 * linear)
}

/// Renders a single toast card in the bottom-right column at `base_y`, with right slide-in
/// and background-preserving alpha blending.
pub fn draw_toast_card_at(
    buffer: &mut [u32],
    width: usize,
    height: usize,
    base_y: i32,
    spec: &ToastSpec<'_>,
) {
    let alpha = spec.alpha.clamp(0.0, 1.0);
    if alpha <= 0.001 || width < 300 || height < 100 {
        return;
    }

    let base_x = width as i32 - TOAST_WIDTH - TOAST_MARGIN;
    let slide_offset = ((1.0 - alpha) * 25.0) as i32;
    let bx = base_x + slide_offset;
    let by = base_y;

    let rx0 = bx.max(0) as usize;
    let rx1 = ((bx + TOAST_WIDTH).max(0) as usize).min(width);
    let ry0 = by.max(0) as usize;
    let ry1 = ((by + TOAST_HEIGHT).max(0) as usize).min(height);
    let mut saved: Vec<u32> = Vec::new();
    if alpha < 0.999 && rx1 > rx0 && ry1 > ry0 {
        saved.reserve((rx1 - rx0) * (ry1 - ry0));
        for y in ry0..ry1 {
            saved.extend_from_slice(&buffer[y * width + rx0..y * width + rx1]);
        }
    }

    let mut ui = UiCanvas::new(buffer, width, height);
    let toast_rect = Rect::new(bx, by, TOAST_WIDTH, TOAST_HEIGHT);
    ui.fill_alpha(toast_rect, pack_color(0.08, 0.10, 0.14), 0.90);
    ui.bevel_border(
        toast_rect,
        1,
        pack_color(0.30, 0.38, 0.50),
        pack_color(0.04, 0.05, 0.08),
    );

    ui.fill(
        Rect::new(bx + 1, by + 1, 3, TOAST_HEIGHT - 2),
        spec.accent_color,
    );
    let content_x = bx + 12;

    let header_trunc: String = spec.header.chars().take(34).collect();
    ui.text(&header_trunc, content_x, by + 4, 1, 1, spec.accent_color);

    let title_trunc: String = spec.title.chars().take(32).collect();
    ui.text_white(&title_trunc, content_x, by + 16, 1, 1);

    let sub_color = pack_color(0.68, 0.74, 0.82);
    let max_sub_chars = if spec.right_label.is_some() { 24 } else { 34 };
    let sub_trunc: String = spec.subtitle.chars().take(max_sub_chars).collect();
    ui.text(&sub_trunc, content_x, by + 27, 1, 1, sub_color);

    if let Some(right_text) = spec.right_label {
        ui.text_right(
            right_text,
            bx + TOAST_WIDTH - 12,
            by + 27,
            1,
            1,
            pack_color(0.60, 0.70, 0.82),
        );
    }

    if let Some(progress) = spec.progress {
        let bar_rect = Rect::new(content_x, by + 41, TOAST_WIDTH - 24, 3);
        let prog_val = progress.clamp(0.0, 1.0);
        ui.progress_bar(
            bar_rect,
            prog_val,
            pack_color(0.18, 0.22, 0.28),
            spec.accent_color,
        );
        let fill_w = ((bar_rect.w as f32) * prog_val).round() as i32;
        if fill_w > 0 && fill_w < bar_rect.w {
            ui.fill(
                Rect::new(bar_rect.x + fill_w - 1, bar_rect.y, 2, bar_rect.h),
                pack_color(1.0, 1.0, 1.0),
            );
        }
    }

    if !saved.is_empty() {
        let rw = rx1 - rx0;
        for (row, y) in (ry0..ry1).enumerate() {
            for i in 0..rw {
                let old = saved[row * rw + i];
                let idx = y * width + rx0 + i;
                let new = buffer[idx];
                let mix = |s: u32| -> u32 {
                    let o = ((old >> s) & 0xFF) as f32;
                    let n = ((new >> s) & 0xFF) as f32;
                    (o + (n - o) * alpha).round().clamp(0.0, 255.0) as u32
                };
                buffer[idx] = (mix(16) << 16) | (mix(8) << 8) | mix(0);
            }
        }
    }
}

/// An active toast entry managed by [`ToastManager`].
#[derive(Clone, Debug)]
pub struct ToastEntry {
    pub key: Option<String>,
    pub header: String,
    pub title: String,
    pub subtitle: String,
    pub right_label: Option<String>,
    pub accent_color: u32,
    pub progress: Option<f32>,
    pub timer: f32,
    pub duration: f32,
    pub elapsed: f32,
}

impl ToastEntry {
    pub fn alpha(&self) -> f32 {
        if self.timer <= 0.0 {
            return 0.0;
        }
        let fade_in = 0.35;
        let fade_out = 0.80;
        let linear = if self.elapsed < fade_in {
            (self.elapsed / fade_in).clamp(0.0, 1.0)
        } else if self.timer < fade_out {
            (self.timer / fade_out).clamp(0.0, 1.0)
        } else {
            1.0
        };
        linear * linear * (3.0 - 2.0 * linear)
    }
}

/// Manages a vertical stack of timed and keyed (live-updating) toasts.
#[derive(Clone, Debug)]
pub struct ToastManager {
    entries: Vec<ToastEntry>,
    max_visible: usize,
}

impl Default for ToastManager {
    fn default() -> Self {
        Self::new(4)
    }
}

impl ToastManager {
    pub fn new(max_visible: usize) -> Self {
        Self {
            entries: Vec::new(),
            max_visible: max_visible.max(1),
        }
    }

    pub fn entries(&self) -> &[ToastEntry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Appends a new one-shot timed toast to the stack.
    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &mut self,
        header: impl Into<String>,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        right_label: Option<String>,
        accent_color: u32,
        progress: Option<f32>,
        duration: f32,
    ) {
        self.entries.push(ToastEntry {
            key: None,
            header: header.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            right_label,
            accent_color,
            progress,
            timer: duration.max(0.5),
            duration: duration.max(0.5),
            elapsed: 0.0,
        });
        while self.entries.len() > self.max_visible {
            self.entries.remove(0);
        }
    }

    /// Inserts or updates a keyed toast in-place (preserving fade-in progress while refreshing
    /// live telemetry values and keeping its timer alive).
    #[allow(clippy::too_many_arguments)]
    pub fn upsert(
        &mut self,
        key: impl Into<String>,
        header: impl Into<String>,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        right_label: Option<String>,
        accent_color: u32,
        progress: Option<f32>,
        hold_duration: f32,
    ) {
        let key_str = key.into();
        let dur = hold_duration.max(0.8);
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.key.as_deref() == Some(key_str.as_str()))
        {
            existing.header = header.into();
            existing.title = title.into();
            existing.subtitle = subtitle.into();
            existing.right_label = right_label;
            existing.accent_color = accent_color;
            existing.progress = progress;
            existing.timer = dur;
            existing.duration = dur;
            return;
        }
        self.entries.push(ToastEntry {
            key: Some(key_str),
            header: header.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            right_label,
            accent_color,
            progress,
            timer: dur,
            duration: dur,
            elapsed: 0.0,
        });
        while self.entries.len() > self.max_visible {
            self.entries.remove(0);
        }
    }

    /// Shortens a keyed toast's remaining timer so it fades out smoothly instead of snapping off.
    pub fn release_key(&mut self, key: &str) {
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.key.as_deref() == Some(key))
        {
            existing.timer = existing.timer.min(0.8);
        }
    }

    pub fn update(&mut self, dt: f32) {
        for entry in &mut self.entries {
            entry.elapsed += dt;
            entry.timer -= dt;
        }
        self.entries.retain(|e| e.timer > 0.0);
    }

    pub fn draw_into(
        &self,
        stack: &mut ToastStack,
        buffer: &mut [u32],
        width: usize,
        height: usize,
    ) {
        for entry in &self.entries {
            let spec = ToastSpec {
                header: &entry.header,
                title: &entry.title,
                subtitle: &entry.subtitle,
                right_label: entry.right_label.as_deref(),
                accent_color: entry.accent_color,
                progress: entry.progress,
                alpha: entry.alpha(),
            };
            stack.draw_card(buffer, width, height, &spec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_stack_places_cards_above_each_other_without_overlap() {
        let (w, h) = (800usize, 600usize);
        let mut fb = vec![0u32; w * h];
        let mut stack = ToastStack::new(h);

        let first_top = stack.next_top_y();
        let spec_a = ToastSpec {
            header: "> NOW PLAYING",
            title: "Track A",
            subtitle: "Artist",
            right_label: Some("1:00/3:00"),
            accent_color: pack_color(0.4, 0.7, 1.0),
            progress: Some(0.33),
            alpha: 1.0,
        };
        assert!(stack.draw_card(&mut fb, w, h, &spec_a));

        let second_top = stack.next_top_y();
        assert_eq!(second_top, first_top - TOAST_HEIGHT - TOAST_GAP);

        let spec_b = ToastSpec {
            header: "! RAM",
            title: "High RAM Usage",
            subtitle: "7.4 / 8.0 GB",
            right_label: Some("92%"),
            accent_color: pack_color(0.95, 0.30, 0.25),
            progress: Some(0.92),
            alpha: 1.0,
        };
        assert!(stack.draw_card(&mut fb, w, h, &spec_b));
        assert_eq!(stack.drawn_count(), 2);

        // Verify both distinct card bands rendered non-zero pixels and the gap row stayed untouched.
        let sample_x = w - TOAST_MARGIN as usize - TOAST_WIDTH as usize / 2;
        let first_mid = (first_top + TOAST_HEIGHT / 2) as usize;
        let second_mid = (second_top + TOAST_HEIGHT / 2) as usize;
        let gap_y = (first_top - TOAST_GAP / 2) as usize;
        assert_ne!(fb[first_mid * w + sample_x], 0);
        assert_ne!(fb[second_mid * w + sample_x], 0);
        assert_eq!(fb[gap_y * w + sample_x], 0);
    }

    #[test]
    fn toast_manager_upserts_keyed_entries_and_expires() {
        let mut mgr = ToastManager::new(3);
        mgr.upsert(
            "resource:ram",
            "! RAM",
            "RAM High",
            "7.0 / 8.0 GB",
            Some("88%".to_string()),
            pack_color(0.98, 0.68, 0.20),
            Some(0.88),
            3.0,
        );
        mgr.update(0.5);
        assert_eq!(mgr.entries().len(), 1);
        assert!(mgr.entries()[0].alpha() > 0.99);

        // Updating the same key must keep elapsed fade-in and not duplicate.
        mgr.upsert(
            "resource:ram",
            "! RAM",
            "RAM Critical",
            "7.6 / 8.0 GB",
            Some("95%".to_string()),
            pack_color(0.95, 0.28, 0.25),
            Some(0.95),
            3.0,
        );
        assert_eq!(mgr.entries().len(), 1);
        assert_eq!(mgr.entries()[0].right_label.as_deref(), Some("95%"));
        assert!(mgr.entries()[0].elapsed >= 0.5);

        mgr.release_key("resource:ram");
        mgr.update(1.0);
        assert!(mgr.is_empty());
    }
}
