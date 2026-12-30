use crate::renderer::{D2DRenderer, RenderNeed};
use crate::state::{DisplayLyricCommand, SharedState};
use sozakisi_core::{AppSettings, PositionPreset};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, ReleaseCapture, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_DOWN,
    VK_H, VK_K, VK_L, VK_LEFT, VK_RIGHT, VK_UP,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, EnumWindows, GetCursorPos,
    GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
    IsWindowVisible, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetForegroundWindow, SetWindowDisplayAffinity, SetWindowLongW, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, GWL_EXSTYLE, HTCAPTION, HWND_TOPMOST,
    ICONINFO, MF_SEPARATOR, MF_STRING, MSG, PM_REMOVE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_DESTROY, WM_HOTKEY, WM_LBUTTONDOWN,
    WM_NCLBUTTONDOWN, WM_NULL, WM_QUIT, WM_RBUTTONUP, WM_USER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_TRAY: u32 = WM_USER + 42;
pub const WM_SHOW_STUDIO: u32 = WM_USER + 43;
const MENU_OPEN_STUDIO: usize = 1001;
const MENU_TEST_ANIM: usize = 1002;
const MENU_NEXT_ANIM: usize = 1003;
const MENU_TOGGLE_VIS: usize = 1004;
const MENU_TOGGLE_LOCK: usize = 1005;
const MENU_EXIT: usize = 1006;
const MENU_TOGGLE_HYPE: usize = 1007;

const HK_TOGGLE_VIS: i32 = 1;
const HK_NEXT_ANIM: i32 = 2;
const HK_PREV_ANIM: i32 = 3;
const HK_OFFSET_UP: i32 = 4;
const HK_OFFSET_DN: i32 = 5;
const HK_LOCK: i32 = 6;
const HK_HYPE: i32 = 7;

pub const OVERLAY_WIDTH: u32 = 1480;
pub const OVERLAY_HEIGHT: u32 = 320;

static GLOBAL_STATE: Mutex<Option<SharedState>> = Mutex::new(None);

pub struct MonitorRect {
    pub bounds: RECT,
    pub work: RECT,
}

pub fn enumerate_monitors() -> Vec<MonitorRect> {
    unsafe extern "system" fn cb(
        hmon: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = &mut *(data.0 as *mut Vec<MonitorRect>);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            list.push(MonitorRect {
                bounds: info.rcMonitor,
                work: info.rcWork,
            });
        }
        true.into()
    }

    let mut list = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

