use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VisualStyle {
    FloatingText,
    GlassPill,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PositionPreset {
    BottomCenter,
    TopCenter,
    BelowTabs,
    TopLeft,
    TopRight,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub overlay_enabled: bool,
    pub is_locked: bool,
    pub visual_style: VisualStyle,
    pub position_preset: PositionPreset,
    pub custom_left: f32,
    pub custom_top: f32,
    pub top_margin_px: i32,
    pub bottom_margin_px: i32,
    pub monitor_index: usize,
    pub exclude_from_capture: bool,

    // Typography & look
    pub font_family: String,
    pub custom_font_path: Option<String>,
    pub font_size: f32,
    pub font_weight: u16,
    pub letter_spacing_px: f32,
    pub text_color_hex: String,
    pub stroke_color_hex: String,
    pub stroke_width: f32,
    pub shadow_opacity: f32,
    pub backdrop_opacity: f32,
    pub show_next_line: bool,
    pub show_translation: bool,
    pub show_track_toast: bool,
    pub use_album_accent: bool,

    // Animation engine
    pub animation_id: String,
    pub orbital_radius_px: f32,
    pub orbital_angle_deg: f32,
    pub orbital_reverse: bool,
    pub launch_distance_px: f32,
    pub launch_bounce: f32,
    pub fall_softness: f32,
    pub idle_hide_sec: f64,
    pub reduced_motion: bool,
    pub overlay_max_fps: u32,
    pub enable_wasapi_beat: bool,
    pub hype_mode_enabled: bool,
    pub hype_intensity: f32,

    // Sync & sources
    pub global_offset_sec: f64,
    pub auto_speed_scale: bool,
    pub only_youtube_sources: bool,
    pub pear_api_port: u16,
    pub pear_api_token: String,
    pub enable_whisper_fallback: bool,
    pub whisper_model: String,
    pub start_with_windows: bool,
    pub open_studio_on_launch: bool,

    // Per-track memory
    pub track_offsets: HashMap<String, f64>,
    pub track_animations: HashMap<String, String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            overlay_enabled: true,
            is_locked: true,
            visual_style: VisualStyle::FloatingText,
            position_preset: PositionPreset::BottomCenter,
            custom_left: -1.0,
            custom_top: -1.0,
            top_margin_px: 12,
            bottom_margin_px: 88,
            monitor_index: 0,
            exclude_from_capture: false,

            font_family: "Segoe UI Variable Display".into(),
            custom_font_path: None,
            font_size: 32.0,
            font_weight: 700,
            letter_spacing_px: 0.0,
            text_color_hex: "#FFFFFF".into(),
            stroke_color_hex: "#000000".into(),
            stroke_width: 4.8,
            shadow_opacity: 0.72,
            backdrop_opacity: 0.92,
            show_next_line: false,
            show_translation: true,
            show_track_toast: true,
            use_album_accent: false,

            animation_id: "spring_pop_fall".into(),
            orbital_radius_px: 1150.0,
            orbital_angle_deg: 28.0,
            orbital_reverse: false,
            launch_distance_px: 135.0,
            launch_bounce: 0.68,
            fall_softness: 0.72,
            idle_hide_sec: 5.2,
            reduced_motion: false,
            overlay_max_fps: 60,
            enable_wasapi_beat: false,
            hype_mode_enabled: false,
            hype_intensity: 0.85,

            global_offset_sec: 0.0,
            auto_speed_scale: true,
            only_youtube_sources: false,
            pear_api_port: 26538,
            pear_api_token: String::new(),
            enable_whisper_fallback: false,
            whisper_model: "small".into(),
            start_with_windows: false,
            open_studio_on_launch: true,

            track_offsets: HashMap::new(),
            track_animations: HashMap::new(),
        }
    }
}

impl AppSettings {
    pub fn app_data_dir() -> PathBuf {
        let base = BaseDirs::new()
            .map(|b| b.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = base.join("SozAkisiV2");
        let _ = fs::create_dir_all(&dir);
        dir
    }

    pub fn settings_path() -> PathBuf {
        Self::app_data_dir().join("settings.json")
    }

    pub fn db_path() -> PathBuf {
        Self::app_data_dir().join("cache.sqlite")
    }

    pub fn user_fonts_dir() -> PathBuf {
        let dir = Self::app_data_dir().join("fonts");
        let _ = fs::create_dir_all(&dir);
        dir
    }

    pub fn user_animations_dir() -> PathBuf {
        let dir = Self::app_data_dir().join("animations");
        let _ = fs::create_dir_all(&dir);
        dir
    }

    pub fn load() -> Self {
        let path = Self::settings_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            let clean = raw.trim_start_matches('\u{FEFF}');
            if let Ok(parsed) = serde_json::from_str::<Self>(clean) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::settings_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, json).map_err(|e| e.to_string())
    }

    pub fn effective_offset(&self, track_key: &str) -> f64 {
        self.global_offset_sec + self.track_offsets.get(track_key).copied().unwrap_or(0.0)
    }

    pub fn effective_animation_id(&self, track_key: Option<&str>) -> String {
        if let Some(k) = track_key {
            if let Some(custom) = self.track_animations.get(k) {
                if !custom.trim().is_empty() {
                    return custom.clone();
                }
            }
        }
        self.animation_id.clone()
    }
}

pub fn parse_hex_rgb(hex: &str, fallback: [u8; 3]) -> [u8; 3] {
    let cleaned = hex.trim().trim_start_matches('#');
    if cleaned.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&cleaned[0..2], 16),
            u8::from_str_radix(&cleaned[2..4], 16),
            u8::from_str_radix(&cleaned[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    fallback
}
