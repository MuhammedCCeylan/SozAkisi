use crate::models::{LyricDocument, LyricLine, WordTiming};
use base64::Engine;
use flate2::read::ZlibDecoder;
use once_cell::sync::Lazy;
use regex::Regex;
use std::io::Read;

static OFFSET_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^\[offset:\s*([+-]?\d+)\s*\]$").unwrap());
static LRC_TS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?\]").unwrap());
static ENHANCED_WORD_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"<(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?>([^<]+)").unwrap());
static INLINE_TAG_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"<\d{1,3}:\d{2}(?:[.:]\d{1,3})?>").unwrap());
static YRC_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\[(\d+),(\d+)\](.*)$").unwrap());
static YRC_WORD_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\((\d+),(\d+),\d+\)([^(\n]*)").unwrap());
static KRC_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\[(\d+),(\d+)\](.*)$").unwrap());
static KRC_WORD_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"<(\d+),(\d+),\d+>([^<\n]*)").unwrap());
static SRT_TS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(\d{1,2}):(\d{2}):(\d{2})[,.](\d{3})\s*-->\s*(\d{1,2}):(\d{2}):(\d{2})[,.](\d{3})")
        .unwrap()
});
static VTT_TS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:(\d{1,2}):)?(\d{2}):(\d{2})\.(\d{3})\s*-->\s*(?:(\d{1,2}):)?(\d{2}):(\d{2})\.(\d{3})")
        .unwrap()
});
static HTML_TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]+>").unwrap());
static MULTI_SPACE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());

const KRC_KEY: [u8; 16] = [
    b'@', b'G', b'a', b'w', b'^', b'2', b't', b'G', b'Q', b'6', b'1', b'-', 0xCE, 0xD2, 0x6E, 0x69,
];

fn parse_frac(frac_str: &str) -> f64 {
    format!("0.{}", frac_str).parse::<f64>().unwrap_or(0.0)
}

pub fn looks_like_lrc(text: &str) -> bool {
    LRC_TS_RE.is_match(text)
}

pub fn parse_lrc(content: &str) -> (Vec<LyricLine>, f64, bool) {
    let mut lines = Vec::new();
    let mut offset_sec = 0.0;
    let mut any_word_sync = false;

    for raw in content.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(caps) = OFFSET_RE.captures(trimmed) {
            if let Ok(ms) = caps[1].parse::<f64>() {
                offset_sec = ms / 1000.0;
            }
            continue;
        }

        let ts_matches: Vec<_> = LRC_TS_RE.captures_iter(trimmed).collect();
        if ts_matches.is_empty() {
            continue;
        }

        let after_ts = LRC_TS_RE.replace_all(trimmed, "").trim().to_string();
        let mut parsed_words = Vec::new();
        if ENHANCED_WORD_RE.is_match(&after_ts) {
            any_word_sync = true;
            let mut cursor = 0usize;
            for wc in ENHANCED_WORD_RE.captures_iter(&after_ts) {
                let m: f64 = wc[1].parse().unwrap_or(0.0);
                let s: f64 = wc[2].parse().unwrap_or(0.0);
                let f = wc.get(3).map(|x| parse_frac(x.as_str())).unwrap_or(0.0);
                let txt = wc[4].to_string();
                let len = txt.chars().count();
                parsed_words.push(WordTiming {
                    start_sec: m * 60.0 + s + f,
                    end_sec: m * 60.0 + s + f + 0.35,
                    text: txt,
                    char_start: cursor,
                    char_end: cursor + len,
                });
                cursor += len;
            }
            for i in 0..parsed_words.len().saturating_sub(1) {
                parsed_words[i].end_sec = parsed_words[i + 1].start_sec.max(parsed_words[i].start_sec + 0.08);
            }
        }

        let clean = INLINE_TAG_RE.replace_all(&after_ts, "");
        let clean = MULTI_SPACE_RE.replace_all(&clean, " ").trim().to_string();

        for caps in &ts_matches {
            let m: f64 = caps[1].parse().unwrap_or(0.0);
            let s: f64 = caps[2].parse().unwrap_or(0.0);
            let f = caps.get(3).map(|x| parse_frac(x.as_str())).unwrap_or(0.0);
            lines.push(LyricLine {
                timestamp_sec: m * 60.0 + s + f,
                end_sec: None,
                text: clean.clone(),
                translation: None,
                words: parsed_words.clone(),
            });
        }
    }

    lines.sort_by(|a, b| a.timestamp_sec.total_cmp(&b.timestamp_sec));
    fill_line_ends_and_estimated_words(&mut lines);
    (lines, offset_sec, any_word_sync)
}

