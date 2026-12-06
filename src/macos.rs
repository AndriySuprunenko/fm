//! Closing the window without quitting, the way Mac apps do.
//!
//! `q` and the red button take the window off screen (`orderOut`), and fm
//! stays the active app with no window, like Finder after its last window
//! closes. The app is never hidden (⌘H): a hidden app makes tiling window
//! managers such as AeroSpace jump to another workspace, and they show the
//! window again on their own when you come back.
//!
//! A click on the Dock icon, or opening fm again (Spotlight, `open -a fm`),
//! sends the app a "reopen" Apple Event; fm answers it by putting the window
//! back.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{AllocAnyThread, class, define_class, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::MainThreadMarker;

/// Repainted once the window is back, so it doesn't show a stale frame.
static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "FmReopenHandler"]
    struct ReopenHandler;

    impl ReopenHandler {
        #[unsafe(method(handleReopen:withReplyEvent:))]
        fn handle_reopen(&self, _event: &AnyObject, _reply: &AnyObject) {
            show_window();
        }
    }
);

/// Take fm's window off screen; fm keeps running.
pub fn close_window(ctx: &eframe::egui::Context) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    listen_for_reopen(ctx);
    for window in NSApplication::sharedApplication(mtm).windows() {
        if window.isVisible() {
            window.orderOut(None);
        }
    }
}

/// Bring the window back, in front and focused.
fn show_window() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    for window in app.windows() {
        if !window.isVisible() && window.canBecomeMainWindow() {
            window.makeKeyAndOrderFront(None);
        }
    }
    #[allow(deprecated)] // `activate` needs macOS 14; fm supports 11+
    app.activateIgnoringOtherApps(true);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

// Private CoreGraphics calls that kitty, Alacritty and winit use for
// background blur; there is no public API for blurring behind a window.
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSMainConnectionID() -> *mut std::ffi::c_void;
    fn CGSSetWindowBackgroundBlurRadius(
        connection: *mut std::ffi::c_void,
        window: isize,
        radius: i64,
    ) -> i32;
}

/// `theme.blur`: blur what's behind fm's see-through parts (0 turns it off).
pub fn set_blur(radius: u32) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    for window in NSApplication::sharedApplication(mtm).windows() {
        unsafe {
            CGSSetWindowBackgroundBlurRadius(
                CGSMainConnectionID(),
                window.windowNumber(),
                radius as i64,
            );
        }
    }
}

/// Install the reopen handler once. AppKit installs its own handlers while
/// launching, so this has to run after that (the first close is late enough).
fn listen_for_reopen(ctx: &eframe::egui::Context) {
    if CTX.set(ctx.clone()).is_err() {
        return; // already installed
    }
    let handler: Retained<ReopenHandler> = unsafe { msg_send![ReopenHandler::alloc(), init] };
    let fourcc = |s: &[u8; 4]| u32::from_be_bytes(*s);
    unsafe {
        let manager: Retained<AnyObject> =
            msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let _: () = msg_send![
            &*manager,
            setEventHandler: &*handler,
            andSelector: sel!(handleReopen:withReplyEvent:),
            forEventClass: fourcc(b"aevt"),
            andEventID: fourcc(b"rapp"),
        ];
    }
    // The event manager doesn't keep the handler alive; it lives as long as fm.
    std::mem::forget(handler);
}
