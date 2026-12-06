//! Native Windows viewport (`anyprofile-view.exe`) for AnyMobile WHPX.
//!
//! Launches a clean Win32 window for a running `anyprofile-vmm.exe` device,
//! maps its zero-disk shared-memory scanout (`Local\avo.<pid>.0.0`), blits
//! BGRA frames at 60fps via `StretchDIBits` (zero external DLL dependencies),
//! and exchanges JSON-lines window/touch events with AnyProfile.
//!
//! shortcut: uses Win32 GDI StretchDIBits for zero-dependency bring-up, upgrade to D3D11 IDXGISwapChain1 if 60fps 4K tiling shows CPU blit overhead on Windows hardware QA.

mod protocol;

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("anyprofile-view-win is a Windows-only binary; run `cargo test` for cross-host protocol tests.");
}

#[cfg(target_os = "windows")]
fn main() {
    win::run();
}

#[cfg(target_os = "windows")]
mod win {
    use crate::protocol::{FrameHeader, format_touch_event};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, DIB_RGB_COLORS, EndPaint, InvalidateRect,
        PAINTSTRUCT, SRCCOPY, StretchDIBits,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Memory::{
        FILE_MAP_READ, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW,
        GetClientRect, GetMessageW, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW,
        SW_SHOW, SetTimer, ShowWindow, TranslateMessage, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEMOVE, WM_PAINT, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };

    struct ShmView {
        ptr: *const u8,
        last_seq: u64,
    }
    unsafe impl Send for ShmView {}

    static SHM: Mutex<Option<ShmView>> = Mutex::new(None);

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn parse_arg(flag: &str) -> Option<String> {
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            if a == flag {
                return args.next();
            }
        }
        None
    }

    fn try_open_shm(name: &str) -> Option<*const u8> {
        let w = wide(name);
        let h = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, w.as_ptr()) };
        if h.is_null() {
            return None;
        }
        let view = unsafe { MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0) };
        if view.Value.is_null() {
            return None;
        }
        Some(view.Value.cast::<u8>())
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_TIMER => {
                if let Ok(mut guard) = SHM.lock() {
                    if let Some(ref mut v) = *guard {
                        let hdr_slice = unsafe { std::slice::from_raw_parts(v.ptr, 64) };
                        if let Some(hdr) = FrameHeader::parse(hdr_slice) {
                            if hdr.seq != v.last_seq {
                                v.last_seq = hdr.seq;
                                unsafe { InvalidateRect(hwnd, null(), 0); }
                            }
                        }
                    }
                }
                0
            }
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
                let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
                let mut rc: RECT = unsafe { std::mem::zeroed() };
                unsafe { GetClientRect(hwnd, &mut rc) };
                if let Ok(guard) = SHM.lock() {
                    if let Some(ref v) = *guard {
                        let hdr_slice = unsafe { std::slice::from_raw_parts(v.ptr, 64) };
                        if let Some(hdr) = FrameHeader::parse(hdr_slice) {
                            let bmi = BITMAPINFO {
                                bmiHeader: BITMAPINFOHEADER {
                                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                                    biWidth: hdr.width as i32,
                                    biHeight: -(hdr.height as i32), // top-down BGRA
                                    biPlanes: 1,
                                    biBitCount: 32,
                                    biCompression: BI_RGB,
                                    biSizeImage: hdr.frame_bytes() as u32,
                                    biXPelsPerMeter: 0,
                                    biYPelsPerMeter: 0,
                                    biClrUsed: 0,
                                    biClrImportant: 0,
                                },
                                bmiColors: [unsafe { std::mem::zeroed() }],
                            };
                            let pixels = unsafe { v.ptr.add(hdr.slot_offset()) };
                            unsafe {
                                StretchDIBits(
                                    hdc,
                                    0,
                                    0,
                                    rc.right - rc.left,
                                    rc.bottom - rc.top,
                                    0,
                                    0,
                                    hdr.width as i32,
                                    hdr.height as i32,
                                    pixels.cast(),
                                    &bmi,
                                    DIB_RGB_COLORS,
                                    SRCCOPY,
                                );
                            }
                        }
                    }
                }
                unsafe { EndPaint(hwnd, &ps) };
                0
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE => {
                if msg != WM_MOUSEMOVE || (wparam & 1) != 0 {
                    let mut rc: RECT = unsafe { std::mem::zeroed() };
                    unsafe { GetClientRect(hwnd, &mut rc) };
                    let w = (rc.right - rc.left).max(1) as f64;
                    let h = (rc.bottom - rc.top).max(1) as f64;
                    let x = (lparam as i16) as f64;
                    let y = ((lparam >> 16) as i16) as f64;
                    let phase = match msg {
                        WM_LBUTTONDOWN => "down",
                        WM_LBUTTONUP => "up",
                        _ => "move",
                    };
                    println!("{}", format_touch_event(phase, x / w, y / h));
                }
                0
            }
            WM_DESTROY => {
                if let Ok(mut guard) = SHM.lock() {
                    if let Some(v) = guard.take() {
                        unsafe { UnmapViewOfFile(windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS { Value: v.ptr as *mut _ }); }
                    }
                }
                unsafe { PostQuitMessage(0) };
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub fn run() {
        let title = parse_arg("--title").unwrap_or_else(|| "AnyProfile Mobile".to_string());
        if let Some(shm_name) = parse_arg("--shm") {
            if let Some(ptr) = try_open_shm(&shm_name) {
                *SHM.lock().unwrap() = Some(ShmView { ptr, last_seq: 0 });
            }
        }
        let width: i32 = parse_arg("--width").and_then(|s| s.parse().ok()).unwrap_or(400);
        let height: i32 = parse_arg("--height").and_then(|s| s.parse().ok()).unwrap_or(820);

        let hinst = unsafe { GetModuleHandleW(null()) };
        let cls_name = wide("AnyProfileMobileView");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls_name.as_ptr(),
        };
        unsafe { RegisterClassW(&wc) };

        let title_w = wide(&title);
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                cls_name.as_ptr(),
                title_w.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width,
                height,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };
        if hwnd.is_null() {
            return;
        }
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetTimer(hwnd, 1, 16, None); // ~60fps SHM poll
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
