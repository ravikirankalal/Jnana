//! Hears macOS's own quits (log out, restart, shut down, the Dock's Quit,
//! another program's quit event) and holds one when Jnana would ask.
//!
//! gpui's app delegate has no `applicationShouldTerminate:`, so AppKit quits
//! without asking; this adds one through the Objective-C runtime. It answers
//! at once, "now" or "cancel", never "later". Anything amiss (the method
//! can't be added, no window, the app is busy, a panic) answers "now", as
//! before: Jnana can always be quit.
//!
//! Not here: what is at stake and the question (`workspace/leaving.rs`).

use gpui_kit::App;

/// Adds the delegate's answer. Call before the application runs: AppKit looks
/// at what its delegate answers when it is set.
pub fn install() {
    #[cfg(target_os = "macos")]
    mac::add_should_terminate();
}

/// Gives the answer the running app to ask.
pub fn attach(cx: &mut App) {
    #[cfg(target_os = "macos")]
    mac::attach(cx.to_async());
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::ffi::{CStr, c_char, c_void};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use gpui_kit::AsyncApp;

    type Id = *mut c_void;
    type Sel = *const c_void;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
        fn class_addMethod(class: Id, name: Sel, imp: unsafe extern "C" fn(), types: *const c_char) -> bool;
    }

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    /// `NSApplicationTerminateReply`.
    const CANCEL: usize = 0;
    const NOW: usize = 1;

    thread_local! {
        /// The app, on the main thread alone.
        static APP: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
    }

    pub fn attach(app: AsyncApp) {
        APP.with(|slot| *slot.borrow_mut() = Some(app));
    }

    pub fn add_should_terminate() {
        let method: extern "C" fn(Id, Sel, Id) -> usize = should_terminate;
        let added = unsafe {
            let class = objc_getClass(c"GPUIApplicationDelegate".as_ptr());
            // `Q@:@`: an unsigned answer to one object.
            !class.is_null()
                && class_addMethod(
                    class,
                    sel_registerName(c"applicationShouldTerminate:".as_ptr()),
                    std::mem::transmute::<extern "C" fn(Id, Sel, Id) -> usize, unsafe extern "C" fn()>(method),
                    c"Q@:@".as_ptr(),
                )
        };
        if !added {
            log::warn!("quit: a quit from macOS can't be held; it quits without asking");
        }
    }

    extern "C" fn should_terminate(_this: Id, _cmd: Sel, _sender: Id) -> usize {
        catch_unwind(AssertUnwindSafe(answer)).unwrap_or(NOW)
    }

    fn answer() -> usize {
        // Jnana's own quit comes with no Apple event, and is marked: either
        // alone lets it through.
        if crate::workspace::leaving::ours() || !from_outside() {
            return NOW;
        }
        let Some(app) = APP.with(|slot| slot.try_borrow().ok().and_then(|app| app.clone())) else { return NOW };
        // Panics while the app is borrowed (a quit from inside its own loop):
        // caught above.
        match app.update(crate::workspace::leaving::hold_outside_quit) {
            true => CANCEL,
            false => NOW,
        }
    }

    /// Whether an Apple event is being handled, which is how a log out, the
    /// Dock and other programs ask an app to quit.
    fn from_outside() -> bool {
        unsafe {
            let send: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let sel = |name: &CStr| sel_registerName(name.as_ptr());
            let manager = send(objc_getClass(c"NSAppleEventManager".as_ptr()), sel(c"sharedAppleEventManager"));
            !send(manager, sel(c"currentAppleEvent")).is_null()
        }
    }
}
