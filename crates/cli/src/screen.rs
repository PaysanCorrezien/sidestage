use sidestage_core::Res;
use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
    unsafe { (*(list.0 as *mut Vec<HWND>)).push(window) };
    true.into()
}

pub fn size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

pub fn rect(window: HWND) -> RECT {
    let mut rect = RECT::default();
    let _ = unsafe { GetWindowRect(window, &mut rect) };
    rect
}

pub fn title(window: HWND) -> String {
    let mut text = [0u16; 512];
    let count = unsafe { InternalGetWindowText(window, &mut text) };
    String::from_utf16_lossy(&text[..count.max(0) as usize])
}

pub fn class(window: HWND) -> String {
    let mut text = [0u16; 256];
    let count = unsafe { GetClassNameW(window, &mut text) };
    String::from_utf16_lossy(&text[..count.max(0) as usize])
}

pub fn pid(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

pub fn minimized() -> Vec<HWND> {
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    all.retain(|&window| unsafe { IsWindowVisible(window).as_bool() && IsIconic(window).as_bool() });
    all
}

pub fn windows() -> Vec<HWND> {
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    all.retain(|&window| unsafe { IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() } && {
        let r = rect(window);
        r.right - r.left > 16 && r.bottom - r.top > 16 && !class(window).starts_with("UAC")
    });
    let (width, height) = size();
    for &window in &all {
        let r = rect(window);
        let (x, y) = (r.left.clamp(0, (width - 60).max(0)), r.top.clamp(0, (height - 60).max(0)));
        let edge = if unsafe { IsZoomed(window) }.as_bool() { 16 } else { 0 };
        if (x - r.left).abs() > edge || (y - r.top).abs() > edge {
            let _ = unsafe { SetWindowPos(window, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS) };
        }
    }
    all
}

fn frame(window: HWND) -> i32 {
    unsafe {
        let sizable = GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
        if sizable && !IsZoomed(window).as_bool() { GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER) } else { 0 }
    }
}

pub fn capture(file: &str, cursor: POINT, only: Option<HWND>) -> Res<(i32, i32, usize)> {
    let (width, height) = size();
    let mut list = windows();
    if let Some(only) = only {
        list.retain(|&window| {
            let mut next = window;
            while !next.is_invalid() && next != only {
                next = unsafe { GetWindow(next, GW_OWNER) }.unwrap_or_default();
            }
            next == only || (class(window) == "#32768" && pid(window) == pid(only))
        });
    }
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    unsafe {
        let screen = GetDC(None);
        let canvas = CreateCompatibleDC(Some(screen));
        let sheet = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(canvas, sheet.into());
        let back = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x00302820));
        FillRect(canvas, &RECT { left: 0, top: 0, right: width, bottom: height }, back);
        let _ = DeleteObject(back.into());
        for &window in list.iter().rev() {
            let r = rect(window);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let part = CreateCompatibleDC(Some(screen));
            let image = CreateCompatibleBitmap(screen, w, h);
            let before = SelectObject(part, image.into());
            if !IsHungAppWindow(window).as_bool() && sidestage_core::input::send(window, WM_NULL, 0, LPARAM(0)).is_some() && PrintWindow(window, part, PRINT_WINDOW_FLAGS(2)).as_bool() {
                let edge = frame(window);
                let empty = |x: i32, y: i32| GetPixel(part, x, y).0 == 0;
                let edge = if edge > 0 && w > 4 * edge && h > 4 * edge && empty(edge / 2, h / 2) && empty(w - edge / 2 - 1, h / 2) && empty(w / 2, h - edge / 2 - 1) { edge } else { 0 };
                let _ = BitBlt(canvas, r.left + edge, r.top, w - 2 * edge, h - edge, Some(part), edge, 0, SRCCOPY);
            }
            SelectObject(part, before);
            let _ = DeleteObject(image.into());
            let _ = DeleteDC(part);
        }
        let arrow = [(0, 0), (0, 17), (4, 13), (7, 20), (10, 19), (7, 12), (12, 12)].map(|(x, y)| POINT { x: cursor.x + x, y: cursor.y + y });
        let red = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x003030F0));
        let brush = SelectObject(canvas, red.into());
        let _ = Polygon(canvas, &arrow);
        SelectObject(canvas, brush);
        let _ = DeleteObject(red.into());
        SelectObject(canvas, old);
        let header = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: width, biHeight: -height, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        GetDIBits(canvas, sheet, 0, height as u32, Some(pixels.as_mut_ptr() as *mut c_void), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(sheet.into());
        let _ = DeleteDC(canvas);
        ReleaseDC(None, screen);
    }
    let (full, (left, top)) = (width as usize, only.map_or((0, 0), |window| (rect(window).left.clamp(0, width - 1), rect(window).top.clamp(0, height - 1))));
    let (width, height) = only.map_or((width, height), |window| (rect(window).right.clamp(left + 1, width) - left, rect(window).bottom.clamp(top + 1, height) - top));
    let inside = |index: &usize| (left as usize..(left + width) as usize).contains(&(index % full)) && (top as usize..(top + height) as usize).contains(&(index / full));
    let colors: Vec<u8> = pixels.as_chunks::<4>().0.iter().enumerate().filter(|(index, _)| inside(index)).map(|(_, pixel)| pixel).flat_map(|p| [p[2], p[1], p[0]]).collect();
    let out = std::fs::File::create(file).map_err(|error| format!("{file}: {error}"))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(out), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer.write_image_data(&colors).map_err(|error| error.to_string())?;
    Ok((width, height, list.len()))
}
