use sozakisi_core::TrackInfo;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

pub struct GsmtcState {
    pub track: Option<TrackInfo>,
    pub provider_label: String,
    pub is_playing: bool,
    anchor_pos_sec: f64,
    anchor_instant: Instant,
    last_reported_pos_sec: f64,
    last_reported_updated_ticks: i64,
}

impl Default for GsmtcState {
    fn default() -> Self {
        Self {
            track: None,
            provider_label: "Şarkı bekleniyor".into(),
            is_playing: false,
            anchor_pos_sec: 0.0,
            anchor_instant: Instant::now(),
            last_reported_pos_sec: -1.0,
            last_reported_updated_ticks: 0,
        }
    }
}

impl GsmtcState {
    pub fn estimated_position_sec(&self) -> f64 {
        let mut pos = self.anchor_pos_sec;
        if self.is_playing {
            pos += self.anchor_instant.elapsed().as_secs_f64();
        }
        if let Some(t) = &self.track {
            if t.duration_sec > 0.0 && pos > t.duration_sec {
                pos = t.duration_sec;
            }
        }
        pos.max(0.0)
    }
}

pub fn run_gsmtc_loop(only_youtube: Arc<AtomicBool>, state: Arc<RwLock<GsmtcState>>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let manager = loop {
        match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .and_then(|op| op.get())
        {
            Ok(m) => break m,
            Err(_) => std::thread::sleep(Duration::from_secs(2)),
        }
    };

    loop {
        poll_once(&manager, only_youtube.load(Ordering::Relaxed), &state);
        std::thread::sleep(Duration::from_millis(550));
    }
}

fn pick_best_session(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    only_yt: bool,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    let sessions = manager.GetSessions().ok()?;
    let mut best: Option<GlobalSystemMediaTransportControlsSession> = None;
    let mut best_score = i32::MIN;

    for i in 0..sessions.Size().unwrap_or(0) {
        let Ok(s) = sessions.GetAt(i) else { continue };
        let app_id = s
            .SourceAppUserModelId()
            .map(|h| h.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let priority = app_priority(&app_id);
        if only_yt && priority < 10 {
            continue;
        }
        let playing = s
            .GetPlaybackInfo()
            .and_then(|p| p.PlaybackStatus())
            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false);
        let score = if playing { 100 } else { 0 } + priority;
        if score > best_score {
            best_score = score;
            best = Some(s);
        }
    }
    best
}

fn app_priority(app_id: &str) -> i32 {
    if app_id.contains("youtube") || app_id.contains("pear") || app_id.contains("th-ch") {
        50
    } else if ["chrome", "msedge", "brave", "firefox", "opera"]
        .iter()
        .any(|k| app_id.contains(k))
    {
        25
    } else {
        1
    }
}

fn format_source_label(app_id: &str) -> String {
    let low = app_id.to_lowercase();
    if low.contains("youtube") || low.contains("pear") || low.contains("th-ch") {
        "YouTube Music (Windows Medya)".into()
    } else if low.contains("chrome") {
        "Chrome (Windows Medya)".into()
    } else if low.contains("msedge") {
        "Edge (Windows Medya)".into()
    } else if low.contains("brave") {
        "Brave (Windows Medya)".into()
    } else if low.contains("firefox") {
        "Firefox (Windows Medya)".into()
    } else if low.contains("spotify") {
        "Spotify (Windows Medya)".into()
    } else {
        "Windows Medya (GSMTC)".into()
    }
}

