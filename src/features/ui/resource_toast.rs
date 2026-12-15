//! Resource pressure monitor (`ResourceMonitor`) that feeds GPU, RAM, and disk warning toasts
//! into the shared bottom-right [`ToastManager`] when capacity thresholds are exceeded.

use crate::core::i18n::{current_language, Language};
use crate::features::ui::draw::pack_color;
use crate::features::ui::toasts::ToastManager;
use crate::platform::resources::ResourceUsage;

const POLL_INTERVAL_SECS: f32 = 1.0;
const HOLD_DURATION_SECS: f32 = 3.0;

const MEM_WARN_RATIO: f32 = 0.85;
const MEM_CRIT_RATIO: f32 = 0.93;
const MEM_RELEASE_RATIO: f32 = 0.82;

const DISK_WARN_RATIO: f32 = 0.90;
const DISK_CRIT_RATIO: f32 = 0.95;
const DISK_RELEASE_RATIO: f32 = 0.87;
const DISK_WARN_FREE_BYTES: u64 = 1024 * 1024 * 1024; // 1 GB
const DISK_CRIT_FREE_BYTES: u64 = 256 * 1024 * 1024; // 256 MB
const DISK_RELEASE_FREE_BYTES: u64 = 1280 * 1024 * 1024; // 1.25 GB

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Gpu = 0,
    Ram = 1,
    Disk = 2,
}