/// Parses NetEase word-timed YRC lyrics: `[start_ms,dur_ms](word_ms,word_dur,0)text...`
pub fn parse_yrc(content: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for raw in content.replace("\r\n", "\n").split('\n') {
        let trimmed = raw.trim();
        let Some(caps) = YRC_LINE_RE.captures(trimmed) else { continue };
        let start_ms: f64 = caps[1].parse().unwrap_or(0.0);
        let dur_ms: f64 = caps[2].parse().unwrap_or(0.0);
        let body = &caps[3];

        let mut words = Vec::new();
        let mut full_text = String::new();
        let mut cursor = 0usize;
        for wc in YRC_WORD_RE.captures_iter(body) {
            let ws: f64 = wc[1].parse().unwrap_or(start_ms);
            let wd: f64 = wc[2].parse().unwrap_or(200.0);
            let txt = wc[3].to_string();
            let len = txt.chars().count();
            full_text.push_str(&txt);
            words.push(WordTiming {
                start_sec: ws / 1000.0,
                end_sec: (ws + wd) / 1000.0,
                text: txt,
                char_start: cursor,
                char_end: cursor + len,
            });
            cursor += len;
        }
        let cleaned = full_text.trim().to_string();
        if !cleaned.is_empty() {
            lines.push(LyricLine {
                timestamp_sec: start_ms / 1000.0,
                end_sec: Some((start_ms + dur_ms) / 1000.0),
                text: cleaned,
                translation: None,
                words,
            });
        }
    }
    lines.sort_by(|a, b| a.timestamp_sec.total_cmp(&b.timestamp_sec));
    lines
}

/// Decodes KuGou KRC (base64 -> skip 4-byte 'krc1' magic -> XOR key -> zlib inflate) into word-synced lines.
pub fn decode_krc_and_parse(b64_content: &str) -> Result<Vec<LyricLine>, String> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(b64_content.trim())
        .map_err(|e| format!("KRC base64: {e}"))?;
    if raw.len() <= 4 || &raw[0..4] != b"krc1" {
        return Err("Geçersiz KRC başlığı".into());
    }
    let decoded: Vec<u8> = raw[4..]
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ KRC_KEY[i % 16])
        .collect();
    let mut inflater = ZlibDecoder::new(&decoded[..]);
    let mut krc_text = String::new();
    inflater
        .read_to_string(&mut krc_text)
        .map_err(|e| format!("KRC zlib: {e}"))?;

    let mut lines = Vec::new();
    for raw_line in krc_text.replace("\r\n", "\n").split('\n') {
        let trimmed = raw_line.trim();
        let Some(caps) = KRC_LINE_RE.captures(trimmed) else { continue };
        let start_ms: f64 = caps[1].parse().unwrap_or(0.0);
        let dur_ms: f64 = caps[2].parse().unwrap_or(0.0);
        let body = &caps[3];

        let mut words = Vec::new();
        let mut full_text = String::new();
        let mut cursor = 0usize;
        for wc in KRC_WORD_RE.captures_iter(body) {
            let rel_ms: f64 = wc[1].parse().unwrap_or(0.0);
            let wd: f64 = wc[2].parse().unwrap_or(180.0);
            let txt = wc[3].to_string();
            let len = txt.chars().count();
            full_text.push_str(&txt);
            words.push(WordTiming {
                start_sec: (start_ms + rel_ms) / 1000.0,
                end_sec: (start_ms + rel_ms + wd) / 1000.0,
                text: txt,
                char_start: cursor,
                char_end: cursor + len,
            });
            cursor += len;
        }
        let cleaned = full_text.trim().to_string();
        if !cleaned.is_empty() {
            lines.push(LyricLine {
                timestamp_sec: start_ms / 1000.0,
                end_sec: Some((start_ms + dur_ms) / 1000.0),
                text: cleaned,
                translation: None,
                words,
            });
        }
    }
    lines.sort_by(|a, b| a.timestamp_sec.total_cmp(&b.timestamp_sec));
    Ok(lines)
}

