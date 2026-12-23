//! The thread that services every window's `CADisplayLink`.
//!
//! macOS ticks a link serviced by the main run loop no faster than the *main display* refreshes,
//! whatever screen the link's own window is on: 60 times a second on a 120 Hz screen beside a
//! 60 Hz main display. The same link serviced by any other thread ticks at its own screen's rate.
//!
//! One thread serves them all. It starts with the first link and sleeps while none ticks. It decides
//! nothing: the main thread pauses, retunes and invalidates its links from outside, and each tick
//! only wakes it.

use std::ffi::c_void;
use std::mem;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rune_objc::{AnyObject, Retained, autoreleasepool, lookup_class, msg_send};

use super::{NSRunLoopCommonModes, invalidate_raw_link};
use crate::frame::present_time::metal::lasting_source;
use crate::sync::lock_unpoisoned;

/// Ample for one tick: a few property reads and a wake.
const STACK: usize = 256 * 1024;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: *const c_void;
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(run_loop: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopSourceSignal(source: *mut c_void);
    fn CFRunLoopWakeUp(run_loop: *mut c_void);
    fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source: u8) -> i32;
}

/// A Core Foundation object that lives as long as the process.
struct Forever(NonNull<c_void>);
// SAFETY: only ever passed to `CFRunLoopSourceSignal` and `CFRunLoopWakeUp`, which may be called
// from any thread.
unsafe impl Send for Forever {}
// SAFETY: as above.
unsafe impl Sync for Forever {}

/// A link on its way to the thread, and whether its owner still wants it.
struct Arriving {
    link: Retained<AnyObject>,
    alive: Arc<AtomicBool>,
}
// SAFETY: retaining and releasing are atomic. The link is added on the thread; its owner meanwhile
// sends it only `setPaused:` and `invalidate`, documented as safe from other threads, and
// `setPreferredFrameRateRange:` while it is paused.
unsafe impl Send for Arriving {}

struct LinkThread {
    arriving: Mutex<Vec<Arriving>>,
    /// Signalled when a link arrives. It also keeps the run loop from ending with its last link.
    source: Forever,
    run_loop: OnceLock<Forever>,
}

static THREAD: OnceLock<Option<LinkThread>> = OnceLock::new();

/// Hands `link` to the thread, which ticks it from then on. `false` when there is no thread.
pub(super) fn service(link: &Retained<AnyObject>, alive: &Arc<AtomicBool>) -> bool {
    let Some(thread) = THREAD.get_or_init(start) else { return false };
    lock_unpoisoned(&thread.arriving).push(Arriving { link: link.clone(), alive: Arc::clone(alive) });
    // SAFETY: both live for the process, and both calls may come from any thread. A thread that
    // hasn't published its run loop yet hasn't run it either, and finds the source signalled.
    unsafe {
        CFRunLoopSourceSignal(thread.source.0.as_ptr());
        if let Some(run_loop) = thread.run_loop.get() { CFRunLoopWakeUp(run_loop.0.as_ptr()); }
    }
    true
}

fn start() -> Option<LinkThread> {
    let source = lasting_source(attach_arriving)?;
    let spawned = std::thread::Builder::new().name("rune-display-link".into()).stack_size(STACK).spawn(run);
    spawned.ok().map(|_| LinkThread { arriving: Mutex::default(), source: Forever(source), run_loop: OnceLock::new() })
}

fn run() {
    interactive();
    // Waits for `start` to return.
    let Some(thread) = THREAD.wait() else { return };
    // SAFETY: the calling thread's own run loop, which lives until the thread ends: never.
    unsafe {
        let Some(run_loop) = NonNull::new(CFRunLoopGetCurrent()) else { return };
        CFRunLoopAddSource(run_loop.as_ptr(), thread.source.0.as_ptr(), kCFRunLoopCommonModes);
        thread.run_loop.get_or_init(|| Forever(run_loop));
    }
    loop {
        // Back out after each tick, so what QuartzCore autoreleased for it goes.
        // SAFETY: runs the calling thread's run loop, in a mode that always has a source.
        autoreleasepool(|| unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 1e10, 1) });
    }
}

/// Runs on the thread, whose run loop is the only one with the source.
unsafe extern "C" fn attach_arriving(_: *mut c_void) {
    let Some(Some(thread)) = THREAD.get() else { return };
    let Some(class) = lookup_class(c"NSRunLoop") else { return };
    let arriving = mem::take(&mut *lock_unpoisoned(&thread.arriving));
    for Arriving { link, alive } in arriving {
        if !alive.load(Ordering::Acquire) { continue; }
        // SAFETY: a live link that is on no run loop yet, and this thread's own run loop.
        // `NSRunLoopCommonModes` is the constant itself, whose identity the run loop checks.
        unsafe {
            let run_loop: *mut AnyObject = msg_send![class, currentRunLoop];
            let _: () = msg_send![&*link, addToRunLoop: run_loop, forMode: NSRunLoopCommonModes];
        }
        // Invalidated while it was being added: the run loop must not keep it.
        if !alive.load(Ordering::Acquire) { invalidate_raw_link(&link); }
    }
}

/// Ticks arrive in time only at the main thread's priority.
fn interactive() {
    const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
    }
    // SAFETY: sets the calling thread's own class.
    unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
}
