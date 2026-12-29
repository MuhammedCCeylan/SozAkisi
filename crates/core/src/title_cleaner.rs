use once_cell::sync::Lazy;
use regex::Regex;

static TOPIC_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\s*-\s*topic\s*$").unwrap());
static VEVO_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\s*vevo\s*$").unwrap());
static OFFICIAL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s*(official\s*(channel|music|artist)?)\s*$").unwrap());
static PIPE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s*\|.*$").unwrap());
static NOISE_BRACKETS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)[\(\[\{]\s*(official\s*(music\s*)?(video|audio|lyric(s)?(\s*video)?|visualizer|mv|hd|4k|version)?|lyrics?|lyric\s*video|audio\s*only|music\s*video|hd|4k|hq|mv|prod\.?[^\)\]\}]*|klip|resmi\s*klip|şarkı\s*sözleri|sarki\s*sozleri|explicit|clean|remaster(ed)?(\s*\d{4})?|slowed(\s*\+\s*reverb|\s*and\s*reverb|\s*down)?|sped\s*up|speed\s*up|nightcore|8d(\s*audio)?|tiktok\s*version|bass\s*boosted|reverb|extended|radio\s*edit)\s*[\)\]\}]").unwrap()
});
static INLINE_SPEED_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(slowed\s*\+?\s*reverb|slowed\s+down|sped\s*up|speed\s*up|nightcore|bass\s*boosted|8d\s*audio)\b").unwrap()
});
static FEAT_BRACKETS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)[\(\[\{]\s*(feat\.?|ft\.?|featuring)\s+[^\)\]\}]*[\)\]\}]").unwrap());
static FEAT_INLINE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s+(feat\.?|ft\.?|featuring)\s+.*$").unwrap());
static ANY_BRACKETS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\(\[\{][^\)\]\}]*[\)\]\}]").unwrap());
static DASH_SPLIT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(.+?)\s+[-–—]\s+(.+)$").unwrap());
static PRIMARY_ARTIST_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\s*(?:,|&|\bx\b|feat\.?|ft\.?)\s*").unwrap());
static NON_ALNUM_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9\s]").unwrap());
static MULTI_SPACE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());

