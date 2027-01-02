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

/// Whether macOS is in dark mode right now. This is the app's appearance,
/// which follows the system (also on the "Auto" setting); fm only ever
/// changes its window's.
pub fn system_dark() -> Option<bool> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    let name = app.effectiveAppearance().name();
    Some(name.to_string().contains("Dark"))
}

// Text Input Sources: the keyboard layout in use. Main thread only.
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyInputSourceIsASCIICapable: *const std::ffi::c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut std::ffi::c_void;
    fn TISCopyCurrentKeyboardInputSource() -> *mut std::ffi::c_void;
    fn TISGetInputSourceProperty(
        source: *mut std::ffi::c_void,
        key: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFBooleanGetValue(boolean: *const std::ffi::c_void) -> u8;
    fn CFRelease(object: *const std::ffi::c_void);
}

/// Whether the keyboard is set to something that types no Latin letters:
/// a layout such as Ukrainian, or an input method such as Japanese.
pub fn non_latin_layout() -> bool {
    if MainThreadMarker::new().is_none() {
        return false;
    }
    // SAFETY: on the main thread; the "Copy" calls return objects we own and
    // release, the property belongs to the source and is read before that.
    let latin = |source: *mut std::ffi::c_void| unsafe {
        if source.is_null() {
            return true;
        }
        let value = TISGetInputSourceProperty(source, kTISPropertyInputSourceIsASCIICapable);
        let latin = value.is_null() || CFBooleanGetValue(value) != 0;
        CFRelease(source);
        latin
    };
    unsafe {
        !latin(TISCopyCurrentKeyboardInputSource())
            || !latin(TISCopyCurrentKeyboardLayoutInputSource())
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

// ---- dragging files out to other apps ---------------------------------------
//
// Inside the window a drag is fm's own (move onto a folder, ⌥ copies).
// Once the pointer leaves the window with files, fm hands them to macOS as
// a regular file drag, so Finder, Mail, a browser's upload box or an editor
// can take them. Other apps get copies; nothing is moved out of fm's folder.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use objc2::MainThreadOnly;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource,
    NSEvent, NSEventModifierFlags, NSEventType, NSWorkspace,
};
use objc2_foundation::{NSArray, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};

/// Set when a drag out of the window ends (dropped or cancelled).
static DRAG_ENDED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// AppKit doesn't keep the drag source alive; we do, until the next drag.
    static SOURCE: RefCell<Option<Retained<DragSource>>> = const { RefCell::new(None) };
    static DRAG_CTX: RefCell<Option<eframe::egui::Context>> = const { RefCell::new(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FmDragSource"]
    struct DragSource;

    unsafe impl NSObjectProtocol for DragSource {}

    unsafe impl NSDraggingSource for DragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn operation_mask(
            &self,
            _session: &NSDraggingSession,
            _context: NSDraggingContext,
        ) -> NSDragOperation {
            NSDragOperation::Copy | NSDragOperation::Generic
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _session: &NSDraggingSession, _point: NSPoint, _op: NSDragOperation) {
            DRAG_ENDED.store(true, Ordering::Relaxed);
            DRAG_CTX.with(|c| {
                if let Some(ctx) = &*c.borrow() {
                    ctx.request_repaint();
                }
            });
        }
    }
);

/// Start a macOS file drag with `paths`, from where the pointer is now.
/// Returns false if it couldn't start (then fm's own drag goes on).
pub fn drag_out(ctx: &eframe::egui::Context, paths: &[PathBuf]) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(window) = app.keyWindow().or_else(|| app.mainWindow()) else {
        return false;
    };
    let Some(view) = window.contentView() else {
        return false;
    };
    let in_window = window.mouseLocationOutsideOfEventStream();
    let at = view.convertPoint_fromView(in_window, None);
    let workspace = NSWorkspace::sharedWorkspace();
    let size = 48.0;
    let mut items = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let path_str = NSString::from_str(&path.to_string_lossy());
        let url = NSURL::fileURLWithPath(&path_str);
        let item = NSDraggingItem::initWithPasteboardWriter(
            NSDraggingItem::alloc(),
            ProtocolObject::from_ref(&*url),
        );
        // A small stack of icons under the pointer.
        let offset = i.min(4) as f64 * 6.0;
        let frame = NSRect::new(
            NSPoint::new(at.x - size / 2.0 + offset, at.y - size / 2.0 - offset),
            NSSize::new(size, size),
        );
        let icon = workspace.iconForFile(&path_str);
        unsafe { item.setDraggingFrame_contents(frame, Some(&icon)) };
        items.push(item);
    }
    if items.is_empty() {
        return false;
    }
    // AppKit wants the mouse event that started the drag; the pointer is
    // held down, so a "dragged" event at its position is what it expects.
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::LeftMouseDragged,
        in_window,
        NSEventModifierFlags::empty(),
        objc2_foundation::NSProcessInfo::processInfo().systemUptime(),
        window.windowNumber(),
        None,
        0,
        1,
        1.0,
    );
    let Some(event) = event else { return false };
    let source: Retained<DragSource> = unsafe { msg_send![DragSource::alloc(mtm), init] };
    let items = NSArray::from_retained_slice(&items);
    DRAG_ENDED.store(false, Ordering::Relaxed);
    DRAG_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let _session = view.beginDraggingSessionWithItems_event_source(
        &items,
        &event,
        ProtocolObject::from_ref(&*source),
    );
    SOURCE.with(|s| *s.borrow_mut() = Some(source));
    true
}

/// Whether a drag out of the window has ended since the last call.
pub fn take_drag_ended() -> bool {
    DRAG_ENDED.swap(false, Ordering::Relaxed)
}

/// Whether another app's window is on top under the pointer, even if fm's
/// window is behind it there (floating windows, overlapping windows).
pub fn pointer_over_other_window() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let at = NSEvent::mouseLocation();
    let top = objc2_app_kit::NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(at, 0, mtm);
    !NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .any(|w| w.windowNumber() == top)
}

// ---- desktop picture -------------------------------------------------------

/// Make `path` the desktop picture on every screen (the current Space of
/// each, like Finder's "Set Desktop Picture").
pub fn set_desktop_picture(path: &std::path::Path) -> Result<(), String> {
    use objc2_app_kit::{NSScreen, NSWorkspace};
    use objc2_foundation::{NSDictionary, NSString, NSURL};

    let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
    let path = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let workspace = NSWorkspace::sharedWorkspace();
    let options = NSDictionary::new();
    let screens = NSScreen::screens(mtm);
    if screens.is_empty() {
        return Err("no screens".into());
    }
    for screen in screens.iter() {
        // SAFETY: an empty options dictionary is valid.
        unsafe { workspace.setDesktopImageURL_forScreen_options_error(&url, &screen, &options) }
            .map_err(|e| e.localizedDescription().to_string())?;
    }
    Ok(())
}
