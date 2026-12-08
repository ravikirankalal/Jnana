//! Phase 14m: agents at full speed in the background. While at least one
//! agent client is connected, or a tool call is running, Jnana holds a macOS
//! activity (`NSProcessInfo.beginActivityWithOptions` with
//! `NSActivityUserInitiatedAllowingIdleSystemSleep`, reason "Agents are
//! working in Jnana"), so App Nap doesn't throttle the agents' timers and
//! sockets; the Mac can still sleep when idle. It ends with `endActivity`
//! when the count drops to 0. Other platforms do nothing.
//!
//! The hub recounts on every connect, disconnect and call; [`ActivityGuard`]
//! turns the count into one begin and one end.

/// What holds the system activity: the real one on macOS, a fake in tests.
pub trait Activity {
    fn begin(&mut self);
    fn end(&mut self);
}

/// Follows a count: begins the activity when it goes from 0 to more, ends it
/// when it drops back to 0. Never begins twice. Ends it when dropped (RAII).
pub struct ActivityGuard<A: Activity> {
    activity: A,
    active: bool,
}

impl<A: Activity> ActivityGuard<A> {
    pub fn new(activity: A) -> Self {
        Self { activity, active: false }
    }

    /// The clients connected plus the calls running, now.
    pub fn follow(&mut self, count: usize) {
        match (count > 0, self.active) {
            (true, false) => {
                self.activity.begin();
                self.active = true;
            }
            (false, true) => {
                self.activity.end();
                self.active = false;
            }
            _ => {}
        }
    }

    #[cfg(test)]
    pub fn is_active(&self) -> bool {
        self.active
    }

    #[cfg(test)]
    pub fn activity(&self) -> &A {
        &self.activity
    }
}

impl<A: Activity> Drop for ActivityGuard<A> {
    fn drop(&mut self) {
        if self.active {
            self.activity.end();
            self.active = false;
        }
    }
}

/// The platform's activity: macOS's, or nothing.
pub fn system() -> Box<dyn Activity> {
    #[cfg(target_os = "macos")]
    {
        Box::new(mac::ProcessActivity::default())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(Nothing)
    }
}

impl Activity for Box<dyn Activity> {
    fn begin(&mut self) {
        (**self).begin()
    }
    fn end(&mut self) {
        (**self).end()
    }
}

/// Other platforms: no App Nap, nothing to hold.
#[cfg(not(target_os = "macos"))]
struct Nothing;

#[cfg(not(target_os = "macos"))]
impl Activity for Nothing {
    fn begin(&mut self) {}
    fn end(&mut self) {}
}

/// `NSProcessInfo`'s activity, through the Objective-C runtime (libobjc and
/// Foundation are always there on macOS; no binding crate needed).
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CStr, c_char, c_void};

    type Id = *mut c_void;
    type Sel = *const c_void;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    /// `NSActivityUserInitiated & ~NSActivityIdleSystemSleepDisabled`.
    const USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP: u64 = 0x00FF_FFFF & !(1 << 20);
    const REASON: &CStr = c"Agents are working in Jnana";

    unsafe fn sel(name: &CStr) -> Sel {
        unsafe { sel_registerName(name.as_ptr()) }
    }

    unsafe fn send0(receiver: Id, selector: &CStr) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
        unsafe { f(receiver, sel(selector)) }
    }

    unsafe fn process_info() -> Id {
        unsafe { send0(objc_getClass(c"NSProcessInfo".as_ptr()), c"processInfo") }
    }

    /// The activity token while held (retained), as an address.
    #[derive(Default)]
    pub struct ProcessActivity {
        token: usize,
    }

    impl super::Activity for ProcessActivity {
        fn begin(&mut self) {
            if self.token != 0 {
                return;
            }
            unsafe {
                let pool = objc_autoreleasePoolPush();
                let string: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
                let reason = string(objc_getClass(c"NSString".as_ptr()), sel(c"stringWithUTF8String:"), REASON.as_ptr());
                let begin: unsafe extern "C" fn(Id, Sel, u64, Id) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
                let token = begin(process_info(), sel(c"beginActivityWithOptions:reason:"), USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP, reason);
                if !token.is_null() {
                    send0(token, c"retain");
                    self.token = token as usize;
                }
                objc_autoreleasePoolPop(pool);
            }
            log::info!("agents: holding the activity (no App Nap while agents work)");
        }

        fn end(&mut self) {
            if self.token == 0 {
                return;
            }
            unsafe {
                let pool = objc_autoreleasePoolPush();
                let token = self.token as Id;
                let end: unsafe extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
                end(process_info(), sel(c"endActivity:"), token);
                send0(token, c"release");
                objc_autoreleasePoolPop(pool);
            }
            self.token = 0;
            log::info!("agents: activity ended");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        begins: usize,
        ends: usize,
    }

    impl Activity for Fake {
        fn begin(&mut self) {
            self.begins += 1;
        }
        fn end(&mut self) {
            self.ends += 1;
        }
    }

    #[test]
    fn the_activity_follows_the_count() {
        let mut g = ActivityGuard::new(Fake::default());
        g.follow(0);
        assert_eq!((g.activity().begins, g.activity().ends), (0, 0), "nothing at 0");
        g.follow(1);
        assert!(g.is_active());
        assert_eq!(g.activity().begins, 1, "begins at 1");
        g.follow(2);
        g.follow(1);
        assert_eq!(g.activity().begins, 1, "no double begin");
        g.follow(0);
        assert!(!g.is_active());
        assert_eq!(g.activity().ends, 1, "ends at 0");
        g.follow(0);
        assert_eq!(g.activity().ends, 1, "no double end");
        g.follow(3);
        assert_eq!(g.activity().begins, 2, "again after the last left");
    }

    #[test]
    fn dropping_the_guard_ends_a_held_activity() {
        struct Shared(std::rc::Rc<std::cell::Cell<(usize, usize)>>);
        impl Activity for Shared {
            fn begin(&mut self) {
                let (b, e) = self.0.get();
                self.0.set((b + 1, e));
            }
            fn end(&mut self) {
                let (b, e) = self.0.get();
                self.0.set((b, e + 1));
            }
        }
        let counts = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
        {
            let mut g = ActivityGuard::new(Shared(counts.clone()));
            g.follow(1);
        }
        assert_eq!(counts.get(), (1, 1));
    }
}
