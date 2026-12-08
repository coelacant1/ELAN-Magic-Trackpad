//! Calls into `MultitouchSupport`, CoreFoundation and CoreGraphics.
//!
//! `MultitouchSupport` is private, so its contact record is taken from open-source readers
//! of it. The record is 96 bytes, and the `i32` frame number is padded before the `f64`
//! timestamp. A reconnected device is listed as a new object under the same device ID.

use std::collections::BTreeSet;
use std::ffi::{c_int, c_void};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::sync::mpsc::SyncSender;
use std::sync::{Mutex, OnceLock, PoisonError};

use super::OUR_FAMILY;
use crate::events::{Event, MacDevice, MacFinger, MacFrame};

type MTDeviceRef = *mut c_void;
type CFArrayRef = *const c_void;

/// Bounds the fingers read from one frame.
const MAX_FRAME_FINGERS: usize = 32;
/// Bounds the devices started in one run, reconnections included.
const MAX_STARTED_DEVICES: usize = 256;
const SURFACE_UNITS_PER_MM: f64 = 100.0;

#[repr(C)]
#[derive(Clone, Copy)]
struct MtPoint {
    x: f32,
    y: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MtFinger {
    frame: i32,
    timestamp: f64,
    identifier: i32,
    state: i32,
    finger_id: i32,
    hand_id: i32,
    norm_pos: MtPoint,
    norm_vel: MtPoint,
    size: f32,
    zero1: i32,
    angle: f32,
    major_axis: f32,
    minor_axis: f32,
    mm_pos: MtPoint,
    mm_vel: MtPoint,
    zero2: [i32; 2],
    unk2: f32,
}

const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(offset_of!(MtFinger, timestamp) == 8);
    assert!(offset_of!(MtFinger, identifier) == 16);
    assert!(offset_of!(MtFinger, norm_pos) == 32);
    assert!(offset_of!(MtFinger, size) == 48);
    assert!(offset_of!(MtFinger, angle) == 56);
    assert!(offset_of!(MtFinger, mm_pos) == 68);
    assert!(offset_of!(MtFinger, zero2) == 84);
    assert!(offset_of!(MtFinger, unk2) == 92);
    assert!(size_of::<MtFinger>() == 96);
    assert!(align_of::<MtFinger>() == 8);
};

type ContactCallback = extern "C" fn(MTDeviceRef, *const MtFinger, i32, f64, i32) -> i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

// SAFETY: signatures match the headers, or open-source users of private ones
unsafe extern "C" {
    fn MTDeviceCreateList() -> CFArrayRef;
    fn MTDeviceGetFamilyID(device: MTDeviceRef, family: *mut i32) -> i32;
    fn MTDeviceGetDeviceID(device: MTDeviceRef, id: *mut u64) -> i32;
    fn MTDeviceIsBuiltIn(device: MTDeviceRef) -> bool;
    fn MTDeviceGetSensorSurfaceDimensions(device: MTDeviceRef, w: *mut i32, h: *mut i32) -> i32;
    fn MTRegisterContactFrameCallback(device: MTDeviceRef, callback: ContactCallback);
    fn MTDeviceStart(device: MTDeviceRef, mode: i32) -> i32;

    fn CFArrayGetCount(array: CFArrayRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> *const c_void;
    fn CFRelease(object: *const c_void);

    fn CGEventCreate(source: *const c_void) -> *const c_void;
    fn CGEventGetLocation(event: *const c_void) -> CGPoint;

    fn dup2(from: c_int, to: c_int) -> c_int;
    fn fflush(stream: *mut c_void) -> c_int;
}

/// Sends stdout to `/dev/null` until dropped.
struct MutedStdout(OwnedFd);

impl MutedStdout {
    fn new() -> io::Result<Self> {
        io::stdout().flush()?;
        let saved = io::stdout().as_fd().try_clone_to_owned()?;
        let null = File::options().write(true).open("/dev/null")?;
        // SAFETY: a null stream flushes every C stream; both descriptors are open
        let redirected = unsafe {
            fflush(std::ptr::null_mut());
            dup2(null.as_raw_fd(), io::stdout().as_raw_fd())
        };
        match redirected {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(Self(saved)),
        }
    }
}

impl Drop for MutedStdout {
    fn drop(&mut self) {
        // ignore a failed restore because nothing can repair the descriptor
        // SAFETY: the saved descriptor is open and owned by this value
        unsafe {
            fflush(std::ptr::null_mut());
            dup2(self.0.as_raw_fd(), io::stdout().as_raw_fd());
        }
    }
}

/// Receives the frames; never dropped, so late callbacks stay valid.
static FRAMES: OnceLock<SyncSender<Event>> = OnceLock::new();

/// Holds the addresses of the started devices.
static STARTED: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());

