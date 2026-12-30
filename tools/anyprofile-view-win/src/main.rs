// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{copy_nonoverlapping, null_mut};
use std::sync::atomic::{fence, AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uds_windows::UnixStream;

use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE as WinHModule, HWND as WinHwnd};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DYNAMIC,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

use windows_sys::Win32::Foundation::{
    CloseHandle, FALSE, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, TRUE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ,
    MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetWindowLongPtrW, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, HWND_TOPMOST,
    IDC_ARROW, MSG, SIZE_MINIMIZED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
    SW_SHOW, WM_APP, WM_CHAR,
    WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETFOCUS, WM_SIZE, WM_SIZING,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT, WMSZ_BOTTOMRIGHT, WMSZ_LEFT,
    WMSZ_RIGHT, WMSZ_TOP,
    WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

const WM_APP_FRAME: u32 = WM_APP + 1;
const WM_APP_LAYOUT: u32 = WM_APP + 2;
const WM_APP_IPC: u32 = WM_APP + 3;

#[derive(Clone, Copy)]
struct SendHwnd(usize);
impl SendHwnd {
    fn post(self, msg: u32) {
        unsafe { PostMessageW(self.0 as HWND, msg, 0, 0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

// ── Shared memory frame ring (matches frames.rs AVOF header) ────────────────

struct ShmRing {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
}

impl ShmRing {
    fn open(location: &str) -> Option<Self> {
        let raw = location.strip_prefix("shm:").unwrap_or(location);
        let trimmed = raw.trim_start_matches('/');
        let candidates = [
            raw.to_string(),
            format!("Local\\{trimmed}"),
            trimmed.to_string(),
        ];
        for name in candidates {
            let w = wide(&name);
            let h = unsafe { OpenFileMappingW(FILE_MAP_READ, FALSE, w.as_ptr()) };
            if h.is_null() {
                continue;
            }
            let view = unsafe { MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0) };
            if view.Value.is_null() {
                unsafe { CloseHandle(h) };
                continue;
            }
            let mut mbi = std::mem::MaybeUninit::<MEMORY_BASIC_INFORMATION>::zeroed();
            let q = unsafe {
                VirtualQuery(view.Value, mbi.as_mut_ptr(), std::mem::size_of::<MEMORY_BASIC_INFORMATION>())
            };
            if q == 0 {
                unsafe {
                    UnmapViewOfFile(view);
                    CloseHandle(h);
                }
                continue;
            }
            let len = unsafe { mbi.assume_init().RegionSize };
            return Some(Self { handle: h, view, len });
        }
        None
    }

    fn read_into(&self, last_seq: &mut u64, dst: *mut u8, dst_pitch: usize, exp_w: u32, exp_h: u32) -> bool {
        if self.len < 64 {
            return false;
        }
        let base = self.view.Value as *const u8;
        let hdr = unsafe { std::slice::from_raw_parts(base, 56) };
        if &hdr[0..4] != b"AVOF" {
            return false;
        }
        let u32_at = |o: usize| u32::from_le_bytes(hdr[o..o + 4].try_into().unwrap());
        let (ver, w, h, stride, fmt, bufs, off0, buf_sz) = (
            u32_at(4), u32_at(12), u32_at(16), u32_at(20) as usize,
            u32_at(24), u32_at(28) as usize, u32_at(32) as usize, u32_at(36) as usize,
        );
        let row_bytes = (w as usize).saturating_mul(4);
        if ver != 1 || w != exp_w || h != exp_h || bufs == 0 || stride < row_bytes || dst_pitch < row_bytes {
            return false;
        }
        let Some(frame_bytes) = stride.checked_mul(h as usize) else { return false };
        if frame_bytes > buf_sz {
            return false;
        }

        let idx_atom = unsafe { AtomicU32::from_ptr(base.add(40) as *mut u32) };
        let seq_atom = unsafe { AtomicU64::from_ptr(base.add(48) as *mut u64) };
        for _ in 0..2 {
            let seq1 = seq_atom.load(Ordering::Acquire);
            if seq1 == 0 || seq1 == *last_seq {
                return false;
            }
            let idx = idx_atom.load(Ordering::Acquire) as usize;
            let Some(buf_off) = idx.checked_mul(buf_sz).and_then(|v| off0.checked_add(v)) else {
                return false;
            };
            if idx >= bufs || buf_off.saturating_add(frame_bytes) > self.len {
                return false;
            }
            unsafe {
                let src = base.add(buf_off);
                for y in 0..h as usize {
                    let srow = src.add(y * stride);
                    let drow = dst.add(y * dst_pitch);
                    if fmt == 0 {
                        copy_nonoverlapping(srow, drow, row_bytes);
                    } else {
                        let sp = std::slice::from_raw_parts(srow, row_bytes);
                        let dp = std::slice::from_raw_parts_mut(drow, row_bytes);
                        for (s, d) in sp
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .zip(dp.as_chunks_mut::<4>().0.iter_mut())
                        {
                            d[0] = s[2];
                            d[1] = s[1];
                            d[2] = s[0];
                            d[3] = 0xff;
                        }
                    }
                }
            }
            fence(Ordering::Acquire);
            let seq2 = seq_atom.load(Ordering::Acquire);
            if seq2.saturating_sub(seq1) <= 1 {
                *last_seq = seq1;
                return true;
            }
        }
        false
    }
}

impl Drop for ShmRing {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.handle);
        }
    }
}

// ── D3D11 / DXGI SwapChain + Dynamic BGRA Upload ────────────────────────────

struct D3dRenderer {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain1,
    staging: ID3D11Texture2D,
    w: u32,
    h: u32,
}

impl D3dRenderer {
    fn new(hwnd: HWND, w: u32, h: u32) -> windows::core::Result<Self> {
        let (w, h) = (w.max(1), h.max(1));
        let levels = [D3D_FEATURE_LEVEL_11_0];
        let mut dev = None;
        let mut ctx = None;
        let mut res = Err(windows::core::Error::empty());
        for drv in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            res = unsafe {
                D3D11CreateDevice(
                    None, drv, WinHModule::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels), D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx),
                )
            };
            if res.is_ok() {
                break;
            }
        }
        res?;
        let (device, ctx) = (dev.unwrap(), ctx.unwrap());
        let dxgi_dev: IDXGIDevice = device.cast()?;
        let adapter = unsafe { dxgi_dev.GetAdapter()? };
        let factory: IDXGIFactory2 = unsafe { adapter.GetParent()? };
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        let swap_chain = unsafe { factory.CreateSwapChainForHwnd(&device, WinHwnd(hwnd), &desc, None, None)? };
        unsafe { let _ = factory.MakeWindowAssociation(WinHwnd(hwnd), DXGI_MWA_NO_ALT_ENTER); }
        let staging = Self::make_dynamic(&device, w, h)?;
        Ok(Self { device, ctx, swap_chain, staging, w, h })
    }

    fn make_dynamic(device: &ID3D11Device, w: u32, h: u32) -> windows::core::Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w.max(1),
            Height: h.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
        Ok(tex.unwrap())
    }

    fn resize_frame(&mut self, w: u32, h: u32) -> windows::core::Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        if w == self.w && h == self.h {
            return Ok(());
        }
        unsafe {
            self.swap_chain.ResizeBuffers(2, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.staging = Self::make_dynamic(&self.device, w, h)?;
        self.w = w;
        self.h = h;
        Ok(())
    }

    fn upload_and_present(&mut self, shm: &ShmRing, last_seq: &mut u64) -> windows::core::Result<()> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { self.ctx.Map(&self.staging, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))? };
        let updated = shm.read_into(last_seq, mapped.pData as *mut u8, mapped.RowPitch as usize, self.w, self.h);
        unsafe { self.ctx.Unmap(&self.staging, 0) };
        if updated {
            let back: ID3D11Texture2D = unsafe { self.swap_chain.GetBuffer(0)? };
            unsafe {
                self.ctx.CopyResource(&back, &self.staging);
                self.swap_chain.Present(1, DXGI_PRESENT(0)).ok()?;
            }
        }
        Ok(())
    }
}