fn apply_overlay_styles(hwnd: HWND, locked: bool, exclude_capture: bool) {
    unsafe {
        let mut ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
        ex |= (WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0 as i32;
        if locked {
            ex |= (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE).0 as i32;
        } else {
            ex &= !((WS_EX_TRANSPARENT | WS_EX_NOACTIVATE).0 as i32);
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        let affinity = if exclude_capture {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        let _ = SetWindowDisplayAffinity(hwnd, affinity);
    }
}

fn position_overlay(hwnd: HWND, settings: &AppSettings) {
    let monitors = enumerate_monitors();
    if monitors.is_empty() {
        return;
    }
    let mon = monitors
        .get(settings.monitor_index)
        .unwrap_or(&monitors[0]);
    let mw = mon.bounds.right - mon.bounds.left;
    let w = OVERLAY_WIDTH.min(mw as u32) as i32;
    let h = OVERLAY_HEIGHT as i32;

    let (x, y) = match settings.position_preset {
        PositionPreset::BottomCenter => (
            mon.bounds.left + (mw - w) / 2,
            mon.bounds.bottom - h,
        ),
        PositionPreset::TopCenter => (
            mon.bounds.left + (mw - w) / 2,
            mon.bounds.top + settings.top_margin_px,
        ),
        PositionPreset::BelowTabs => (
            mon.bounds.left + (mw - w) / 2,
            mon.bounds.top + 48,
        ),
        PositionPreset::TopLeft => (
            mon.work.left + 12,
            mon.bounds.top + settings.top_margin_px,
        ),
        PositionPreset::TopRight => (
            mon.work.right - w - 12,
            mon.bounds.top + settings.top_margin_px,
        ),
        PositionPreset::Custom if settings.custom_left >= -500.0 && settings.custom_top >= -40.0 => (
            settings.custom_left.round() as i32,
            (settings.custom_top.round() as i32).clamp(mon.bounds.top - 40, mon.bounds.bottom - 120),
        ),
        _ => (
            mon.bounds.left + (mw - w) / 2,
            mon.bounds.bottom - h,
        ),
    };

    unsafe {
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
    }
}

fn build_vinyl_hicon() -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    const BGRA_32: &[u8] = include_bytes!("../../../assets/tray_32.bgra");
    let sz = 32i32;
    let mask = vec![0u8; ((sz * sz) / 8) as usize];
    unsafe {
        let hbm_color = CreateBitmap(sz, sz, 1, 32, Some(BGRA_32.as_ptr() as _));
        let hbm_mask = CreateBitmap(sz, sz, 1, 1, Some(mask.as_ptr() as _));
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&info).ok();
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(hbm_color);
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(hbm_mask);
        icon
    }
}

pub fn find_studio_hwnd(state: &SharedState) -> Option<HWND> {
    let cached = state.studio_hwnd.load(Ordering::Acquire);
    if cached != 0 {
        let hwnd = HWND(cached as *mut core::ffi::c_void);
        if unsafe { IsWindow(hwnd).as_bool() } {
            return Some(hwnd);
        }
        state.studio_hwnd.store(0, Ordering::Release);
    }

    struct SearchCtx {
        pid: u32,
        found: isize,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != ctx.pid {
            return true.into();
        }
        let mut buf = [0u16; 64];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            let title = String::from_utf16_lossy(&buf[..len as usize]);
            if title == "SözAkışı Stüdyo" {
                ctx.found = hwnd.0 as isize;
                return false.into();
            }
        }
        true.into()
    }

    let mut ctx = SearchCtx {
        pid: std::process::id(),
        found: 0,
    };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    if ctx.found != 0 {
        state.studio_hwnd.store(ctx.found, Ordering::Release);
        Some(HWND(ctx.found as *mut core::ffi::c_void))
    } else {
        None
    }
}

pub fn hide_studio_win32(state: &SharedState) -> bool {
    if let Some(hwnd) = find_studio_hwnd(state) {
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        return true;
    }
    false
}

