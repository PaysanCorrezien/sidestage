use crate::input;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::StationsAndDesktops::{EnumDesktopWindows, HDESK};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
    unsafe { (*(list.0 as *mut Vec<HWND>)).push(window) };
    true.into()
}

pub fn on(desktop: Option<HDESK>) -> Vec<HWND> {
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumDesktopWindows(desktop, Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    all
}

pub fn all() -> Vec<HWND> {
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    all.retain(|&window| unsafe { IsWindowVisible(window) }.as_bool());
    all
}

pub fn rect(window: HWND) -> RECT {
    let mut rect = RECT::default();
    let _ = unsafe { GetWindowRect(window, &mut rect) };
    rect
}

pub fn class(window: HWND) -> String {
    let mut text = [0u16; 256];
    let count = unsafe { GetClassNameW(window, &mut text) };
    String::from_utf16_lossy(&text[..count.max(0) as usize])
}

pub fn drawable(window: HWND) -> bool {
    let r = rect(window);
    !unsafe { IsIconic(window) }.as_bool() && r.right - r.left > 16 && r.bottom - r.top > 16 && !class(window).starts_with("UAC")
}

fn frame(window: HWND) -> i32 {
    unsafe {
        let sizable = GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
        if sizable && !IsZoomed(window).as_bool() { GetSystemMetrics(SM_CXSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER) } else { 0 }
    }
}

pub fn draw(canvas: HDC, screen: HDC, list: &[HWND], corner: POINT, width: i32, height: i32) {
    unsafe {
        let back = CreateSolidBrush(COLORREF(0x00302820));
        FillRect(canvas, &RECT { left: 0, top: 0, right: width, bottom: height }, back);
        let _ = DeleteObject(back.into());
        for &window in list.iter().rev() {
            let r = rect(window);
            let (x, y, w, h) = (r.left - corner.x, r.top - corner.y, r.right - r.left, r.bottom - r.top);
            if x >= width || y >= height || x + w <= 0 || y + h <= 0 {
                continue;
            }
            let part = CreateCompatibleDC(Some(screen));
            let image = CreateCompatibleBitmap(screen, w, h);
            let before = SelectObject(part, image.into());
            if !IsHungAppWindow(window).as_bool() && input::send(window, WM_NULL, 0, LPARAM(0)).is_some() && PrintWindow(window, part, PRINT_WINDOW_FLAGS(2)).as_bool() {
                let edge = frame(window);
                let empty = |x: i32, y: i32| GetPixel(part, x, y).0 == 0;
                let edge = if edge > 0 && w > 4 * edge && h > 4 * edge && empty(edge / 2, h / 2) && empty(w - edge / 2 - 1, h / 2) && empty(w / 2, h - edge / 2 - 1) { edge } else { 0 };
                let _ = BitBlt(canvas, x + edge, y, w - 2 * edge, h - edge, Some(part), edge, 0, SRCCOPY);
            }
            SelectObject(part, before);
            let _ = DeleteObject(image.into());
            let _ = DeleteDC(part);
        }
    }
}