// ── Control Socket + View IPC (matches internal/mobile/avo/view_ipc.go) ─────

struct CtrlWriter {
    path: String,
    stream: Mutex<Option<UnixStream>>,
}

impl CtrlWriter {
    fn new(path: String) -> Self {
        Self { path, stream: Mutex::new(None) }
    }

    fn send(&self, cmd: &str) {
        let mut guard = self.stream.lock().unwrap();
        if guard.is_none() {
            if let Ok(s) = UnixStream::connect(&self.path) {
                let _ = s.set_write_timeout(Some(Duration::from_millis(200)));
                *guard = Some(s);
            }
        }
        if let Some(s) = guard.as_mut() {
            if writeln!(s, "{cmd}").is_err() {
                *guard = None;
            }
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct IpcCmd {
    cmd: String,
    fg: u32,
    bg: u32,
    hidden: u32,
    afk: bool,
    #[serde(rename = "keepRunning")]
    keep_running: bool,
    landscape: bool,
    mode: String,
    country: String,
    label: String,
    role: String,
    count: u32,
    visible: bool,
    muted: bool,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Serialize)]
struct ViewEv<'a> {
    ev: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    landscape: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rotation: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    w: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    h: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    phase: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rx: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ry: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dy: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    down: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<&'a str>,
}

impl<'a> ViewEv<'a> {
    fn simple(ev: &'a str) -> Self {
        Self {
            ev, landscape: None, rotation: None, w: None, h: None, phase: None,
            rx: None, ry: None, dy: None, code: None, down: None, text: None,
        }
    }
}

struct SharedQueues {
    frame_pending: AtomicBool,
    layout: Mutex<Option<LayoutMsg>>,
    ipc_cmds: Mutex<VecDeque<IpcCmd>>,
    ipc_tx: Mutex<Option<UnixStream>>,
}

impl SharedQueues {
    fn send_ev(&self, ev: &ViewEv<'_>) {
        if let Some(s) = self.ipc_tx.lock().unwrap().as_mut() {
            if let Ok(line) = serde_json::to_string(ev) {
                let _ = writeln!(s, "{line}");
            }
        }
    }
}

enum LayoutMsg {
    Ready { w: u32, h: u32, loc: String },
    Off,
}

// ── Application State & Win32 WndProc ───────────────────────────────────────

struct AppState {
    hwnd: HWND,
    base_title: String,
    badge: String,
    sync_tag: String,
    muted: bool,
    renderer: D3dRenderer,
    shm: Option<ShmRing>,
    last_seq: u64,
    frame_w: u32,
    frame_h: u32,
    visible: bool,
    focused: bool,
    minimized: bool,
    dragging: bool,
    fps_fg: u32,
    fps_bg: u32,
    fps_hidden: u32,
    keep_running: bool,
    ctrl: Arc<CtrlWriter>,
    queues: Arc<SharedQueues>,
}

impl AppState {
    fn refresh_title(&self) {
        let mut t = self.base_title.clone();
        if !self.badge.is_empty() {
            t.push_str(&format!(" [{}]", self.badge));
        }
        if !self.sync_tag.is_empty() {
            t.push_str(&format!(" [{}]", self.sync_tag));
        }
        if self.muted {
            t.push_str(" [MUTED]");
        }
        let w = wide(&t);
        unsafe { SetWindowTextW(self.hwnd, w.as_ptr()) };
    }

