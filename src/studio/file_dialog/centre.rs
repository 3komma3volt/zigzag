//! Centring the Windows file dialog over our window.
//!
//! `IFileDialog` ignores its owner when placing itself: it opens where it was
//! last shown, or near the owner's top-left. `rfd` has no way to place it, so
//! a hook on this thread waits for the first visible position change.
//! Activation can come before Windows restores the remembered size, so
//! centring on activation can leave the resized dialog off centre.

/// A rectangle in screen pixels, `right` and `bottom` being exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    fn width(self) -> i32 {
        self.right - self.left
    }

    fn height(self) -> i32 {
        self.bottom - self.top
    }
}

/// Where the top-left of a dialog of `size` goes to be centred on `owner`,
/// kept inside `work` (the work area of the owner's monitor). A dialog
/// bigger than the work area is pinned to its top-left.
pub(super) fn centred(owner: Rect, size: (i32, i32), work: Rect) -> (i32, i32) {
    let (w, h) = size;
    let x = owner.left + (owner.width() - w) / 2;
    let y = owner.top + (owner.height() - h) / 2;
    (
        x.min(work.right - w).max(work.left),
        y.min(work.bottom - h).max(work.top),
    )
}

#[cfg(windows)]
pub(super) use hook::Centring;

#[cfg(windows)]
mod hook {
    use super::{Rect, centred};
    use std::cell::Cell;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CWPSTRUCT, CallNextHookEx, GW_OWNER, GetClassNameW, GetWindow, GetWindowRect, HHOOK,
        IsWindowVisible, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
        SetWindowsHookExW, UnhookWindowsHookEx, WH_CALLWNDPROC, WM_WINDOWPOSCHANGED,
    };

    thread_local! {
        /// The window the dialog is owned by, and the hook to remove once
        /// the dialog has been placed; set only while a dialog is coming up.
        static OWNER: Cell<HWND> = const { Cell::new(null_mut()) };
        static HOOK: Cell<HHOOK> = const { Cell::new(null_mut()) };
    }

    /// Centres the next common item dialog owned by `owner`; the hook is
    /// removed when this is dropped, fired or not.
    pub(in super::super) struct Centring;

    impl Centring {
        pub fn over(owner: HWND) -> Option<Self> {
            // SAFETY: the hook is for this thread only, so `hook_proc` runs
            // on it and nowhere else, and `Centring` removes it on drop.
            let hook = unsafe {
                SetWindowsHookExW(WH_CALLWNDPROC, Some(hook_proc), null_mut(), GetCurrentThreadId())
            };
            if hook.is_null() {
                return None;
            }
            OWNER.set(owner);
            HOOK.set(hook);
            Some(Self)
        }
    }

    impl Drop for Centring {
        fn drop(&mut self) {
            remove();
            OWNER.set(null_mut());
        }
    }

    fn remove() {
        let hook = HOOK.replace(null_mut());
        if !hook.is_null() {
            // SAFETY: `hook` came from `SetWindowsHookExW` on this thread
            // and has just been taken out of `HOOK`, so it goes only once.
            unsafe { UnhookWindowsHookEx(hook) };
        }
    }

    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            // SAFETY: WH_CALLWNDPROC supplies a CWPSTRUCT for this callback.
            let msg = unsafe { &*(lparam as *const CWPSTRUCT) };
            let dialog = msg.hwnd;
            let owner = OWNER.get();
            if msg.message == WM_WINDOWPOSCHANGED
                && is_ours(dialog, owner)
                // SAFETY: the message targets this live dialog on our thread.
                && unsafe { IsWindowVisible(dialog) } != 0
            {
                // Remove before moving to avoid re-entry.
                remove();
                centre(dialog, owner);
            }
        }
        // SAFETY: passing the hook's own arguments on, as the contract asks;
        // a null hook handle is allowed.
        unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
    }

    /// The common dialog (class `#32770`) owned by `owner`.
    fn is_ours(window: HWND, owner: HWND) -> bool {
        if owner.is_null() {
            return false;
        }
        let mut class = [0u16; 8];
        // SAFETY: `window` is a live window handed to the hook, and the
        // buffer length passed is the buffer's own.
        let (len, parent) = unsafe {
            (
                GetClassNameW(window, class.as_mut_ptr(), class.len() as i32),
                GetWindow(window, GW_OWNER),
            )
        };
        parent == owner && String::from_utf16_lossy(&class[..len.max(0) as usize]) == "#32770"
    }

    fn rect_of(window: HWND) -> Option<Rect> {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: `r` is a valid out-pointer for the call.
        let ok = unsafe { GetWindowRect(window, &mut r) } != 0;
        ok.then_some(Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
    }

    fn work_area(owner: HWND) -> Option<Rect> {
        // SAFETY: `MONITORINFO` is plain data; `cbSize` is set as the call
        // requires, and the pointer is valid for it.
        let info = unsafe {
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
            (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info)
        }?;
        let w = info.rcWork;
        Some(Rect { left: w.left, top: w.top, right: w.right, bottom: w.bottom })
    }

    fn centre(dialog: HWND, owner: HWND) {
        let (Some(d), Some(o), Some(work)) = (rect_of(dialog), rect_of(owner), work_area(owner))
        else {
            return;
        };
        let (x, y) = centred(o, (d.right - d.left, d.bottom - d.top), work);
        // SAFETY: `dialog` is the visible dialog receiving the message.
        // Its size, order and activation stay unchanged.
        unsafe {
            SetWindowPos(dialog, null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn r(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect { left, top, right, bottom }
    }

    #[test]
    fn centres_on_the_owner() {
        let work = r(0, 0, 1920, 1040);
        assert_eq!(centred(r(100, 100, 900, 700), (400, 200), work), (300, 300));
    }

    #[test]
    fn owner_straddling_the_right_edge_keeps_the_dialog_on_screen() {
        let work = r(0, 0, 1920, 1040);
        let owner = r(1500, 200, 2300, 800);
        assert_eq!(centred(owner, (600, 400), work), (1320, 300));
    }

    #[test]
    fn owner_straddling_the_left_edge_of_a_second_monitor() {
        let work = r(1920, 0, 3840, 1040);
        let owner = r(1500, -100, 2300, 500);
        assert_eq!(centred(owner, (600, 400), work), (1920, 0));
    }

    #[test]
    fn dialog_bigger_than_the_owner_still_centres() {
        let work = r(0, 0, 1920, 1040);
        assert_eq!(centred(r(500, 300, 700, 400), (600, 500), work), (300, 100));
    }

    #[test]
    fn dialog_bigger_than_the_work_area_is_pinned_top_left() {
        let work = r(0, 40, 800, 600);
        assert_eq!(centred(r(0, 0, 800, 600), (1000, 700), work), (0, 40));
    }

    #[test]
    fn taskbar_is_avoided() {
        let work = r(0, 0, 1920, 1040);
        assert_eq!(centred(r(0, 700, 1920, 1080), (400, 400), work), (760, 640));
    }
}