fn identity(device: MTDeviceRef) -> (i32, u64) {
    let (mut family, mut id) = (0, 0);
    // SAFETY: getters on a live device, writing to live locals
    unsafe {
        MTDeviceGetFamilyID(device, &mut family);
        MTDeviceGetDeviceID(device, &mut id);
    }
    (family, id)
}

/// Runs on a `MultitouchSupport` thread.
extern "C" fn on_frame(
    device: MTDeviceRef,
    fingers: *const MtFinger,
    count: i32,
    ts: f64,
    frame: i32,
) -> i32 {
    let Some(tx) = FRAMES.get() else { return 0 };
    let count = usize::try_from(count).map_or(0, |n| n.min(MAX_FRAME_FINGERS));
    let records = match fingers.is_null() {
        true => &[][..],
        // SAFETY: the framework passes `count` records that live for this call
        false => unsafe { std::slice::from_raw_parts(fingers, count) },
    };
    let fingers = records.iter().map(|f| MacFinger {
        identifier: f.identifier,
        state: f.state,
        x: f.norm_pos.x,
        y: f.norm_pos.y,
        size: f.size,
        major: f.major_axis,
        minor: f.minor_axis,
        angle: f.angle,
    });
    let (family, device_id) = identity(device);
    let frame = MacFrame {
        frame,
        family,
        device_id,
        ts,
        fingers: fingers.collect(),
    };
    // drop a frame when the queue's full, so the framework never blocks
    let _ = tx.try_send(Event::MacFrame(frame));
    0
}

fn describe(device: MTDeviceRef) -> MacDevice {
    let (family, device_id) = identity(device);
    let (mut width, mut height) = (0, 0);
    // SAFETY: getters on a live device, writing to live locals
    let (built_in, status) = unsafe {
        (
            MTDeviceIsBuiltIn(device),
            MTDeviceGetSensorSurfaceDimensions(device, &mut width, &mut height),
        )
    };
    let mm = |units: i32| f64::from(units) / SURFACE_UNITS_PER_MM;
    MacDevice {
        device_id,
        family,
        built_in,
        surface_mm: (status == 0 && width > 0 && height > 0).then(|| (mm(width), mm(height))),
        ours: family == OUR_FAMILY,
    }
}

/// Lists the devices and starts any that is new.
fn list_and_start() -> Vec<MacDevice> {
    // SAFETY: returns an array owned by the caller, or null
    let list = unsafe { MTDeviceCreateList() };
    if list.is_null() {
        return Vec::new();
    }
    let mut started = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut found = Vec::new();
    let mut keep_list = false;
    // SAFETY: `list` is a live array
    let count = unsafe { CFArrayGetCount(list) };
    for index in 0..count {
        // SAFETY: the index is within the live array
        let device = unsafe { CFArrayGetValueAtIndex(list, index) } as MTDeviceRef;
        if device.is_null() {
            continue;
        }
        found.push(describe(device));
        if started.len() < MAX_STARTED_DEVICES && started.insert(device as usize) {
            keep_list = true;
            // ignore the start status because a failed device delivers no frames
            // SAFETY: the kept list holds the device; the callback matches the ABI
            unsafe {
                MTRegisterContactFrameCallback(device, on_frame);
                MTDeviceStart(device, 0);
            }
        }
    }
    // keep only lists with a new device, so rescans do not leak
    if !keep_list {
        // SAFETY: releases the caller's only reference, which is not used again
        unsafe { CFRelease(list) };
    }
    found
}

/// Lists the trackpads and sends the frames of new ones to `tx`.
pub fn scan(tx: &SyncSender<Event>) -> Vec<MacDevice> {
    FRAMES.get_or_init(|| tx.clone());
    // hide the framework's banner; scan even if stdout cannot be redirected
    let _muted = MutedStdout::new().ok();
    list_and_start()
}

/// Returns global display coordinates.
pub fn cursor() -> Option<(f64, f64)> {
    // SAFETY: the event is checked for null and released after use
    unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return None;
        }
        let point = CGEventGetLocation(event);
        CFRelease(event);
        Some((point.x, point.y))
    }
}
