use crate::font_loader::copy_font_into_user_dir;
use crate::state::SharedState;
use eframe::egui::{
    self, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};
use sozakisi_anim::{evaluate_glyph, EvalContext, GlyphMeta, MotionMode};
use sozakisi_core::{
    build_estimated_timeline, parse_lrc, parse_srt_or_vtt, AppSettings, LyricDocument,
    PositionPreset, VisualStyle,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

const ICON_64_RGBA: &[u8] = include_bytes!("../../../assets/icon_64.rgba");

// Warm Obsidian Vinyl Design Tokens
const BG_WINDOW: Color32 = Color32::from_rgb(0x0E, 0x0E, 0x11);
const BG_SIDEBAR: Color32 = Color32::from_rgb(0x13, 0x13, 0x17);
const BG_CARD: Color32 = Color32::from_rgb(0x19, 0x19, 0x1F);
const BG_ELEVATED: Color32 = Color32::from_rgb(0x23, 0x23, 0x2B);
const BG_HOVER: Color32 = Color32::from_rgb(0x2C, 0x2C, 0x36);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(0x27, 0x27, 0x31);
const BORDER_STRONG: Color32 = Color32::from_rgb(0x3B, 0x3B, 0x48);
const FG_PRIMARY: Color32 = Color32::from_rgb(0xFA, 0xF6, 0xF2);
const FG_SECONDARY: Color32 = Color32::from_rgb(0xC6, 0xC1, 0xBC);
const FG_MUTED: Color32 = Color32::from_rgb(0x9A, 0x95, 0x90);
const ACCENT: Color32 = Color32::from_rgb(0xFF, 0x3B, 0x47);
const ACCENT_SOFT: Color32 = Color32::from_rgba_premultiplied(0x3A, 0x14, 0x19, 0xFF);
const STATUS_OK: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
const STATUS_WARN: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);
const STATUS_ERR: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);

#[derive(Clone, Copy, PartialEq, Eq)]
enum StudioTab {
    Animation,
    FontStyle,
    LyricsSources,
    SystemHotkeys,
}

pub struct StudioApp {
    state: SharedState,
    tab: StudioTab,
    search_query: String,
    custom_lrc: String,
    last_synced_key: String,
    preview_start: Instant,
    status_msg: Option<(String, Instant)>,
    logo_tex: Option<egui::TextureHandle>,
    was_visible: bool,
    rt: tokio::runtime::Handle,
}