pub fn parse_srt_or_vtt(content: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    for block in normalized.split("\n\n") {
        let blines: Vec<&str> = block.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        if blines.is_empty() {
            continue;
        }
        let Some(ts_idx) = blines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let ts_line = blines[ts_idx];
        let parsed = if let Some(c) = SRT_TS_RE.captures(ts_line) {
            let s = c[1].parse::<f64>().unwrap_or(0.0) * 3600.0
                + c[2].parse::<f64>().unwrap_or(0.0) * 60.0
                + c[3].parse::<f64>().unwrap_or(0.0)
                + c[4].parse::<f64>().unwrap_or(0.0) / 1000.0;
            let e = c[5].parse::<f64>().unwrap_or(0.0) * 3600.0
                + c[6].parse::<f64>().unwrap_or(0.0) * 60.0
                + c[7].parse::<f64>().unwrap_or(0.0)
                + c[8].parse::<f64>().unwrap_or(0.0) / 1000.0;
            Some((s, e))
        } else if let Some(c) = VTT_TS_RE.captures(ts_line) {
            let sh = c.get(1).and_then(|m| m.as_str().parse::<f64>().ok()).unwrap_or(0.0);
            let s = sh * 3600.0
                + c[2].parse::<f64>().unwrap_or(0.0) * 60.0
                + c[3].parse::<f64>().unwrap_or(0.0)
                + c[4].parse::<f64>().unwrap_or(0.0) / 1000.0;
            let eh = c.get(5).and_then(|m| m.as_str().parse::<f64>().ok()).unwrap_or(0.0);
            let e = eh * 3600.0
                + c[6].parse::<f64>().unwrap_or(0.0) * 60.0
                + c[7].parse::<f64>().unwrap_or(0.0)
                + c[8].parse::<f64>().unwrap_or(0.0) / 1000.0;
            Some((s, e))
        } else {
            None
        };

        let Some((start, end)) = parsed else { continue };
        let text = blines[ts_idx + 1..]
            .join(" ")
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">");
        let text = HTML_TAG_RE.replace_all(&text, "");
        let text = MULTI_SPACE_RE.replace_all(&text, " ").trim().to_string();
        if !text.is_empty() {
            lines.push(LyricLine {
                timestamp_sec: start,
                end_sec: Some(end),
                text,
                translation: None,
                words: Vec::new(),
            });
        }
    }
    lines.sort_by(|a, b| a.timestamp_sec.total_cmp(&b.timestamp_sec));
    fill_line_ends_and_estimated_words(&mut lines);
    lines
}

pub fn build_estimated_timeline(plain: &str, duration_sec: f64) -> Vec<LyricLine> {
    let normalized = plain.replace("\r\n", "\n");
    let raw: Vec<&str> = normalized
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if raw.is_empty() {
        return Vec::new();
    }
    let total = if duration_sec >= 20.0 {
        duration_sec
    } else {
        raw.len() as f64 * 3.8
    };
    let intro = (total * 0.06).min(8.0);
    let outro = (total * 0.08).min(10.0);
    let usable = (total - intro - outro).max(raw.len() as f64 * 1.5);
    let step = usable / raw.len() as f64;

    let mut lines: Vec<LyricLine> = raw
        .iter()
        .enumerate()
        .map(|(i, text)| LyricLine {
            timestamp_sec: intro + i as f64 * step,
            end_sec: Some(intro + (i + 1) as f64 * step),
            text: (*text).to_string(),
            translation: None,
            words: Vec::new(),
        })
        .collect();
    fill_line_ends_and_estimated_words(&mut lines);
    lines
}

pub fn attach_translations(lines: &mut [LyricLine], translation_lrc: &str) {
    let (tr_lines, _, _) = parse_lrc(translation_lrc);
    if tr_lines.is_empty() {
        return;
    }
    for line in lines.iter_mut() {
        if line.text.trim().is_empty() {
            continue;
        }
        if let Some(best) = tr_lines
            .iter()
            .filter(|t| !t.text.trim().is_empty())
            .min_by(|a, b| {
                (a.timestamp_sec - line.timestamp_sec)
                    .abs()
                    .total_cmp(&(b.timestamp_sec - line.timestamp_sec).abs())
            })
        {
            if (best.timestamp_sec - line.timestamp_sec).abs() <= 0.85 {
                line.translation = Some(best.text.clone());
            }
        }
    }
}

pub fn fill_line_ends_and_estimated_words(lines: &mut [LyricLine]) {
    let count = lines.len();
    for i in 0..count {
        if lines[i].end_sec.is_none() {
            let next_ts = lines
                .get(i + 1)
                .map(|l| l.timestamp_sec)
                .unwrap_or(lines[i].timestamp_sec + 4.2);
            lines[i].end_sec = Some(next_ts.min(lines[i].timestamp_sec + 6.5).max(lines[i].timestamp_sec + 0.8));
        }
        if lines[i].words.is_empty() && !lines[i].text.trim().is_empty() {
            lines[i].words = estimate_words(&lines[i].text, lines[i].timestamp_sec, lines[i].end_sec.unwrap_or(lines[i].timestamp_sec + 3.0));
        }
    }
}

