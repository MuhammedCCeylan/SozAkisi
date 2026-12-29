use futures_util::StreamExt;
use serde_json::Value;
use sozakisi_core::TrackInfo;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

pub struct PearState {
    pub reachable: bool,
    pub connected: bool,
    pub needs_auth: bool,
    pub track: Option<TrackInfo>,
    pub is_playing: bool,
    anchor_pos_sec: f64,
    anchor_instant: Instant,
}

impl Default for PearState {
    fn default() -> Self {
        Self {
            reachable: false,
            connected: false,
            needs_auth: false,
            track: None,
            is_playing: false,
            anchor_pos_sec: 0.0,
            anchor_instant: Instant::now(),
        }
    }
}

impl PearState {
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

pub async fn run_pear_loop(
    port: Arc<AtomicU16>,
    token: Arc<RwLock<String>>,
    state: Arc<RwLock<PearState>>,
) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(900))
        .build()
        .unwrap();

    loop {
        let p = port.load(Ordering::Relaxed);
        let tok = token.read().unwrap().clone();
        let probe_url = format!("http://127.0.0.1:{p}/api/v1/song");
        let mut req = client.get(&probe_url);
        if !tok.is_empty() {
            req = req.bearer_auth(&tok);
        }

        match req.send().await {
            Ok(resp) => {
                let code = resp.status().as_u16();
                if code == 401 || code == 403 {
                    {
                        let mut st = state.write().unwrap();
                        st.reachable = true;
                        st.needs_auth = true;
                        st.connected = false;
                    }
                    tokio::time::sleep(Duration::from_secs(4)).await;
                    continue;
                }
                {
                    let mut st = state.write().unwrap();
                    st.reachable = true;
                    st.needs_auth = false;
                }
                if code == 200 {
                    if let Ok(val) = resp.json::<Value>().await {
                        apply_song_value(&val, None, None, &state);
                    }
                }
                let ws_url = if tok.is_empty() {
                    format!("ws://127.0.0.1:{p}/api/v1/ws")
                } else {
                    format!("ws://127.0.0.1:{p}/api/v1/ws?token={tok}")
                };
                if let Ok((ws_stream, _)) = tokio_tungstenite::connect_async(&ws_url).await {
                    state.write().unwrap().connected = true;
                    let (_, mut read) = ws_stream.split();
                    while let Some(msg) = read.next().await {
                        match msg {
                            Ok(Message::Text(txt)) => {
                                if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                                    handle_ws_msg(&v, &state);
                                }
                            }
                            Ok(Message::Close(_)) | Err(_) => break,
                            _ => {}
                        }
                    }
                    state.write().unwrap().connected = false;
                }
            }
            Err(_) => {
                let mut st = state.write().unwrap();
                st.reachable = false;
                st.connected = false;
                st.needs_auth = false;
                st.track = None;
            }
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

fn handle_ws_msg(v: &Value, state: &Arc<RwLock<PearState>>) {
    let typ = v.get("type").and_then(Value::as_str).unwrap_or("");
    match typ {
        "PLAYER_INFO" => {
            let playing = v.get("isPlaying").and_then(Value::as_bool);
            let pos = v.get("position").and_then(Value::as_f64);
            if let Some(song) = v.get("song") {
                apply_song_value(song, playing, pos, state);
            }
        }
        "VIDEO_CHANGED" => {
            let pos = v.get("position").and_then(Value::as_f64).or(Some(0.0));
            if let Some(song) = v.get("song") {
                apply_song_value(song, Some(true), pos, state);
            }
        }
        "PLAYER_STATE_CHANGED" => {
            let mut st = state.write().unwrap();
            st.is_playing = v.get("isPlaying").and_then(Value::as_bool).unwrap_or(st.is_playing);
            if let Some(pos) = v.get("position").and_then(Value::as_f64) {
                st.anchor_pos_sec = pos.max(0.0);
            }
            st.anchor_instant = Instant::now();
        }
        "POSITION_CHANGED" => {
            if let Some(pos) = v.get("position").and_then(Value::as_f64) {
                let mut st = state.write().unwrap();
                if (pos - st.estimated_position_sec()).abs() > 0.35 || !st.is_playing {
                    st.anchor_pos_sec = pos.max(0.0);
                    st.anchor_instant = Instant::now();
                }
            }
        }
        _ => {}
    }
}

fn apply_song_value(
    v: &Value,
    playing_override: Option<bool>,
    pos_override: Option<f64>,
    state: &Arc<RwLock<PearState>>,
) {
    let title = v.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let artist = v.get("artist").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let album = v.get("album").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let video_id = v.get("videoId").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let dur = v.get("songDuration").and_then(Value::as_f64).unwrap_or(0.0);
    let elapsed = pos_override.or_else(|| v.get("elapsedSeconds").and_then(Value::as_f64)).unwrap_or(0.0);
    let playing = playing_override
        .or_else(|| v.get("isPaused").and_then(Value::as_bool).map(|p| !p))
        .unwrap_or(true);

    let mut st = state.write().unwrap();
    st.is_playing = playing;
    st.anchor_pos_sec = elapsed.max(0.0);
    st.anchor_instant = Instant::now();
    st.track = if title.is_empty() {
        None
    } else {
        Some(TrackInfo {
            title,
            artist,
            album,
            video_id,
            source_app_id: "youtube-music-pear".into(),
            provider_name: "Pear API".into(),
            duration_sec: dur,
            thumbnail_bytes: None,
            accent_rgb: [0xFF, 0x3B, 0x47],
        })
    };
}

pub async fn request_auth_token(port: u16) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post(format!("http://127.0.0.1:{port}/auth/sozakisi"))
        .send()
        .await
        .map_err(|e| format!("Pear API ulaşılamadı: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("İzin verilmedi ({})", resp.status().as_u16()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    val.get("accessToken")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "accessToken bulunamadı".into())
}

pub async fn post_action(port: u16, token: &str, path: &str) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .ok();
    if let Some(c) = client {
        let mut r = c.post(format!("http://127.0.0.1:{port}/api/v1/{path}"));
        if !token.is_empty() {
            r = r.bearer_auth(token);
        }
        let _ = r.send().await;
    }
}
