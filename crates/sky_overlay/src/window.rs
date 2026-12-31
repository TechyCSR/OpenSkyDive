use crate::renderer::render_overlay;
use sky_core::{OverlayCommand, Rect};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum OverlayWindowError {
    #[error("Native click-through overlay error: {0}")]
    Platform(String),
}

pub struct OverlayHandle {
    closed: Arc<AtomicBool>,
}

impl OverlayHandle {
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
}

impl Drop for OverlayHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// Opens a borderless click-through overlay for `duration_ms` rendering `tiny-skia` commands.
pub fn show_overlay_window(
    bounds: Rect,
    commands: Vec<OverlayCommand>,
    duration_ms: u64,
    exclude_from_capture: bool,
) -> Result<OverlayHandle, OverlayWindowError> {
    let closed = Arc::new(AtomicBool::new(false));
    let buf = render_overlay(bounds.width, bounds.height, &commands);

    #[cfg(windows)]
    {
        win_impl::spawn_layered_overlay(
            bounds,
            buf,
            duration_ms,
            exclude_from_capture,
            Arc::clone(&closed),
        )?;
    }

    #[cfg(target_os = "linux")]
    {
        let _ = exclude_from_capture;
        linux_impl::spawn_x11_overlay(bounds, buf, duration_ms, Arc::clone(&closed))?;
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (bounds, buf, duration_ms, exclude_from_capture);
    }

    Ok(OverlayHandle { closed })
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use windows::Win32::Foundation::{
        COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE,
        PeekMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SetWindowDisplayAffinity, ShowWindow,
        TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WNDCLASSW,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    };
    use windows::core::w;

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub fn spawn_layered_overlay(
        bounds: Rect,
        buf: crate::renderer::OverlayBuffer,
        duration_ms: u64,
        exclude_from_capture: bool,
        closed: Arc<AtomicBool>,
    ) -> Result<(), OverlayWindowError> {
        let bgra = buf.to_bgra_premul();
        thread::spawn(move || unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class_name = w!("OpenSkyDiveOverlayClass");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinst,
                lpszClassName: class_name,
                ..zeroed()
            };
            let _ = RegisterClassW(&wc);

            let ex_style = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE;

            let Ok(hwnd) = CreateWindowExW(
                ex_style,
                class_name,
                w!("OpenSkyDive Overlay"),
                WS_POPUP,
                bounds.x,
                bounds.y,
                bounds.width as i32,
                bounds.height as i32,
                None,
                None,
                Some(hinst),
                None,
            ) else {
                return;
            };

            if exclude_from_capture {
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            }

            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: buf.width as i32,
                    biHeight: -(buf.height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..zeroed()
                },
                ..zeroed()
            };
            let mut bits_ptr: *mut c_void = std::ptr::null_mut();
            if let Ok(dib) = CreateDIBSection(
                Some(screen_dc),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                None,
                0,
            ) {
                if !bits_ptr.is_null() {
                    std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits_ptr.cast(), bgra.len());
                }
                let old = SelectObject(mem_dc, dib.into());
                let dst = POINT {
                    x: bounds.x,
                    y: bounds.y,
                };
                let sz = SIZE {
                    cx: buf.width as i32,
                    cy: buf.height as i32,
                };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    Some(screen_dc),
                    Some(&dst),
                    Some(&sz),
                    Some(mem_dc),
                    Some(&src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

                let start = std::time::Instant::now();
                let mut msg = MSG::default();
                while !closed.load(Ordering::Acquire)
                    && start.elapsed().as_millis() < u128::from(duration_ms)
                {
                    while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    thread::sleep(Duration::from_millis(15));
                }

                let _ = SelectObject(mem_dc, old);
                let _ = DeleteObject(dib.into());
            }

            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            let _ = DestroyWindow(hwnd);
        });
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{self, ConnectionExt as ShapeExt};
    use x11rb::protocol::xproto::{
        ClipOrdering, ColormapAlloc, ConnectionExt as XprotoExt, CreateGCAux, CreateWindowAux,
        EventMask, ImageFormat, VisualClass, WindowClass,
    };

    pub fn spawn_x11_overlay(
        bounds: Rect,
        buf: crate::renderer::OverlayBuffer,
        duration_ms: u64,
        closed: Arc<AtomicBool>,
    ) -> Result<(), OverlayWindowError> {
        let bgra = buf.to_bgra_premul();
        let width = buf.width;
        let height = buf.height;

        thread::spawn(move || {
            let Ok((conn, screen_num)) = x11rb::connect(None) else {
                wait_until_closed(duration_ms, &closed);
                return;
            };
            let Some(screen) = conn.setup().roots.get(screen_num).cloned() else {
                wait_until_closed(duration_ms, &closed);
                return;
            };

            let (depth, visual_id) = pick_argb_or_root_visual(&screen);
            let (Ok(win), Ok(gc), Ok(cmap)) =
                (conn.generate_id(), conn.generate_id(), conn.generate_id())
            else {
                wait_until_closed(duration_ms, &closed);
                return;
            };

            let cmap_ok = conn
                .create_colormap(ColormapAlloc::NONE, cmap, screen.root, visual_id)
                .is_ok();
            let mut aux = CreateWindowAux::new()
                .background_pixel(0)
                .border_pixel(0)
                .override_redirect(1)
                .event_mask(EventMask::EXPOSURE);
            if cmap_ok {
                aux = aux.colormap(cmap);
            }

            if conn
                .create_window(
                    depth,
                    win,
                    screen.root,
                    bounds.x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                    bounds.y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                    width.min(u32::from(u16::MAX)) as u16,
                    height.min(u32::from(u16::MAX)) as u16,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    visual_id,
                    &aux,
                )
                .is_err()
            {
                wait_until_closed(duration_ms, &closed);
                return;
            }

            // Empty XShape INPUT region passes all mouse clicks/scrolls cleanly to the app below.
            if conn
                .extension_information(shape::X11_EXTENSION_NAME)
                .ok()
                .flatten()
                .is_some()
            {
                let _ = conn.shape_rectangles(
                    shape::SO::SET,
                    shape::SK::INPUT,
                    ClipOrdering::UNSORTED,
                    win,
                    0,
                    0,
                    &[],
                );
            }

            let _ = conn.create_gc(gc, win, &CreateGCAux::new());
            let _ = conn.map_window(win);
            upload_bgra_strips(&conn, win, gc, depth, width, height, &bgra);
            let _ = conn.flush();

            let start = std::time::Instant::now();
            while !closed.load(Ordering::Acquire)
                && start.elapsed().as_millis() < u128::from(duration_ms)
            {
                let mut exposed = false;
                while let Ok(Some(ev)) = conn.poll_for_event() {
                    if matches!(ev, x11rb::protocol::Event::Expose(_)) {
                        exposed = true;
                    }
                }
                if exposed {
                    upload_bgra_strips(&conn, win, gc, depth, width, height, &bgra);
                    let _ = conn.flush();
                }
                thread::sleep(Duration::from_millis(16));
            }

            let _ = conn.destroy_window(win);
            let _ = conn.free_gc(gc);
            if cmap_ok {
                let _ = conn.free_colormap(cmap);
            }
            let _ = conn.flush();
        });
        Ok(())
    }

    fn wait_until_closed(duration_ms: u64, closed: &AtomicBool) {
        let start = std::time::Instant::now();
        while !closed.load(Ordering::Acquire)
            && start.elapsed().as_millis() < u128::from(duration_ms)
        {
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn pick_argb_or_root_visual(screen: &x11rb::protocol::xproto::Screen) -> (u8, u32) {
        for d in &screen.allowed_depths {
            if d.depth == 32 {
                for vis in &d.visuals {
                    if vis.class == VisualClass::TRUE_COLOR {
                        return (32, vis.visual_id);
                    }
                }
            }
        }
        (screen.root_depth, screen.root_visual)
    }

    fn upload_bgra_strips(
        conn: &x11rb::rust_connection::RustConnection,
        win: u32,
        gc: u32,
        depth: u8,
        width: u32,
        height: u32,
        bgra: &[u8],
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let stride = (width as usize) * 4;
        let max_rows = 32u32;
        let mut y = 0u32;
        while y < height {
            let chunk_h = max_rows.min(height - y);
            let start = (y as usize) * stride;
            let end = start + (chunk_h as usize) * stride;
            if end <= bgra.len() {
                let _ = conn.put_image(
                    ImageFormat::Z_PIXMAP,
                    win,
                    gc,
                    width.min(u32::from(u16::MAX)) as u16,
                    chunk_h.min(u32::from(u16::MAX)) as u16,
                    0,
                    y.min(u32::from(i16::MAX as u32)) as i16,
                    0,
                    depth,
                    &bgra[start..end],
                );
            }
            y += chunk_h;
        }
    }
}