impl StudioApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        state: SharedState,
        rt: tokio::runtime::Handle,
    ) -> Self {
        Self::install_fonts_and_style(&cc.egui_ctx);
        let initial_q = state
            .media
            .current_track()
            .map(|t| format!("{} {}", t.artist, t.title).trim().to_string())
            .unwrap_or_default();
        let logo_img = egui::ColorImage::from_rgba_unmultiplied([64, 64], ICON_64_RGBA);
        let logo_tex = Some(cc.egui_ctx.load_texture(
            "sozakisi_logo",
            logo_img,
            egui::TextureOptions::LINEAR,
        ));
        Self {
            state,
            tab: StudioTab::Animation,
            search_query: initial_q,
            custom_lrc: String::new(),
            last_synced_key: String::new(),
            preview_start: Instant::now(),
            status_msg: None,
            logo_tex,
            was_visible: true,
            rt,
        }
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = Some((msg.into(), Instant::now()));
    }

    fn install_fonts_and_style(ctx: &egui::Context) {
        let mut fonts = FontDefinitions::default();
        if let Ok(reg) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            fonts
                .font_data
                .insert("segoe_reg".into(), Arc::new(FontData::from_owned(reg)));
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_reg".into());
        }
        if let Ok(bold) = std::fs::read(r"C:\Windows\Fonts\segoeuib.ttf") {
            fonts
                .font_data
                .insert("segoe_bold".into(), Arc::new(FontData::from_owned(bold)));
            fonts
                .families
                .insert(FontFamily::Name("Bold".into()), vec!["segoe_bold".into()]);
        }
        ctx.set_fonts(fonts);

        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(10.0, 10.0);
        style.spacing.button_padding = Vec2::new(14.0, 8.0);
        style.spacing.window_margin = egui::Margin::same(0);
        style.spacing.scroll.bar_width = 7.0;

        let mut v = egui::Visuals::dark();
        v.panel_fill = BG_WINDOW;
        v.window_fill = BG_WINDOW;
        v.extreme_bg_color = Color32::from_rgb(0x13, 0x13, 0x18);
        v.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
        v.window_corner_radius = egui::CornerRadius::same(14);
        v.widgets.noninteractive.bg_fill = BG_CARD;
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, FG_SECONDARY);
        v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(10);
        v.widgets.inactive.bg_fill = BG_ELEVATED;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, FG_PRIMARY);
        v.widgets.inactive.corner_radius = egui::CornerRadius::same(9);
        v.widgets.hovered.bg_fill = BG_HOVER;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
        v.widgets.hovered.corner_radius = egui::CornerRadius::same(9);
        v.widgets.active.bg_fill = ACCENT;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
        v.widgets.active.corner_radius = egui::CornerRadius::same(9);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0_f32, FG_PRIMARY);
        v.override_text_color = Some(FG_PRIMARY);
        style.visuals = v;
        ctx.set_style(style);
    }

    fn bold_font(size: f32) -> FontId {
        FontId::new(size, FontFamily::Name("Bold".into()))
    }

    fn body_font(size: f32) -> FontId {
        FontId::new(size, FontFamily::Proportional)
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
                    match copy_font_into_user_dir(&path) {
                        Ok(dest) => {
                            self.state.fonts_rev.fetch_add(1, Ordering::Release);
                            self.set_status(format!(
                                "Font eklendi: {}",
                                dest.file_name().unwrap_or_default().to_string_lossy()
                            ));
                        }
                        Err(e) => self.set_status(e),
                    }
                } else if matches!(ext.as_str(), "lrc" | "srt" | "vtt" | "txt") {
                    if let Ok(content) = std::fs::read_to_string(&path) {
                        self.import_lyric_content(&content, &ext);
                    }
                } else if ext == "json" {
                    let dest = AppSettings::user_animations_dir()
                        .join(path.file_name().unwrap_or_default());
                    if std::fs::copy(&path, &dest).is_ok() {
                        self.state.reload_presets();
                        self.set_status("Özel animasyon eklendi");
                    }
                }
            }
        }
    }

    fn import_lyric_content(&mut self, content: &str, ext: &str) {
        let Some(track) = self.state.media.current_track() else {
            self.set_status("Önce bir şarkı açın");
            return;
        };
        let (lines, offset, has_word, synced) = if ext == "srt" || ext == "vtt" {
            let l = parse_srt_or_vtt(content);
            (l, 0.0, false, true)
        } else if sozakisi_core::looks_like_lrc(content) {
            let (l, o, w) = parse_lrc(content);
            (l, o, w, true)
        } else {
            (
                build_estimated_timeline(content, track.duration_sec),
                0.0,
                false,
                false,
            )
        };
        let doc = LyricDocument {
            track_key: track.track_key(),
            track_name: track.title,
            artist_name: track.artist,
            album_name: track.album,
            duration_sec: track.duration_sec,
            source: "İçe Aktarılan".into(),
            is_synced: synced,
            has_word_sync: has_word,
            is_instrumental: false,
            is_user_custom: true,
            lrc_offset_sec: offset,
            speed_ratio: 1.0,
            raw_content: content.to_string(),
            lines,
        };
        self.state.lyrics.save_custom_document(&doc);
        *self.state.current_doc.write().unwrap() = Some(doc);
        *self.state.lyrics_status.write().unwrap() = "Özel söz uygulandı".into();
        self.set_status("Sözler kaydedildi");
    }

    fn draw_title_bar(&self, ctx: &egui::Context, snap: &sozakisi_core::MediaSnapshot) {
        egui::TopBottomPanel::top("custom_title_bar")
            .exact_height(54.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(egui::Margin::symmetric(18, 0))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                let bar_rect = ui.max_rect();
                let drag = ui.interact(
                    bar_rect.shrink2(Vec2::new(110.0, 0.0)),
                    egui::Id::new("title_drag"),
                    Sense::click_and_drag(),
                );
                if drag.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                ui.horizontal_centered(|ui| {
                    if let Some(tex) = &self.logo_tex {
                        ui.image((tex.id(), Vec2::splat(28.0)));
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(RichText::new("Söz").font(Self::bold_font(19.0)).color(FG_PRIMARY));
                        ui.label(RichText::new("Akışı").font(Self::bold_font(19.0)).color(ACCENT));
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new("Stüdyo").font(Self::body_font(13.0)).color(FG_MUTED));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Hide Studio cleanly via Win32 SW_HIDE (reliable on Windows; avoids eframe black frozen box!)
                        if icon_window_btn(ui, "win_close", true) {
                            self.state.studio_visible.store(false, Ordering::Release);
                            crate::overlay::hide_studio_win32(&self.state);
                        }
                        if icon_window_btn(ui, "win_min", false) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                        ui.add_space(12.0);

                        // Status pill
                        let (dot_col, txt) = if snap.track.is_some() && snap.is_playing {
                            (STATUS_OK, "Canlı senkron")
                        } else if snap.track.is_some() {
                            (STATUS_WARN, "Duraklatıldı")
                        } else {
                            (STATUS_WARN, "Şarkı bekleniyor")
                        };
                        egui::Frame::new()
                            .fill(BG_ELEVATED)
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .corner_radius(14.0)
                            .inner_margin(egui::Margin::symmetric(12, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    let (dr, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                    ui.painter().circle_filled(dr.center(), 4.0, dot_col);
                                    ui.label(RichText::new(txt).font(Self::body_font(12.5)).color(FG_SECONDARY));
                                });
                            });
                    });
                });
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, snap: &sozakisi_core::MediaSnapshot) {
        egui::SidePanel::left("studio_sidebar")
            .exact_width(218.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(egui::Margin::symmetric(14, 18))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for (tab, label, kind) in [
                        (StudioTab::Animation, "Animasyonlar", NavIcon::Motion),
                        (StudioTab::FontStyle, "Yazı ve stil", NavIcon::Type),
                        (StudioTab::LyricsSources, "Sözler ve kaynak", NavIcon::Lyrics),
                        (StudioTab::SystemHotkeys, "Kısayol ve sistem", NavIcon::System),
                    ] {
                        if sidebar_nav_item(ui, label, kind, self.tab == tab) {
                            self.tab = tab;
                            if tab == StudioTab::Animation {
                                self.preview_start = Instant::now();
                            }
                        }
                    }
                });

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    // Footer telemetry
                    let fps = self.state.fps_estimate.load(Ordering::Relaxed);
                    ui.label(
                        RichText::new(if fps > 0 {
                            format!("{fps} FPS • Overlay")
                        } else {
                            "0 FPS • Boşta".into()
                        })
                        .font(Self::body_font(12.0))
                        .color(FG_MUTED),
                    );
                    ui.add_space(6.0);

                    // Lock/unlock drag shortcut button
                    let locked = self.state.settings.read().unwrap().is_locked;
                    let lock_lbl = if locked { "Konumu taşı" } else { "Konumu kilitle" };
                    if full_ghost_btn(ui, lock_lbl, !locked) {
                        self.state.update_settings(|s| s.is_locked = !s.is_locked);
                    }
                    ui.add_space(8.0);

                    // Compact Now-Playing card
                    egui::Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(13.0)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                            if let Some(track) = &snap.track {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&track.title)
                                            .font(Self::bold_font(13.5))
                                            .color(FG_PRIMARY),
                                    )
                                    .truncate(),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&track.artist)
                                            .font(Self::body_font(12.5))
                                            .color(FG_MUTED),
                                    )
                                    .truncate(),
                                );
                                ui.add_space(6.0);
                                // Progress bar
                                let frac = if track.duration_sec > 0.0 {
                                    (snap.position_sec / track.duration_sec).clamp(0.0, 1.0) as f32
                                } else {
                                    0.0
                                };
                                let (pb, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
                                ui.painter().rect_filled(pb, 2.0, BG_ELEVATED);
                                let filled = Rect::from_min_size(pb.min, Vec2::new(pb.width() * frac, pb.height()));
                                ui.painter().rect_filled(filled, 2.0, ACCENT);
                                ui.add_space(3.0);
                                let cur = fmt_time(snap.position_sec);
                                let tot = if track.duration_sec > 0.0 {
                                    fmt_time(track.duration_sec)
                                } else {
                                    "--:--".into()
                                };
                                ui.label(
                                    RichText::new(format!("{cur} / {tot}"))
                                        .font(Self::body_font(11.5))
                                        .color(FG_SECONDARY),
                                );
                                ui.add_space(6.0);
                            } else {
                                ui.label(
                                    RichText::new("Müzik bekleniyor")
                                        .font(Self::bold_font(13.5))
                                        .color(FG_PRIMARY),
                                );
                                ui.label(
                                    RichText::new("YouTube Music'ten bir şarkı açın.")
                                        .font(Self::body_font(12.0))
                                        .color(FG_MUTED),
                                );
                                ui.add_space(6.0);
                            }

                            ui.horizontal(|ui| {
                                let w = (ui.available_width() - 12.0) / 3.0;
                                if media_icon_btn(ui, "prev", Vec2::new(w, 32.0), MediaIcon::Prev) {
                                    self.state.media.prev_track();
                                }
                                let ic = if snap.is_playing { MediaIcon::Pause } else { MediaIcon::Play };
                                if media_icon_btn(ui, "play", Vec2::new(w, 32.0), ic) {
                                    self.state.media.toggle_play_pause();
                                }
                                if media_icon_btn(ui, "next", Vec2::new(w, 32.0), MediaIcon::Next) {
                                    self.state.media.next_track();
                                }
                            });
                            });
                        });
                    ui.add_space(10.0);
                });
            });
    }

    fn draw_live_preview(&self, ui: &mut egui::Ui) {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 158.0), Sense::hover());
        let painter = ui.painter_at(rect);

        // Simulated calm obsidian desktop sky + subtle taskbar silhouette at bottom
        painter.rect_filled(rect, 15.0, Color32::from_rgb(0x13, 0x14, 0x1B));
        let taskbar = Rect::from_min_max(Pos2::new(rect.left() + 1.0, rect.bottom() - 26.0), Pos2::new(rect.right() - 1.0, rect.bottom() - 1.0));
        painter.rect_filled(taskbar, egui::CornerRadius { nw: 0, ne: 0, sw: 14, se: 14 }, Color32::from_rgb(0x1D, 0x1E, 0x26));
        for i in -3..=3 {
            let ix = taskbar.center().x + i as f32 * 22.0;
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(ix, taskbar.center().y), Vec2::splat(10.0)),
                3.0,
                Color32::from_rgb(0x3A, 0x3C, 0x48),
            );
        }
        painter.rect_stroke(rect, 15.0, Stroke::new(1.0_f32, BORDER_SUBTLE), StrokeKind::Inside);

        let settings = self.state.settings.read().unwrap().clone();
        let preset = self.state.active_preset(None);

        // Draw subtle dashed orbital guide arc when viewing circular mode
        let cx = rect.center().x;
        let cy = taskbar.top() - 36.0;
        if preset.mode == MotionMode::OrbitalArc {
            let r = (settings.orbital_radius_px * 0.58).clamp(380.0, 1100.0);
            let mut prev = None;
            for step in -24..=24 {
                let th = (step as f32 * 1.1).to_radians();
                let pt = Pos2::new(cx + r * th.sin(), cy + r * (1.0 - th.cos()));
                if pt.y <= taskbar.top() - 2.0 && pt.x >= rect.left() + 12.0 && pt.x <= rect.right() - 12.0 {
                    if let Some(p0) = prev {
                        if step % 2 == 0 {
                            painter.line_segment([p0, pt], Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0xFF, 0x3B, 0x47, 70)));
                        }
                    }
                    prev = Some(pt);
                } else {
                    prev = None;
                }
            }
        }

        let cycle = 3.2_f32;
        let t = self.preview_start.elapsed().as_secs_f32() % cycle;
        let exiting = t >= 2.25;
        let exit_age = if exiting { t - 2.25 } else { 0.0 };

        let snap = self.state.snapshot();
        let sim_hype = if settings.hype_mode_enabled {
            if snap.hype_level > 0.05 { snap.hype_level } else { ((t * 1.9).sin().max(0.0)).powf(1.2) }
        } else {
            0.0
        };
        let sim_hit = if settings.hype_mode_enabled {
            if snap.beat_hit > 0.05 { snap.beat_hit } else { ((t * 6.0).sin().max(0.0)).powf(4.0) }
        } else {
            0.0
        };

        let ctx = EvalContext {
            age_sec: t,
            hold_sec: 2.25,
            is_exiting: exiting,
            exit_age_sec: exit_age,
            replaced_by_next: false,
            reduced_motion: settings.reduced_motion,
            beat_energy: snap.beat_energy.max(((t * 5.0).sin().max(0.0)).powf(3.0) * 0.7),
            beat_hit: sim_hit,
            hype_level: sim_hype,
            hype_enabled: settings.hype_mode_enabled,
            hype_intensity: settings.hype_intensity,
            wall_time_sec: self.preview_start.elapsed().as_secs_f32(),
            user_bounce: settings.launch_bounce,
            user_softness: settings.fall_softness,
            user_rise_px: 54.0,
            user_orbital_radius_px: (settings.orbital_radius_px * 0.58).clamp(380.0, 1100.0),
            user_orbital_angle_deg: settings.orbital_angle_deg,
            user_orbital_reverse: settings.orbital_reverse,
        };

        let sample = "Sözler alttan yörüngeyle akıyor";
        let chars: Vec<char> = sample.chars().collect();
        let n = chars.len();
        let spacing = 13.8_f32;
        let total_w = n as f32 * spacing;

        for (i, ch) in chars.iter().enumerate() {
            let offset = i as f32 * spacing - total_w * 0.5 + spacing * 0.5;
            let meta = GlyphMeta {
                index: i,
                count: n,
                word_index: i / 7,
                word_count: 4,
                center_x_offset: offset,
                line_width: total_w,
                norm_pos: i as f32 / n.saturating_sub(1).max(1) as f32,
                word_start_frac: i as f32 / n as f32,
                word_end_frac: (i + 1) as f32 / n as f32,
            };
            let pose = evaluate_glyph(&preset, &meta, &ctx);
            if pose.opacity <= 0.02 {
                continue;
            }
            let pos = Pos2::new(cx + offset + pose.dx, cy + pose.dy * 0.58);
            if pos.y > taskbar.bottom() {
                continue;
            }
            let a = (pose.opacity * 255.0).clamp(0.0, 255.0) as u8;
            let font_id = Self::bold_font((25.0 * pose.scale_y).clamp(13.0, 32.0));
            painter.text(pos + Vec2::new(0.0, 1.8), Align2::CENTER_CENTER, ch.to_string(), font_id.clone(), Color32::from_rgba_unmultiplied(0, 0, 0, a));
            painter.text(pos, Align2::CENTER_CENTER, ch.to_string(), font_id, Color32::from_rgba_unmultiplied(255, 255, 255, a));
        }

        painter.text(
            Pos2::new(rect.left() + 16.0, rect.top() + 12.0),
            Align2::LEFT_TOP,
            format!("Canlı önizleme  •  {}", preset.name),
            Self::body_font(12.5),
            FG_MUTED,
        );
    }

    fn ui_animation_tab(&mut self, ui: &mut egui::Ui) {
        self.draw_live_preview(ui);
        ui.add_space(16.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Animasyon stili").font(Self::bold_font(17.0)).color(FG_PRIMARY));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if accent_btn(ui, "Ekranda test et") {
                    self.state.push_demo();
                }
                if ghost_btn(ui, "JSON yenile") {
                    self.state.reload_presets();
                    self.set_status("Animasyonlar yenilendi");
                }
                if ghost_btn(ui, "Klasörü aç") {
                    let _ = std::process::Command::new("explorer")
                        .arg(AppSettings::user_animations_dir())
                        .spawn();
                }
            });
        });
        ui.add_space(8.0);

        let presets = self.state.presets.read().unwrap().clone();
        let cur_id = self.state.settings.read().unwrap().animation_id.clone();

        // Spacious 2-column selectable card grid
        let cols = 2;
        let gap = 12.0;
        let card_w = (ui.available_width() - gap) / cols as f32;
        for row in presets.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for p in row {
                    let selected = p.id == cur_id;
                    if preset_card(ui, &p.id, &p.name, &p.description, selected, card_w) {
                        let id = p.id.clone();
                        self.state.update_settings(|s| s.animation_id = id);
                        self.preview_start = Instant::now();
                        self.state.push_demo();
                    }
                }
            });
            ui.add_space(8.0);
        }

        ui.add_space(10.0);
        let mut s = self.state.settings.read().unwrap().clone();
        let mut changed = false;
        let snap = self.state.snapshot();

        section_card(ui, "Çıldırma / drop modu (sese ve vurgulara tepkili)", |ui| {
            changed |= toggle_switch(ui, &mut s.hype_mode_enabled, "Şarkının heyecanlı kısımlarında ve bas vuruşlarında yazılar coşsun");
            if s.hype_mode_enabled {
                ui.add_space(4.0);
                changed |= styled_slider(
                    ui,
                    &mut s.hype_intensity,
                    0.2..=1.5,
                    "Coşku ve titreşim şiddeti",
                    |v| format!("%{:.0}", v * 100.0),
                );
                ui.add_space(4.0);
                let mood = if snap.hype_level >= 0.65 {
                    ("COŞTU!", ACCENT)
                } else if snap.hype_level >= 0.30 {
                    ("Yükseliyor", STATUS_WARN)
                } else {
                    ("Sakin", FG_MUTED)
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Canlı coşku seviyesi").font(Self::body_font(13.0)).color(FG_SECONDARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(mood.0).font(Self::bold_font(13.0)).color(mood.1));
                    });
                });
                let (mr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
                ui.painter().rect_filled(mr, 4.0, Color32::from_rgb(0x28, 0x28, 0x32));
                let fill_w = mr.width() * snap.hype_level.clamp(0.0, 1.0);
                let bar_col = if snap.beat_hit > 0.4 {
                    Color32::from_rgb(0xFF, 0x7A, 0x59)
                } else {
                    mood.1
                };
                ui.painter().rect_filled(Rect::from_min_size(mr.min, Vec2::new(fill_w, mr.height())), 4.0, bar_col);
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Kısayol: Ctrl + Alt + H ile istediğin an açıp kapatabilirsin.")
                        .font(Self::body_font(12.0))
                        .color(FG_MUTED),
                );
            }
        });

        ui.add_space(12.0);

        section_card(ui, "Hareket ve yörünge ayarları", |ui| {
            changed |= styled_slider(ui, &mut s.launch_distance_px, 24.0..=220.0, "Alttan yükselme mesafesi", |v| format!("{v:.0} px"));
            changed |= styled_slider(ui, &mut s.launch_bounce, 0.0..=1.0, "Fırlama enerjisi (yaylanma)", |v| format!("%{:.0}", v * 100.0));
            changed |= styled_slider(ui, &mut s.fall_softness, 0.0..=1.0, "Düşüş yumuşaklığı", |v| format!("%{:.0}", v * 100.0));
            let mut idle = s.idle_hide_sec as f32;
            if styled_slider(ui, &mut idle, 2.0..=12.0, "Uzun boşlukta gizlenme", |v| format!("{v:.1} sn")) {
                s.idle_hide_sec = idle as f64;
                changed = true;
            }

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            changed |= styled_slider(ui, &mut s.orbital_radius_px, 500.0..=2600.0, "Çember yarıçapı (yörünge)", |v| format!("{v:.0} px"));
            changed |= styled_slider(ui, &mut s.orbital_angle_deg, 8.0..=45.0, "Giriş ve çıkış eğimi", |v| format!("{v:.0}°"));
            ui.add_space(6.0);
            changed |= toggle_switch(ui, &mut s.orbital_reverse, "Ters yöne döndür (Sol → Sağ)");
            changed |= toggle_switch(ui, &mut s.enable_wasapi_beat, "Müziğin bas ritmine hafif tepki (Ritim Tepkili Fırlama / WASAPI)");
            changed |= toggle_switch(ui, &mut s.reduced_motion, "Hareketi azalt (yalnızca yumuşak solma)");
        });

        if changed {
            self.state.update_settings(|dst| *dst = s);
        }
    }

    fn ui_font_style_tab(&mut self, ui: &mut egui::Ui) {
        self.draw_live_preview(ui);
        ui.add_space(16.0);

        let mut s = self.state.settings.read().unwrap().clone();
        let mut changed = false;

        section_card(ui, "Yazı tipi (sürükle-bırak destekli)", |ui| {
            ui.label(
                RichText::new("Herhangi bir .ttf, .otf veya .ttc dosyasını bu pencereye sürükleyip bırakabilirsin; anında uygulanır.")
                    .font(Self::body_font(13.0))
                    .color(FG_MUTED),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if accent_btn(ui, "Font dosyası seç...") {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Font", &["ttf", "otf", "ttc"])
                        .pick_file()
                    {
                        match copy_font_into_user_dir(&path) {
                            Ok(dest) => {
                                self.state.fonts_rev.fetch_add(1, Ordering::Release);
                                self.set_status(format!(
                                    "Font yüklendi: {}",
                                    dest.file_name().unwrap_or_default().to_string_lossy()
                                ));
                            }
                            Err(e) => self.set_status(e),
                        }
                    }
                }
                if ghost_btn(ui, "fonts/ klasörünü aç") {
                    let _ = std::process::Command::new("explorer")
                        .arg(AppSettings::user_fonts_dir())
                        .spawn();
                }
            });
            ui.add_space(8.0);

            let custom_fonts = self.state.custom_fonts.read().unwrap().clone();
            ui.horizontal(|ui| {
                ui.label(RichText::new("Aktif yazı tipi").font(Self::body_font(14.0)).color(FG_SECONDARY));
                ui.add_space(12.0);
                egui::ComboBox::from_id_salt("font_picker")
                    .width(280.0)
                    .selected_text(RichText::new(&s.font_family).font(Self::body_font(14.0)))
                    .show_ui(ui, |ui| {
                        for sys in ["Segoe UI Variable Display", "Segoe UI", "Bahnschrift", "Cascadia Code"] {
                            if ui.selectable_value(&mut s.font_family, sys.into(), sys).changed() {
                                changed = true;
                            }
                        }
                        for cf in &custom_fonts {
                            let lbl = format!("{} (Özel)", cf.family_name);
                            if ui.selectable_value(&mut s.font_family, cf.family_name.clone(), lbl).changed() {
                                changed = true;
                            }
                        }
                    });
            });
        });

        ui.add_space(12.0);

        section_card(ui, "Görünüm ve okunabilirlik", |ui| {
            ui.horizontal(|ui| {
                if seg_btn(ui, "Yalnızca yazı (arka plansız)", s.visual_style == VisualStyle::FloatingText) {
                    s.visual_style = VisualStyle::FloatingText;
                    changed = true;
                }
                if seg_btn(ui, "Cam kapsül", s.visual_style == VisualStyle::GlassPill) {
                    s.visual_style = VisualStyle::GlassPill;
                    changed = true;
                }
            });
            ui.add_space(8.0);
            changed |= styled_slider(ui, &mut s.font_size, 18.0..=58.0, "Yazı boyutu", |v| format!("{v:.0} px"));
            let mut wt = s.font_weight as f32;
            if styled_slider(ui, &mut wt, 300.0..=900.0, "Yazı kalınlığı", |v| format!("{v:.0}")) {
                s.font_weight = ((wt / 100.0).round() * 100.0) as u16;
                changed = true;
            }
            changed |= styled_slider(ui, &mut s.stroke_width, 0.0..=9.0, "Kontur kalınlığı", |v| format!("{v:.1} px"));
            changed |= styled_slider(ui, &mut s.shadow_opacity, 0.0..=1.0, "Gölge yoğunluğu", |v| format!("%{:.0}", v * 100.0));
            changed |= styled_slider(ui, &mut s.letter_spacing_px, -2.0..=8.0, "Harf aralığı", |v| format!("{v:.1} px"));
            if s.visual_style == VisualStyle::GlassPill {
                changed |= styled_slider(ui, &mut s.backdrop_opacity, 0.3..=0.98, "Kapsül koyuluğu", |v| format!("%{:.0}", v * 100.0));
            }
            ui.add_space(6.0);
            changed |= toggle_switch(ui, &mut s.overlay_enabled, "Söz katmanı açık");
            changed |= toggle_switch(ui, &mut s.show_next_line, "Sonraki satır önizlemesi");
            changed |= toggle_switch(ui, &mut s.show_translation, "Çeviri alt satırı (varsa)");
            changed |= toggle_switch(ui, &mut s.use_album_accent, "Albüm kapağı rengi vurgusu");
        });

        ui.add_space(12.0);

        section_card(ui, "Ekran konumu ve gizlilik", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (preset, name) in [
                    (PositionPreset::BottomCenter, "En alt orta"),
                    (PositionPreset::TopCenter, "Üst orta"),
                    (PositionPreset::BelowTabs, "Sekmelerin altı"),
                    (PositionPreset::TopLeft, "Üst sol"),
                    (PositionPreset::TopRight, "Üst sağ"),
                ] {
                    if seg_btn(ui, name, s.position_preset == preset) {
                        s.position_preset = preset;
                        changed = true;
                    }
                }
            });
            ui.add_space(8.0);
            let mut bm = s.bottom_margin_px as f32;
            if styled_slider(ui, &mut bm, 16.0..=200.0, "Alt kenardan yükseklik", |v| format!("{v:.0} px")) {
                s.bottom_margin_px = bm as i32;
                changed = true;
            }
            changed |= toggle_switch(ui, &mut s.exclude_from_capture, "Ekran paylaşımında gizle (Discord / Zoom)");
        });

        if changed {
            self.state.update_settings(|dst| *dst = s);
        }
    }

    fn ui_lyrics_tab(&mut self, ui: &mut egui::Ui) {
        let mut s = self.state.settings.read().unwrap().clone();
        let mut changed = false;

        section_card(ui, "Zamanlama ince ayarı", |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Genel kayma: {:+.2} sn", s.global_offset_sec))
                        .font(Self::bold_font(15.0))
                        .color(FG_PRIMARY),
                );
                ui.add_space(16.0);
                for d in [-0.5_f64, -0.1, 0.0, 0.1, 0.5] {
                    let lbl = if d == 0.0 { "Sıfırla".into() } else { format!("{d:+.1}") };
                    if ghost_btn(ui, &lbl) {
                        s.global_offset_sec = if d == 0.0 {
                            0.0
                        } else {
                            ((s.global_offset_sec + d) * 100.0).round() / 100.0
                        };
                        changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            changed |= toggle_switch(ui, &mut s.auto_speed_scale, "Slowed / Sped-Up parçalarda zamanı otomatik ölçekle");
        });

        if changed {
            self.state.update_settings(|dst| *dst = s);
        }

        ui.add_space(12.0);

        section_card(ui, "Çoklu sağlayıcı söz arama (LRCLIB • NetEase • KuGou)", |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.search_query)
                        .font(Self::body_font(14.0))
                        .desired_width((ui.available_width() - 250.0).max(200.0))
                        .margin(Vec2::new(12.0, 9.0)),
                );
                if accent_btn(ui, "Ara") {
                    let q = self.search_query.clone();
                    let st = self.state.clone();
                    let dur = st.media.current_track().map(|t| t.duration_sec).unwrap_or(0.0);
                    *st.search_status.write().unwrap() = "Aranıyor...".into();
                    self.rt.spawn(async move {
                        let res = st.lyrics.manual_search(&q, dur).await;
                        *st.search_status.write().unwrap() = format!("{} sonuç", res.len());
                        *st.search_results.write().unwrap() = res;
                    });
                }
                if ghost_btn(ui, ".lrc / .srt seç") {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Söz", &["lrc", "srt", "vtt", "txt"])
                        .pick_file()
                    {
                        if let Ok(raw) = std::fs::read_to_string(&p) {
                            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("lrc").to_lowercase();
                            self.import_lyric_content(&raw, &ext);
                        }
                    }
                }
            });

            let results = self.state.search_results.read().unwrap().clone();
            if !results.is_empty() {
                ui.add_space(8.0);
                for r in results.iter().take(10) {
                    let row_lbl = format!("{} — {}", r.artist_name, r.track_name);
                    let meta = format!("{} • {} • {}", r.provider, r.badge(), r.format_duration());
                    if result_row(ui, &r.id, &row_lbl, &meta, r.corruption_warning) {
                        if let Some(track) = self.state.media.current_track() {
                            let chosen = r.clone();
                            let st = self.state.clone();
                            let auto = st.settings.read().unwrap().auto_speed_scale;
                            self.rt.spawn(async move {
                                if let Some(doc) = st.lyrics.apply_search_result(&track, chosen, auto).await {
                                    *st.lyrics_status.write().unwrap() =
                                        format!("{} • {} satır (Elle)", doc.source, doc.display_line_count());
                                    *st.current_doc.write().unwrap() = Some(doc);
                                }
                            });
                            self.set_status("Sözler uygulanıyor...");
                        }
                    }
                }
            }
        });

        ui.add_space(12.0);

        section_card(ui, "Sağlayıcı sağlığı", |ui| {
            ui.horizontal_wrapped(|ui| {
                for h in self.state.health() {
                    let col = if h.ok { STATUS_OK } else { STATUS_ERR };
                    egui::Frame::new()
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(10.0)
                        .inner_margin(egui::Margin::symmetric(11, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (dr, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                                ui.painter().circle_filled(dr.center(), 3.5, col);
                                ui.label(
                                    RichText::new(format!("{}  {} ms", h.name, h.last_latency_ms))
                                        .font(Self::body_font(12.5))
                                        .color(FG_SECONDARY),
                                );
                            });
                        });
                }
            });
        });

        ui.add_space(12.0);

        section_card(ui, "Özel .LRC veya düz metin yapıştır", |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.custom_lrc)
                    .font(FontId::new(13.0, FontFamily::Monospace))
                    .desired_rows(6)
                    .desired_width(f32::INFINITY)
                    .margin(Vec2::new(12.0, 10.0)),
            );
            ui.add_space(6.0);
            if accent_btn(ui, "Kaydet ve uygula") {
                self.import_lyric_content(&self.custom_lrc.clone(), "lrc");
            }
        });
    }

    fn ui_system_tab(&mut self, ui: &mut egui::Ui) {
        section_card(ui, "Klavye kısayolları", |ui| {
            for (keys, desc) in [
                ("Ctrl + Alt + L", "Söz katmanını gizle veya göster"),
                ("Ctrl + Alt + H", "Çıldırma / drop modunu aç veya kapat"),
                ("Ctrl + Alt + → / ←", "Sonraki / önceki animasyon preset'i"),
                ("Ctrl + Alt + ↑ / ↓", "Senkron kaymasını ±0.1 sn ayarla"),
                ("Ctrl + Alt + K", "Konum kilidini aç veya kapat"),
            ] {
                ui.horizontal(|ui| {
                    egui::Frame::new()
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                        .corner_radius(7.0)
                        .inner_margin(egui::Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.label(RichText::new(keys).font(Self::bold_font(12.5)).color(FG_PRIMARY));
                        });
                    ui.add_space(6.0);
                    ui.label(RichText::new(desc).font(Self::body_font(14.0)).color(FG_SECONDARY));
                });
            }
        });

        ui.add_space(12.0);

        let mut s = self.state.settings.read().unwrap().clone();
        let mut changed = false;
        section_card(ui, "Sistem tercihleri", |ui| {
            changed |= toggle_switch(ui, &mut s.only_youtube_sources, "Yalnızca YouTube ve tarayıcı kaynakları");
            changed |= toggle_switch(ui, &mut s.start_with_windows, "Windows açılışında sistem tepsisinde başlat");
            changed |= toggle_switch(ui, &mut s.enable_whisper_fallback, "Hiçbir kaynakta yoksa yerel Whisper AI öner (RTX 4060)");
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(
                RichText::new("Overlay FPS limiti (GPU tasarrufu)")
                    .font(Self::body_font(13.5))
                    .color(FG_SECONDARY),
            );
            ui.horizontal(|ui| {
                for (fps, label) in [
                    (30u32, "30 FPS (En düşük)"),
                    (60u32, "60 FPS (Önerilen)"),
                    (144u32, "144 FPS (Akıcı)"),
                ] {
                    if seg_btn(ui, label, s.overlay_max_fps == fps) {
                        s.overlay_max_fps = fps;
                        changed = true;
                    }
                }
            });
            ui.label(
                RichText::new("Söz sabit dururken ve boşta otomatik 0 FPS'e düşer.")
                    .font(Self::body_font(12.0))
                    .color(FG_MUTED),
            );
        });
        if changed {
            self.state.update_settings(|dst| *dst = s);
        }

        if self.state.snapshot().pear_needs_auth {
            ui.add_space(12.0);
            section_card(ui, "Pear Desktop API bağlantısı", |ui| {
                ui.label(RichText::new("YouTube Music API sunucusu bulundu. Bağlamak için onaylayın.").font(Self::body_font(13.5)).color(FG_SECONDARY));
                if accent_btn(ui, "Bağlantıyı onayla") {
                    let st = self.state.clone();
                    self.rt.spawn(async move {
                        if let Ok(tok) = st.media.authorize_pear().await {
                            st.update_settings(|cfg| cfg.pear_api_token = tok);
                        }
                    });
                }
            });
        }

        ui.add_space(12.0);
        section_card(ui, "Önbellek ve uygulama", |ui| {
            ui.horizontal(|ui| {
                if ghost_btn(ui, "SQLite önbelleğini temizle") {
                    let n = self.state.lyrics.clear_cache();
                    self.set_status(format!("{n} kayıt temizlendi"));
                }
                if ghost_btn(ui, "Uygulamadan tamamen çık") {
                    self.state.quit_flag.store(true, Ordering::Release);
                }
            });
        });
    }
}

