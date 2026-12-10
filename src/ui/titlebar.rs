//! 윈도우 제목 표시줄을 처음부터 다크로 만든다.
//! egui 가 창을 만든 뒤 테마를 바꾸면, 포커스 없이 열린 창(업데이트 후 다시 시작 등)에서
//! 제목 표시줄이 흰 바탕에 흰 글자로 그려지는 문제가 있어 그 처리를 끄고 여기서 직접 지정한다.
use eframe::CreationContext;

#[cfg(windows)]
pub fn dark(cc: &CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const c_void, size: u32) -> i32;
    }
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20; // Windows 10 20H1 이상
    const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19; // Windows 10 1809~1909

    let Ok(handle) = cc.window_handle() else { return };
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return };
    let hwnd = h.hwnd.get();
    let on: i32 = 1;
    // SAFETY: 살아 있는 창 핸들과 4바이트 BOOL 값을 넘긴다
    unsafe {
        let size = std::mem::size_of::<i32>() as u32;
        if DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const i32 as *const c_void, size) != 0 {
            DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE_OLD, &on as *const i32 as *const c_void, size);
        }
    }
}

#[cfg(not(windows))]
pub fn dark(_cc: &CreationContext<'_>) {}
