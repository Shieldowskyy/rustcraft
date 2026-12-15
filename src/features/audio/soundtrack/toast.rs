//! Powiadomienie "Teraz odtwarzane" (`MusicToast`) z paskiem postępu odtwarzania w prawym dolnym rogu.

use crate::core::i18n::t;
use crate::features::ui::draw::pack_color;
use crate::features::ui::toasts::{toast_smoothstep_alpha, ToastSpec, ToastStack};

use super::types::SoundtrackCategory;

#[derive(Clone, Debug)]
pub struct MusicToast {
    pub title: String,
    pub artist: String,
    pub category_name: String,
    pub accent_color: u32,
    pub timer: f32,
    pub duration: f32,
    pub visible: bool,
}

impl Default for MusicToast {
    fn default() -> Self {
        Self {
            title: String::new(),
            artist: String::new(),
            category_name: String::new(),
            accent_color: pack_color(0.4, 0.7, 1.0),
            timer: 0.0,
            duration: 5.0,
            visible: false,
        }
    }
}

impl MusicToast {
    pub fn show(&mut self, title: &str, artist: &str, category: SoundtrackCategory) {
        self.title = title.to_string();
        self.artist = artist.to_string();
        self.category_name = category.display_name().to_string();
        self.accent_color = category.accent_color();
        self.duration = 7.0;
        self.timer = 7.0;
        self.visible = true;
    }

    pub fn update(&mut self, dt: f32) {
        if self.visible {
            self.timer -= dt;
            if self.timer <= 0.0 {
                self.visible = false;
            }
        }
    }

    pub fn draw(
        &self,
        buffer: &mut [u32],
        width: usize,
        height: usize,
        force_show: bool,
        progress: Option<f32>,
        duration_sec: Option<f32>,
    ) {
        let mut stack = ToastStack::new(height);
        self.draw_into(&mut stack, buffer, width, height, force_show, progress, duration_sec);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_into(
        &self,
        stack: &mut ToastStack,
        buffer: &mut [u32],
        width: usize,
        height: usize,
        force_show: bool,
        progress: Option<f32>,
        duration_sec: Option<f32>,
    ) -> bool {
        if !force_show && (!self.visible || self.timer <= 0.0) {
            return false;
        }

        let alpha = if force_show {
            1.0
        } else {
            toast_smoothstep_alpha(self.timer, self.duration, 1.0, 1.4)
        };

        let header_str = t("toast.now_playing");
        let header_text = if header_str.is_empty() || header_str.starts_with("toast.") {
            "NOW PLAYING"
        } else {
            header_str
        };
        let header_display = format!("> {}", header_text);

        let sub_text = if !self.artist.is_empty() {
            format!("{} * {}", self.artist, self.category_name)
        } else {
            self.category_name.clone()
        };

        let time_str = match (progress, duration_sec) {
            (Some(p), Some(dur)) if dur > 0.0 => {
                let cur_s = (p * dur) as u32;
                let total_s = dur as u32;
                Some(format!(
                    "{}:{:02}/{}:{:02}",
                    cur_s / 60,
                    cur_s % 60,
                    total_s / 60,
                    total_s % 60
                ))
            }
            _ => None,
        };

        let spec = ToastSpec {
            header: &header_display,
            title: &self.title,
            subtitle: &sub_text,
            right_label: time_str.as_deref(),
            accent_color: self.accent_color,
            progress: Some(progress.unwrap_or(0.0).clamp(0.0, 1.0)),
            alpha,
        };
        stack.draw_card(buffer, width, height, &spec)
    }
}