impl eframe::App for StudioApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        BG_WINDOW.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Intercept OS close (Alt+F4 / taskbar close) so winit's single-use EventLoop stays alive for reopening!
        if ctx.input(|i| i.viewport().close_requested()) && !self.state.quit_flag.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.state.studio_visible.store(false, Ordering::Release);
            self.was_visible = false;
            crate::overlay::hide_studio_win32(&self.state);
            return;
        }
        if self.state.quit_flag.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        let want_vis = self.state.studio_visible.load(Ordering::Acquire);
        if want_vis && !self.was_visible {
            self.was_visible = true;
            crate::overlay::try_show_studio_win32(&self.state);
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        } else if !want_vis {
            self.was_visible = false;
            crate::overlay::hide_studio_win32(&self.state);
            ctx.request_repaint_after(std::time::Duration::from_millis(1000));
            return;
        }

        self.handle_dropped_files(ctx);
        let (minimized, focused) = ctx.input(|i| {
            (
                i.viewport().minimized.unwrap_or(false),
                i.viewport().focused,
            )
        });
        let repaint_ms = if minimized {
            1000
        } else if matches!(self.tab, StudioTab::Animation | StudioTab::FontStyle) && focused.unwrap_or(true) {
            33
        } else {
            500
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(repaint_ms));

        let snap = self.state.snapshot();
        if let Some(t) = &snap.track {
            let k = t.track_key();
            if k != self.last_synced_key {
                self.last_synced_key = k;
                self.search_query = format!("{} {}", t.artist, t.title).trim().to_string();
                if let Some(doc) = self.state.current_doc.read().unwrap().as_ref() {
                    self.custom_lrc = doc.raw_content.clone();
                }
            }
        }

        self.draw_title_bar(ctx, &snap);
        self.draw_sidebar(ctx, &snap);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_WINDOW)
                    .inner_margin(egui::Margin::symmetric(24, 18)),
            )
            .show(ctx, |ui| {
                // Status toast strip
                if let Some((msg, at)) = &self.status_msg {
                    if at.elapsed().as_secs_f32() < 3.5 {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(0x16, 0x2B, 0x22))
                            .stroke(Stroke::new(1.0_f32, STATUS_OK))
                            .corner_radius(10.0)
                            .inner_margin(egui::Margin::symmetric(14, 7))
                            .show(ui, |ui| {
                                ui.label(RichText::new(msg).font(Self::body_font(13.0)).color(FG_PRIMARY));
                            });
                        ui.add_space(10.0);
                    } else {
                        self.status_msg = None;
                    }
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        match self.tab {
                            StudioTab::Animation => self.ui_animation_tab(ui),
                            StudioTab::FontStyle => self.ui_font_style_tab(ui),
                            StudioTab::LyricsSources => self.ui_lyrics_tab(ui),
                            StudioTab::SystemHotkeys => self.ui_system_tab(ui),
                        }
                        ui.add_space(14.0);
                    });
            });
    }
}

