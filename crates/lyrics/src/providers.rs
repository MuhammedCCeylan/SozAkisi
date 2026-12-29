use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;
use sozakisi_core::{
    decode_krc_and_parse, detect_turkish_corruption, parse_lrc, score_candidate, LyricLine,
    LyricSearchResult, ProviderHealth, TempoVariant,
};
use std::time::{Duration, Instant};

static XML_TEXT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"<text start="([\d.]+)"(?: dur="([\d.]+)")?[^>]*>(.*?)</text>"#).unwrap());

pub struct CircuitBreaker {
    pub name: String,
    failures: u32,
    open_until: Option<Instant>,
    last_latency_ms: u32,
    last_ok: bool,
    last_note: String,
}

impl CircuitBreaker {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            failures: 0,
            open_until: None,
            last_latency_ms: 0,
            last_ok: true,
            last_note: "Hazır".into(),
        }
    }

    pub fn allow(&self) -> bool {
        match self.open_until {
            Some(until) => Instant::now() >= until,
            None => true,
        }
    }

    pub fn record(&mut self, ok: bool, latency_ms: u32, note: &str) {
        self.last_latency_ms = latency_ms;
        self.last_ok = ok;
        self.last_note = note.to_string();
        if ok {
            self.failures = 0;
            self.open_until = None;
        } else {
            self.failures += 1;
            if self.failures >= 3 {
                self.open_until = Some(Instant::now() + Duration::from_secs(90));
            }
        }
    }

    pub fn to_health(&self) -> ProviderHealth {
        let rem = self
            .open_until
            .and_then(|u| u.checked_duration_since(Instant::now()))
            .map(|d| d.as_secs() as u32)
            .unwrap_or(0);
        ProviderHealth {
            name: self.name.clone(),
            ok: self.last_ok && rem == 0,
            last_latency_ms: self.last_latency_ms,
            cooldown_remaining_sec: rem,
            note: self.last_note.clone(),
        }
    }
}

pub async fn try_lrclib_exact(
    client: &reqwest::Client,
    artist: &str,
    title: &str,
    album: &str,
    duration_sec: f64,
    variant: TempoVariant,
) -> Option<LyricSearchResult> {
    let mut url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        urlencoding::encode(title),
        urlencoding::encode(artist)
    );
    if !album.trim().is_empty() {
        url.push_str(&format!("&album_name={}", urlencoding::encode(album)));
    }
    if duration_sec > 15.0 {
        url.push_str(&format!("&duration={}", duration_sec.round() as u64));
    }
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    parse_lrclib_item(&val, artist, title, duration_sec, variant)
}

