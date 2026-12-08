//! Calls into CoreGraphics and CoreFoundation for the cursor and the event tap.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use super::Counts;

type Ref = *mut c_void;

const SESSION_EVENT_TAP: u32 = 1;
const HEAD_INSERT: u32 = 0;
const DEFAULT_OPTIONS: u32 = 0;
const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
/// Bounds how long the tap thread takes to notice a stop request.
const RUN_SLICE_S: f64 = 0.1;
/// CGEventType values: mouse buttons, moves and drags.
const POINTER: [u32; 10] = [1, 2, 3, 4, 5, 6, 7, 25, 26, 27];
const SCROLL: [u32; 1] = [22];
/// NSEventType values of gestures, magnify, swipe, rotate and pressure.
const GESTURE: [u32; 8] = [29, 30, 31, 18, 19, 20, 32, 34];

type TapCallback = extern "C" fn(Ref, u32, Ref, Ref) -> Ref;

// SAFETY: signatures match the CoreGraphics and CoreFoundation headers
unsafe extern "C" {
    fn CGAssociateMouseAndMouseCursorPosition(connected: i32) -> i32;
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        mask: u64,
        callback: TapCallback,
        user_info: Ref,
    ) -> Ref;
    fn CGEventTapEnable(tap: Ref, enable: bool);
    fn CFMachPortCreateRunLoopSource(allocator: Ref, port: Ref, order: isize) -> Ref;
    fn CFMachPortInvalidate(port: Ref);
    fn CFRunLoopGetCurrent() -> Ref;
    fn CFRunLoopAddSource(run_loop: Ref, source: Ref, mode: Ref);
    fn CFRunLoopRunInMode(mode: Ref, seconds: f64, return_after_source: u8) -> i32;
    fn CFRelease(object: *const c_void);
    static kCFRunLoopDefaultMode: Ref;
}

pub fn set_cursor_held(held: bool) -> bool {
    // SAFETY: a window server call with a boolean argument
    unsafe { CGAssociateMouseAndMouseCursorPosition(i32::from(!held)) == 0 }
}

struct Context {
    counts: Arc<Counts>,
    tap: Ref,
}

extern "C" fn on_event(_proxy: Ref, kind: u32, event: Ref, user: Ref) -> Ref {
    // SAFETY: `user` is the Context, freed only after the tap
    let context = unsafe { &*(user as *const Context) };
    if kind == TAP_DISABLED_BY_TIMEOUT || kind == TAP_DISABLED_BY_USER_INPUT {
        // SAFETY: the tap is valid while its run loop delivers events
        unsafe { CGEventTapEnable(context.tap, true) };
        return event;
    }
    let counter = if SCROLL.contains(&kind) {
        &context.counts.scroll
    } else if GESTURE.contains(&kind) {
        &context.counts.gesture
    } else {
        &context.counts.pointer
    };
    counter.fetch_add(1, Ordering::Relaxed);
    std::ptr::null_mut()
}

/// Runs the tap until `stop`; sends whether it was created.
fn serve(counts: Arc<Counts>, stop: &AtomicBool, ready: &mpsc::SyncSender<bool>) {
    let kinds = POINTER.iter().chain(&SCROLL).chain(&GESTURE);
    let mask = kinds.fold(0u64, |mask, &kind| mask | 1 << kind);
    let context = Box::into_raw(Box::new(Context {
        counts,
        tap: std::ptr::null_mut(),
    }));
    // SAFETY: the objects are created and released on this thread, and `context`
    // outlives the tap, which is invalidated before the box is freed
    unsafe {
        let tap = CGEventTapCreate(
            SESSION_EVENT_TAP,
            HEAD_INSERT,
            DEFAULT_OPTIONS,
            mask,
            on_event,
            context as Ref,
        );
        if tap.is_null() {
            // ignore a caller that stopped waiting
            let _ = ready.send(false);
            drop(Box::from_raw(context));
            return;
        }
        (*context).tap = tap;
        let source = CFMachPortCreateRunLoopSource(std::ptr::null_mut(), tap, 0);
        if !source.is_null() {
            CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopDefaultMode);
            CGEventTapEnable(tap, true);
        }
        // ignore a caller that stopped waiting
        let _ = ready.send(!source.is_null());
        while !source.is_null() && !stop.load(Ordering::SeqCst) {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, RUN_SLICE_S, 0);
        }
        CGEventTapEnable(tap, false);
        CFMachPortInvalidate(tap);
        if !source.is_null() {
            CFRelease(source);
        }
        CFRelease(tap);
        drop(Box::from_raw(context));
    }
}

pub struct Tap {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Tap {
    /// Returns None without Accessibility permission because the tap cannot be created.
    pub fn start(counts: Arc<Counts>) -> Option<Self> {
        let (ready, started) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_seen = stop.clone();
        let thread = thread::spawn(move || serve(counts, &stop_seen, &ready));
        let tap = Self {
            stop,
            thread: Some(thread),
        };
        started.recv().unwrap_or(false).then_some(tap)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            // continue after a panicked tap thread because the tap died with it
            let _ = thread.join();
        }
    }
}