// ── Custom Hand-Crafted Controls (Zero Generic egui Look!) ─────────────────

#[derive(Clone, Copy)]
enum NavIcon {
    Motion,
    Type,
    Lyrics,
    System,
}

#[derive(Clone, Copy)]
enum MediaIcon {
    Prev,
    Play,
    Pause,
    Next,
}

fn section_card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(15.0)
        .inner_margin(egui::Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).font(StudioApp::bold_font(15.5)).color(FG_PRIMARY));
            ui.add_space(8.0);
            add_contents(ui);
        });
}

fn sidebar_nav_item(ui: &mut egui::Ui, label: &str, icon: NavIcon, selected: bool) -> bool {
    let h = 42.0;
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let bg = if selected {
        ACCENT_SOFT
    } else if resp.hovered() {
        BG_ELEVATED
    } else {
        Color32::TRANSPARENT
    };
    let fg = if selected { FG_PRIMARY } else { FG_SECONDARY };
    let ic_col = if selected { ACCENT } else { FG_MUTED };

    let p = ui.painter();
    p.rect_filled(rect, 11.0, bg);
    if selected {
        let bar = Rect::from_min_size(Pos2::new(rect.left() + 4.0, rect.center().y - 10.0), Vec2::new(3.0, 20.0));
        p.rect_filled(bar, 1.5, ACCENT);
    }

    let c = Pos2::new(rect.left() + 24.0, rect.center().y);
    match icon {
        NavIcon::Motion => {
            p.circle_stroke(c, 7.0, Stroke::new(1.6_f32, ic_col));
            p.circle_filled(c + Vec2::new(5.0, -5.0), 2.3, ic_col);
        }
        NavIcon::Type => {
            p.text(c, Align2::CENTER_CENTER, "Aa", StudioApp::bold_font(13.5), ic_col);
        }
        NavIcon::Lyrics => {
            p.line_segment([c + Vec2::new(-6.0, -4.0), c + Vec2::new(6.0, -4.0)], Stroke::new(1.7_f32, ic_col));
            p.line_segment([c + Vec2::new(-6.0, 0.0), c + Vec2::new(3.0, 0.0)], Stroke::new(1.7_f32, ic_col));
            p.line_segment([c + Vec2::new(-6.0, 4.0), c + Vec2::new(5.0, 4.0)], Stroke::new(1.7_f32, ic_col));
        }
        NavIcon::System => {
            p.circle_stroke(c, 5.5, Stroke::new(1.6_f32, ic_col));
            p.circle_filled(c, 2.0, ic_col);
        }
    }

    p.text(
        Pos2::new(rect.left() + 44.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if selected { StudioApp::bold_font(14.0) } else { StudioApp::body_font(14.0) },
        fg,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn preset_card(ui: &mut egui::Ui, id: &str, name: &str, desc: &str, selected: bool, width: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 72.0), Sense::click());
    let bg = if selected {
        ACCENT_SOFT
    } else if resp.hovered() {
        BG_HOVER
    } else {
        BG_CARD
    };
    let stroke = if selected {
        Stroke::new(1.5_f32, ACCENT)
    } else if resp.hovered() {
        Stroke::new(1.0_f32, BORDER_STRONG)
    } else {
        Stroke::new(1.0_f32, BORDER_SUBTLE)
    };
    let p = ui.painter();
    p.rect_filled(rect, 13.0, bg);
    p.rect_stroke(rect, 13.0, stroke, StrokeKind::Inside);

    if selected {
        p.circle_filled(Pos2::new(rect.right() - 18.0, rect.top() + 20.0), 4.5, ACCENT);
    }

    p.text(
        Pos2::new(rect.left() + 16.0, rect.top() + 16.0),
        Align2::LEFT_TOP,
        name,
        StudioApp::bold_font(14.5),
        FG_PRIMARY,
    );

    let short_desc: String = if desc.chars().count() > 54 {
        format!("{}…", desc.chars().take(53).collect::<String>())
    } else {
        desc.to_string()
    };
    p.text(
        Pos2::new(rect.left() + 16.0, rect.top() + 40.0),
        Align2::LEFT_TOP,
        short_desc,
        StudioApp::body_font(12.0),
        if selected { FG_SECONDARY } else { FG_MUTED },
    );

    let _ = id;
    resp.on_hover_text(desc)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn styled_slider(
    ui: &mut egui::Ui,
    val: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    label: &str,
    fmt: impl Fn(f32) -> String,
) -> bool {
    let mut changed = false;
    let value_text = fmt(*val);
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).font(StudioApp::body_font(14.0)).color(FG_SECONDARY));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(value_text).font(StudioApp::bold_font(13.5)).color(FG_PRIMARY));
        });
    });

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::click_and_drag());
    let min = *range.start();
    let max = *range.end();
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - (rect.left() + 8.0)) / (rect.width() - 16.0).max(1.0)).clamp(0.0, 1.0);
            let next = min + (max - min) * t;
            if (next - *val).abs() > 1e-4 {
                *val = next;
                changed = true;
            }
        }
    }

    let frac = ((*val - min) / (max - min).max(1e-4)).clamp(0.0, 1.0);
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + 8.0, rect.center().y - 3.0),
        Pos2::new(rect.right() - 8.0, rect.center().y + 3.0),
    );
    let thumb_x = track.left() + track.width() * frac;
    let active = Rect::from_min_max(track.min, Pos2::new(thumb_x, track.bottom()));

    let p = ui.painter();
    p.rect_filled(track, 3.0, Color32::from_rgb(0x2D, 0x2D, 0x37));
    p.rect_filled(active, 3.0, ACCENT);
    let r = if resp.hovered() || resp.dragged() { 9.0 } else { 7.5 };
    p.circle_filled(Pos2::new(thumb_x, rect.center().y), r, FG_PRIMARY);
    p.circle_stroke(Pos2::new(thumb_x, rect.center().y), r, Stroke::new(2.0_f32, ACCENT));

    ui.add_space(4.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    changed
}