pub fn try_show_studio_win32(state: &SharedState) -> bool {
    if let Some(hwnd) = find_studio_hwnd(state) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return true;
    }
    false
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            if let Some(st) = GLOBAL_STATE.lock().unwrap().as_ref() {
                if !st.settings.read().unwrap().is_locked {
                    let _ = ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                    let mut rc = RECT::default();
                    if GetWindowRect(hwnd, &mut rc).is_ok() {
                        st.update_settings(|s| {
                            s.position_preset = PositionPreset::Custom;
                            s.custom_left = rc.left as f32;
                            s.custom_top = rc.top as f32;
                        });
                    }
                    return LRESULT(0);
                }
            }
        }
        WM_RBUTTONUP => {
            if let Some(st) = GLOBAL_STATE.lock().unwrap().as_ref() {
                if !st.settings.read().unwrap().is_locked {
                    st.update_settings(|s| s.is_locked = true);
                    return LRESULT(0);
                }
            }
        }
        WM_HOTKEY => {
            if let Some(st) = GLOBAL_STATE.lock().unwrap().as_ref() {
                match wparam.0 as i32 {
                    HK_TOGGLE_VIS => {
                        st.update_settings(|s| s.overlay_enabled = !s.overlay_enabled);
                        let on = st.settings.read().unwrap().overlay_enabled;
                        if !on {
                            st.push_dismiss();
                        }
                    }
                    HK_NEXT_ANIM => { st.cycle_animation(1); }
                    HK_PREV_ANIM => { st.cycle_animation(-1); }
                    HK_OFFSET_UP => {
                        st.update_settings(|s| s.global_offset_sec = ((s.global_offset_sec + 0.1) * 100.0).round() / 100.0);
                    }
                    HK_OFFSET_DN => {
                        st.update_settings(|s| s.global_offset_sec = ((s.global_offset_sec - 0.1) * 100.0).round() / 100.0);
                    }
                    HK_LOCK => {
                        st.update_settings(|s| s.is_locked = !s.is_locked);
                    }
                    HK_HYPE => {
                        st.update_settings(|s| s.hype_mode_enabled = !s.hype_mode_enabled);
                    }
                    _ => {}
                }
            }
            return LRESULT(0);
        }
        WM_TRAY => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == 0x0203 /* WM_LBUTTONDBLCLK */ {
                if let Some(st) = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    st.studio_visible.store(true, Ordering::Release);
                    if !try_show_studio_win32(st) {
                        st.open_studio_flag.store(true, Ordering::Release);
                    }
                }
            } else if ev == WM_RBUTTONUP {
                show_tray_menu(hwnd);
            }
            return LRESULT(0);
        }
        WM_SHOW_STUDIO => {
            if let Some(st) = GLOBAL_STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                st.studio_visible.store(true, Ordering::Release);
                if !try_show_studio_win32(st) {
                    st.open_studio_flag.store(true, Ordering::Release);
                }
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            crate::state::log_line("Overlay WM_DESTROY alındı");
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let st_guard = GLOBAL_STATE.lock().unwrap();
    let (enabled, locked, hype) = st_guard
        .as_ref()
        .map(|s| {
            let cfg = s.settings.read().unwrap();
            (cfg.overlay_enabled, cfg.is_locked, cfg.hype_mode_enabled)
        })
        .unwrap_or((true, true, false));
    drop(st_guard);

    let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN_STUDIO, w!("Stüdyoyu aç"));
    let _ = AppendMenuW(menu, MF_STRING, MENU_TEST_ANIM, w!("Animasyonu test et"));
    let _ = AppendMenuW(menu, MF_STRING, MENU_NEXT_ANIM, w!("Sonraki animasyon (Ctrl+Alt+→)"));
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_TOGGLE_HYPE,
        if hype { w!("Çıldırma modu: AÇIK (Ctrl+Alt+H)") } else { w!("Çıldırma modu: KAPALI (Ctrl+Alt+H)") },
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_TOGGLE_VIS,
        if enabled { w!("Sözleri gizle") } else { w!("Sözleri göster") },
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_TOGGLE_LOCK,
        if locked { w!("Kilidi aç (taşı)") } else { w!("Konumu kilitle") },
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Çıkış"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | windows::Win32::UI::WindowsAndMessaging::TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);

    if let Some(st) = GLOBAL_STATE.lock().unwrap().as_ref() {
        match cmd.0 as usize {
            MENU_OPEN_STUDIO => {
                st.studio_visible.store(true, Ordering::Release);
                if !try_show_studio_win32(st) {
                    st.open_studio_flag.store(true, Ordering::Release);
                }
            }
            MENU_TEST_ANIM => st.push_demo(),
            MENU_NEXT_ANIM => { st.cycle_animation(1); }
            MENU_TOGGLE_VIS => st.update_settings(|s| s.overlay_enabled = !s.overlay_enabled),
            MENU_TOGGLE_LOCK => st.update_settings(|s| s.is_locked = !s.is_locked),
            MENU_TOGGLE_HYPE => st.update_settings(|s| s.hype_mode_enabled = !s.hype_mode_enabled),
            MENU_EXIT => st.quit_flag.store(true, Ordering::Release),
            _ => {}
        }
    }
}

