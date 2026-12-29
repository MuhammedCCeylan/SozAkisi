use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub video_id: Option<String>,
    pub source_app_id: String,
    pub provider_name: String,
    pub duration_sec: f64,
    pub thumbnail_bytes: Option<Vec<u8>>,
    pub accent_rgb: [u8; 3],
}

impl TrackInfo {
    pub fn empty() -> Self {
        Self {
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            video_id: None,
            source_app_id: String::new(),
            provider_name: "Bekleniyor".into(),
            duration_sec: 0.0,
            thumbnail_bytes: None,
            accent_rgb: [0xFF, 0x3B, 0x47],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.title.trim().is_empty()
    }

    pub fn track_key(&self) -> String {
        if let Some(vid) = &self.video_id {
            if !vid.trim().is_empty() {
                return format!("yt:{}", vid.trim());
            }
        }
        format!(
            "{}|{}",
            self.artist.trim().to_lowercase(),
            self.title.trim().to_lowercase()
        )
    }

    pub fn is_same_track(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (&self.video_id, &other.video_id) {
            if !a.is_empty() && !b.is_empty() {
                return a.eq_ignore_ascii_case(b);
            }
        }
        self.title.trim().eq_ignore_ascii_case(other.title.trim())
            && self.artist.trim().eq_ignore_ascii_case(other.artist.trim())
    }

    pub fn is_youtube_or_browser(&self) -> bool {
        let s = self.source_app_id.to_lowercase();
        let p = self.provider_name.to_lowercase();
        ["youtube", "pear", "th-ch", "chrome", "msedge", "brave", "firefox", "opera"]
            .iter()
            .any(|k| s.contains(k) || p.contains(k))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WordTiming {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    pub char_start: usize,
    pub char_end: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LyricLine {
    pub timestamp_sec: f64,
    pub end_sec: Option<f64>,
    pub text: String,
    #[serde(default)]
    pub translation: Option<String>,
    #[serde(default)]
    pub words: Vec<WordTiming>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LyricDocument {
    pub track_key: String,
    pub track_name: String,
    pub artist_name: String,
    pub album_name: String,
    pub duration_sec: f64,
    pub source: String,
    pub is_synced: bool,
    pub has_word_sync: bool,
    pub is_instrumental: bool,
    pub is_user_custom: bool,
    pub lrc_offset_sec: f64,
    pub speed_ratio: f64,
    pub raw_content: String,
    pub lines: Vec<LyricLine>,
}

impl LyricDocument {
    pub fn has_displayable_lines(&self) -> bool {
        self.lines.iter().any(|l| !l.text.trim().is_empty())
    }

    pub fn display_line_count(&self) -> usize {
        self.lines.iter().filter(|l| !l.text.trim().is_empty()).count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricSearchResult {
    pub id: String,
    pub provider: String,
    pub track_name: String,
    pub artist_name: String,
    pub album_name: String,
    pub duration_sec: f64,
    pub is_synced: bool,
    pub has_word_sync: bool,
    pub is_instrumental: bool,
    pub synced_raw: Option<String>,
    pub plain_raw: Option<String>,
    pub translation_raw: Option<String>,
    pub score: f64,
    pub corruption_warning: bool,
}

impl LyricSearchResult {
    pub fn badge(&self) -> &'static str {
        if self.is_instrumental {
            "Enstrümantal"
        } else if self.has_word_sync {
            "Kelime Senkron"
        } else if self.is_synced {
            "Senkronize"
        } else {
            "Düz metin"
        }
    }

    pub fn format_duration(&self) -> String {
        if self.duration_sec <= 0.0 {
            "--:--".into()
        } else {
            let secs = self.duration_sec.round() as u64;
            format!("{}:{:02}", secs / 60, secs % 60)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaSnapshot {
    pub track: Option<TrackInfo>,
    pub position_sec: f64,
    pub is_playing: bool,
    pub provider_label: String,
    pub pear_connected: bool,
    pub pear_reachable: bool,
    pub pear_needs_auth: bool,
    pub beat_energy: f32,
    pub beat_hit: f32,
    pub hype_level: f32,
}

impl Default for MediaSnapshot {
    fn default() -> Self {
        Self {
            track: None,
            position_sec: 0.0,
            is_playing: false,
            provider_label: "Şarkı bekleniyor".into(),
            pear_connected: false,
            pear_reachable: false,
            pear_needs_auth: false,
            beat_energy: 0.0,
            beat_hit: 0.0,
            hype_level: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderHealth {
    pub name: String,
    pub ok: bool,
    pub last_latency_ms: u32,
    pub cooldown_remaining_sec: u32,
    pub note: String,
}