    fn sync_fps(&self) {
        let target = if !self.visible || self.minimized {
            self.fps_hidden.max(1)
        } else if self.focused {
            self.fps_fg
        } else {
            self.fps_bg
        };
        self.ctrl.send(&format!("fps {target}"));
    }

    fn apply_layout(&mut self) {
        let Some(msg) = self.queues.layout.lock().unwrap().take() else { return };
        match msg {
            LayoutMsg::Off => {
                self.shm = None;
                self.last_seq = 0;
            }
            LayoutMsg::Ready { w, h, loc } => {
                let was_land = self.frame_w > self.frame_h;
                let now_land = w > h;
                self.shm = ShmRing::open(&loc);
                self.last_seq = 0;
                self.frame_w = w.max(1);
                self.frame_h = h.max(1);
                let _ = self.renderer.resize_frame(self.frame_w, self.frame_h);
                if was_land != now_land {
                    self.fit_window_aspect();
                    let mut ev = ViewEv::simple("orientation");
                    ev.landscape = Some(now_land);
                    ev.rotation = Some(if now_land { 1 } else { 0 });
                    ev.w = Some(self.frame_w);
                    ev.h = Some(self.frame_h);
                    self.queues.send_ev(&ev);
                }
            }
        }
    }

    fn fit_window_aspect(&self) {
        let mut cr = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetClientRect(self.hwnd, &mut cr) };
        let cur_w = (cr.right - cr.left).max(200) as f64;
        let cur_h = (cr.bottom - cr.top).max(200) as f64;
        let long_edge = cur_w.max(cur_h);
        let ratio = self.frame_w as f64 / self.frame_h.max(1) as f64;
        let (cw, ch) = if ratio >= 1.0 {
            (long_edge.round() as i32, (long_edge / ratio).round() as i32)
        } else {
            ((long_edge * ratio).round() as i32, long_edge.round() as i32)
        };
        let mut wr = RECT { left: 0, top: 0, right: cw.max(200), bottom: ch.max(180) };
        unsafe {
            AdjustWindowRectEx(&mut wr, WS_OVERLAPPEDWINDOW, FALSE, 0);
            SetWindowPos(
                self.hwnd, null_mut(), 0, 0, wr.right - wr.left, wr.bottom - wr.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn apply_ipc(&mut self) {
        let cmds: Vec<IpcCmd> = self.queues.ipc_cmds.lock().unwrap().drain(..).collect();
        for c in cmds {
            match c.cmd.as_str() {
                "set-fps" => {
                    self.fps_fg = c.fg;
                    self.fps_bg = c.bg;
                    self.fps_hidden = c.hidden;
                    self.keep_running = c.keep_running || c.afk;
                    self.sync_fps();
                }
                "afk-hide" => {
                    self.keep_running = true;
                    self.visible = false;
                    unsafe { ShowWindow(self.hwnd, SW_HIDE) };
                    self.ctrl.send("resume");
                    self.ctrl.send("fps 1");
                    self.queues.send_ev(&ViewEv::simple("afk-background"));
                }
                "set-visible" => {
                    self.visible = c.visible;
                    unsafe { ShowWindow(self.hwnd, if c.visible { SW_SHOW } else { SW_HIDE }) };
                    self.sync_fps();
                }
                "set-orientation" if c.mode != "auto" => {
                    let (mut w, mut h) = (self.frame_w, self.frame_h);
                    if (c.landscape && w < h) || (!c.landscape && w > h) {
                        std::mem::swap(&mut w, &mut h);
                    }
                    self.ctrl.send(&format!("display 0 {w} {h}"));
                }
                "badge" => {
                    self.badge = if !c.label.is_empty() { c.label } else { c.country };
                    self.refresh_title();
                }
                "sync-role" => {
                    self.sync_tag = match c.role.as_str() {
                        "master" => format!("MASTER x{}", c.count),
                        "slave" => "SYNC".into(),
                        _ => String::new(),
                    };
                    self.refresh_title();
                }
                "set-frame" if c.w > 0 && c.h > 0 => {
                    let mut wr = RECT { left: 0, top: 0, right: c.w.max(200), bottom: c.h.max(180) };
                    unsafe {
                        AdjustWindowRectEx(&mut wr, WS_OVERLAPPEDWINDOW, FALSE, 0);
                        SetWindowPos(
                            self.hwnd,
                            null_mut(),
                            c.x + wr.left,
                            c.y + wr.top,
                            wr.right - wr.left,
                            wr.bottom - wr.top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                "set-muted" => {
                    self.muted = c.muted;
                    self.refresh_title();
                }
                _ => {}
            }
        }
    }

    fn client_norm(&self, x: i32, y: i32) -> (f64, f64, u32, u32) {
        let mut r = RECT { left: 0, top: 0, right: 1, bottom: 1 };
        unsafe { GetClientRect(self.hwnd, &mut r) };
        let rx = (x as f64 / (r.right - r.left).max(1) as f64).clamp(0.0, 1.0);
        let ry = (y as f64 / (r.bottom - r.top).max(1) as f64).clamp(0.0, 1.0);
        let gx = (rx * self.frame_w as f64).round() as u32;
        let gy = (ry * self.frame_h as f64).round() as u32;
        (rx, ry, gx, gy)
    }

    fn send_touch(&self, phase: &str, x: i32, y: i32) {
        let (rx, ry, gx, gy) = self.client_norm(x, y);
        self.ctrl.send(&format!("touch {phase} 0 {gx} {gy}"));
        let mut ev = ViewEv::simple("touch");
        ev.phase = Some(phase);
        ev.rx = Some(rx);
        ev.ry = Some(ry);
        self.queues.send_ev(&ev);
    }

    fn present_frame(&mut self) {
        self.queues.frame_pending.store(false, Ordering::Release);
        if !self.visible || self.minimized {
            return;
        }
        if let Some(shm) = self.shm.as_ref() {
            if self.renderer.upload_and_present(shm, &mut self.last_seq).is_err() {
                if let Ok(r) = D3dRenderer::new(self.hwnd, self.frame_w, self.frame_h) {
                    self.renderer = r;
                }
            }
        }
    }
}

fn scancode_to_evdev(sc: u16, ext: bool) -> Option<u16> {
    if !ext {
        return (1..=0x58).contains(&sc).then_some(sc);
    }
    Some(match sc {
        0x1C => 96,  // KPENTER
        0x1D => 97,  // RIGHTCTRL
        0x35 => 98,  // KPSLASH
        0x38 => 100, // RIGHTALT
        0x47 => 102, // HOME
        0x48 => 103, // UP
        0x49 => 104, // PAGEUP
        0x4B => 105, // LEFT
        0x4D => 106, // RIGHT
        0x4F => 107, // END
        0x50 => 108, // DOWN
        0x51 => 109, // PAGEDOWN
        0x52 => 110, // INSERT
        0x53 => 111, // DELETE
        0x5B => 125, // LEFTMETA
        0x5C => 126, // RIGHTMETA
        _ => return None,
    })
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let st = &mut *ptr;
    match msg {
        WM_APP_FRAME => {
            st.present_frame();
            0
        }
        WM_APP_LAYOUT => {
            st.apply_layout();
            st.present_frame();
            0
        }
        WM_APP_IPC => {
            st.apply_ipc();
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            ValidateRect(hwnd, null_mut());
            st.present_frame();
            0
        }
        WM_SETFOCUS => {
            st.focused = true;
            st.sync_fps();
            st.queues.send_ev(&ViewEv::simple("focus"));
            0
        }
        WM_KILLFOCUS => {
            st.focused = false;
            st.sync_fps();
            0
        }
        WM_SIZE => {
            st.minimized = wp as u32 == SIZE_MINIMIZED;
            st.sync_fps();
            0
        }
        WM_SIZING => {
            let r = &mut *(lp as *mut RECT);
            let mut pad = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            AdjustWindowRectEx(&mut pad, WS_OVERLAPPEDWINDOW, FALSE, 0);
            let (dw, dh) = (pad.right - pad.left, pad.bottom - pad.top);
            let ratio = st.frame_w as f64 / st.frame_h.max(1) as f64;
            match wp as u32 {
                WMSZ_LEFT | WMSZ_RIGHT => {
                    let cw = (r.right - r.left - dw).max(160);
                    r.bottom = r.top + (cw as f64 / ratio).round() as i32 + dh;
                }
                WMSZ_TOP | WMSZ_BOTTOM | WMSZ_TOPLEFT | WMSZ_TOPRIGHT | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
                    let ch = (r.bottom - r.top - dh).max(160);
                    let target_w = (ch as f64 * ratio).round() as i32 + dw;
                    if matches!(wp as u32, WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
                        r.left = r.right - target_w;
                    } else {
                        r.right = r.left + target_w;
                    }
                }
                _ => {}
            }
            TRUE as LRESULT
        }
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            st.dragging = true;
            st.send_touch("down", (lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
            0
        }
        WM_MOUSEMOVE if st.dragging => {
            st.send_touch("move", (lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
            0
        }
        WM_LBUTTONUP if st.dragging => {
            ReleaseCapture();
            st.dragging = false;
            st.send_touch("up", (lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
            0
        }
        WM_MOUSEWHEEL => {
            let mut pt = POINT { x: (lp & 0xffff) as i16 as i32, y: ((lp >> 16) & 0xffff) as i16 as i32 };
            ScreenToClient(hwnd, &mut pt);
            let (rx, ry, _, _) = st.client_norm(pt.x, pt.y);
            let dy = ((wp >> 16) as i16) as f64 / 120.0;
            st.ctrl.send(&format!("scroll {dy:.2}"));
            let mut ev = ViewEv::simple("scroll");
            ev.rx = Some(rx);
            ev.ry = Some(ry);
            ev.dy = Some(dy);
            st.queues.send_ev(&ev);
            0
        }
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
            let sc = ((lp >> 16) & 0xff) as u16;
            let ext = ((lp >> 24) & 1) != 0;
            if let Some(code) = scancode_to_evdev(sc, ext) {
                st.ctrl.send(&format!("key {code} {}", u8::from(down)));
                let mut ev = ViewEv::simple("key");
                ev.code = Some(code);
                ev.down = Some(down);
                st.queues.send_ev(&ev);
            }
            0
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wp as u32) {
                if !ch.is_control() {
                    let s = ch.to_string();
                    let mut ev = ViewEv::simple("text");
                    ev.text = Some(&s);
                    st.queues.send_ev(&ev);
                }
            }
            0
        }
        WM_CLOSE => {
            st.queues.send_ev(&ViewEv::simple("window-close"));
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ── Background Readers & Entry Point ────────────────────────────────────────

fn spawn_control_reader(ctrl_path: String, hwnd: SendHwnd, q: Arc<SharedQueues>) {
    std::thread::spawn(move || {
        let Ok(mut stream) = UnixStream::connect(&ctrl_path) else {
            hwnd.post(WM_CLOSE);
            return;
        };
        if stream.write_all(b"events\n").is_err() {
            hwnd.post(WM_CLOSE);
            return;
        }
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            let p: Vec<&str> = line.split_whitespace().collect();
            match p.as_slice() {
                ["frames", "0", _, w, h, _, _, loc] => {
                    if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                        *q.layout.lock().unwrap() = Some(LayoutMsg::Ready { w, h, loc: (*loc).into() });
                        hwnd.post(WM_APP_LAYOUT);
                    }
                }
                ["frame", "0", _] => {
                    if !q.frame_pending.swap(true, Ordering::AcqRel) {
                        hwnd.post(WM_APP_FRAME);
                    }
                }
                ["frames-off", "0"] => {
                    *q.layout.lock().unwrap() = Some(LayoutMsg::Off);
                    hwnd.post(WM_APP_LAYOUT);
                }
                _ => {}
            }
        }
        hwnd.post(WM_CLOSE);
    });
}

fn spawn_view_ipc(path: String, hwnd: SendHwnd, q: Arc<SharedQueues>) {
    std::thread::spawn(move || {
        let Ok(stream) = UnixStream::connect(&path) else { return };
        if let Ok(tx) = stream.try_clone() {
            let _ = tx.set_write_timeout(Some(Duration::from_millis(250)));
            *q.ipc_tx.lock().unwrap() = Some(tx);
        }
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if let Ok(cmd) = serde_json::from_str::<IpcCmd>(&line) {
                q.ipc_cmds.lock().unwrap().push_back(cmd);
                hwnd.post(WM_APP_IPC);
            }
        }
    });
}

fn main() {
    let mut ctrl_sock = String::new();
    let mut view_sock = None;
    let mut title = String::from("AnyProfile");
    let (mut init_x, mut init_y): (Option<i32>, Option<i32>) = (None, None);
    let (mut init_w, mut init_h) = (420u32, 840u32);
    let mut on_top = false;
    let mut muted = false;
    let mut keep_running = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--control" => ctrl_sock = args.next().unwrap_or_default(),
            "--view-sock" => view_sock = args.next(),
            "--title" => title = args.next().unwrap_or(title),
            "--x" => init_x = args.next().and_then(|v| v.parse().ok()),
            "--y" => init_y = args.next().and_then(|v| v.parse().ok()),
            "--w" | "--width" => {
                init_w = args.next().and_then(|v| v.parse().ok()).unwrap_or(init_w)
            }
            "--h" | "--height" => {
                init_h = args.next().and_then(|v| v.parse().ok()).unwrap_or(init_h)
            }
            "--on-top" => on_top = true,
            "--muted" => muted = true,
            "--keep-running" => keep_running = true,
            // Consume value-taking flags passed by avo.rs that Windows view does not use yet.
            "--bounds-file" | "--adb-bin" | "--adb-serial" | "--owner-pid" => {
                let _ = args.next();
            }
            _ => {}
        }
    }
    if ctrl_sock.is_empty() {
        eprintln!("usage: anyprofile-view-win --control <control.sock> [--view-sock <view.sock>] [--title <str>] [--x <n> --y <n>] [--w <n> --h <n>]");
        std::process::exit(2);
    }

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(null_mut());
        let cls = wide("AnyProfileViewWin");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null_mut(),
            lpszClassName: cls.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);
        let mut wr = RECT {
            left: 0,
            top: 0,
            right: init_w.max(200) as i32,
            bottom: init_h.max(180) as i32,
        };
        AdjustWindowRectEx(&mut wr, WS_OVERLAPPEDWINDOW, FALSE, 0);
        let wx = init_x.map(|x| x + wr.left).unwrap_or(CW_USEDEFAULT);
        let wy = init_y.map(|y| y + wr.top).unwrap_or(CW_USEDEFAULT);
        let wtitle = wide(&title);
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            wtitle.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            wx,
            wy,
            wr.right - wr.left,
            wr.bottom - wr.top,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        );
        if hwnd.is_null() {
            std::process::exit(1);
        }
        if on_top {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        let renderer = D3dRenderer::new(hwnd, init_w, init_h).expect("D3D11 init failed");
        let queues = Arc::new(SharedQueues {
            frame_pending: AtomicBool::new(false),
            layout: Mutex::new(None),
            ipc_cmds: Mutex::new(VecDeque::new()),
            ipc_tx: Mutex::new(None),
        });
        let state = Box::into_raw(Box::new(AppState {
            hwnd,
            base_title: title,
            badge: String::new(),
            sync_tag: String::new(),
            muted,
            renderer,
            shm: None,
            last_seq: 0,
            frame_w: init_w,
            frame_h: init_h,
            visible: true,
            focused: true,
            minimized: false,
            dragging: false,
            fps_fg: 0,
            fps_bg: 15,
            fps_hidden: 1,
            keep_running,
            ctrl: Arc::new(CtrlWriter::new(ctrl_sock.clone())),
            queues: queues.clone(),
        }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);

        let shwnd = SendHwnd(hwnd as usize);
        spawn_control_reader(ctrl_sock, shwnd, queues.clone());
        if let Some(vs) = view_sock {
            spawn_view_ipc(vs, shwnd, queues);
        }

        let mut msg = std::mem::zeroed::<MSG>();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drop(Box::from_raw(state));
    }
}
