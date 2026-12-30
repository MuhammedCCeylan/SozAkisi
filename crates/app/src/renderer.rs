use crate::font_loader::build_custom_font_collection;
use crate::state::{DisplayLyricCommand, SharedState};
use sozakisi_anim::{
    evaluate_glyph, preset_has_continuous_hold_motion, preset_settle_sec, EvalContext, GlyphMeta,
    MotionMode,
};
use sozakisi_core::{parse_hex_rgb, AppSettings, PositionPreset, VisualStyle};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;
use windows::core::{implement, HSTRING, Interface, Result};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1PathGeometry,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_ROUND,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_LINE_JOIN_ROUND,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteInlineObject,
    IDWritePixelSnapping_Impl, IDWriteTextLayout, IDWriteTextRenderer,
    IDWriteTextRenderer_Impl, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION,
    DWRITE_MEASURING_MODE, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_STRIKETHROUGH,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWRITE_UNDERLINE,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    DXGI_CREATE_FACTORY_FLAGS, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

struct CachedGlyph {
    geometry: ID2D1PathGeometry,
    /// Local half-advance to center glyph geometry around its own X=0 origin
    local_half_adv: f32,
    /// Offset from line horizontal center (px)
    center_x_offset: f32,
    /// Offset from line vertical center baseline (px)
    baseline_y_offset: f32,
    meta: GlyphMeta,
}

struct CachedSlot {
    glyphs: Vec<CachedGlyph>,
    line_width: f32,
    line_height: f32,
    birth: Instant,
    hold_sec: f32,
    exiting: bool,
    exit_start: Option<Instant>,
    replaced_by_next: bool,
    next_text: Option<String>,
    translation: Option<String>,
    is_toast: bool,
    last_key: String,
}

#[implement(IDWriteTextRenderer)]
struct GlyphCaptureRenderer {
    d2d_factory: ID2D1Factory1,
    /// (geometry, layout_center_x, local_half_adv, baseline_y, char_pos)
    captured: Rc<RefCell<Vec<(ID2D1PathGeometry, f32, f32, f32, u32)>>>,
}