fn poll_once(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    only_yt: bool,
    state: &Arc<RwLock<GsmtcState>>,
) {
    let Some(session) = pick_best_session(manager, only_yt) else {
        let mut g = state.write().unwrap();
        g.track = None;
        g.is_playing = false;
        g.provider_label = "Şarkı bekleniyor".into();
        return;
    };

    let app_id = session
        .SourceAppUserModelId()
        .map(|h| h.to_string_lossy())
        .unwrap_or_default();
    let is_playing = session
        .GetPlaybackInfo()
        .and_then(|p| p.PlaybackStatus())
        .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);

    let Ok(timeline) = session.GetTimelineProperties() else { return };
    let Ok(props) = session.TryGetMediaPropertiesAsync().and_then(|o| o.get()) else {
        return;
    };

    let title = props.Title().map(|h| h.to_string_lossy().trim().to_string()).unwrap_or_default();
    let artist = props.Artist().map(|h| h.to_string_lossy().trim().to_string()).unwrap_or_default();
    let album = props.AlbumTitle().map(|h| h.to_string_lossy().trim().to_string()).unwrap_or_default();

    let start_ticks = timeline.StartTime().map(|t| t.Duration).unwrap_or(0);
    let end_ticks = timeline.EndTime().map(|t| t.Duration).unwrap_or(0);
    let pos_ticks = timeline.Position().map(|t| t.Duration).unwrap_or(0);
    let updated_ticks = timeline.LastUpdatedTime().map(|d| d.UniversalTime).unwrap_or(0);

    let dur_sec = ((end_ticks - start_ticks).max(0) as f64) / 10_000_000.0;
    let reported_pos = ((pos_ticks - start_ticks).max(0) as f64) / 10_000_000.0;

    // Calibrate position with UTC delta if LastUpdatedTime is sane (after year 2020)
    // WinRT DateTime UniversalTime is 100ns ticks since 1601-01-01 UTC
    let now_unix_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let now_win_secs = now_unix_secs + 11_644_473_600.0;
    let updated_win_secs = (updated_ticks as f64) / 10_000_000.0;
    let valid_updated = updated_win_secs > 13_222_000_000.0 && updated_win_secs <= now_win_secs + 60.0;

    let mut calibrated_pos = reported_pos;
    if is_playing && valid_updated {
        let delta = now_win_secs - updated_win_secs;
        if (0.0..=900.0).contains(&delta) {
            calibrated_pos = reported_pos + delta;
        }
    }

    let mut g = state.write().unwrap();
    let track_changed = match &g.track {
        None => !title.is_empty(),
        Some(prev) => !prev.title.eq_ignore_ascii_case(&title) || !prev.artist.eq_ignore_ascii_case(&artist),
    };

    let local_est = g.estimated_position_sec();
    let timeline_moved = (reported_pos - g.last_reported_pos_sec).abs() > 0.2
        || updated_ticks != g.last_reported_updated_ticks;
    let big_drift = (calibrated_pos - local_est).abs() > 0.85;
    let play_changed = is_playing != g.is_playing;

    if track_changed {
        g.anchor_pos_sec = if dur_sec > 0.0 && calibrated_pos > dur_sec { 0.0 } else { calibrated_pos };
        g.anchor_instant = Instant::now();
        g.last_reported_pos_sec = reported_pos;
        g.last_reported_updated_ticks = updated_ticks;
    } else if play_changed || (timeline_moved && big_drift) || !is_playing {
        g.anchor_pos_sec = if is_playing { calibrated_pos } else { reported_pos };
        g.anchor_instant = Instant::now();
        g.last_reported_pos_sec = reported_pos;
        g.last_reported_updated_ticks = updated_ticks;
    }

    g.is_playing = is_playing;
    g.provider_label = format_source_label(&app_id);
    g.track = if title.is_empty() {
        None
    } else {
        Some(TrackInfo {
            title,
            artist,
            album,
            video_id: None,
            source_app_id: app_id,
            provider_name: "GSMTC".into(),
            duration_sec: dur_sec,
            thumbnail_bytes: None,
            accent_rgb: [0xFF, 0x3B, 0x47],
        })
    };
}

pub fn send_toggle_play_pause() {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    if let Ok(m) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|o| o.get()) {
        if let Some(s) = pick_best_session(&m, false) {
            let _ = s.TryTogglePlayPauseAsync();
        }
    }
}

pub fn send_next() {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    if let Ok(m) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|o| o.get()) {
        if let Some(s) = pick_best_session(&m, false) {
            let _ = s.TrySkipNextAsync();
        }
    }
}

pub fn send_previous() {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    if let Ok(m) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|o| o.get()) {
        if let Some(s) = pick_best_session(&m, false) {
            let _ = s.TrySkipPreviousAsync();
        }
    }
}