fn toggle_switch(ui: &mut egui::Ui, val: &mut bool, label: &str) -> bool {
    let mut changed = false;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
    if resp.clicked() {
        *val = !*val;
        changed = true;
    }

    let p = ui.painter();
    let track = Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - 12.0), Vec2::new(44.0, 24.0));
    let bg = if *val { ACCENT } else { Color32::from_rgb(0x2E, 0x2E, 0x38) };
    p.rect_filled(track, 12.0, bg);
    let thumb_x = if *val { track.right() - 12.0 } else { track.left() + 12.0 };
    p.circle_filled(Pos2::new(thumb_x, track.center().y), 9.0, FG_PRIMARY);

    p.text(
        Pos2::new(track.right() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        StudioApp::body_font(14.0),
        if *val { FG_PRIMARY } else { FG_SECONDARY },
    );

    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    changed
}

fn accent_btn(ui: &mut egui::Ui, label: &str) -> bool {
    let btn = egui::Button::new(RichText::new(label).font(StudioApp::bold_font(13.5)).color(FG_PRIMARY))
        .fill(ACCENT)
        .stroke(Stroke::NONE)
        .corner_radius(9.0)
        .min_size(Vec2::new(0.0, 36.0));
    ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn ghost_btn(ui: &mut egui::Ui, label: &str) -> bool {
    let btn = egui::Button::new(RichText::new(label).font(StudioApp::body_font(13.0)).color(FG_PRIMARY))
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
        .corner_radius(9.0)
        .min_size(Vec2::new(0.0, 36.0));
    ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn full_ghost_btn(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let btn = egui::Button::new(RichText::new(label).font(StudioApp::bold_font(13.5)).color(FG_PRIMARY))
        .fill(if active { ACCENT } else { BG_ELEVATED })
        .stroke(Stroke::new(1.0_f32, if active { ACCENT } else { BORDER_STRONG }))
        .corner_radius(10.0)
        .min_size(Vec2::new(ui.available_width(), 38.0));
    ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn seg_btn(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let btn = egui::Button::new(
        RichText::new(label)
            .font(if active { StudioApp::bold_font(13.0) } else { StudioApp::body_font(13.0) })
            .color(if active { FG_PRIMARY } else { FG_SECONDARY }),
    )
    .fill(if active { ACCENT_SOFT } else { BG_ELEVATED })
    .stroke(Stroke::new(if active { 1.4_f32 } else { 1.0_f32 }, if active { ACCENT } else { BORDER_SUBTLE }))
    .corner_radius(9.0)
    .min_size(Vec2::new(0.0, 36.0));
    ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn result_row(ui: &mut egui::Ui, _id: &str, title: &str, meta: &str, warn: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::click());
    let bg = if resp.hovered() { BG_HOVER } else { BG_ELEVATED };
    let p = ui.painter();
    p.rect_filled(rect, 10.0, bg);
    p.text(Pos2::new(rect.left() + 14.0, rect.center().y), Align2::LEFT_CENTER, title, StudioApp::bold_font(13.5), FG_PRIMARY);
    let mcol = if warn { STATUS_WARN } else { ACCENT };
    p.text(Pos2::new(rect.right() - 14.0, rect.center().y), Align2::RIGHT_CENTER, meta, StudioApp::body_font(12.0), mcol);
    ui.add_space(4.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn media_icon_btn(ui: &mut egui::Ui, _id: &str, size: Vec2, kind: MediaIcon) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.hovered() { BG_HOVER } else { BG_ELEVATED };
    let p = ui.painter();
    p.rect_filled(rect, 8.0, bg);
    let c = rect.center();
    match kind {
        MediaIcon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![c + Vec2::new(-4.0, -6.0), c + Vec2::new(6.0, 0.0), c + Vec2::new(-4.0, 6.0)],
                FG_PRIMARY,
                Stroke::NONE,
            ));
        }
        MediaIcon::Pause => {
            p.rect_filled(Rect::from_center_size(c + Vec2::new(-3.5, 0.0), Vec2::new(3.2, 12.0)), 1.0, FG_PRIMARY);
            p.rect_filled(Rect::from_center_size(c + Vec2::new(3.5, 0.0), Vec2::new(3.2, 12.0)), 1.0, FG_PRIMARY);
        }
        MediaIcon::Prev => {
            p.line_segment([c + Vec2::new(-5.0, -6.0), c + Vec2::new(-5.0, 6.0)], Stroke::new(2.0_f32, FG_PRIMARY));
            p.add(egui::Shape::convex_polygon(
                vec![c + Vec2::new(5.0, -6.0), c + Vec2::new(-3.0, 0.0), c + Vec2::new(5.0, 6.0)],
                FG_PRIMARY,
                Stroke::NONE,
            ));
        }
        MediaIcon::Next => {
            p.line_segment([c + Vec2::new(5.0, -6.0), c + Vec2::new(5.0, 6.0)], Stroke::new(2.0_f32, FG_PRIMARY));
            p.add(egui::Shape::convex_polygon(
                vec![c + Vec2::new(-5.0, -6.0), c + Vec2::new(3.0, 0.0), c + Vec2::new(-5.0, 6.0)],
                FG_PRIMARY,
                Stroke::NONE,
            ));
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn icon_window_btn(ui: &mut egui::Ui, _id: &str, is_close: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 32.0), Sense::click());
    if resp.hovered() {
        let bg = if is_close { ACCENT } else { BG_HOVER };
        ui.painter().rect_filled(rect, 8.0, bg);
    }
    let col = if resp.hovered() && is_close { Color32::WHITE } else { FG_SECONDARY };
    let c = rect.center();
    if is_close {
        ui.painter().line_segment([c + Vec2::new(-5.0, -5.0), c + Vec2::new(5.0, 5.0)], Stroke::new(1.6_f32, col));
        ui.painter().line_segment([c + Vec2::new(5.0, -5.0), c + Vec2::new(-5.0, 5.0)], Stroke::new(1.6_f32, col));
    } else {
        ui.painter().line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(5.5, 0.0)], Stroke::new(1.6_f32, col));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn fmt_time(sec: f64) -> String {
    let s = sec.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn run_studio_window(state: SharedState, rt: tokio::runtime::Handle) {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    if state.studio_alive.swap(true, Ordering::SeqCst) {
        return;
    }

    let win_icon = egui::IconData {
        rgba: ICON_64_RGBA.to_vec(),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 740.0])
            .with_min_inner_size([860.0, 620.0])
            .with_decorations(false)
            .with_transparent(false)
            .with_active(true)
            .with_icon(win_icon)
            .with_title("SözAkışı Stüdyo"),
        event_loop_builder: Some(Box::new(|b| {
            b.with_any_thread(true);
        })),
        ..Default::default()
    };

    let st_clone = state.clone();
    state.studio_visible.store(true, Ordering::Release);
    let res = eframe::run_native(
        "SözAkışı Stüdyo",
        options,
        Box::new(move |cc| Ok(Box::new(StudioApp::new(cc, st_clone, rt)))),
    );
    if let Err(e) = res {
        crate::state::log_line(&format!("Studio eframe hatası: {e}"));
    }
    state.studio_alive.store(false, Ordering::SeqCst);
    state.studio_visible.store(false, Ordering::Release);
    state.studio_hwnd.store(0, Ordering::Release);
}
