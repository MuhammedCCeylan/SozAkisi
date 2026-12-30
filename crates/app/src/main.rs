#![windows_subsystem = "windows"]

mod font_loader;
mod overlay;
mod renderer;
mod state;
mod studio;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use sozakisi_core::AppSettings;
use sozakisi_lyrics::LyricsEngine;
use sozakisi_media::MediaController;
use state::{locate_assets_dir, DisplayLyricCommand, SharedState};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::ERROR_ALREADY_EXISTS;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

fn main() {
    // Write every panic message to %LOCALAPPDATA%\SozAkisiV2\crash.log so nothing ever vanishes silently
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current().name().unwrap_or("unknown").to_string();
        let bt = std::backtrace::Backtrace::force_capture();
        state::log_line(&format!("PANIC [{thread}]: {info}\n{bt}"));
        let crash_path = AppSettings::app_data_dir().join("crash.log");
        let _ = std::fs::write(&crash_path, format!("PANIC [{thread}]: {info}\n{bt}"));
    }));

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _mutex = CreateMutexW(None, true, w!("Local\\SozAkisiV2_SingleInstance"));
        if windows::Win32::Foundation::GetLastError() == ERROR_ALREADY_EXISTS {
            // Signal the already-running instance to show its Studio window instead of silently exiting!
            if let Ok(hwnd) = windows::Win32::UI::WindowsAndMessaging::FindWindowW(w!("SozAkisiV2Overlay"), None) {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    hwnd,
                    overlay::WM_SHOW_STUDIO,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
            return;
        }
    }
    state::log_line(&format!("SözAkışı v{} başlatıldı", env!("CARGO_PKG_VERSION")));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Tokio başlatılamadı");
    let _guard = rt.enter();

    let settings = AppSettings::load();
    let assets_dir = locate_assets_dir();
    let lyrics = Arc::new(LyricsEngine::open().expect("Söz motoru başlatılamadı"));
    let media = MediaController::start(
        settings.pear_api_port,
        settings.pear_api_token.clone(),
        settings.only_youtube_sources,
        settings.hype_mode_enabled,
    );
    let state = SharedState::new(settings.clone(), media, lyrics, assets_dir.clone());
    state.sync_beat_capture();

    // Live file watcher for drop-in fonts and custom JSON animations
    let _watcher = spawn_hot_reload_watcher(state.clone(), assets_dir);

    // Background async lyrics sync coordinator (generation-guarded against stale responses)
    {
        let st = state.clone();
        rt.spawn(async move {
            run_sync_coordinator(st).await;
        });
    }

    // Studio launcher watcher thread (so closing Studio frees its GPU/UI memory!)
    let args: Vec<String> = std::env::args().collect();
    let start_in_tray = args.iter().any(|a| a.eq_ignore_ascii_case("--tray"));
    if !start_in_tray && settings.open_studio_on_launch {
        state.open_studio_flag.store(true, Ordering::Release);
    }
    {
        let st = state.clone();
        let rt_handle = rt.handle().clone();
        std::thread::Builder::new()
            .name("sozakisi-studio-spawner".into())
            .spawn(move || {
                while !st.quit_flag.load(Ordering::Acquire) {
                    if st.open_studio_flag.swap(false, Ordering::AcqRel) {
                        st.studio_visible.store(true, Ordering::Release);
                        if !st.studio_alive.load(Ordering::Acquire) {
                            let s2 = st.clone();
                            let h2 = rt_handle.clone();
                            let _ = std::thread::Builder::new()
                                .name("sozakisi-studio".into())
                                .spawn(move || studio::run_studio_window(s2, h2));
                        } else {
                            let _ = overlay::try_show_studio_win32(&st);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
            })
            .expect("Studio watcher thread");
    }

    // Main thread owns the Win32 + DirectComposition 144Hz overlay, global hotkeys, and tray
    overlay::run_overlay_loop(state);
}

fn spawn_hot_reload_watcher(state: SharedState, assets_dir: std::path::PathBuf) -> Option<RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |res: Result<notify::Event, notify::Error>| {
        let Ok(ev) = res else { return };
        let affects_fonts = ev.paths.iter().any(|p| {
            matches!(
                p.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
                Some("ttf" | "otf" | "ttc")
            )
        });
        let affects_anim = ev.paths.iter().any(|p| {
            p.extension().and_then(|e| e.to_str()).map(|s| s.eq_ignore_ascii_case("json")).unwrap_or(false)
        });
        if affects_fonts {
            state.fonts_rev.fetch_add(1, Ordering::Release);
        }
        if affects_anim {
            state.reload_presets();
        }
    })
    .ok()?;

    for dir in [
        AppSettings::user_fonts_dir(),
        AppSettings::user_animations_dir(),
        assets_dir.join("fonts"),
        assets_dir.join("animations"),
    ] {
        let _ = std::fs::create_dir_all(&dir);
        let _ = watcher.watch(&dir, RecursiveMode::NonRecursive);
    }
    Some(watcher)
}