const GENERIC_CHANNELS: &[&str] = &[
    "netd müzik", "netd muzik", "youtube", "youtube music", "vevo", "music",
    "official", "topics", "poll production", "dmc", "avrupa müzik",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchCandidate {
    pub artist: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempoVariant {
    Normal,
    Slowed,
    SpedUp,
}

pub fn detect_tempo_variant(title: &str) -> TempoVariant {
    let lower = title.to_lowercase();
    if lower.contains("slowed") || lower.contains("reverb") && !lower.contains("sped") {
        TempoVariant::Slowed
    } else if lower.contains("sped up") || lower.contains("speed up") || lower.contains("nightcore") {
        TempoVariant::SpedUp
    } else {
        TempoVariant::Normal
    }
}

pub fn clean_artist(artist: &str) -> String {
    let s = artist.trim();
    if s.is_empty() {
        return String::new();
    }
    let s = TOPIC_RE.replace(s, "");
    let s = VEVO_RE.replace(&s, "");
    let s = OFFICIAL_RE.replace(&s, "");
    let s = MULTI_SPACE_RE.replace_all(&s, " ");
    s.trim_matches(|c: char| " -–—•|".contains(c)).to_string()
}

pub fn clean_title(title: &str) -> String {
    let s = title.trim();
    if s.is_empty() {
        return String::new();
    }
    let s = PIPE_RE.replace(s, "");
    let s = NOISE_BRACKETS_RE.replace_all(&s, "");
    let s = FEAT_BRACKETS_RE.replace_all(&s, "");
    let s = FEAT_INLINE_RE.replace(&s, "");
    let s = INLINE_SPEED_RE.replace_all(&s, "");
    let s = MULTI_SPACE_RE.replace_all(&s, " ");
    s.trim_matches(|c: char| " -–—•|".contains(c)).to_string()
}

pub fn build_candidates(raw_artist: &str, raw_title: &str) -> Vec<SearchCandidate> {
    let mut results = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let mut push = |a: &str, t: &str| {
        let a = a.trim().to_string();
        let t = t.trim().to_string();
        if t.is_empty() {
            return;
        }
        let key = format!("{}|{}", a.to_lowercase(), t.to_lowercase());
        if seen.insert(key) {
            results.push(SearchCandidate { artist: a, title: t });
        }
    };

    let ca = clean_artist(raw_artist);
    let ct = clean_title(raw_title);
    let ca_low = ca.to_lowercase();
    let generic = ca.is_empty() || GENERIC_CHANNELS.iter().any(|g| ca_low.contains(g));

    if let Some(caps) = DASH_SPLIT_RE.captures(&ct) {
        let left = clean_artist(&caps[1]);
        let right = clean_title(&caps[2]);
        if generic {
            push(&left, &right);
            push(&ca, &ct);
        } else {
            push(&ca, &ct);
            push(&left, &right);
        }
    } else {
        push(&ca, &ct);
    }

    if let Some(primary) = PRIMARY_ARTIST_RE.split(&ca).next() {
        let p = primary.trim();
        if !p.eq_ignore_ascii_case(&ca) {
            push(p, &ct);
        }
    }

    let bare = ANY_BRACKETS_RE.replace_all(&ct, "");
    let bare = MULTI_SPACE_RE.replace_all(&bare, " ");
    let bare = bare.trim();
    if !bare.is_empty() && !bare.eq_ignore_ascii_case(&ct) {
        let p = PRIMARY_ARTIST_RE.split(&ca).next().unwrap_or(&ca);
        push(p, bare);
    }

    push("", &ct);
    if !bare.is_empty() {
        push("", bare);
    }
    results
}

pub fn fold_for_comparison(input: &str) -> String {
    let folded: String = input
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'ı' | 'İ' | 'î' => 'i',
            'ğ' => 'g',
            'ş' => 's',
            'ö' => 'o',
            'ü' | 'û' => 'u',
            'ç' => 'c',
            'â' => 'a',
            other => other,
        })
        .collect();
    let stripped = NON_ALNUM_RE.replace_all(&folded, " ");
    MULTI_SPACE_RE.replace_all(&stripped, " ").trim().to_string()
}

pub fn token_similarity(a: &str, b: &str) -> f64 {
    let fa = fold_for_comparison(a);
    let fb = fold_for_comparison(b);
    if fa.is_empty() || fb.is_empty() {
        return 0.0;
    }
    if fa == fb {
        return 1.0;
    }
    if fa.contains(&fb) || fb.contains(&fa) {
        return 0.85;
    }
    let sa: std::collections::HashSet<&str> = fa.split_whitespace().collect();
    let sb: std::collections::HashSet<&str> = fb.split_whitespace().collect();
    if sa.is_empty() || sb.is_empty() {
        return 0.0;
    }
    let inter = sa.intersection(&sb).count() as f64;
    let union = sa.union(&sb).count() as f64;
    if union == 0.0 { 0.0 } else { inter / union }
}

/// Detects lyrics.ovh-style stripped Turkish characters (e.g. "Krld kolum kanadm").
pub fn detect_turkish_corruption(text: &str, expected_title: &str, expected_artist: &str) -> bool {
    let sample = text.trim();
    if sample.len() < 60 {
        return false;
    }
    let hint_has_tr = [expected_title, expected_artist].iter().any(|s| {
        s.chars()
            .any(|c| matches!(c, 'ı' | 'İ' | 'ğ' | 'Ğ' | 'ş' | 'Ş' | 'ö' | 'Ö' | 'ü' | 'Ü' | 'ç' | 'Ç'))
    });
    let text_has_tr = sample.chars().any(|c| {
        matches!(c, 'ı' | 'İ' | 'ğ' | 'Ğ' | 'ş' | 'Ş' | 'ö' | 'Ö' | 'ü' | 'Ü' | 'ç' | 'Ç')
    });
    let replacement_chars = sample.chars().filter(|&c| c == '\u{FFFD}').count();
    if replacement_chars >= 2 {
        return true;
    }
    // Common stripped Turkish consonant clusters seen in broken lyrics.ovh responses
    let low = sample.to_lowercase();
    let suspicious_hits = ["krld", "kanadm", "olmad", "alamadm", "tutunamadm", "yokluun", "kalbm", "gzel", "arkl", "dnya"]
        .iter()
        .filter(|w| low.contains(**w))
        .count();
    if suspicious_hits >= 2 {
        return true;
    }
    hint_has_tr && !text_has_tr
}

