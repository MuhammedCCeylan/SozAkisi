pub mod cache;
pub mod providers;

use crate::cache::LyricCache;
use crate::providers::{
    fetch_kugou_by_id, fetch_netease_by_id, search_kugou, search_lrclib, search_netease,
    try_lrclib_exact, try_lyrics_ovh, try_youtube_timedtext, CircuitBreaker,
};
use sozakisi_core::{
    attach_translations, build_candidates, build_estimated_timeline, detect_tempo_variant,
    detect_turkish_corruption, parse_lrc, parse_yrc, scale_document_timing, LyricDocument,
    LyricSearchResult, ProviderHealth, TempoVariant, TrackInfo,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct LyricsEngine {
    client: reqwest::Client,
    cache: Arc<Mutex<LyricCache>>,
    breakers: Arc<Mutex<HashMap<String, CircuitBreaker>>>,
}

impl LyricsEngine {
    pub fn open() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .user_agent("SozAkisi/2.0 (https://github.com/sozakisi-local)")
            .timeout(Duration::from_millis(3200))
            .build()
            .map_err(|e| format!("HTTP istemcisi hatası: {e}"))?;

        let cache = LyricCache::open(&sozakisi_core::AppSettings::db_path())?;
        let mut map = HashMap::new();
        for name in ["LRCLIB", "NetEase", "KuGou", "TimedText", "lyrics.ovh"] {
            map.insert(name.to_string(), CircuitBreaker::new(name));
        }

        Ok(Self {
            client,
            cache: Arc::new(Mutex::new(cache)),
            breakers: Arc::new(Mutex::new(map)),
        })
    }

    pub fn health_snapshot(&self) -> Vec<ProviderHealth> {
        let g = self.breakers.lock().unwrap();
        ["LRCLIB", "NetEase", "KuGou", "TimedText", "lyrics.ovh"]
            .iter()
            .filter_map(|k| g.get(*k).map(|b| b.to_health()))
            .collect()
    }

    pub fn clear_cache(&self) -> usize {
        self.cache.lock().unwrap().clear_all().unwrap_or(0)
    }

    pub fn remove_track_cache(&self, track_key: &str) {
        let _ = self.cache.lock().unwrap().remove(track_key);
    }

    pub fn save_custom_document(&self, doc: &LyricDocument) {
        let _ = self.cache.lock().unwrap().put(doc);
    }

    fn can_call(&self, name: &str) -> bool {
        self.breakers
            .lock()
            .unwrap()
            .get(name)
            .map(|b| b.allow())
            .unwrap_or(true)
    }

    fn record(&self, name: &str, ok: bool, latency_ms: u32, note: &str) {
        if let Some(b) = self.breakers.lock().unwrap().get_mut(name) {
            b.record(ok, latency_ms, note);
        }
    }

    /// 6-tier resilient waterfall: SQLite -> parallel (LRCLIB + NetEase + KuGou) -> TimedText -> smart transform -> Lyrics.ovh.
    pub async fn fetch_for_track(&self, track: &TrackInfo, auto_speed_scale: bool) -> Option<LyricDocument> {
        if track.is_empty() {
            return None;
        }
        let key = track.track_key();

        // Tier 1: Persistent SQLite cache (0 ms)
        if let Some(mut cached) = self.cache.lock().unwrap().get(&key) {
            if auto_speed_scale && (cached.speed_ratio - 1.0).abs() < 0.01 {
                let variant = detect_tempo_variant(&track.title);
                if variant != TempoVariant::Normal {
                    scale_document_timing(&mut cached, track.duration_sec);
                }
            }
            return Some(cached);
        }

        let variant = detect_tempo_variant(&track.title);
        let candidates = build_candidates(&track.artist, &track.title);
        let primary = candidates.first()?;

        // Tier 2: Exact LRCLIB + Parallel race across LRCLIB, NetEase, KuGou
        let mut all_results: Vec<LyricSearchResult> = Vec::new();
        let (lrc_exact, lrc_list, netease_list, kugou_list) = tokio::join!(
            self.timed_lrclib_exact(&primary.artist, &primary.title, &track.album, track.duration_sec, variant),
            self.timed_lrclib_search(&primary.artist, &primary.title, track.duration_sec, variant),
            self.timed_netease_search(&primary.artist, &primary.title, track.duration_sec, variant),
            self.timed_kugou_search(&primary.artist, &primary.title, track.duration_sec, variant),
        );

        if let Some(ex) = lrc_exact {
            if ex.is_synced && ex.score >= 78.0 && !ex.corruption_warning {
                let doc = self.materialize_result(&key, ex.clone(), track, auto_speed_scale, variant).await;
                if let Some(d) = doc {
                    let _ = self.cache.lock().unwrap().put(&d);
                    return Some(d);
                }
            }
            all_results.push(ex);
        }
        all_results.extend(lrc_list);
        all_results.extend(netease_list);
        all_results.extend(kugou_list);

        // Tier 4 (early retry if Tier 2 had no strong synced match): secondary cleaned candidate
        let best_sync_score = all_results
            .iter()
            .filter(|r| r.is_synced && !r.corruption_warning)
            .map(|r| r.score)
            .fold(0.0_f64, f64::max);

        if best_sync_score < 66.0 {
            for cand in candidates.iter().skip(1).take(2) {
                let (l2, n2) = tokio::join!(
                    self.timed_lrclib_search(&cand.artist, &cand.title, track.duration_sec, variant),
                    self.timed_netease_search(&cand.artist, &cand.title, track.duration_sec, variant),
                );
                all_results.extend(l2);
                all_results.extend(n2);
            }
        }

        // Pick best overall candidate prioritizing word-sync > synced > instrumental > plain, minus corruption
        all_results.sort_by(|a, b| {
            let rank = |r: &LyricSearchResult| {
                let base = if r.has_word_sync {
                    2000.0
                } else if r.is_synced {
                    1000.0
                } else if r.is_instrumental {
                    200.0
                } else {
                    0.0
                };
                let warn = if r.corruption_warning { -800.0 } else { 0.0 };
                base + r.score + warn
            };
            rank(b).total_cmp(&rank(a))
        });

        for chosen in all_results.into_iter().filter(|r| r.score >= 38.0).take(3) {
            if let Some(doc) = self.materialize_result(&key, chosen, track, auto_speed_scale, variant).await {
                let _ = self.cache.lock().unwrap().put(&doc);
                return Some(doc);
            }
        }

        // Tier 3: YouTube TimedText captions if videoId available
        if let Some(vid) = &track.video_id {
            if self.can_call("TimedText") {
                let t0 = Instant::now();
                let tt = try_youtube_timedtext(&self.client, vid).await;
                let ms = t0.elapsed().as_millis() as u32;
                if let Some(lines) = tt {
                    self.record("TimedText", true, ms, "CC bulundu");
                    let doc = LyricDocument {
                        track_key: key,
                        track_name: track.title.clone(),
                        artist_name: track.artist.clone(),
                        album_name: track.album.clone(),
                        duration_sec: track.duration_sec,
                        source: "YouTube CC".into(),
                        is_synced: true,
                        has_word_sync: false,
                        is_instrumental: false,
                        is_user_custom: false,
                        lrc_offset_sec: 0.0,
                        speed_ratio: 1.0,
                        raw_content: lines.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n"),
                        lines,
                    };
                    let _ = self.cache.lock().unwrap().put(&doc);
                    return Some(doc);
                } else {
                    self.record("TimedText", true, ms, "Altyazı yok");
                }
            }
        }

        // Tier 5: Lyrics.ovh last resort with Turkish corruption guard
        if !primary.artist.is_empty() && self.can_call("lyrics.ovh") {
            let t0 = Instant::now();
            let plain = try_lyrics_ovh(&self.client, &primary.artist, &primary.title).await;
            let ms = t0.elapsed().as_millis() as u32;
            if let Some(txt) = plain {
                let corrupt = detect_turkish_corruption(&txt, &track.title, &track.artist);
                self.record("lyrics.ovh", !corrupt, ms, if corrupt { "Türkçe karakter bozuk" } else { "Düz metin" });
                let doc = LyricDocument {
                    track_key: key,
                    track_name: primary.title.clone(),
                    artist_name: primary.artist.clone(),
                    album_name: track.album.clone(),
                    duration_sec: track.duration_sec,
                    source: if corrupt { "lyrics.ovh (bozuk uyarılı)".into() } else { "lyrics.ovh".into() },
                    is_synced: false,
                    has_word_sync: false,
                    is_instrumental: false,
                    is_user_custom: false,
                    lrc_offset_sec: 0.0,
                    speed_ratio: 1.0,
                    raw_content: txt.clone(),
                    lines: build_estimated_timeline(&txt, track.duration_sec),
                };
                let _ = self.cache.lock().unwrap().put(&doc);
                return Some(doc);
            } else {
                self.record("lyrics.ovh", true, ms, "Bulunamadı");
            }
        }

        None
    }

    pub async fn manual_search(&self, query: &str, duration_sec: f64) -> Vec<LyricSearchResult> {
        let q = query.trim();
        if q.is_empty() {
            return Vec::new();
        }
        let variant = detect_tempo_variant(q);
        let (lrc, netease, kugou) = tokio::join!(
            self.timed_lrclib_search("", q, duration_sec, variant),
            self.timed_netease_search("", q, duration_sec, variant),
            self.timed_kugou_search("", q, duration_sec, variant),
        );
        let mut combined = Vec::new();
        combined.extend(lrc);
        combined.extend(netease);
        combined.extend(kugou);
        combined.sort_by(|a, b| {
            let bonus = |r: &LyricSearchResult| {
                if r.has_word_sync { 200.0 } else if r.is_synced { 100.0 } else { 0.0 }
            };
            (b.score + bonus(b)).total_cmp(&(a.score + bonus(a)))
        });
        combined.truncate(25);
        combined
    }

    pub async fn apply_search_result(
        &self,
        track: &TrackInfo,
        result: LyricSearchResult,
        auto_speed_scale: bool,
    ) -> Option<LyricDocument> {
        let mut doc = self
            .materialize_result(&track.track_key(), result, track, auto_speed_scale, detect_tempo_variant(&track.title))
            .await?;
        doc.is_user_custom = true;
        let _ = self.cache.lock().unwrap().put(&doc);
        Some(doc)
    }

    async fn materialize_result(
        &self,
        track_key: &str,
        res: LyricSearchResult,
        track: &TrackInfo,
        auto_speed_scale: bool,
        variant: TempoVariant,
    ) -> Option<LyricDocument> {
        let mut doc = match res.provider.as_str() {
            "NetEase" if res.synced_raw.is_none() => {
                let (lrc, yrc, tlyric) = fetch_netease_by_id(&self.client, &res.id).await?;
                let (mut lines, offset, has_word) = if let Some(ref y) = yrc {
                    let wl = parse_yrc(y);
                    if !wl.is_empty() { (wl, 0.0, true) } else { parse_lrc(lrc.as_deref().unwrap_or("")) }
                } else if let Some(ref l) = lrc {
                    parse_lrc(l)
                } else {
                    return None;
                };
                if let Some(tr) = tlyric {
                    attach_translations(&mut lines, &tr);
                }
                let raw = yrc.or(lrc).unwrap_or_default();
                let synced = !lines.is_empty();
                LyricDocument {
                    track_key: track_key.to_string(),
                    track_name: res.track_name,
                    artist_name: res.artist_name,
                    album_name: res.album_name,
                    duration_sec: if res.duration_sec > 10.0 { res.duration_sec } else { track.duration_sec },
                    source: if has_word { "NetEase (Kelime)".into() } else { "NetEase".into() },
                    is_synced: synced,
                    has_word_sync: has_word,
                    is_instrumental: false,
                    is_user_custom: false,
                    lrc_offset_sec: offset,
                    speed_ratio: 1.0,
                    raw_content: raw,
                    lines,
                }
            }
            "KuGou" if res.synced_raw.is_none() => {
                let (lines, raw) = fetch_kugou_by_id(&self.client, &res.id).await?;
                if lines.is_empty() {
                    return None;
                }
                let has_word = lines.iter().any(|l| !l.words.is_empty());
                LyricDocument {
                    track_key: track_key.to_string(),
                    track_name: res.track_name,
                    artist_name: res.artist_name,
                    album_name: res.album_name,
                    duration_sec: if res.duration_sec > 10.0 { res.duration_sec } else { track.duration_sec },
                    source: if has_word { "KuGou (Kelime)".into() } else { "KuGou".into() },
                    is_synced: true,
                    has_word_sync: has_word,
                    is_instrumental: false,
                    is_user_custom: false,
                    lrc_offset_sec: 0.0,
                    speed_ratio: 1.0,
                    raw_content: raw,
                    lines,
                }
            }
            _ => {
                if res.is_instrumental {
                    LyricDocument {
                        track_key: track_key.to_string(),
                        track_name: res.track_name,
                        artist_name: res.artist_name,
                        album_name: res.album_name,
                        duration_sec: res.duration_sec,
                        source: res.provider,
                        is_synced: true,
                        has_word_sync: false,
                        is_instrumental: true,
                        is_user_custom: false,
                        lrc_offset_sec: 0.0,
                        speed_ratio: 1.0,
                        raw_content: String::new(),
                        lines: Vec::new(),
                    }
                } else if let Some(ref synced) = res.synced_raw {
                    let (mut lines, offset, has_word) = parse_lrc(synced);
                    if let Some(ref tr) = res.translation_raw {
                        attach_translations(&mut lines, tr);
                    }
                    LyricDocument {
                        track_key: track_key.to_string(),
                        track_name: res.track_name,
                        artist_name: res.artist_name,
                        album_name: res.album_name,
                        duration_sec: if res.duration_sec > 10.0 { res.duration_sec } else { track.duration_sec },
                        source: res.provider,
                        is_synced: true,
                        has_word_sync: has_word,
                        is_instrumental: false,
                        is_user_custom: false,
                        lrc_offset_sec: offset,
                        speed_ratio: 1.0,
                        raw_content: synced.clone(),
                        lines,
                    }
                } else if let Some(ref plain) = res.plain_raw {
                    let dur = if res.duration_sec > 10.0 { res.duration_sec } else { track.duration_sec };
                    LyricDocument {
                        track_key: track_key.to_string(),
                        track_name: res.track_name,
                        artist_name: res.artist_name,
                        album_name: res.album_name,
                        duration_sec: dur,
                        source: res.provider,
                        is_synced: false,
                        has_word_sync: false,
                        is_instrumental: false,
                        is_user_custom: false,
                        lrc_offset_sec: 0.0,
                        speed_ratio: 1.0,
                        raw_content: plain.clone(),
                        lines: build_estimated_timeline(plain, dur),
                    }
                } else {
                    return None;
                }
            }
        };

        if auto_speed_scale && (variant != TempoVariant::Normal || (doc.duration_sec > 20.0 && track.duration_sec > 20.0 && (track.duration_sec - doc.duration_sec).abs() > 14.0)) {
            scale_document_timing(&mut doc, track.duration_sec);
        }

        Some(doc)
    }

    async fn timed_lrclib_exact(&self, artist: &str, title: &str, album: &str, dur: f64, v: TempoVariant) -> Option<LyricSearchResult> {
        if !self.can_call("LRCLIB") || artist.is_empty() {
            return None;
        }
        let t0 = Instant::now();
        let res = try_lrclib_exact(&self.client, artist, title, album, dur, v).await;
        self.record("LRCLIB", true, t0.elapsed().as_millis() as u32, if res.is_some() { "Tam eşleşme" } else { "Arama kullanıldı" });
        res
    }

    async fn timed_lrclib_search(&self, artist: &str, title: &str, dur: f64, v: TempoVariant) -> Vec<LyricSearchResult> {
        if !self.can_call("LRCLIB") {
            return Vec::new();
        }
        let t0 = Instant::now();
        match search_lrclib(&self.client, artist, title, dur, v).await {
            Ok(list) => {
                self.record("LRCLIB", true, t0.elapsed().as_millis() as u32, &format!("{} sonuç", list.len()));
                list
            }
            Err(e) => {
                self.record("LRCLIB", false, t0.elapsed().as_millis() as u32, &e);
                Vec::new()
            }
        }
    }

    async fn timed_netease_search(&self, artist: &str, title: &str, dur: f64, v: TempoVariant) -> Vec<LyricSearchResult> {
        if !self.can_call("NetEase") {
            return Vec::new();
        }
        let t0 = Instant::now();
        match search_netease(&self.client, artist, title, dur, v).await {
            Ok(list) => {
                self.record("NetEase", true, t0.elapsed().as_millis() as u32, &format!("{} sonuç", list.len()));
                list
            }
            Err(e) => {
                self.record("NetEase", false, t0.elapsed().as_millis() as u32, &e);
                Vec::new()
            }
        }
    }

    async fn timed_kugou_search(&self, artist: &str, title: &str, dur: f64, v: TempoVariant) -> Vec<LyricSearchResult> {
        if !self.can_call("KuGou") {
            return Vec::new();
        }
        let t0 = Instant::now();
        match search_kugou(&self.client, artist, title, dur, v).await {
            Ok(list) => {
                self.record("KuGou", true, t0.elapsed().as_millis() as u32, &format!("{} sonuç", list.len()));
                list
            }
            Err(e) => {
                self.record("KuGou", false, t0.elapsed().as_millis() as u32, &e);
                Vec::new()
            }
        }
    }
}
