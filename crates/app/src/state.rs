use sozakisi_anim::{builtin_presets, load_presets_merging_dirs, AnimationPreset};
use sozakisi_core::{AppSettings, LyricDocument, LyricSearchResult, MediaSnapshot, ProviderHealth};
use sozakisi_lyrics::LyricsEngine;
use sozakisi_media::MediaController;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct DisplayLyricCommand {
    pub seq: u64,
    pub line_key: String,
    pub text: String,
    pub next_line: Option<String>,
    pub translation: Option<String>,
    pub hold_sec: f32,
    pub word_spans: Vec<(usize, usize, f32, f32)>,
    pub is_toast: bool,
}

#[derive(Clone)]
pub struct SharedState {
    pub settings: Arc<RwLock<AppSettings>>,
    pub settings_rev: Arc<AtomicU64>,
    pub presets: Arc<RwLock<Vec<AnimationPreset>>>,
    pub custom_fonts: Arc<RwLock<Vec<FontEntry>>>,
    pub fonts_rev: Arc<AtomicU64>,
    pub media: MediaController,
    pub lyrics: Arc<LyricsEngine>,
    pub current_doc: Arc<RwLock<Option<LyricDocument>>>,
    pub lyrics_status: Arc<RwLock<String>>,
    pub search_results: Arc<RwLock<Vec<LyricSearchResult>>>,
    pub search_status: Arc<RwLock<String>>,
    pub active_command: Arc<RwLock<Option<DisplayLyricCommand>>>,
    pub dismiss_seq: Arc<AtomicU64>,
    pub demo_seq: Arc<AtomicU64>,
    pub fps_estimate: Arc<AtomicU32>,
    pub open_studio_flag: Arc<AtomicBool>,
    pub studio_visible: Arc<AtomicBool>,
    pub studio_alive: Arc<AtomicBool>,
    pub studio_hwnd: Arc<AtomicIsize>,
    pub quit_flag: Arc<AtomicBool>,
    pub toast_notice: Arc<RwLock<Option<(String, Instant)>>>,
    pub assets_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct FontEntry {
    pub family_name: String,
    pub file_path: PathBuf,
}

impl SharedState {
    pub fn new(
        settings: AppSettings,
        media: MediaController,
        lyrics: Arc<LyricsEngine>,
        assets_dir: PathBuf,
    ) -> Self {
        let user_anim = AppSettings::user_animations_dir();
        let bundled_anim = assets_dir.join("animations");
        let presets = load_presets_merging_dirs(&[bundled_anim.as_path(), user_anim.as_path()]);
        let presets = if presets.is_empty() { builtin_presets() } else { presets };

        Self {
            settings: Arc::new(RwLock::new(settings)),
            settings_rev: Arc::new(AtomicU64::new(1)),
            presets: Arc::new(RwLock::new(presets)),
            custom_fonts: Arc::new(RwLock::new(Vec::new())),
            fonts_rev: Arc::new(AtomicU64::new(1)),
            media,
            lyrics,
            current_doc: Arc::new(RwLock::new(None)),
            lyrics_status: Arc::new(RwLock::new("Şarkı bekleniyor".into())),
            search_results: Arc::new(RwLock::new(Vec::new())),
            search_status: Arc::new(RwLock::new(String::new())),
            active_command: Arc::new(RwLock::new(None)),
            dismiss_seq: Arc::new(AtomicU64::new(0)),
            demo_seq: Arc::new(AtomicU64::new(0)),
            fps_estimate: Arc::new(AtomicU32::new(0)),
            open_studio_flag: Arc::new(AtomicBool::new(false)),
            studio_visible: Arc::new(AtomicBool::new(false)),
            studio_alive: Arc::new(AtomicBool::new(false)),
            studio_hwnd: Arc::new(AtomicIsize::new(0)),
            quit_flag: Arc::new(AtomicBool::new(false)),
            toast_notice: Arc::new(RwLock::new(None)),
            assets_dir,
        }
    }

    pub fn update_settings(&self, f: impl FnOnce(&mut AppSettings)) {
        let (pear_port, pear_tok, only_yt, start_win) = {
            let mut s = self.settings.write().unwrap();
            f(&mut s);
            let _ = s.save();
            (
                s.pear_api_port,
                s.pear_api_token.clone(),
                s.only_youtube_sources,
                s.start_with_windows,
            )
        };
        let beat = self.needs_beat_capture();
        self.media.update_config(pear_port, pear_tok, only_yt, beat);
        set_windows_startup(start_win);
        self.settings_rev.fetch_add(1, Ordering::Release);
    }