pub fn score_candidate(
    target_artist: &str,
    target_title: &str,
    target_duration_sec: f64,
    cand_artist: &str,
    cand_title: &str,
    cand_duration_sec: f64,
    is_synced: bool,
    has_word_sync: bool,
    is_instrumental: bool,
    corruption_warning: bool,
    tempo_variant: TempoVariant,
) -> f64 {
    let title_sim = token_similarity(target_title, cand_title);
    // Reject completely unrelated songs (e.g. documentaries/Shorts matching by duration alone!)
    if !target_title.trim().is_empty() && title_sim < 0.35 {
        return 0.0;
    }
    let artist_sim = if target_artist.trim().is_empty() {
        0.55
    } else {
        token_similarity(target_artist, cand_artist)
    };
    if !target_artist.trim().is_empty() && title_sim < 0.65 && artist_sim < 0.25 {
        return 0.0;
    }

    let mut score = title_sim * 48.0 + artist_sim * 30.0;
    if has_word_sync {
        score += 28.0;
    } else if is_synced {
        score += 22.0;
    } else if is_instrumental {
        score += 4.0;
    }

    if target_duration_sec > 15.0 && cand_duration_sec > 15.0 {
        let diff = (target_duration_sec - cand_duration_sec).abs();
        let ratio = target_duration_sec / cand_duration_sec;
        if tempo_variant != TempoVariant::Normal && (0.65..=1.45).contains(&ratio) {
            // Slowed/sped-up versions are intentionally stretched — don't penalize!
            score += 12.0;
        } else if diff <= 2.5 {
            score += 18.0;
        } else if diff <= 6.0 {
            score += 10.0;
        } else if diff <= 14.0 {
            score += 2.0;
        } else if diff > 35.0 {
            score -= 22.0;
        } else {
            score -= 8.0;
        }
    }

    if corruption_warning {
        score -= 35.0;
    }
    score
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_youtube_noise_and_splits_generic_channel() {
        let cands = build_candidates("netd müzik", "Duman - Senden Daha Güzel (Official Video) | 4K");
        assert_eq!(cands[0].artist, "Duman");
        assert_eq!(cands[0].title, "Senden Daha Güzel");
    }

    #[test]
    fn detects_slowed_and_sped_up_variants() {
        assert_eq!(detect_tempo_variant("Memory Reboot (Slowed + Reverb)"), TempoVariant::Slowed);
        assert_eq!(detect_tempo_variant("After Dark Sped Up"), TempoVariant::SpedUp);
        assert_eq!(detect_tempo_variant("Kuzu Kuzu"), TempoVariant::Normal);
    }

    #[test]
    fn turkish_folding_matches_accent_differences() {
        assert!(token_similarity("Senden Daha Güzel", "senden daha guzel") >= 0.99);
        assert!(token_similarity("Işıklar", "isiklar") >= 0.99);
    }

    #[test]
    fn detects_lyrics_ovh_turkish_corruption() {
        let broken = "Bak\nKrld kolum kanadm\nOlmad tutunamadm\nZor yokluun ok zor alamadm\nVur bu ak beni ldrr";
        assert!(detect_turkish_corruption(broken, "Kuzu Kuzu", "Tarkan"));
        let good = "Bak kırıldı kolum kanadım, olmadı tutunamadım, zor yokluğun çok zor ağlamadım";
        assert!(!detect_turkish_corruption(good, "Kuzu Kuzu", "Tarkan"));
    }

    #[test]
    fn rejects_unrelated_song_matching_only_duration() {
        let s = score_candidate(
            "İlginç",
            "Ülkelerin En Çok Aranan Suçluları",
            180.0,
            "Random Artist",
            "Random Song",
            180.0,
            true,
            true,
            false,
            false,
            TempoVariant::Normal,
        );
        assert_eq!(s, 0.0);
    }
}