fn estimate_words(text: &str, start: f64, end: f64) -> Vec<WordTiming> {
    let dur = (end - start).max(0.4).min(5.8);
    let mut parts = Vec::new();
    let mut idx = 0usize;
    let chars: Vec<char> = text.chars().collect();
    while idx < chars.len() {
        while idx < chars.len() && chars[idx].is_whitespace() {
            idx += 1;
        }
        let s = idx;
        while idx < chars.len() && !chars[idx].is_whitespace() {
            idx += 1;
        }
        if idx > s {
            let word: String = chars[s..idx].iter().collect();
            parts.push((s, idx, word));
        }
    }
    if parts.is_empty() {
        return Vec::new();
    }
    let total_weight: f64 = parts
        .iter()
        .map(|(_, _, w)| (w.chars().count().max(1) as f64).powf(0.82))
        .sum();

    let mut t = start;
    parts
        .into_iter()
        .map(|(cs, ce, w)| {
            let weight = (w.chars().count().max(1) as f64).powf(0.82);
            let slice = dur * (weight / total_weight.max(1.0));
            let wt = WordTiming {
                start_sec: t,
                end_sec: t + slice,
                text: w,
                char_start: cs,
                char_end: ce,
            };
            t += slice;
            wt
        })
        .collect()
}

/// Proportionally scales all timestamps for Slowed/Reverb or Sped-Up tracks when ratio is safe.
pub fn scale_document_timing(doc: &mut LyricDocument, target_duration_sec: f64) {
    if !doc.is_synced || doc.duration_sec < 20.0 || target_duration_sec < 20.0 {
        return;
    }
    let ratio = target_duration_sec / doc.duration_sec;
    if (ratio - 1.0).abs() < 0.045 || !(0.65..=1.45).contains(&ratio) {
        return;
    }
    doc.speed_ratio = ratio;
    doc.duration_sec = target_duration_sec;
    for line in &mut doc.lines {
        line.timestamp_sec *= ratio;
        if let Some(end) = line.end_sec.as_mut() {
            *end *= ratio;
        }
        for w in &mut line.words {
            w.start_sec *= ratio;
            w.end_sec *= ratio;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_timestamp_lrc_and_offset() {
        let sample = "[offset:-200]\n[00:10.50][00:40.00]Merhaba dünya\n[00:15.00]\n[00:22.125]İkinci satır";
        let (lines, offset, _) = parse_lrc(sample);
        assert!((offset - (-0.2)).abs() < 1e-6);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].text, "Merhaba dünya");
        assert!(lines[1].text.is_empty()); // blank gap marker
        assert_eq!(lines[2].text, "İkinci satır");
        assert_eq!(lines[3].text, "Merhaba dünya");
        assert!((lines[3].timestamp_sec - 40.0).abs() < 1e-6);
    }

    #[test]
    fn parses_netease_yrc_word_sync() {
        let sample = "[1000,2500](1000,500,0)Sen(1500,1000,0)den (2500,1000,0)güzel";
        let lines = parse_yrc(sample);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Senden güzel");
        assert_eq!(lines[0].words.len(), 3);
        assert!((lines[0].words[1].start_sec - 1.5).abs() < 1e-6);
    }

    #[test]
    fn scales_slowed_reverb_document_ratio() {
        let (lines, _, _) = parse_lrc("[00:10.00]Satır 1\n[01:40.00]Satır 2");
        let mut doc = LyricDocument {
            track_key: "t".into(),
            track_name: "T".into(),
            artist_name: "A".into(),
            album_name: "".into(),
            duration_sec: 100.0,
            source: "LRCLIB".into(),
            is_synced: true,
            has_word_sync: false,
            is_instrumental: false,
            is_user_custom: false,
            lrc_offset_sec: 0.0,
            speed_ratio: 1.0,
            raw_content: String::new(),
            lines,
        };
        scale_document_timing(&mut doc, 120.0);
        assert!((doc.speed_ratio - 1.2).abs() < 1e-5);
        assert!((doc.lines[0].timestamp_sec - 12.0).abs() < 1e-5);
        assert!((doc.lines[1].timestamp_sec - 120.0).abs() < 1e-5);
    }
}