async fn run_sync_coordinator(state: SharedState) {
    let mut interval = tokio::time::interval(Duration::from_millis(45));
    let mut last_track_key = String::new();
    let mut active_gen = 0u64;
    let mut last_line_idx: isize = -1;
    let mut cmd_seq = 0u64;
    let mut intro_toast_shown = false;

    loop {
        interval.tick().await;
        if state.quit_flag.load(Ordering::Acquire) {
            break;
        }
        let snap = state.snapshot();
        let Some(track) = snap.track else {
            if !last_track_key.is_empty() {
                last_track_key.clear();
                last_line_idx = -1;
                *state.current_doc.write().unwrap() = None;
                *state.lyrics_status.write().unwrap() = "Şarkı bekleniyor".into();
                state.push_dismiss();
            }
            continue;
        };

        let key = track.track_key();
        if key != last_track_key {
            last_track_key = key.clone();
            last_line_idx = -1;
            active_gen += 1;
            intro_toast_shown = false;
            state.sync_beat_capture();
            *state.current_doc.write().unwrap() = None;
            *state.lyrics_status.write().unwrap() = "6 katmanlı söz aranıyor...".into();
            state.push_dismiss();

            let show_toast = state.settings.read().unwrap().show_track_toast;
            if snap.is_playing && show_toast {
                intro_toast_shown = true;
                cmd_seq += 1;
                *state.active_command.write().unwrap() = Some(DisplayLyricCommand {
                    seq: cmd_seq,
                    line_key: format!("toast:{key}"),
                    text: format!("{} — {}", track.artist, track.title),
                    next_line: None,
                    translation: None,
                    hold_sec: 2.8,
                    word_spans: Vec::new(),
                    is_toast: true,
                });
            }

            let st = state.clone();
            let track_clone = track.clone();
            let my_gen = active_gen;
            let auto_scale = st.settings.read().unwrap().auto_speed_scale;
            tokio::spawn(async move {
                let doc = st.lyrics.fetch_for_track(&track_clone, auto_scale).await;
                if st.snapshot().track.map(|t| t.track_key()).as_deref() != Some(track_clone.track_key().as_str()) {
                    return; // Stale guard!
                }
                let _ = my_gen;
                match doc {
                    Some(d) => {
                        let status = if d.is_instrumental {
                            format!("Enstrümantal ({})", d.source)
                        } else {
                            let speed_note = if (d.speed_ratio - 1.0).abs() >= 0.045 {
                                format!(" • {:.2}× ölçekli", d.speed_ratio)
                            } else {
                                String::new()
                            };
                            format!("{} • {} satır{}", d.source, d.display_line_count(), speed_note)
                        };
                        *st.lyrics_status.write().unwrap() = status;
                        *st.current_doc.write().unwrap() = Some(d);
                    }
                    None => {
                        *st.lyrics_status.write().unwrap() = "Bulunamadı — Elle ara / Whisper".into();
                    }
                }
            });
            continue;
        }

        if !snap.is_playing {
            if last_line_idx != -2 {
                last_line_idx = -2;
                state.push_dismiss();
            }
            continue;
        }

        let doc_opt = state.current_doc.read().unwrap().clone();
        let Some(doc) = doc_opt else {
            let _ = intro_toast_shown;
            continue;
        };
        if !doc.has_displayable_lines() {
            continue;
        }

        let settings = state.settings.read().unwrap().clone();
        let eff_sec = snap.position_sec + settings.effective_offset(&key) + doc.lrc_offset_sec;

        let mut idx: isize = -1;
        for (i, line) in doc.lines.iter().enumerate() {
            if line.timestamp_sec <= eff_sec {
                idx = i as isize;
            } else {
                break;
            }
        }

        if idx < 0 {
            if last_line_idx != -1 {
                last_line_idx = -1;
                state.push_dismiss();
            }
            continue;
        }
        if idx == last_line_idx {
            continue;
        }
        last_line_idx = idx;

        let active = &doc.lines[idx as usize];
        if active.text.trim().is_empty() {
            state.push_dismiss();
            continue;
        }

        let mut hold_sec = settings.idle_hide_sec as f32;
        let mut next_line = None;
        if let Some(next) = doc.lines.get(idx as usize + 1) {
            let gap = (next.timestamp_sec - active.timestamp_sec) as f32;
            if gap > 0.3 {
                hold_sec = gap;
            }
            if !next.text.trim().is_empty() && gap <= 10.0 {
                next_line = Some(next.text.clone());
            }
        }

        let line_dur = (hold_sec as f64).max(0.5);
        let word_spans: Vec<(usize, usize, f32, f32)> = active
            .words
            .iter()
            .map(|w| {
                let sf = ((w.start_sec - active.timestamp_sec) / line_dur).clamp(0.0, 0.96) as f32;
                let ef = ((w.end_sec - active.timestamp_sec) / line_dur).clamp((sf as f64 + 0.02).min(1.0), 1.0) as f32;
                (w.char_start, w.char_end, sf, ef)
            })
            .collect();

        cmd_seq += 1;
        *state.active_command.write().unwrap() = Some(DisplayLyricCommand {
            seq: cmd_seq,
            line_key: format!("{key}:{idx}:{:.0}", active.timestamp_sec * 1000.0),
            text: active.text.clone(),
            next_line,
            translation: active.translation.clone(),
            hold_sec,
            word_spans,
            is_toast: false,
        });
    }
}