impl ResourceKind {
    const fn key(self) -> &'static str {
        match self {
            Self::Gpu => "resource:gpu",
            Self::Ram => "resource:ram",
            Self::Disk => "resource:disk",
        }
    }

    fn labels(self, critical: bool) -> (&'static str, &'static str) {
        match (current_language(), self, critical) {
            (Language::Polish, Self::Gpu, false) => ("! PAMIEC GPU", "Pamiec GPU prawie pelna"),
            (Language::Polish, Self::Gpu, true) => ("! PAMIEC GPU", "Krytyczne zuzycie GPU"),
            (Language::Polish, Self::Ram, false) => ("! PAMIEC RAM", "Pamiec RAM prawie pelna"),
            (Language::Polish, Self::Ram, true) => ("! PAMIEC RAM", "Krytyczne zuzycie RAM"),
            (Language::Polish, Self::Disk, false) => ("! DYSK", "Malo miejsca na dysku"),
            (Language::Polish, Self::Disk, true) => ("! DYSK", "Krytycznie malo miejsca"),
            (Language::English, Self::Gpu, false) => ("! GPU MEMORY", "GPU memory nearly full"),
            (Language::English, Self::Gpu, true) => ("! GPU MEMORY", "Critical GPU memory usage"),
            (Language::English, Self::Ram, false) => ("! RAM MEMORY", "System RAM nearly full"),
            (Language::English, Self::Ram, true) => ("! RAM MEMORY", "Critical RAM usage"),
            (Language::English, Self::Disk, false) => ("! DISK SPACE", "Low disk space"),
            (Language::English, Self::Disk, true) => ("! DISK SPACE", "Critically low disk space"),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Severity {
    Normal,
    Warning,
    Critical,
}

/// Polls hardware resource snapshots periodically and upserts/releases pressure warning toasts.
#[derive(Clone, Debug)]
pub struct ResourceMonitor {
    poll_timer: f32,
    active: [bool; 3],
}

impl Default for ResourceMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl ResourceMonitor {
    pub fn new() -> Self {
        Self {
            // Trigger first check shortly after startup without blocking frame 0.
            poll_timer: 0.5,
            active: [false; 3],
        }
    }

    /// Advances the internal polling timer; returns `true` when the caller should sample resources.
    pub fn should_poll(&mut self, dt: f32) -> bool {
        self.poll_timer -= dt;
        if self.poll_timer <= 0.0 {
            self.poll_timer = POLL_INTERVAL_SECS;
            true
        } else {
            false
        }
    }

    /// Releases all active resource warning toasts immediately (e.g. when disabled in settings).
    pub fn clear(&mut self, toasts: &mut ToastManager) {
        for kind in [ResourceKind::Gpu, ResourceKind::Ram, ResourceKind::Disk] {
            if self.active[kind as usize] {
                self.active[kind as usize] = false;
                toasts.release_key(kind.key());
            }
        }
    }

    /// Evaluates GPU, RAM, and disk usage and updates/releases their keyed toasts in `toasts`.
    pub fn evaluate(
        &mut self,
        gpu: Option<ResourceUsage>,
        ram: Option<ResourceUsage>,
        disk: Option<ResourceUsage>,
        toasts: &mut ToastManager,
    ) {
        self.evaluate_one(ResourceKind::Gpu, gpu, toasts);
        self.evaluate_one(ResourceKind::Ram, ram, toasts);
        self.evaluate_one(ResourceKind::Disk, disk, toasts);
    }

    fn evaluate_one(
        &mut self,
        kind: ResourceKind,
        sample: Option<ResourceUsage>,
        toasts: &mut ToastManager,
    ) {
        let idx = kind as usize;
        let Some(usage) = sample else {
            if self.active[idx] {
                self.active[idx] = false;
                toasts.release_key(kind.key());
            }
            return;
        };

        let ratio = usage.ratio();
        let was_active = self.active[idx];
        let severity = classify_severity(kind, usage, was_active);

        match severity {
            Severity::Normal => {
                if was_active {
                    self.active[idx] = false;
                    toasts.release_key(kind.key());
                }
            }
            Severity::Warning | Severity::Critical => {
                self.active[idx] = true;
                let is_crit = severity == Severity::Critical;
                let (header, title) = kind.labels(is_crit);
                let accent = if is_crit {
                    pack_color(0.95, 0.28, 0.25)
                } else {
                    pack_color(0.98, 0.68, 0.20)
                };
                let pct = format!("{}%", (ratio * 100.0).round() as u32);
                toasts.upsert(
                    kind.key(),
                    header,
                    title,
                    usage.format_pair(),
                    Some(pct),
                    accent,
                    Some(ratio),
                    HOLD_DURATION_SECS,
                );
            }
        }
    }
}

fn classify_severity(kind: ResourceKind, usage: ResourceUsage, was_active: bool) -> Severity {
    let ratio = usage.ratio();
    match kind {
        ResourceKind::Gpu | ResourceKind::Ram => {
            if ratio >= MEM_CRIT_RATIO {
                Severity::Critical
            } else if ratio >= MEM_WARN_RATIO || (was_active && ratio >= MEM_RELEASE_RATIO) {
                Severity::Warning
            } else {
                Severity::Normal
            }
        }
        ResourceKind::Disk => {
            let free = usage.free_bytes();
            if ratio >= DISK_CRIT_RATIO || free < DISK_CRIT_FREE_BYTES {
                Severity::Critical
            } else if ratio >= DISK_WARN_RATIO
                || free < DISK_WARN_FREE_BYTES
                || (was_active && (ratio >= DISK_RELEASE_RATIO || free < DISK_RELEASE_FREE_BYTES))
            {
                Severity::Warning
            } else {
                Severity::Normal
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;

    #[test]
    fn normal_usage_emits_no_toasts() {
        let mut mon = ResourceMonitor::new();
        let mut toasts = ToastManager::default();
        mon.evaluate(
            ResourceUsage::new(2 * GIB, 8 * GIB),
            ResourceUsage::new(8 * GIB, 16 * GIB),
            ResourceUsage::new(100 * GIB, 500 * GIB),
            &mut toasts,
        );
        assert!(toasts.is_empty());
    }

    #[test]
    fn simultaneous_pressure_stacks_gpu_ram_and_disk_toasts() {
        let mut mon = ResourceMonitor::new();
        let mut toasts = ToastManager::default();
        mon.evaluate(
            ResourceUsage::new(116 * MIB, 128 * MIB), // ~91% GPU
            ResourceUsage::new(15 * GIB, 16 * GIB),   // ~94% RAM (critical)
            ResourceUsage::new(99 * GIB + 800 * MIB, 100 * GIB), // ~224 MB free (critical)
            &mut toasts,
        );
        assert_eq!(toasts.entries().len(), 3);
        assert_eq!(toasts.entries()[0].key.as_deref(), Some("resource:gpu"));
        assert_eq!(toasts.entries()[1].key.as_deref(), Some("resource:ram"));
        assert_eq!(toasts.entries()[2].key.as_deref(), Some("resource:disk"));
        assert_eq!(toasts.entries()[1].right_label.as_deref(), Some("94%"));
    }

    #[test]
    fn hysteresis_keeps_toast_until_below_release_threshold() {
        let mut mon = ResourceMonitor::new();
        let mut toasts = ToastManager::default();

        // Trigger at 86%
        mon.evaluate(None, ResourceUsage::new(86, 100), None, &mut toasts);
        assert_eq!(toasts.entries().len(), 1);

        // Drop to 83% (between 82% release and 85% warn): must stay active.
        mon.evaluate(None, ResourceUsage::new(83, 100), None, &mut toasts);
        assert_eq!(toasts.entries().len(), 1);
        assert!(toasts.entries()[0].timer > 2.0);

        // Drop to 75% (below 82% release): timer shortened for smooth fade-out.
        mon.evaluate(None, ResourceUsage::new(75, 100), None, &mut toasts);
        assert!(toasts.entries()[0].timer <= 0.8);
        toasts.update(1.0);
        assert!(toasts.is_empty());
    }
}