pub async fn search_lrclib(
    client: &reqwest::Client,
    artist: &str,
    title: &str,
    duration_sec: f64,
    variant: TempoVariant,
) -> Result<Vec<LyricSearchResult>, String> {
    let url = if artist.trim().is_empty() {
        format!("https://lrclib.net/api/search?q={}", urlencoding::encode(title))
    } else {
        format!(
            "https://lrclib.net/api/search?track_name={}&artist_name={}",
            urlencoding::encode(title),
            urlencoding::encode(artist)
        )
    };
    let resp = client.get(&url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let arr: Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    if let Some(items) = arr.as_array() {
        for item in items.iter().take(20) {
            if let Some(r) = parse_lrclib_item(item, artist, title, duration_sec, variant) {
                out.push(r);
            }
        }
    }
    Ok(out)
}

fn parse_lrclib_item(
    v: &Value,
    target_artist: &str,
    target_title: &str,
    target_dur: f64,
    variant: TempoVariant,
) -> Option<LyricSearchResult> {
    let id = v.get("id")?.as_i64()?.to_string();
    let track_name = v.get("trackName").and_then(Value::as_str).unwrap_or("").to_string();
    let artist_name = v.get("artistName").and_then(Value::as_str).unwrap_or("").to_string();
    let album_name = v.get("albumName").and_then(Value::as_str).unwrap_or("").to_string();
    let dur = v.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let inst = v.get("instrumental").and_then(Value::as_bool).unwrap_or(false);
    let synced = v.get("syncedLyrics").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
    let plain = v.get("plainLyrics").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
    let has_word = v.get("hasWordSync").and_then(Value::as_bool).unwrap_or(false);

    if !inst && synced.is_none() && plain.is_none() {
        return None;
    }

    let check_txt = synced.as_deref().or(plain.as_deref()).unwrap_or("");
    let corrupt = detect_turkish_corruption(check_txt, target_title, target_artist);
    let score = score_candidate(
        target_artist,
        target_title,
        target_dur,
        &artist_name,
        &track_name,
        dur,
        synced.is_some(),
        has_word,
        inst,
        corrupt,
        variant,
    );

    Some(LyricSearchResult {
        id,
        provider: "LRCLIB".into(),
        track_name,
        artist_name,
        album_name,
        duration_sec: dur,
        is_synced: synced.is_some(),
        has_word_sync: has_word,
        is_instrumental: inst,
        synced_raw: synced,
        plain_raw: plain,
        translation_raw: None,
        score,
        corruption_warning: corrupt,
    })
}

pub async fn search_netease(
    client: &reqwest::Client,
    artist: &str,
    title: &str,
    duration_sec: f64,
    variant: TempoVariant,
) -> Result<Vec<LyricSearchResult>, String> {
    let q = format!("{artist} {title}").trim().to_string();
    let url = format!(
        "https://music.163.com/api/search/get?s={}&type=1&limit=8",
        urlencoding::encode(&q)
    );
    let resp = client
        .get(&url)
        .header("Referer", "https://music.163.com")
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    if let Some(songs) = val.pointer("/result/songs").and_then(Value::as_array) {
        for s in songs {
            let Some(id) = s.get("id").and_then(Value::as_i64) else { continue };
            let name = s.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            let art = s
                .get("artists")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|x| x.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let album = s
                .pointer("/album/name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let dur = s.get("duration").and_then(Value::as_f64).unwrap_or(0.0) / 1000.0;
            // Assume NetEase results likely have synced LRC (fetched lazily on selection)
            let score = score_candidate(artist, title, duration_sec, &art, &name, dur, true, false, false, false, variant) - 4.0;
            out.push(LyricSearchResult {
                id: id.to_string(),
                provider: "NetEase".into(),
                track_name: name,
                artist_name: art,
                album_name: album,
                duration_sec: dur,
                is_synced: true,
                has_word_sync: false,
                is_instrumental: false,
                synced_raw: None,
                plain_raw: None,
                translation_raw: None,
                score,
                corruption_warning: false,
            });
        }
    }
    Ok(out)
}

pub async fn fetch_netease_by_id(
    client: &reqwest::Client,
    song_id: &str,
) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let url = format!("https://music.163.com/api/song/lyric?id={song_id}&lv=1&kv=1&tv=-1&yv=1");
    let resp = client
        .get(&url)
        .header("Referer", "https://music.163.com")
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    let lrc = val.pointer("/lrc/lyric").and_then(Value::as_str).filter(|s| s.contains('[')).map(str::to_string);
    let yrc = val.pointer("/yrc/lyric").and_then(Value::as_str).filter(|s| s.contains('(')).map(str::to_string);
    let tlyric = val.pointer("/tlyric/lyric").and_then(Value::as_str).filter(|s| s.contains('[')).map(str::to_string);
    if lrc.is_none() && yrc.is_none() {
        return None;
    }
    Some((lrc, yrc, tlyric))
}

pub async fn search_kugou(
    client: &reqwest::Client,
    artist: &str,
    title: &str,
    duration_sec: f64,
    variant: TempoVariant,
) -> Result<Vec<LyricSearchResult>, String> {
    let q = format!("{artist} {title}").trim().to_string();
    let url = format!(
        "https://mobileservice.kugou.com/api/v3/search/song?keyword={}&page=1&pagesize=6",
        urlencoding::encode(&q)
    );
    let resp = client
        .get(&url)
        .header("User-Agent", "Mozilla/5.0")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    if let Some(items) = val.pointer("/data/info").and_then(Value::as_array) {
        for item in items {
            let hash = item.get("hash").and_then(Value::as_str).unwrap_or("");
            if hash.is_empty() {
                continue;
            }
            let name = item.get("songname").and_then(Value::as_str).unwrap_or("").to_string();
            let art = item.get("singername").and_then(Value::as_str).unwrap_or("").to_string();
            let album = item.get("album_name").and_then(Value::as_str).unwrap_or("").to_string();
            let dur = item.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
            let score = score_candidate(artist, title, duration_sec, &art, &name, dur, true, false, false, false, variant) - 10.0;
            if score < 38.0 {
                continue;
            }
            out.push(LyricSearchResult {
                id: format!("{hash}:{}", dur.round() as u64 * 1000),
                provider: "KuGou".into(),
                track_name: name,
                artist_name: art,
                album_name: album,
                duration_sec: dur,
                is_synced: true,
                has_word_sync: false,
                is_instrumental: false,
                synced_raw: None,
                plain_raw: None,
                translation_raw: None,
                score,
                corruption_warning: false,
            });
        }
    }
    Ok(out)
}

pub async fn fetch_kugou_by_id(client: &reqwest::Client, composite_id: &str) -> Option<(Vec<LyricLine>, String)> {
    let mut parts = composite_id.split(':');
    let hash = parts.next()?;
    let dur_ms = parts.next().unwrap_or("0");

    let search_url = format!(
        "https://krcs.kugou.com/search?ver=1&man=yes&client=mobi&keyword=&duration={dur_ms}&hash={hash}"
    );
    let sr: Value = client.get(&search_url).send().await.ok()?.json().await.ok()?;
    let cand = sr.get("candidates")?.as_array()?.first()?;
    let id = cand.get("id")?.as_str()?;
    let accesskey = cand.get("accesskey")?.as_str()?;

    let dl_url = format!(
        "https://krcs.kugou.com/download?ver=1&client=pc&id={id}&accesskey={accesskey}&fmt=krc&charset=utf8"
    );
    let dr: Value = client.get(&dl_url).send().await.ok()?.json().await.ok()?;
    let content = dr.get("content")?.as_str()?;
    let lines = decode_krc_and_parse(content).ok()?;
    // Reject KuGou instrumental placeholder ("纯音乐，请欣赏")
    let meaningful: Vec<LyricLine> = lines
        .into_iter()
        .filter(|l| {
            let t = l.text.trim();
            !t.is_empty()
                && !t.contains("纯音乐")
                && !t.contains("没有填词")
                && !t.eq_ignore_ascii_case("pure music, please enjoy")
        })
        .collect();
    if meaningful.is_empty() {
        return None;
    }
    Some((meaningful, content.to_string()))
}

pub async fn try_youtube_timedtext(client: &reqwest::Client, video_id: &str) -> Option<Vec<LyricLine>> {
    for lang in ["tr", "en", ""] {
        let url = if lang.is_empty() {
            format!("https://video.google.com/timedtext?v={video_id}")
        } else {
            format!("https://video.google.com/timedtext?v={video_id}&lang={lang}")
        };
        let Ok(resp) = client.get(&url).send().await else { continue };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(xml) = resp.text().await else { continue };
        if !xml.contains("<text") {
            continue;
        }
        let mut lines = Vec::new();
        for caps in XML_TEXT_RE.captures_iter(&xml) {
            let start = caps[1].parse::<f64>().unwrap_or(0.0);
            let dur = caps.get(2).and_then(|m| m.as_str().parse::<f64>().ok()).unwrap_or(3.0);
            let txt = caps[3]
                .replace("&amp;", "&")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace('\n', " ")
                .trim()
                .to_string();
            if !txt.is_empty() {
                lines.push(LyricLine {
                    timestamp_sec: start,
                    end_sec: Some(start + dur),
                    text: txt,
                    translation: None,
                    words: Vec::new(),
                });
            }
        }
        if lines.len() >= 4 {
            sozakisi_core::fill_line_ends_and_estimated_words(&mut lines);
            return Some(lines);
        }
    }
    None
}

pub async fn try_lyrics_ovh(client: &reqwest::Client, artist: &str, title: &str) -> Option<String> {
    let url = format!(
        "https://api.lyrics.ovh/v1/{}/{}",
        urlencoding::encode(artist),
        urlencoding::encode(title)
    );
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    val.get("lyrics").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string)
}

#[allow(dead_code)]
fn _keep_parse_lrc_used() {
    let _ = parse_lrc;
}
