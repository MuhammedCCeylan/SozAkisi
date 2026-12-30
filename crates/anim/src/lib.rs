use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MotionMode {
    SpringPopFall,
    OrbitalArc,
    VinylDrum,
    KaraokeSweep,
    KineticWords,
    RibbonDrift,
    CurtainFan,
    TypeWhisper,
    BassBounce,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ArcDirection {
    RightToLeft,
    LeftToRight,
}

impl Default for ArcDirection {
    fn default() -> Self {
        Self::RightToLeft
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimationPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub mode: MotionMode,
    pub enter_ms: u32,
    pub exit_ms: u32,
    pub rise_height_px: f32,
    pub stiffness: f32,
    pub damping_ratio: f32,
    pub scale_enter: f32,
    pub scale_exit: f32,
    pub glyph_stagger_ms: f32,
    pub float_amp_px: f32,
    // Orbital / curved circle parameters
    pub radius_px: f32,
    pub enter_angle_deg: f32,
    pub drift_angle_deg: f32,
    pub exit_angle_deg: f32,
    pub direction: ArcDirection,
    pub tilt_strength: f32,
}

impl Default for AnimationPreset {
    fn default() -> Self {
        Self {
            id: "spring_pop_fall".into(),
            name: "Alttan Fırlama".into(),
            description: "Ekranın altından yaylanarak yukarı fırlar, yumuşakça aşağı süzülür.".into(),
            mode: MotionMode::SpringPopFall,
            enter_ms: 420,
            exit_ms: 620,
            rise_height_px: 135.0,
            stiffness: 310.0,
            damping_ratio: 0.56,
            scale_enter: 0.88,
            scale_exit: 0.86,
            glyph_stagger_ms: 0.0,
            float_amp_px: 2.2,
            radius_px: 1150.0,
            enter_angle_deg: 28.0,
            drift_angle_deg: 5.0,
            exit_angle_deg: -32.0,
            direction: ArcDirection::RightToLeft,
            tilt_strength: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GlyphMeta {
    pub index: usize,
    pub count: usize,
    pub word_index: usize,
    pub word_count: usize,
    /// Horizontal offset from the centered line origin (px).
    pub center_x_offset: f32,
    pub line_width: f32,
    /// Normalized 0..1 position inside the line.
    pub norm_pos: f32,
    /// Exact or estimated word start/end progress relative to line start (0..1).
    pub word_start_frac: f32,
    pub word_end_frac: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct EvalContext {
    pub age_sec: f32,
    pub hold_sec: f32,
    pub is_exiting: bool,
    pub exit_age_sec: f32,
    pub replaced_by_next: bool,
    pub reduced_motion: bool,
    pub beat_energy: f32,
    pub beat_hit: f32,
    pub hype_level: f32,
    pub hype_enabled: bool,
    pub hype_intensity: f32,
    pub wall_time_sec: f32,
    // Live user slider overrides
    pub user_bounce: f32,
    pub user_softness: f32,
    pub user_rise_px: f32,
    pub user_orbital_radius_px: f32,
    pub user_orbital_angle_deg: f32,
    pub user_orbital_reverse: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GlyphPose {
    pub dx: f32,
    pub dy: f32,
    pub rotation_rad: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub opacity: f32,
    /// 0.0 = outline only, 1.0 = full bright fill (for karaoke_sweep)
    pub fill_progress: f32,
    /// 0.0 = calm baseline, 1.0 = explosive drop/hype glow flash
    pub hype_flash: f32,
}

/// Closed-form damped harmonic spring normalized from 0 (at t=0) -> 1 (at rest).
pub fn damped_spring_unit(t_sec: f32, stiffness: f32, damping_ratio: f32) -> f32 {
    if t_sec <= 0.0 {
        return 0.0;
    }
    let w0 = stiffness.max(20.0).sqrt();
    let zeta = damping_ratio.clamp(0.18, 1.35);
    if zeta < 1.0 {
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        let decay = (-zeta * w0 * t_sec).exp();
        let resp = 1.0 - decay * ((wd * t_sec).cos() + (zeta * w0 / wd) * (wd * t_sec).sin());
        resp
    } else {
        let decay = (-w0 * t_sec).exp();
        1.0 - decay * (1.0 + w0 * t_sec)
    }
}

fn ease_in_pow(p: f32, k: f32) -> f32 {
    p.clamp(0.0, 1.0).powf(k)
}

fn ease_out_cubic(p: f32) -> f32 {
    let inv = 1.0 - p.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Evaluates the exact 2D transform + opacity + karaoke fill for a single glyph at frame time.
pub fn evaluate_glyph(preset: &AnimationPreset, glyph: &GlyphMeta, ctx: &EvalContext) -> GlyphPose {
    if ctx.reduced_motion {
        let enter_p = (ctx.age_sec / 0.20).clamp(0.0, 1.0);
        let exit_p = if ctx.is_exiting {
            (ctx.exit_age_sec / 0.28).clamp(0.0, 1.0)
        } else {
            0.0
        };
        return GlyphPose {
            dx: 0.0,
            dy: 0.0,
            rotation_rad: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            opacity: enter_p * (1.0 - exit_p),
            fill_progress: 1.0,
            hype_flash: 0.0,
        };
    }

    let stiffness = (preset.stiffness * (0.65 + ctx.user_bounce * 0.72)).max(60.0);
    let damping_ratio = (preset.damping_ratio * (1.28 - ctx.user_bounce * 0.54)).clamp(0.28, 1.10);
    let rise = if ctx.user_rise_px > 10.0 {
        ctx.user_rise_px
    } else {
        preset.rise_height_px
    };
    let exit_dur = ((preset.exit_ms as f32 / 1000.0) * (0.62 + ctx.user_softness * 0.75))
        .clamp(0.28, 1.30);
    let effective_exit_dur = if ctx.replaced_by_next {
        exit_dur.min(0.48)
    } else {
        exit_dur
    };
    let exit_p = if ctx.is_exiting {
        (ctx.exit_age_sec / effective_exit_dur).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let line_frac = (ctx.age_sec / ctx.hold_sec.max(0.6)).clamp(0.0, 1.0);

    let mut pose = match preset.mode {
        MotionMode::SpringPopFall => {
            let s = damped_spring_unit(ctx.age_sec, stiffness, damping_ratio);
            let float_y = if ctx.age_sec > 0.35 && !ctx.is_exiting {
                ((ctx.age_sec - 0.35) * 2.1).sin() * preset.float_amp_px
            } else {
                0.0
            };
            let drop_y = (rise + 14.0) * ease_in_pow(exit_p, 1.65);
            let dy = (1.0 - s) * rise + float_y + drop_y;
            let scale = preset.scale_enter + (1.0 - preset.scale_enter) * s;
            let exit_scale = 1.0 - (1.0 - preset.scale_exit) * exit_p;
            let enter_op = (ctx.age_sec / 0.14).clamp(0.0, 1.0);
            let exit_op = 1.0 - exit_p.powf(if ctx.replaced_by_next { 0.85 } else { 1.25 });
            GlyphPose {
                dx: 0.0,
                dy,
                rotation_rad: 0.0,
                scale_x: scale * exit_scale,
                scale_y: scale * exit_scale,
                opacity: (enter_op * exit_op).clamp(0.0, 1.0),
                fill_progress: 1.0,
                hype_flash: 0.0,
            }
        }

        MotionMode::OrbitalArc => {
            let dir_sign = if (preset.direction == ArcDirection::RightToLeft) ^ ctx.user_orbital_reverse {
                1.0_f32
            } else {
                -1.0_f32
            };
            let radius = ctx.user_orbital_radius_px.max(380.0);
            let enter_deg = ctx.user_orbital_angle_deg.max(6.0) * dir_sign;
            let exit_deg = -(ctx.user_orbital_angle_deg.max(6.0) + 4.0) * dir_sign;
            let drift_deg = preset.drift_angle_deg * dir_sign;

            let stagger = (glyph.index as f32) * (preset.glyph_stagger_ms / 1000.0);
            let enter_t = (ctx.age_sec - stagger * 0.5).max(0.0);
            let s = damped_spring_unit(enter_t, stiffness * 0.82, damping_ratio.max(0.55));

            // Circle sweeps smoothly from right-bottom (+enter_deg) -> gentle live drift -> left-bottom (-exit_deg)
            let drift = (line_frac - 0.5) * -drift_deg;
            let exit_theta = ease_in_pow(exit_p, 1.45) * exit_deg;
            let theta_center_deg = (1.0 - s) * enter_deg + drift + exit_theta;
            let theta_center = theta_center_deg.to_radians();

            let arc_theta = glyph.center_x_offset / radius;
            let theta = theta_center + arc_theta;

            // Convert polar arc coordinates back to delta relative to flat line's (center_x_offset, 0)
            let arc_x = radius * theta.sin();
            let arc_y = radius * (1.0 - theta.cos());
            let dx = arc_x - glyph.center_x_offset;
            let sink_on_enter = (1.0 - ease_out_cubic((enter_t / 0.36).clamp(0.0, 1.0))) * (rise * 0.25);
            let sink_on_exit = ease_in_pow(exit_p, 1.5) * (rise * 0.55);
            let dy = arc_y + sink_on_enter + sink_on_exit;

            let rotation_rad = theta * preset.tilt_strength;
            let enter_scale = preset.scale_enter + (1.0 - preset.scale_enter) * s;
            let exit_scale = 1.0 - (1.0 - preset.scale_exit) * exit_p;
            let enter_op = (enter_t / 0.16).clamp(0.0, 1.0);
            let exit_op = 1.0 - exit_p.powf(if ctx.replaced_by_next { 0.65 } else { 1.1 });

            GlyphPose {
                dx,
                dy,
                rotation_rad,
                scale_x: enter_scale * exit_scale,
                scale_y: enter_scale * exit_scale,
                opacity: (enter_op * exit_op).clamp(0.0, 1.0),
                fill_progress: 1.0,
                hype_flash: 0.0,
            }
        }

        MotionMode::VinylDrum => {
            let enter_p = damped_spring_unit(ctx.age_sec, stiffness, damping_ratio);
            let angle_in = (1.0 - enter_p) * (PI * 0.46);
            let angle_out = ease_in_pow(exit_p, 1.5) * (-PI * 0.48);
            let a = angle_in + angle_out;
            let cos_a = a.cos().max(0.08);
            let sin_a = a.sin();
            let dy = sin_a * rise * 0.92;
            let enter_op = (ctx.age_sec / 0.15).clamp(0.0, 1.0);
            let exit_op = 1.0 - exit_p.powf(1.15);
            GlyphPose {
                dx: 0.0,
                dy,
                rotation_rad: 0.0,
                scale_x: 0.88 + 0.12 * cos_a,
                scale_y: cos_a,
                opacity: (enter_op * exit_op).clamp(0.0, 1.0),
                fill_progress: 1.0,
                hype_flash: 0.0,
            }
        }

        MotionMode::KaraokeSweep => {
            let s = damped_spring_unit(ctx.age_sec, stiffness, damping_ratio);
            let dy = (1.0 - s) * rise + ease_in_pow(exit_p, 1.6) * (rise + 10.0);
            let fill = ((line_frac - glyph.word_start_frac)
                / (glyph.word_end_frac - glyph.word_start_frac).max(0.04))
            .clamp(0.0, 1.0);
            let enter_op = (ctx.age_sec / 0.14).clamp(0.0, 1.0);
            let exit_op = 1.0 - exit_p.powf(1.2);
            GlyphPose {
                dx: 0.0,
                dy,
                rotation_rad: 0.0,
                scale_x: 0.94 + 0.06 * s,
                scale_y: 0.94 + 0.06 * s,
                opacity: (enter_op * exit_op).clamp(0.0, 1.0),
                fill_progress: fill,
                hype_flash: 0.0,
            }
        }

        MotionMode::KineticWords => {
            let delay = (glyph.word_index as f32) * (preset.glyph_stagger_ms / 1000.0);
            let wt = (ctx.age_sec - delay).max(0.0);
            let s = damped_spring_unit(wt, stiffness, damping_ratio);
            let exit_delay = (glyph.word_index as f32) * 0.032;
            let we = if ctx.is_exiting {
                ((ctx.exit_age_sec - exit_delay).max(0.0) / effective_exit_dur).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let dy = (1.0 - s) * rise + ease_in_pow(we, 1.55) * (rise + 18.0);
            let sc = (preset.scale_enter + (1.0 - preset.scale_enter) * s)
                * (1.0 - (1.0 - preset.scale_exit) * we);
            let op = (wt / 0.11).clamp(0.0, 1.0) * (1.0 - we.powf(1.15));
            GlyphPose {
                dx: 0.0,
                dy,
                rotation_rad: (1.0 - s) * -0.08 * if glyph.word_index % 2 == 0 { 1.0 } else { -1.0 },
                scale_x: sc,
                scale_y: sc,
                opacity: op.clamp(0.0, 1.0),
                fill_progress: 1.0,
                hype_flash: 0.0,
            }
        }

        MotionMode::RibbonDrift => {
            let enter_p = ease_out_cubic((ctx.age_sec / (preset.enter_ms as f32 / 1000.0).max(0.18)).clamp(0.0, 1.0));
            let drift_x = (1.0 - enter_p) * 140.0 + (line_frac - 0.5) * -44.0 - ease_in_pow(exit_p, 1.3) * 160.0;
            let wave = ((ctx.age_sec * 3.1) - glyph.norm_pos * 5.2).sin() * preset.float_amp_px;
            let rise_off = (1.0 - enter_p) * (rise * 0.35) + ease_in_pow(exit_p, 1.4) * (rise * 0.72);
            let op = (ctx.age_sec / 0.22).clamp(0.0, 1.0) * (1.0 - exit_p.powf(1.1));
            GlyphPose {
                dx: drift_x,
                dy: wave + rise_off,
                rotation_rad: (wave / 42.0).clamp(-0.08, 0.08),
                scale_x: 1.0,
                scale_y: 1.0,
                opacity: op.clamp(0.0, 1.0),
                fill_progress: 1.0,
                hype_flash: 0.0,
            }
        }

        MotionMode::CurtainFan => {
            let dist_from_center = (glyph.norm_pos - 0.5).abs() * 2.0; // 0 center .. 1 edge
            let delay = dist_from_center * (preset.glyph_stagger_ms / 1000.0) * 6.0;
            let gt = (ctx.age_sec - delay).max(0.0);
            let s = damped_spring_unit(gt, stiffness, damping_ratio);
            let side = if glyph.norm_pos >= 0.5 { 1.0 } else { -1.0 };
            let dx = side * (1.0 - s) * -32.0 * dist_from_center;
            let dy = (1.0 - s) * rise + ease_in_pow(exit_p, 1.55) * (rise + 14.0);
            let rot = side * (1.0 - s) * 0.32 * preset.tilt_strength + side * exit_p * 0.16;
            let sc = (preset.scale_enter + (1.0 - preset.scale_enter) * s) * (1.0 - 0.12 * exit_p);
            let op = (gt / 0.14).clamp(0.0, 1.0) * (1.0 - exit_p.powf(1.1));
            GlyphPose {
                dx,
                dy,
                rotation_rad: rot,
                scale_x: sc,
                scale_y: sc,
                opacity: op.clamp(0.0, 1.0),
                fill_progress: 1.0,
                hype_flash: 0.0,
            }
        }

        MotionMode::TypeWhisper => {
            let delay = (glyph.index as f32) * (preset.glyph_stagger_ms / 1000.0);
            let gt = (ctx.age_sec - delay).max(0.0);
            let p = ease_out_cubic((gt / 0.18).clamp(0.0, 1.0));
            let dy = (1.0 - p) * 14.0 + ease_in_pow(exit_p, 1.5) * rise * 0.65;
            let op = p * (1.0 - exit_p.powf(1.15));
            GlyphPose {
                dx: 0.0,
                dy,
                rotation_rad: 0.0,
                scale_x: 0.94 + 0.06 * p,
                scale_y: 0.94 + 0.06 * p,
                opacity: op.clamp(0.0, 1.0),
                fill_progress: 1.0,
                hype_flash: 0.0,
            }
        }

        MotionMode::BassBounce => {
            let s = damped_spring_unit(ctx.age_sec, stiffness, damping_ratio);
            let pulse = (ctx.beat_energy.clamp(0.0, 1.0)) * 0.075;
            let dy = (1.0 - s) * rise - pulse * 52.0 + ease_in_pow(exit_p, 1.65) * (rise + 14.0);
            let sc = (preset.scale_enter + (1.0 - preset.scale_enter) * s) * (1.0 + pulse) * (1.0 - 0.14 * exit_p);
            let op = (ctx.age_sec / 0.12).clamp(0.0, 1.0) * (1.0 - exit_p.powf(1.2));
            GlyphPose {
                dx: 0.0,
                dy,
                rotation_rad: 0.0,
                scale_x: sc,
                scale_y: sc,
                opacity: op.clamp(0.0, 1.0),
                fill_progress: 1.0,
                hype_flash: 0.0,
            }
        }
    };

    // Optional toggleable Hype / Drop chaos modifier layered on top of ANY preset!
    if ctx.hype_enabled && !ctx.is_exiting {
        let intensity = ctx.hype_intensity.clamp(0.0, 1.6);
        let hype = ctx.hype_level.clamp(0.0, 1.0);
        let hit = ctx.beat_hit.clamp(0.0, 1.0);
        let energy = ctx.beat_energy.clamp(0.0, 1.0);

        // Smooth ramp: calm during quiet verses, goes wild during drops/choruses/screams!
        let craze = ((hype - 0.18).max(0.0) / 0.82).powf(1.2) * intensity;
        let punch = (hit * 0.80 + energy * 0.25).clamp(0.0, 1.1) * intensity;

        let t = ctx.wall_time_sec;
        let gi = glyph.index as f32;
        let phase_x = t * 44.0 + gi * 1.93;
        let phase_y = t * 53.0 + gi * 2.71;
        let phase_r = t * 38.0 + gi * 1.47;

        let jitter_amp = (craze * 8.5 + punch * 3.8 * hype).clamp(0.0, 18.0);
        let jx = (phase_x.sin() * 0.65 + (phase_x * 1.7).cos() * 0.35) * jitter_amp;
        let jy = (phase_y.cos() * 0.65 + (phase_y * 1.5).sin() * 0.35) * jitter_amp
            - punch * 14.0 * (0.45 + 0.55 * hype) * ((gi * 0.9 - t * 9.0).sin().abs());

        let tilt = phase_r.sin() * (craze * 0.16 + hit * hype * 0.08).clamp(0.0, 0.26);
        let scale_pump = 1.0 + (punch * 0.13 + craze * 0.06).clamp(0.0, 0.26);

        pose.dx += jx;
        pose.dy += jy;
        pose.rotation_rad += tilt;
        pose.scale_x *= scale_pump;
        pose.scale_y *= scale_pump;
        pose.hype_flash = (hit * (0.35 + 0.65 * hype) * intensity).clamp(0.0, 1.0);
    }

    pose
}

/// Time (seconds) after which a preset's enter animation has visually settled to rest.
pub fn preset_settle_sec(preset: &AnimationPreset, word_count: usize, glyph_count: usize, reduced_motion: bool) -> f32 {
    if reduced_motion {
        return 0.24;
    }
    let stagger = (preset.glyph_stagger_ms / 1000.0).max(0.0);
    let base = (preset.enter_ms as f32 / 1000.0).max(0.25);
    match preset.mode {
        MotionMode::SpringPopFall => (base * 2.2).clamp(0.85, 1.35),
        MotionMode::OrbitalArc => (base * 2.1 + stagger * glyph_count as f32 * 0.5).clamp(0.95, 1.65),
        MotionMode::VinylDrum => (base * 2.1).clamp(0.85, 1.35),
        MotionMode::KaraokeSweep => (base * 2.0).clamp(0.75, 1.25),
        MotionMode::KineticWords => {
            (base * 2.0 + stagger * word_count.saturating_sub(1) as f32).clamp(0.90, 2.20)
        }
        MotionMode::RibbonDrift => base + 0.15,
        MotionMode::CurtainFan => (base * 2.0 + stagger * 6.0).clamp(0.90, 2.20),
        MotionMode::TypeWhisper => (0.24 + stagger * glyph_count.saturating_sub(1) as f32).clamp(0.45, 2.40),
        MotionMode::BassBounce => (base * 2.0).clamp(0.75, 1.25),
    }
}

/// Returns true if a preset continues moving smoothly during the steady hold phase.
pub fn preset_has_continuous_hold_motion(preset: &AnimationPreset, reduced_motion: bool) -> bool {
    if reduced_motion {
        return false;
    }
    match preset.mode {
        MotionMode::SpringPopFall => preset.float_amp_px.abs() > 0.05,
        MotionMode::OrbitalArc => preset.drift_angle_deg.abs() > 0.1,
        MotionMode::RibbonDrift | MotionMode::KaraokeSweep => true,
        MotionMode::VinylDrum
        | MotionMode::KineticWords
        | MotionMode::CurtainFan
        | MotionMode::TypeWhisper
        | MotionMode::BassBounce => false,
    }
}

pub fn builtin_presets() -> Vec<AnimationPreset> {
    vec![
        AnimationPreset {
            id: "spring_pop_fall".into(),
            name: "Alttan Fırlama".into(),
            description: "Ekranın altından yaylanarak yukarı fırlar, yumuşakça aşağı süzülür.".into(),
            mode: MotionMode::SpringPopFall,
            ..Default::default()
        },
        AnimationPreset {
            id: "orbital_arc".into(),
            name: "Yörünge Çemberi (Sağ→Sol)".into(),
            description: "Harfler alt kenardaki dev çember üzerinde sağdan sola dönüp alta iner.".into(),
            mode: MotionMode::OrbitalArc,
            enter_ms: 560,
            exit_ms: 720,
            rise_height_px: 118.0,
            stiffness: 240.0,
            damping_ratio: 0.72,
            scale_enter: 0.84,
            scale_exit: 0.78,
            glyph_stagger_ms: 0.0,
            radius_px: 1150.0,
            enter_angle_deg: 26.0,
            drift_angle_deg: 5.0,
            exit_angle_deg: -30.0,
            direction: ArcDirection::RightToLeft,
            tilt_strength: 1.0,
            float_amp_px: 1.4,
        },
        AnimationPreset {
            id: "wide_horizon_arc".into(),
            name: "Geniş Ufuk Çemberi".into(),
            description: "Daha yumuşak ve geniş dünya ufku eğrisiyle sağdan sola akış.".into(),
            mode: MotionMode::OrbitalArc,
            enter_ms: 600,
            exit_ms: 760,
            rise_height_px: 112.0,
            stiffness: 210.0,
            damping_ratio: 0.78,
            scale_enter: 0.90,
            scale_exit: 0.86,
            glyph_stagger_ms: 0.0,
            radius_px: 1900.0,
            enter_angle_deg: 20.0,
            drift_angle_deg: 3.5,
            exit_angle_deg: -22.0,
            direction: ArcDirection::RightToLeft,
            tilt_strength: 1.0,
            float_amp_px: 1.0,
        },
        AnimationPreset {
            id: "vinyl_drum".into(),
            name: "3B Plak Silindiri".into(),
            description: "Satır yatay bir silindir yüzeyinden öne dönüp yükselir, alta kıvrılır.".into(),
            mode: MotionMode::VinylDrum,
            enter_ms: 480,
            exit_ms: 580,
            rise_height_px: 108.0,
            stiffness: 260.0,
            damping_ratio: 0.68,
            scale_enter: 0.72,
            scale_exit: 0.68,
            ..Default::default()
        },
        AnimationPreset {
            id: "karaoke_sweep".into(),
            name: "Sinema Dolgu Akışı".into(),
            description: "İnce kontur alttan gelir, şarkıcı söyledikçe saf beyaz dolgu soldan sağa akar.".into(),
            mode: MotionMode::KaraokeSweep,
            enter_ms: 380,
            exit_ms: 540,
            rise_height_px: 110.0,
            stiffness: 290.0,
            damping_ratio: 0.70,
            scale_enter: 0.92,
            scale_exit: 0.90,
            ..Default::default()
        },
        AnimationPreset {
            id: "kinetic_words".into(),
            name: "Kelime Kelime Zıplama".into(),
            description: "Her kelime sırayla kendi yaylanma gecikmesiyle alttan fırlar.".into(),
            mode: MotionMode::KineticWords,
            enter_ms: 400,
            exit_ms: 580,
            rise_height_px: 122.0,
            stiffness: 340.0,
            damping_ratio: 0.52,
            scale_enter: 0.80,
            scale_exit: 0.82,
            glyph_stagger_ms: 55.0,
            ..Default::default()
        },
        AnimationPreset {
            id: "ribbon_drift".into(),
            name: "İpek Şerit Akışı".into(),
            description: "Yumuşak sinüs dalgasıyla sağdan sola akıp alt kenara erir.".into(),
            mode: MotionMode::RibbonDrift,
            enter_ms: 520,
            exit_ms: 680,
            rise_height_px: 95.0,
            stiffness: 210.0,
            damping_ratio: 0.80,
            float_amp_px: 4.5,
            ..Default::default()
        },
        AnimationPreset {
            id: "curtain_fan".into(),
            name: "Merkez Yelpaze".into(),
            description: "Harfler ortadan sağa ve sola yelpaze gibi açılarak yükselir.".into(),
            mode: MotionMode::CurtainFan,
            enter_ms: 500,
            exit_ms: 620,
            rise_height_px: 115.0,
            stiffness: 270.0,
            damping_ratio: 0.62,
            scale_enter: 0.78,
            scale_exit: 0.80,
            glyph_stagger_ms: 18.0,
            tilt_strength: 0.65,
            ..Default::default()
        },
        AnimationPreset {
            id: "type_whisper".into(),
            name: "Daktilo Belirme".into(),
            description: "Sakin/akustik şarkılar için harflerin sırayla belirdiği dingin mod.".into(),
            mode: MotionMode::TypeWhisper,
            enter_ms: 420,
            exit_ms: 540,
            rise_height_px: 56.0,
            stiffness: 240.0,
            damping_ratio: 0.88,
            scale_enter: 0.95,
            scale_exit: 0.95,
            glyph_stagger_ms: 22.0,
            ..Default::default()
        },
        AnimationPreset {
            id: "bass_bounce".into(),
            name: "Ritim Tepkili Fırlama".into(),
            description: "WASAPI ses enerjisiyle bas vuruşlarında canlı mikro nabız ve fırlama.".into(),
            mode: MotionMode::BassBounce,
            enter_ms: 380,
            exit_ms: 580,
            rise_height_px: 128.0,
            stiffness: 360.0,
            damping_ratio: 0.50,
            scale_enter: 0.86,
            scale_exit: 0.84,
            ..Default::default()
        },
    ]
}

pub fn load_presets_merging_dirs(dirs: &[&Path]) -> Vec<AnimationPreset> {
    let mut map: Vec<AnimationPreset> = builtin_presets();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()).map(|s| s.eq_ignore_ascii_case("json")) != Some(true) {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path) {
                let clean = raw.trim_start_matches('\u{FEFF}');
                if let Ok(preset) = serde_json::from_str::<AnimationPreset>(clean) {
                    if let Some(existing) = map.iter_mut().find(|p| p.id == preset.id) {
                        *existing = preset;
                    } else {
                        map.push(preset);
                    }
                }
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_glyph(offset: f32) -> GlyphMeta {
        GlyphMeta {
            index: 0,
            count: 10,
            word_index: 0,
            word_count: 3,
            center_x_offset: offset,
            line_width: 400.0,
            norm_pos: 0.5,
            word_start_frac: 0.0,
            word_end_frac: 0.5,
        }
    }

    #[test]
    fn orbital_arc_enters_from_right_rests_flat_exits_left_down() {
        let preset = builtin_presets().into_iter().find(|p| p.id == "orbital_arc").unwrap();
        let g = sample_glyph(0.0);

        let enter_ctx = EvalContext {
            age_sec: 0.02,
            hold_sec: 3.0,
            is_exiting: false,
            exit_age_sec: 0.0,
            replaced_by_next: false,
            reduced_motion: false,
            beat_energy: 0.0,
            beat_hit: 0.0,
            hype_level: 0.0,
            hype_enabled: false,
            hype_intensity: 0.85,
            wall_time_sec: 1.5,
            user_bounce: 0.65,
            user_softness: 0.70,
            user_rise_px: 120.0,
            user_orbital_radius_px: 1100.0,
            user_orbital_angle_deg: 28.0,
            user_orbital_reverse: false,
        };
        let p_enter = evaluate_glyph(&preset, &g, &enter_ctx);
        assert!(p_enter.dx > 100.0, "should enter from the right, got dx={}", p_enter.dx);
        assert!(p_enter.rotation_rad > 0.1, "should tilt right while entering");

        let mid_ctx = EvalContext { age_sec: 1.5, ..enter_ctx };
        let p_mid = evaluate_glyph(&preset, &g, &mid_ctx);
        assert!(p_mid.dx.abs() < 60.0, "should sit near center at rest");
        assert!(p_mid.rotation_rad.abs() < 0.08, "should be nearly level at peak");

        let exit_ctx = EvalContext { age_sec: 2.8, is_exiting: true, exit_age_sec: 0.6, ..enter_ctx };
        let p_exit = evaluate_glyph(&preset, &g, &exit_ctx);
        assert!(p_exit.dx < -100.0, "should exit towards the left, got dx={}", p_exit.dx);
        assert!(p_exit.dy > 40.0, "should drop downward off screen bottom");
        assert!(p_exit.rotation_rad < -0.1, "should tilt left while exiting");
    }

    #[test]
    fn spring_reaches_rest_cleanly() {
        let s = damped_spring_unit(2.0, 300.0, 0.6);
        assert!((s - 1.0).abs() < 0.01);
        let peak = damped_spring_unit(0.19, 300.0, 0.5);
        assert!(peak > 1.02, "underdamped spring should overshoot nicely");
    }

    #[test]
    fn hype_mode_is_inert_when_off_and_active_on_drop() {
        let preset = builtin_presets().into_iter().find(|p| p.id == "spring_pop_fall").unwrap();
        let g = sample_glyph(0.0);
        let off_ctx = EvalContext {
            age_sec: 1.5,
            hold_sec: 3.0,
            is_exiting: false,
            exit_age_sec: 0.0,
            replaced_by_next: false,
            reduced_motion: false,
            beat_energy: 1.0,
            beat_hit: 1.0,
            hype_level: 1.0,
            hype_enabled: false,
            hype_intensity: 1.0,
            wall_time_sec: 1.23,
            user_bounce: 0.65,
            user_softness: 0.70,
            user_rise_px: 120.0,
            user_orbital_radius_px: 1100.0,
            user_orbital_angle_deg: 28.0,
            user_orbital_reverse: false,
        };
        let p_off = evaluate_glyph(&preset, &g, &off_ctx);
        assert_eq!(p_off.hype_flash, 0.0);
        assert_eq!(p_off.rotation_rad, 0.0);

        let on_ctx = EvalContext { hype_enabled: true, ..off_ctx };
        let p_on = evaluate_glyph(&preset, &g, &on_ctx);
        assert!(p_on.scale_x > p_off.scale_x + 0.05, "hype should pump scale on drop");
        assert!(p_on.hype_flash > 0.5, "hype should flash glow on drop hit");
        assert!(p_on.dx.is_finite() && p_on.dy.is_finite() && p_on.rotation_rad.is_finite());
    }

    #[test]
    fn settle_and_hold_motion_classify_static_vs_ambient_presets() {
        let presets = builtin_presets();
        let find = |id: &str| presets.iter().find(|p| p.id == id).unwrap();
        assert!(!preset_has_continuous_hold_motion(find("vinyl_drum"), false));
        assert!(!preset_has_continuous_hold_motion(find("kinetic_words"), false));
        assert!(!preset_has_continuous_hold_motion(find("curtain_fan"), false));
        assert!(!preset_has_continuous_hold_motion(find("type_whisper"), false));
        assert!(preset_has_continuous_hold_motion(find("spring_pop_fall"), false));
        assert!(preset_has_continuous_hold_motion(find("orbital_arc"), false));
        assert!(preset_has_continuous_hold_motion(find("karaoke_sweep"), false));
        assert!(!preset_has_continuous_hold_motion(find("orbital_arc"), true));
        assert!((preset_settle_sec(find("vinyl_drum"), 3, 20, true) - 0.24).abs() < 0.001);
        assert!(preset_settle_sec(find("kinetic_words"), 6, 30, false) > preset_settle_sec(find("vinyl_drum"), 6, 30, false));
    }
}
