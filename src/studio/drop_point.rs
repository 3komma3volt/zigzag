//! Where the pointer is while a file is dragged over the window, and where
//! it was let go.
//!
//! The window library (winit 0.30) says when a file comes over the window
//! and when it's dropped, but not where: a drag from another program sends
//! no pointer moves, and leaving the window to pick the file up already told
//! egui the pointer was gone. So during a drag the system is asked where its
//! cursor is. (Elsewhere — Linux — this is `None`, and egui's last pointer
//! position is all there is.)

use eframe::egui::{Context, Pos2};

/// The system cursor, in egui points from the window's top-left, if the
/// system can say.
pub fn pointer(ctx: &Context) -> Option<Pos2> {
    #[cfg(test)]
    if let Some(p) = SYSTEM.get() {
        return Some(p);
    }
    #[cfg(target_os = "macos")]
    {
        let (x, y) = mac::in_window()?;
        let zoom = ctx.zoom_factor().max(0.01);
        Some(Pos2::new(x as f32 / zoom, y as f32 / zoom))
    }
    #[cfg(target_os = "windows")]
    {
        let (x, y) = win::on_screen()?;
        // (egui's window rect is the window's pixels over pixels a point.)
        let inner = ctx.input(|i| i.viewport().inner_rect)?;
        let ppp = ctx.pixels_per_point().max(0.01);
        Some(Pos2::new(x as f32 / ppp - inner.min.x, y as f32 / ppp - inner.min.y))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = ctx;
        None
    }
}

#[cfg(test)]
thread_local! {
    /// The system's cursor, as a test has it.
    static SYSTEM: std::cell::Cell<Option<Pos2>> = const { std::cell::Cell::new(None) };
}

/// Tests: where the system says its cursor is.
#[cfg(test)]
pub fn set_system_pointer(at: Option<Pos2>) {
    SYSTEM.set(at);
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        w: f64,
        h: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        at: Point,
        size: Size,
    }
    // SAFETY: laid out as, and named for, the CoreGraphics types AppKit
    // passes (two doubles; two doubles; a point and a size).
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[Encoding::Double, Encoding::Double]);
    }
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[Encoding::Double, Encoding::Double]);
    }
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
    }

    /// The cursor in the window's content, in points from its top-left.
    pub fn in_window() -> Option<(f64, f64)> {
        objc2::MainThreadMarker::new()?;
        // SAFETY: AppKit queries on the main thread (checked above); nothing
        // is kept past the call.
        unsafe {
            let window = crate::lights::main_window()?;
            let at: Point = msg_send![&*window, mouseLocationOutsideOfEventStream];
            let view: *mut AnyObject = msg_send![&*window, contentView];
            let view = view.as_ref()?;
            let p: Point = msg_send![view, convertPoint: at, fromView: std::ptr::null::<AnyObject>()];
            let flipped: bool = msg_send![view, isFlipped];
            let bounds: Rect = msg_send![view, bounds];
            let y = if flipped { p.y - bounds.at.y } else { bounds.at.y + bounds.size.h - p.y };
            Some((p.x - bounds.at.x, y))
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(at: *mut Point) -> i32;
    }

    /// The cursor on the screen, in device pixels.
    pub fn on_screen() -> Option<(f64, f64)> {
        let mut at = Point { x: 0, y: 0 };
        // SAFETY: a plain Win32 query into a local.
        (unsafe { GetCursorPos(&mut at) } != 0).then_some((at.x as f64, at.y as f64))
    }
}
