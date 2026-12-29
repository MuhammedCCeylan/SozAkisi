pub mod beat;
pub mod gsmtc;
pub mod pear;

use sozakisi_core::{MediaSnapshot, TrackInfo};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

#[derive(Clone)]
pub struct MediaController {
    pear_port: Arc<AtomicU16>,
    pear_token: Arc<RwLock<String>>,
    only_youtube: Arc<AtomicBool>,
    beat_enabled: Arc<AtomicBool>,
    snapshot: Arc<RwLock<MediaSnapshot>>,
}

impl MediaController {
    pub fn start(
        pear_port: u16,
        pear_token: String,
        only_youtube: bool,
        beat_enabled: bool,
    ) -> Self {
        let ctrl = Self {
            pear_port: Arc::new(AtomicU16::new(pear_port)),
            pear_token: Arc::new(RwLock::new(pear_token)),
            only_youtube: Arc::new(AtomicBool::new(only_youtube)),
            beat_enabled: Arc::new(AtomicBool::new(beat_enabled)),
            snapshot: Arc::new(RwLock::new(MediaSnapshot::default())),
        };

        let pear_state = Arc::new(RwLock::new(pear::PearState::default()));
        let gsmtc_state = Arc::new(RwLock::new(gsmtc::GsmtcState::default()));
        let audio_signals = beat::AudioSignals::new();

        // Spawn Pear Desktop WebSocket probe/client
        {
            let p_state = pear_state.clone();
            let port = ctrl.pear_port.clone();
            let token = ctrl.pear_token.clone();
            tokio::spawn(async move {
                pear::run_pear_loop(port, token, p_state).await;
            });
        }

        // Spawn dedicated GSMTC WinRT polling thread (MTA apartment)
        {
            let g_state = gsmtc_state.clone();
            let only_yt = ctrl.only_youtube.clone();
            std::thread::Builder::new()
                .name("sozakisi-gsmtc".into())
                .spawn(move || {
                    gsmtc::run_gsmtc_loop(only_yt, g_state);
                })
                .expect("GSMTC thread");
        }

        // Spawn optional WASAPI loopback beat/drop energy thread
        {
            let enabled = ctrl.beat_enabled.clone();
            let sigs = audio_signals.clone();
            std::thread::Builder::new()
                .name("sozakisi-beat".into())
                .spawn(move || {
                    beat::run_beat_loop(enabled, sigs);
                })
                .expect("WASAPI beat thread");
        }

        // Coordinator merger loop (~35Hz smooth position + audio reactivity)
        {
            let snap_out = ctrl.snapshot.clone();
            let p_state = pear_state;
            let g_state = gsmtc_state;
            let sigs = audio_signals;
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_millis(28));
                loop {
                    interval.tick().await;
                    let (energy, hit, hype) = sigs.read();

                    let (pear_conn, pear_reach, pear_auth, pear_track, pear_pos, pear_play) = {
                        let p = p_state.read().unwrap();
                        (
                            p.connected,
                            p.reachable,
                            p.needs_auth,
                            p.track.clone(),
                            p.estimated_position_sec(),
                            p.is_playing,
                        )
                    };

                    let merged = if pear_conn && pear_track.is_some() {
                        MediaSnapshot {
                            track: pear_track,
                            position_sec: pear_pos,
                            is_playing: pear_play,
                            provider_label: "YouTube Music (Pear API • Canlı)".into(),
                            pear_connected: true,
                            pear_reachable: pear_reach,
                            pear_needs_auth: pear_auth,
                            beat_energy: energy,
                            beat_hit: hit,
                            hype_level: hype,
                        }
                    } else {
                        let g = g_state.read().unwrap();
                        MediaSnapshot {
                            track: g.track.clone(),
                            position_sec: g.estimated_position_sec(),
                            is_playing: g.is_playing,
                            provider_label: g.provider_label.clone(),
                            pear_connected: pear_conn,
                            pear_reachable: pear_reach,
                            pear_needs_auth: pear_auth,
                            beat_energy: energy,
                            beat_hit: hit,
                            hype_level: hype,
                        }
                    };

                    *snap_out.write().unwrap() = merged;
                }
            });
        }

        ctrl
    }

    pub fn update_config(&self, pear_port: u16, pear_token: String, only_yt: bool, beat: bool) {
        self.pear_port.store(pear_port, Ordering::Relaxed);
        *self.pear_token.write().unwrap() = pear_token;
        self.only_youtube.store(only_yt, Ordering::Relaxed);
        self.beat_enabled.store(beat, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> MediaSnapshot {
        self.snapshot.read().unwrap().clone()
    }

    pub fn toggle_play_pause(&self) {
        let port = self.pear_port.load(Ordering::Relaxed);
        let token = self.pear_token.read().unwrap().clone();
        let use_pear = self.snapshot.read().unwrap().pear_connected;
        if use_pear {
            tokio::spawn(async move { pear::post_action(port, &token, "toggle-play").await });
        } else {
            std::thread::spawn(gsmtc::send_toggle_play_pause);
        }
    }

    pub fn next_track(&self) {
        let port = self.pear_port.load(Ordering::Relaxed);
        let token = self.pear_token.read().unwrap().clone();
        let use_pear = self.snapshot.read().unwrap().pear_connected;
        if use_pear {
            tokio::spawn(async move { pear::post_action(port, &token, "next").await });
        } else {
            std::thread::spawn(gsmtc::send_next);
        }
    }

    pub fn prev_track(&self) {
        let port = self.pear_port.load(Ordering::Relaxed);
        let token = self.pear_token.read().unwrap().clone();
        let use_pear = self.snapshot.read().unwrap().pear_connected;
        if use_pear {
            tokio::spawn(async move { pear::post_action(port, &token, "previous").await });
        } else {
            std::thread::spawn(gsmtc::send_previous);
        }
    }

    pub async fn authorize_pear(&self) -> Result<String, String> {
        let port = self.pear_port.load(Ordering::Relaxed);
        let tok = pear::request_auth_token(port).await?;
        *self.pear_token.write().unwrap() = tok.clone();
        Ok(tok)
    }

    pub fn current_track(&self) -> Option<TrackInfo> {
        self.snapshot.read().unwrap().track.clone()
    }
}