pub fn run_overlay_loop(state: SharedState) {
    *GLOBAL_STATE.lock().unwrap() = Some(state.clone());

    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("SozAkisiV2Overlay");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name,
            w!("SözAkışı v2"),
            WS_POPUP,
            0,
            0,
            OVERLAY_WIDTH as i32,
            OVERLAY_HEIGHT as i32,
            None,
            None,
            hinst,
            None,
        )
        .expect("Overlay penceresi oluşturulamadı");

        let init_settings = state.settings.read().unwrap().clone();
        apply_overlay_styles(hwnd, init_settings.is_locked, init_settings.exclude_from_capture);
        position_overlay(hwnd, &init_settings);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        // Register global hotkeys (ignore individual failures if another app owns one)
        let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let _ = RegisterHotKey(hwnd, HK_TOGGLE_VIS, mods, VK_L.0 as u32);
        let _ = RegisterHotKey(hwnd, HK_NEXT_ANIM, mods, VK_RIGHT.0 as u32);
        let _ = RegisterHotKey(hwnd, HK_PREV_ANIM, mods, VK_LEFT.0 as u32);
        let _ = RegisterHotKey(hwnd, HK_OFFSET_UP, mods, VK_UP.0 as u32);
        let _ = RegisterHotKey(hwnd, HK_OFFSET_DN, mods, VK_DOWN.0 as u32);
        let _ = RegisterHotKey(hwnd, HK_LOCK, mods, VK_K.0 as u32);
        let _ = RegisterHotKey(hwnd, HK_HYPE, mods, VK_H.0 as u32);

        // System tray icon
        let hicon = build_vinyl_hicon();
        let mut tip = [0u16; 128];
        for (i, ch) in "SözAkışı v2 — YouTube Music Sözleri".encode_utf16().take(127).enumerate() {
            tip[i] = ch;
        }
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: hicon.unwrap_or_default(),
            szTip: tip,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        let font_dirs = vec![
            state.assets_dir.join("fonts"),
            AppSettings::user_fonts_dir(),
        ];
        let mut renderer = match D2DRenderer::new(hwnd, OVERLAY_WIDTH, OVERLAY_HEIGHT, font_dirs.clone()) {
            Ok(r) => r,
            Err(e) => {
                crate::state::log_line(&format!("Direct2D ilk başlatma hatası: {e:?}"));
                return;
            }
        };

        let mut last_settings_rev = 0u64;
        let mut last_cmd_seq = 0u64;
        let mut last_dismiss_seq = 0u64;
        let mut last_demo_seq = 0u64;
        let mut demo_step: Option<(usize, Instant)> = None;
        let mut last_topmost = Instant::now();
        let mut was_dirty = true;
        let mut last_need = RenderNeed::Idle;

        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if state.quit_flag.load(Ordering::Acquire) {
                break;
            }

            // Re-apply styles/position on settings change
            let srev = state.settings_rev.load(Ordering::Acquire);
            if srev != last_settings_rev {
                last_settings_rev = srev;
                let s = state.settings.read().unwrap().clone();
                apply_overlay_styles(hwnd, s.is_locked, s.exclude_from_capture);
                position_overlay(hwnd, &s);
                was_dirty = true;
            }

            renderer.sync_fonts_if_needed(&state);

            // Handle demo animation sequence
            let dseq = state.demo_seq.load(Ordering::Acquire);
            if dseq != last_demo_seq {
                last_demo_seq = dseq;
                demo_step = Some((0, Instant::now() - Duration::from_secs(10)));
            }
            if let Some((step, last_t)) = demo_step {
                let s = state.settings.read().unwrap().clone();
                if step == 0 || last_t.elapsed() >= Duration::from_millis(2350) {
                    if step >= 3 {
                        demo_step = None;
                        renderer.dismiss_active();
                    } else {
                        let sample = match step {
                            0 => "Müzik başladı, sözler hazır",
                            1 => "Alt kenardan yörüngeyle dönerek yükseliyor",
                            _ => "Ve işin sürerken yumuşakça aşağı iniyor",
                        };
                        let cmd = DisplayLyricCommand {
                            seq: 900_000 + step as u64,
                            line_key: format!("demo:{dseq}:{step}"),
                            text: sample.into(),
                            next_line: None,
                            translation: None,
                            hold_sec: 2.3,
                            word_spans: Vec::new(),
                            is_toast: false,
                        };
                        renderer.push_command(&cmd, &s);
                        demo_step = Some((step + 1, Instant::now()));
                        was_dirty = true;
                    }
                }
            }

            // Handle live lyric dismiss
            let dis = state.dismiss_seq.load(Ordering::Acquire);
            if dis != last_dismiss_seq {
                last_dismiss_seq = dis;
                renderer.dismiss_active();
                was_dirty = true;
            }

            // Handle new live lyric command
            if let Some(cmd) = state.active_command.read().unwrap().clone() {
                if cmd.seq != last_cmd_seq {
                    last_cmd_seq = cmd.seq;
                    let s = state.settings.read().unwrap().clone();
                    if s.overlay_enabled {
                        renderer.push_command(&cmd, &s);
                        was_dirty = true;
                    }
                }
            }

            let need = renderer.render_need(&state);
            match need {
                RenderNeed::Idle => {
                    if was_dirty {
                        let _ = renderer.render_clear();
                        was_dirty = false;
                        state.fps_estimate.store(0, Ordering::Relaxed);
                    } else {
                        // Idle: 0% GPU & ~0% CPU
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                RenderNeed::Static => {
                    if was_dirty || last_need != RenderNeed::Static {
                        if let Err(err) = renderer.render_frame(&state) {
                            crate::state::log_line(&format!("Direct2D çizim hatası, yeniden oluşturuluyor: {err:?}"));
                            if let Ok(new_r) = D2DRenderer::new(hwnd, OVERLAY_WIDTH, OVERLAY_HEIGHT, font_dirs.clone()) {
                                renderer = new_r;
                            } else {
                                std::thread::sleep(Duration::from_millis(250));
                            }
                        } else {
                            was_dirty = false;
                        }
                        state.fps_estimate.store(0, Ordering::Relaxed);
                    } else {
                        // Settled static lyric: 0 FPS, 0% GPU until exit/next line/settings change
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                RenderNeed::Ambient(target_fps) | RenderNeed::Active(target_fps) => {
                    let frame_start = Instant::now();
                    if let Err(err) = renderer.render_frame(&state) {
                        crate::state::log_line(&format!("Direct2D çizim hatası, yeniden oluşturuluyor: {err:?}"));
                        if let Ok(new_r) = D2DRenderer::new(hwnd, OVERLAY_WIDTH, OVERLAY_HEIGHT, font_dirs.clone()) {
                            renderer = new_r;
                        } else {
                            std::thread::sleep(Duration::from_millis(250));
                        }
                    }
                    was_dirty = true;
                    // Adaptive pacing: 60 FPS transitions/hype, 30 FPS gentle drift, native VSync if 144 selected
                    if target_fps < 120 {
                        let budget = Duration::from_secs_f32(1.0 / target_fps.max(1) as f32);
                        let spent = frame_start.elapsed();
                        if spent < budget {
                            std::thread::sleep(budget - spent);
                        }
                    }
                }
            }
            last_need = need;

            // Periodically reassert HWND_TOPMOST above browsers/IDEs/taskbar
            if last_topmost.elapsed() >= Duration::from_millis(2500) {
                last_topmost = Instant::now();
                let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }

        let _ = UnregisterHotKey(hwnd, HK_TOGGLE_VIS);
        let _ = UnregisterHotKey(hwnd, HK_NEXT_ANIM);
        let _ = UnregisterHotKey(hwnd, HK_PREV_ANIM);
        let _ = UnregisterHotKey(hwnd, HK_OFFSET_UP);
        let _ = UnregisterHotKey(hwnd, HK_OFFSET_DN);
        let _ = UnregisterHotKey(hwnd, HK_LOCK);
        let _ = UnregisterHotKey(hwnd, HK_HYPE);
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        if let Some(ic) = hicon {
            let _ = DestroyIcon(ic);
        }
        let _ = DestroyWindow(hwnd);
    }
}