impl IDWritePixelSnapping_Impl for GlyphCaptureRenderer_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> Result<windows::Win32::Foundation::BOOL> {
        Ok(true.into())
    }
    fn GetCurrentTransform(
        &self,
        _: *const core::ffi::c_void,
        transform: *mut windows::Win32::Graphics::DirectWrite::DWRITE_MATRIX,
    ) -> Result<()> {
        unsafe {
            if !transform.is_null() {
                *transform = windows::Win32::Graphics::DirectWrite::DWRITE_MATRIX {
                    m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, dx: 0.0, dy: 0.0,
                };
            }
        }
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for GlyphCaptureRenderer_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const core::ffi::c_void,
        baseline_origin_x: f32,
        baseline_origin_y: f32,
        _: DWRITE_MEASURING_MODE,
        glyph_run: *const DWRITE_GLYPH_RUN,
        glyph_run_desc: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Option<&windows::core::IUnknown>,
    ) -> Result<()> {
        unsafe {
            let run = &*glyph_run;
            if run.glyphCount == 0 || run.glyphIndices.is_null() {
                return Ok(());
            }
            let Some(face) = run.fontFace.as_ref() else {
                return Ok(());
            };
            let indices = std::slice::from_raw_parts(run.glyphIndices, run.glyphCount as usize);
            let advances = if !run.glyphAdvances.is_null() {
                std::slice::from_raw_parts(run.glyphAdvances, run.glyphCount as usize)
            } else {
                &[]
            };
            let offsets = if !run.glyphOffsets.is_null() {
                std::slice::from_raw_parts(run.glyphOffsets, run.glyphCount as usize)
            } else {
                &[]
            };
            let base_text_pos = if !glyph_run_desc.is_null() {
                (*glyph_run_desc).textPosition
            } else {
                0
            };
            let cluster_map = if !glyph_run_desc.is_null() && !(*glyph_run_desc).clusterMap.is_null() && (*glyph_run_desc).stringLength > 0 {
                std::slice::from_raw_parts((*glyph_run_desc).clusterMap, (*glyph_run_desc).stringLength as usize)
            } else {
                &[]
            };

            let mut pen_x = baseline_origin_x;
            for i in 0..indices.len() {
                let adv = advances.get(i).copied().unwrap_or(0.0);
                let off = offsets.get(i).copied().unwrap_or_default();
                let geom = self.d2d_factory.CreatePathGeometry()?;
                let sink = geom.Open()?;
                let single_idx = [indices[i]];
                let single_adv = [adv];
                let single_off = [off];
                let res = face.GetGlyphRunOutline(
                    run.fontEmSize,
                    single_idx.as_ptr(),
                    Some(single_adv.as_ptr()),
                    Some(single_off.as_ptr()),
                    1,
                    run.isSideways.as_bool(),
                    (run.bidiLevel % 2) != 0,
                    &sink,
                );
                let _ = sink.Close();
                if res.is_ok() {
                    let bounds = geom.GetBounds(None).unwrap_or_default();
                    let has_ink = bounds.right > bounds.left + 0.01 && bounds.bottom > bounds.top + 0.01;
                    if has_ink {
                        // Find approximate text index for word-sync mapping
                        let mut char_pos = base_text_pos + i as u32;
                        if let Some(pos) = cluster_map.iter().position(|&gi| gi as usize == i) {
                            char_pos = base_text_pos + pos as u32;
                        }
                        self.captured.borrow_mut().push((
                            geom.into(),
                            pen_x + adv * 0.5,
                            adv * 0.5,
                            baseline_origin_y,
                            char_pos,
                        ));
                    }
                }
                pen_x += adv;
            }
        }
        Ok(())
    }

    fn DrawUnderline(
        &self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: Option<&windows::core::IUnknown>,
    ) -> Result<()> { Ok(()) }

    fn DrawStrikethrough(
        &self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: Option<&windows::core::IUnknown>,
    ) -> Result<()> { Ok(()) }

    fn DrawInlineObject(
        &self, _: *const core::ffi::c_void, _: f32, _: f32, _: Option<&IDWriteInlineObject>, _: windows::Win32::Foundation::BOOL, _: windows::Win32::Foundation::BOOL, _: Option<&windows::core::IUnknown>,
    ) -> Result<()> { Ok(()) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderNeed {
    /// No slots and overlay is locked — nothing to draw.
    Idle,
    /// Visual output is completely stationary — draw once when dirty, then sleep at 0 FPS.
    Static,
    /// Subtle continuous hold motion (float, drift, karaoke fill) — cap gently (~30 FPS).
    Ambient(u32),
    /// Active enter/exit transition, beat pulse, or hype drop — render up to user's FPS cap (default 60 FPS).
    Active(u32),
}

pub struct D2DRenderer {
    _d3d_device: ID3D11Device,
    _dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    swap_chain: IDXGISwapChain1,
    d2d_factory: ID2D1Factory1,
    d2d_ctx: ID2D1DeviceContext,
    dwrite_factory: IDWriteFactory,
    custom_fonts: Option<IDWriteFontCollection>,
    round_stroke: ID2D1StrokeStyle,
    brush_fill: ID2D1SolidColorBrush,
    brush_stroke: ID2D1SolidColorBrush,
    brush_halo: ID2D1SolidColorBrush,
    brush_dim_fill: ID2D1SolidColorBrush,
    brush_pill_bg: ID2D1SolidColorBrush,
    brush_pill_border: ID2D1SolidColorBrush,
    brush_sub_text: ID2D1SolidColorBrush,
    brush_unlock_bg: ID2D1SolidColorBrush,
    brush_unlock_border: ID2D1SolidColorBrush,
    cached_sub_fmt: Option<(String, u16, u32, windows::Win32::Graphics::DirectWrite::IDWriteTextFormat)>,
    width: f32,
    height: f32,
    slots: Vec<CachedSlot>,
    last_fonts_rev: u64,
    last_font_dirs: Vec<PathBuf>,
    frame_counter: u32,
    fps_timer: Instant,
    start_instant: Instant,
}

impl D2DRenderer {
    pub fn new(hwnd: HWND, width: u32, height: u32, font_dirs: Vec<PathBuf>) -> Result<Self> {
        unsafe {
            let feature_levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            let mut d3d_device = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                None,
            )?;
            let d3d_device = d3d_device.unwrap();
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;

            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width.max(1),
                Height: height.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swap_chain = dxgi_factory.CreateSwapChainForComposition(&dxgi_device, &swap_desc, None)?;

            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let dcomp_target = dcomp_device.CreateTargetForHwnd(hwnd, true)?;
            let dcomp_visual = dcomp_device.CreateVisual()?;
            dcomp_visual.SetContent(&swap_chain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            dcomp_device.Commit()?;

            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device: ID2D1Device = d2d_factory.CreateDevice(&dxgi_device)?;
            let d2d_ctx = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;

            let dxgi_surface: IDXGISurface = swap_chain.GetBuffer(0)?;
            let bmp_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let target_bmp = d2d_ctx.CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bmp_props))?;
            d2d_ctx.SetTarget(&target_bmp);

            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let (custom_fonts, _) = build_custom_font_collection(&dwrite_factory, &font_dirs);

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 2.0,
                ..Default::default()
            };
            let round_stroke = windows::Win32::Graphics::Direct2D::ID2D1Factory::CreateStrokeStyle(
                &d2d_factory,
                &stroke_props,
                None,
            )?;

            let brush_fill = d2d_ctx.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)?;
            let brush_stroke = d2d_ctx.CreateSolidColorBrush(&rgba(0, 0, 0, 0.92), None)?;
            let brush_halo = d2d_ctx.CreateSolidColorBrush(&rgba(0, 0, 0, 0.25), None)?;
            let brush_dim_fill = d2d_ctx.CreateSolidColorBrush(&rgba(255, 255, 255, 0.34), None)?;
            let brush_pill_bg = d2d_ctx.CreateSolidColorBrush(&rgba(18, 18, 22, 0.92), None)?;
            let brush_pill_border = d2d_ctx.CreateSolidColorBrush(&rgba(255, 59, 71, 0.65), None)?;
            let brush_sub_text = d2d_ctx.CreateSolidColorBrush(&rgba(230, 226, 222, 0.92), None)?;
            let brush_unlock_bg = d2d_ctx.CreateSolidColorBrush(&rgba(20, 20, 24, 0.42), None)?;
            let brush_unlock_border = d2d_ctx.CreateSolidColorBrush(&rgba(255, 59, 71, 0.90), None)?;

            Ok(Self {
                _d3d_device: d3d_device,
                _dcomp_device: dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                swap_chain,
                d2d_factory,
                d2d_ctx,
                dwrite_factory,
                custom_fonts,
                round_stroke,
                brush_fill,
                brush_stroke,
                brush_halo,
                brush_dim_fill,
                brush_pill_bg,
                brush_pill_border,
                brush_sub_text,
                brush_unlock_bg,
                brush_unlock_border,
                cached_sub_fmt: None,
                width: width as f32,
                height: height as f32,
                slots: Vec::new(),
                last_fonts_rev: 0,
                last_font_dirs: font_dirs,
                frame_counter: 0,
                fps_timer: Instant::now(),
                start_instant: Instant::now(),
            })
        }
    }

    pub fn sync_fonts_if_needed(&mut self, state: &SharedState) {
        let rev = state.fonts_rev.load(std::sync::atomic::Ordering::Acquire);
        if rev == self.last_fonts_rev {
            return;
        }
        self.last_fonts_rev = rev;
        let (coll, entries) = build_custom_font_collection(&self.dwrite_factory, &self.last_font_dirs);
        self.custom_fonts = coll;
        self.cached_sub_fmt = None;
        *state.custom_fonts.write().unwrap() = entries;
    }

    pub fn render_need(&self, state: &SharedState) -> RenderNeed {
        let settings = state.settings.read().unwrap().clone();
        let unlocked = !settings.is_locked;
        if self.slots.is_empty() {
            return if unlocked { RenderNeed::Static } else { RenderNeed::Idle };
        }

        let snap = state.snapshot();
        let track_key = snap.track.as_ref().map(|t| t.track_key());
        let preset = state.active_preset(track_key.as_deref());
        let max_fps = settings.overlay_max_fps.clamp(30, 144);
        let ambient_fps = max_fps.min(30);
        let max_hold = settings.idle_hide_sec as f32;
        let now = Instant::now();

        let mut need = RenderNeed::Static;
        for slot in &self.slots {
            let age = now.duration_since(slot.birth).as_secs_f32();
            if slot.exiting || age >= slot.hold_sec.min(max_hold) {
                return RenderNeed::Active(max_fps);
            }
            let word_count = slot.glyphs.last().map(|g| g.meta.word_count).unwrap_or(1);
            let settle = preset_settle_sec(&preset, word_count, slot.glyphs.len(), settings.reduced_motion);
            if age < settle {
                return RenderNeed::Active(max_fps);
            }
            if settings.hype_mode_enabled
                && (snap.hype_level > 0.14 || snap.beat_hit > 0.03 || snap.beat_energy > 0.08)
            {
                return RenderNeed::Active(max_fps);
            }
            if preset.mode == MotionMode::BassBounce && snap.beat_energy > 0.03 {
                return RenderNeed::Active(max_fps);
            }
            if preset_has_continuous_hold_motion(&preset, settings.reduced_motion) {
                need = RenderNeed::Ambient(ambient_fps);
            }
        }
        need
    }

    pub fn push_command(&mut self, cmd: &DisplayLyricCommand, settings: &AppSettings) {
        if cmd.text.trim().is_empty() {
            self.dismiss_active();
            return;
        }
        if self.slots.iter().any(|s| !s.exiting && s.last_key == cmd.line_key) {
            return;
        }
        self.dismiss_active_replaced();

        if let Some(slot) = self.build_slot(cmd, settings) {
            self.slots.push(slot);
        }
    }

    pub fn dismiss_active(&mut self) {
        let now = Instant::now();
        for s in &mut self.slots {
            if !s.exiting {
                s.exiting = true;
                s.exit_start = Some(now);
                s.replaced_by_next = false;
            }
        }
    }

    fn dismiss_active_replaced(&mut self) {
        let now = Instant::now();
        for s in &mut self.slots {
            if !s.exiting {
                s.exiting = true;
                s.exit_start = Some(now);
                s.replaced_by_next = true;
            }
        }
    }

    fn create_text_format(&self, settings: &AppSettings, font_size: f32) -> Result<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat> {
        let desired_family = settings.font_family.trim();
        let weight = DWRITE_FONT_WEIGHT(settings.font_weight.clamp(300, 900) as i32);

        // Try custom font collection first if matching family exists
        if let Some(ref coll) = self.custom_fonts {
            let mut idx = 0u32;
            let mut exists = false.into();
            let wide_fam = HSTRING::from(desired_family);
            if unsafe { coll.FindFamilyName(&wide_fam, &mut idx, &mut exists) }.is_ok() && exists.as_bool() {
                if let Ok(fmt) = unsafe {
                    self.dwrite_factory.CreateTextFormat(
                        &wide_fam,
                        coll,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        font_size,
                        &HSTRING::from("tr-TR"),
                    )
                } {
                    return Ok(fmt);
                }
            }
        }

        // System font fallback
        let try_families = [desired_family, "Segoe UI Variable Display", "Segoe UI"];
        for fam in try_families {
            if fam.is_empty() {
                continue;
            }
            if let Ok(fmt) = unsafe {
                self.dwrite_factory.CreateTextFormat(
                    &HSTRING::from(fam),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    font_size,
                    &HSTRING::from("tr-TR"),
                )
            } {
                return Ok(fmt);
            }
        }
        unsafe {
            self.dwrite_factory.CreateTextFormat(
                &HSTRING::from("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font_size,
                &HSTRING::from("tr-TR"),
            )
        }
    }

    fn build_slot(&self, cmd: &DisplayLyricCommand, settings: &AppSettings) -> Option<CachedSlot> {
        let len = cmd.text.chars().count();
        let mut fs = if cmd.is_toast {
            (settings.font_size * 0.72).max(18.0)
        } else {
            settings.font_size
        };
        if len > 62 {
            fs = (fs * 0.78).max(20.0);
        } else if len > 46 {
            fs = (fs * 0.88).max(22.0);
        }

        let fmt = self.create_text_format(settings, fs).ok()?;
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }

        let max_w = (self.width - 140.0).max(400.0);
        let wide_txt: Vec<u16> = cmd.text.encode_utf16().collect();
        let layout: IDWriteTextLayout = unsafe {
            self.dwrite_factory.CreateTextLayout(&wide_txt, &fmt, max_w, 220.0).ok()?
        };

        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics).ok()? };
        let line_width = metrics.widthIncludingTrailingWhitespace.max(metrics.width).max(10.0);
        let line_height = metrics.height.max(fs);

        let captured = Rc::new(RefCell::new(Vec::new()));
        let renderer: IDWriteTextRenderer = GlyphCaptureRenderer {
            d2d_factory: self.d2d_factory.clone(),
            captured: captured.clone(),
        }
        .into();

        unsafe {
            let _ = layout.Draw(None, &renderer, 0.0, 0.0);
        }

        let raw_glyphs = captured.borrow();
        let total_glyphs = raw_glyphs.len().max(1);
        let word_count = cmd.word_spans.len().max(1);
        let layout_center_x = max_w * 0.5;
        let layout_mid_y = raw_glyphs
            .iter()
            .map(|(_, _, _, gy, _)| *gy)
            .fold(0.0_f32, |acc, y| acc + y)
            / raw_glyphs.len().max(1) as f32;

        let mut glyphs = Vec::with_capacity(raw_glyphs.len());
        for (i, (geom, gx, half_adv, gy, char_pos)) in raw_glyphs.iter().enumerate() {
            let cp = *char_pos as usize;
            let (wi, ws, we) = cmd
                .word_spans
                .iter()
                .enumerate()
                .find(|(_, (cs, ce, _, _))| cp >= *cs && cp < (*ce).max(*cs + 1))
                .map(|(idx, (_, _, sf, ef))| (idx, *sf, *ef))
                .unwrap_or_else(|| {
                    let frac = i as f32 / total_glyphs as f32;
                    let end = ((i + 1) as f32 / total_glyphs as f32).min(1.0);
                    let widx = ((frac * word_count as f32) as usize).min(word_count - 1);
                    (widx, frac, end)
                });

            glyphs.push(CachedGlyph {
                geometry: geom.clone(),
                local_half_adv: *half_adv,
                center_x_offset: *gx - layout_center_x,
                baseline_y_offset: *gy - layout_mid_y,
                meta: GlyphMeta {
                    index: i,
                    count: total_glyphs,
                    word_index: wi,
                    word_count,
                    center_x_offset: *gx - layout_center_x,
                    line_width,
                    norm_pos: i as f32 / total_glyphs.saturating_sub(1).max(1) as f32,
                    word_start_frac: ws,
                    word_end_frac: we,
                },
            });
        }

        // Apply optional letter spacing symmetrically
        if settings.letter_spacing_px.abs() > 0.1 && glyphs.len() > 1 {
            let mid = (glyphs.len() - 1) as f32 * 0.5;
            for (i, g) in glyphs.iter_mut().enumerate() {
                let shift = (i as f32 - mid) * settings.letter_spacing_px;
                g.center_x_offset += shift;
                g.meta.center_x_offset += shift;
            }
        }

        Some(CachedSlot {
            glyphs,
            line_width,
            line_height,
            birth: Instant::now(),
            hold_sec: cmd.hold_sec.max(1.2),
            exiting: false,
            exit_start: None,
            replaced_by_next: false,
            next_text: cmd.next_line.clone(),
            translation: cmd.translation.clone(),
            is_toast: cmd.is_toast,
            last_key: cmd.line_key.clone(),
        })
    }

    pub fn render_frame(&mut self, state: &SharedState) -> Result<()> {
        let settings = state.settings.read().unwrap().clone();
        let snap = state.snapshot();
        let track_key = snap.track.as_ref().map(|t| t.track_key());
        let preset = state.active_preset(track_key.as_deref());
        let now = Instant::now();

        let text_rgb = parse_hex_rgb(&settings.text_color_hex, [255, 255, 255]);
        let stroke_rgb = parse_hex_rgb(&settings.stroke_color_hex, [0, 0, 0]);
        let accent_rgb = if settings.use_album_accent {
            snap.track.as_ref().map(|t| t.accent_rgb).unwrap_or([0xFF, 0x3B, 0x47])
        } else {
            [0xFF, 0x3B, 0x47]
        };

        // Determine baseline vertical center inside the overlay window
        let baseline_y = match settings.position_preset {
            PositionPreset::BottomCenter => {
                // Anchor near bottom edge leaving room above taskbar
                (self.height - settings.bottom_margin_px as f32 - settings.font_size * 0.85).clamp(60.0, self.height - 46.0)
            }
            _ => (62.0 + settings.font_size * 0.4).min(self.height * 0.42),
        };
        let center_x = self.width * 0.5;

        // Prune expired slots & trigger auto-fall after hold_sec / idle_hide_sec
        let max_hold = settings.idle_hide_sec as f32;
        self.slots.retain_mut(|slot| {
            let age = now.duration_since(slot.birth).as_secs_f32();
            if !slot.exiting && age >= slot.hold_sec.min(max_hold) {
                slot.exiting = true;
                slot.exit_start = Some(now);
            }
            if slot.exiting {
                let ea = slot.exit_start.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(0.0);
                let dur = ((preset.exit_ms as f32 / 1000.0) * (0.62 + settings.fall_softness * 0.75))
                    .clamp(0.28, 1.35);
                let eff = if slot.replaced_by_next { dur.min(0.50) } else { dur };
                ea < eff + 0.14
            } else {
                true
            }
        });

        unsafe {
            self.d2d_ctx.BeginDraw();
            self.d2d_ctx.SetTransform(&Matrix3x2::identity());
            self.d2d_ctx.Clear(Some(&rgba(0, 0, 0, 0.0)));

            // Unlock drag frame
            if !settings.is_locked {
                let rect = D2D_RECT_F {
                    left: 16.0,
                    top: 12.0,
                    right: self.width - 16.0,
                    bottom: self.height - 12.0,
                };
                self.d2d_ctx.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect, radiusX: 18.0, radiusY: 18.0 },
                    &self.brush_unlock_bg,
                );
                self.d2d_ctx.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect, radiusX: 18.0, radiusY: 18.0 },
                    &self.brush_unlock_border,
                    1.6,
                    None,
                );
            }

            for slot in &self.slots {
                let age = now.duration_since(slot.birth).as_secs_f32();
                let exit_age = slot
                    .exit_start
                    .map(|t| now.duration_since(t).as_secs_f32())
                    .unwrap_or(0.0);

                let ctx = EvalContext {
                    age_sec: age,
                    hold_sec: slot.hold_sec.min(max_hold),
                    is_exiting: slot.exiting,
                    exit_age_sec: exit_age,
                    replaced_by_next: slot.replaced_by_next,
                    reduced_motion: settings.reduced_motion,
                    beat_energy: snap.beat_energy,
                    beat_hit: snap.beat_hit,
                    hype_level: snap.hype_level,
                    hype_enabled: settings.hype_mode_enabled,
                    hype_intensity: settings.hype_intensity,
                    wall_time_sec: self.start_instant.elapsed().as_secs_f32(),
                    user_bounce: settings.launch_bounce,
                    user_softness: settings.fall_softness,
                    user_rise_px: settings.launch_distance_px,
                    user_orbital_radius_px: settings.orbital_radius_px,
                    user_orbital_angle_deg: settings.orbital_angle_deg,
                    user_orbital_reverse: settings.orbital_reverse,
                };

                // Optional GlassPill backdrop when user explicitly selects it
                if settings.visual_style == VisualStyle::GlassPill {
                    let center_meta = GlyphMeta {
                        index: 0,
                        count: 1,
                        word_index: 0,
                        word_count: 1,
                        center_x_offset: 0.0,
                        line_width: slot.line_width,
                        norm_pos: 0.5,
                        word_start_frac: 0.0,
                        word_end_frac: 1.0,
                    };
                    let p = evaluate_glyph(&preset, &center_meta, &ctx);
                    let pad_x = 30.0;
                    let pad_y = 14.0;
                    let extra_sub = if (settings.show_next_line && slot.next_text.is_some())
                        || (settings.show_translation && slot.translation.is_some())
                    {
                        20.0
                    } else {
                        0.0
                    };
                    let pill_w = (slot.line_width + pad_x * 2.0).min(self.width - 40.0);
                    let pill_h = slot.line_height + pad_y * 2.0 + extra_sub;
                    let rect = D2D_RECT_F {
                        left: -pill_w * 0.5,
                        top: -pill_h * 0.5 + extra_sub * 0.35,
                        right: pill_w * 0.5,
                        bottom: pill_h * 0.5 + extra_sub * 0.35,
                    };
                    self.brush_pill_bg.SetColor(&rgba(18, 18, 22, settings.backdrop_opacity * p.opacity));
                    self.brush_pill_border.SetColor(&rgba(accent_rgb[0], accent_rgb[1], accent_rgb[2], 0.65 * p.opacity));
                    let xf = mul_mat(
                        mul_mat(
                            scale_mat(p.scale_x, p.scale_y),
                            rot_mat(p.rotation_rad),
                        ),
                        trans_mat(center_x + p.dx, baseline_y + p.dy - settings.font_size * 0.35),
                    );
                    self.d2d_ctx.SetTransform(&xf);
                    let rr = D2D1_ROUNDED_RECT { rect, radiusX: 22.0, radiusY: 22.0 };
                    self.d2d_ctx.FillRoundedRectangle(&rr, &self.brush_pill_bg);
                    self.d2d_ctx.DrawRoundedRectangle(&rr, &self.brush_pill_border, 1.2, None);
                }

                // Pass per-glyph GPU transform + soft halo + crisp contour + pure white fill!
                let stroke_w = settings.stroke_width.clamp(0.0, 10.0);
                for g in &slot.glyphs {
                    let pose = evaluate_glyph(&preset, &g.meta, &ctx);
                    if pose.opacity <= 0.01 {
                        continue;
                    }

                    // GetGlyphRunOutline outputs geometry already centered around (0..adv, baseline=0).
                    // Shift X by -local_half_adv so each glyph rotates around its own horizontal center!
                    let world_x = center_x + g.center_x_offset + pose.dx;
                    let world_y = baseline_y + g.baseline_y_offset + pose.dy;

                    let base_xf = mul_mat(
                        mul_mat(
                            mul_mat(
                                trans_mat(-g.local_half_adv, 0.0),
                                scale_mat(pose.scale_x, pose.scale_y),
                            ),
                            rot_mat(pose.rotation_rad),
                        ),
                        trans_mat(world_x, world_y),
                    );

                    // Soft outer ambient halo stroke (replaces slow WPF Gaussian blur at 100x speed!)
                    // Flashes electric crimson-coral subtly during explosive hype drops!
                    if (settings.shadow_opacity > 0.02 || pose.hype_flash > 0.08) && stroke_w > 0.2 {
                        let hf = pose.hype_flash.clamp(0.0, 1.0);
                        let hr = (stroke_rgb[0] as f32 + (255.0 - stroke_rgb[0] as f32) * hf * 0.95) as u8;
                        let hg = (stroke_rgb[1] as f32 + (59.0 - stroke_rgb[1] as f32) * hf * 0.95) as u8;
                        let hb = (stroke_rgb[2] as f32 + (71.0 - stroke_rgb[2] as f32) * hf * 0.95) as u8;
                        let h_alpha = ((settings.shadow_opacity * 0.28 + hf * 0.42) * pose.opacity).clamp(0.0, 0.95);
                        self.brush_halo.SetColor(&rgba(hr, hg, hb, h_alpha));
                        let halo_xf = mul_mat(base_xf, trans_mat(0.0, if hf > 0.2 { 0.0 } else { 1.8 }));
                        self.d2d_ctx.SetTransform(&halo_xf);
                        self.d2d_ctx.DrawGeometry(
                            &g.geometry,
                            &self.brush_halo,
                            stroke_w * (1.95 + hf * 0.75),
                            &self.round_stroke,
                        );
                    }

                    self.d2d_ctx.SetTransform(&base_xf);
                    if stroke_w > 0.2 {
                        self.brush_stroke.SetColor(&rgba(
                            stroke_rgb[0],
                            stroke_rgb[1],
                            stroke_rgb[2],
                            0.92 * pose.opacity,
                        ));
                        self.d2d_ctx.DrawGeometry(
                            &g.geometry,
                            &self.brush_stroke,
                            stroke_w,
                            &self.round_stroke,
                        );
                    }

                    if pose.fill_progress < 0.99 {
                        self.brush_dim_fill.SetColor(&rgba(
                            text_rgb[0],
                            text_rgb[1],
                            text_rgb[2],
                            (0.28 + 0.72 * pose.fill_progress) * pose.opacity,
                        ));
                        self.d2d_ctx.FillGeometry(&g.geometry, &self.brush_dim_fill, None);
                    } else {
                        self.brush_fill.SetColor(&rgba(
                            text_rgb[0],
                            text_rgb[1],
                            text_rgb[2],
                            pose.opacity,
                        ));
                        self.d2d_ctx.FillGeometry(&g.geometry, &self.brush_fill, None);
                    }
                }

                // Optional whisper translation OR next-line preview below main lyric
                let sub_str = if settings.show_translation && slot.translation.is_some() {
                    slot.translation.as_deref()
                } else if settings.show_next_line && !slot.is_toast {
                    slot.next_text.as_deref()
                } else {
                    None
                };

                if let Some(sub) = sub_str {
                    let center_meta = GlyphMeta {
                        index: 0, count: 1, word_index: 0, word_count: 1,
                        center_x_offset: 0.0, line_width: slot.line_width, norm_pos: 0.5,
                        word_start_frac: 0.0, word_end_frac: 1.0,
                    };
                    let p = evaluate_glyph(&preset, &center_meta, &ctx);
                    if p.opacity > 0.05 {
                        let sub_size = (settings.font_size * 0.44).max(12.5);
                        let sub_key_size = (sub_size * 10.0).round() as u32;
                        let cache_hit = self
                            .cached_sub_fmt
                            .as_ref()
                            .map(|(fam, w, sz, _)| fam == &settings.font_family && *w == settings.font_weight && *sz == sub_key_size)
                            .unwrap_or(false);
                        if !cache_hit {
                            if let Ok(fmt) = self.create_text_format(&settings, sub_size) {
                                let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                                self.cached_sub_fmt = Some((settings.font_family.clone(), settings.font_weight, sub_key_size, fmt));
                            }
                        }
                        if let Some((_, _, _, ref sub_fmt)) = self.cached_sub_fmt {
                            let wide: Vec<u16> = sub.encode_utf16().collect();
                            let sub_xf = trans_mat(center_x + p.dx * 0.4, baseline_y + p.dy + settings.font_size * 0.42);
                            self.d2d_ctx.SetTransform(&sub_xf);
                            let rect = D2D_RECT_F {
                                left: -self.width * 0.44,
                                top: 0.0,
                                right: self.width * 0.44,
                                bottom: 32.0,
                            };
                            self.brush_stroke.SetColor(&rgba(0, 0, 0, 0.80 * p.opacity));
                            self.d2d_ctx.DrawText(
                                &wide,
                                sub_fmt,
                                &D2D_RECT_F { left: rect.left, top: rect.top + 1.4, right: rect.right, bottom: rect.bottom + 1.4 },
                                &self.brush_stroke,
                                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                            );
                            self.brush_sub_text.SetColor(&rgba(235, 232, 228, 0.88 * p.opacity));
                            self.d2d_ctx.DrawText(
                                &wide,
                                sub_fmt,
                                &rect,
                                &self.brush_sub_text,
                                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                }
            }

            self.d2d_ctx.EndDraw(None, None)?;
            let _ = self.swap_chain.Present(1, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0));
        }

        // Update live FPS telemetry
        self.frame_counter += 1;
        let elapsed = self.fps_timer.elapsed().as_secs_f32();
        if elapsed >= 0.8 {
            let fps = (self.frame_counter as f32 / elapsed).round() as u32;
            state.fps_estimate.store(fps, std::sync::atomic::Ordering::Relaxed);
            self.frame_counter = 0;
            self.fps_timer = Instant::now();
        }

        Ok(())
    }

    pub fn render_clear(&mut self) -> Result<()> {
        unsafe {
            self.d2d_ctx.BeginDraw();
            self.d2d_ctx.SetTransform(&Matrix3x2::identity());
            self.d2d_ctx.Clear(Some(&rgba(0, 0, 0, 0.0)));
            self.d2d_ctx.EndDraw(None, None)?;
            let _ = self.swap_chain.Present(0, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0));
        }
        Ok(())
    }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

fn trans_mat(tx: f32, ty: f32) -> Matrix3x2 {
    Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: tx, M32: ty }
}

fn scale_mat(sx: f32, sy: f32) -> Matrix3x2 {
    Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: 0.0, M32: 0.0 }
}

fn rot_mat(rad: f32) -> Matrix3x2 {
    let (s, c) = rad.sin_cos();
    Matrix3x2 { M11: c, M12: s, M21: -s, M22: c, M31: 0.0, M32: 0.0 }
}

fn mul_mat(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}
