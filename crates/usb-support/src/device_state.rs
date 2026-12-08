//! The host link's state, shared by the USB task and the personality.

use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use bridge_core::HostOs;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Instant, Timer};
use embassy_usb::Handler;

const HOST_SAVE_POLL_MS: u64 = 1000;

pub struct DeviceState {
    configured: AtomicBool,
    suspended: AtomicBool,
    remote_wakeup_enabled: AtomicBool,
    configured_at_ms: AtomicU32,
    session: AtomicU32,
    suspend_count: AtomicU32,
    host: AtomicU8,
    wake: Signal<CriticalSectionRawMutex, ()>,
}

impl DeviceState {
    pub const fn new() -> Self {
        Self {
            configured: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            remote_wakeup_enabled: AtomicBool::new(false),
            configured_at_ms: AtomicU32::new(0),
            session: AtomicU32::new(0),
            suspend_count: AtomicU32::new(0),
            host: AtomicU8::new(0),
            wake: Signal::new(),
        }
    }

    pub fn is_configured(&self) -> bool {
        self.configured.load(Ordering::Relaxed)
    }

    pub fn is_suspended(&self) -> bool {
        self.suspended.load(Ordering::Relaxed)
    }

    pub fn configured_for_ms(&self) -> Option<u32> {
        let since_ms = self.configured_at_ms.load(Ordering::Relaxed);
        self.is_configured()
            .then(|| now_ms().wrapping_sub(since_ms))
    }

    /// Changes whenever the host resets, deconfigures or disconnects the device.
    pub fn host_session(&self) -> u32 {
        self.session.load(Ordering::Relaxed)
    }

    pub fn suspend_count(&self) -> u32 {
        self.suspend_count.load(Ordering::Relaxed)
    }

    /// Returns true once per resume; `seen` holds the caller's suspend count.
    pub fn take_resume(&self, seen: &mut u32) -> bool {
        let count = self.suspend_count();
        let is_resumed = !self.is_suspended() && count != *seen;
        if is_resumed {
            *seen = count;
        }
        is_resumed
    }

    /// Records the host type once a personality has identified it.
    pub fn set_host(&self, host: HostOs) {
        self.host.store(host.into(), Ordering::Relaxed);
    }

    pub fn host(&self) -> HostOs {
        HostOs::try_from(self.host.load(Ordering::Relaxed)).unwrap_or_default()
    }

    /// Calls `save` whenever the identified host differs from the saved one.
    pub async fn watch_host(&self, mut saved: Option<HostOs>, mut save: impl FnMut(HostOs)) -> ! {
        loop {
            Timer::after_millis(HOST_SAVE_POLL_MS).await;
            let host = self.host();
            if host != HostOs::Unknown && saved != Some(host) {
                save(host);
                saved = Some(host);
            }
        }
    }

    /// Asks the USB task to wake a suspended host that allows it.
    pub fn request_wake(&self) {
        if self.is_suspended() && self.remote_wakeup_enabled.load(Ordering::Relaxed) {
            self.wake.signal(());
        }
    }

    pub fn clear_wake_request(&self) {
        self.wake.reset();
    }

    pub async fn wait_wake_request(&self) {
        self.wake.wait().await
    }

    /// Marks the host as configured or gone, and losing it ends the host session.
    ///
    /// Bluetooth calls this for a host that connects and subscribes, or disconnects.
    pub fn set_link_up(&self, up: bool) {
        if up {
            self.configured_at_ms.store(now_ms(), Ordering::Relaxed);
        } else {
            increment(&self.session);
        }
        self.configured.store(up, Ordering::Relaxed);
    }

    pub fn set_suspended(&self, suspended: bool) {
        if suspended && !self.is_suspended() {
            increment(&self.suspend_count);
        }
        self.suspended.store(suspended, Ordering::Relaxed);
    }

    fn disconnect(&self) {
        self.set_suspended(false);
        self.set_link_up(false);
    }
}

impl Default for DeviceState {
    fn default() -> Self {
        Self::new()
    }
}

/// Returns the uptime, wrapped to 32 bits, which is enough
/// to subtract two times.
pub fn now_ms() -> u32 {
    Instant::now().as_millis() as u32
}

fn increment(counter: &AtomicU32) {
    // load then store because thumbv6m has no atomic add
    let next = counter.load(Ordering::Relaxed).wrapping_add(1);
    counter.store(next, Ordering::Relaxed);
}

/// Records embassy-usb's device events in a shared [`DeviceState`].
pub struct DeviceStateHandler<'d>(pub &'d DeviceState);

impl Handler for DeviceStateHandler<'_> {
    fn enabled(&mut self, enabled: bool) {
        if !enabled {
            self.0.disconnect();
        }
    }

    fn reset(&mut self) {
        self.0.disconnect();
    }

    fn configured(&mut self, configured: bool) {
        self.0.set_link_up(configured);
        let state = if configured {
            "configured"
        } else {
            "deconfigured"
        };
        log::info!("usb: {state}");
    }

    fn suspended(&mut self, suspended: bool) {
        self.0.set_suspended(suspended);
    }

    fn remote_wakeup_enabled(&mut self, enabled: bool) {
        self.0
            .remote_wakeup_enabled
            .store(enabled, Ordering::Relaxed);
    }
}