    pub fn needs_beat_capture(&self) -> bool {
        let hype = self.settings.read().unwrap().hype_mode_enabled;
        if hype {
            return true;
        }
        let want_beat = self.settings.read().unwrap().enable_wasapi_beat;
        if !want_beat {
            return false;
        }
        let track_key = self.media.current_track().map(|t| t.track_key());
        let eff_id = self
            .settings
            .read()
            .unwrap()
            .effective_animation_id(track_key.as_deref());
        let list = self.presets.read().unwrap();
        list.iter()
            .find(|p| p.id == eff_id)
            .or_else(|| list.first())
            .map(|p| p.mode == sozakisi_anim::MotionMode::BassBounce)
            .unwrap_or(false)
    }

    pub fn sync_beat_capture(&self) {
        let (pear_port, pear_tok, only_yt) = {
            let s = self.settings.read().unwrap();
            (s.pear_api_port, s.pear_api_token.clone(), s.only_youtube_sources)
        };
        self.media
            .update_config(pear_port, pear_tok, only_yt, self.needs_beat_capture());
    }

    pub fn reload_presets(&self) {
        let user_anim = AppSettings::user_animations_dir();
        let bundled_anim = self.assets_dir.join("animations");
        let list = load_presets_merging_dirs(&[bundled_anim.as_path(), user_anim.as_path()]);
        *self.presets.write().unwrap() = list;
        self.sync_beat_capture();
        self.settings_rev.fetch_add(1, Ordering::Release);
    }

    pub fn active_preset(&self, track_key: Option<&str>) -> AnimationPreset {
        let id = self.settings.read().unwrap().effective_animation_id(track_key);
        let list = self.presets.read().unwrap();
        list.iter()
            .find(|p| p.id == id)
            .cloned()
            .or_else(|| list.first().cloned())
            .unwrap_or_default()
    }

    pub fn cycle_animation(&self, dir: i32) -> String {
        let list = self.presets.read().unwrap().clone();
        if list.is_empty() {
            return String::new();
        }
        let cur_id = self.settings.read().unwrap().animation_id.clone();
        let cur_idx = list.iter().position(|p| p.id == cur_id).unwrap_or(0) as i32;
        let next_idx = (cur_idx + dir).rem_euclid(list.len() as i32) as usize;
        let next = &list[next_idx];
        let next_id = next.id.clone();
        let next_name = next.name.clone();
        self.update_settings(|s| s.animation_id = next_id);
        self.push_demo();
        self.notify(&format!("Animasyon: {next_name}"));
        next_name
    }

    pub fn push_demo(&self) {
        self.demo_seq.fetch_add(1, Ordering::Release);
    }

    pub fn push_dismiss(&self) {
        self.dismiss_seq.fetch_add(1, Ordering::Release);
    }

    pub fn notify(&self, msg: &str) {
        *self.toast_notice.write().unwrap() = Some((msg.to_string(), Instant::now()));
    }

    pub fn snapshot(&self) -> MediaSnapshot {
        self.media.snapshot()
    }

    pub fn health(&self) -> Vec<ProviderHealth> {
        self.lyrics.health_snapshot()
    }
}

pub fn locate_assets_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p1 = dir.join("assets");
            if p1.exists() {
                return p1;
            }
            // During `cargo run` from target/release
            if let Some(p2) = dir.parent().and_then(|d| d.parent()).map(|d| d.join("assets")) {
                if p2.exists() {
                    return p2;
                }
            }
        }
    }
    let cwd = PathBuf::from("assets");
    if cwd.exists() {
        return cwd;
    }
    AppSettings::app_data_dir()
}

pub fn log_line(msg: &str) {
    use std::io::Write;
    let path = AppSettings::app_data_dir().join("sozakisi.log");
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

pub fn set_windows_startup(enable: bool) {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let val_name: Vec<u16> = "SozAkisiV2\0".encode_utf16().collect();

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_ok()
        {
            if enable {
                if let Ok(exe) = std::env::current_exe() {
                    let cmd = format!("\"{}\" --tray\0", exe.display());
                    let wide: Vec<u16> = cmd.encode_utf16().collect();
                    let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                    let _ = RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_SZ, Some(bytes));
                }
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            }
            let _ = RegCloseKey(hkey);
        }
    }
}
