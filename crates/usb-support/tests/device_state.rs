//! `DeviceStateHandler` with the events embassy-usb sends it.

use embassy_usb::Handler;
use usb_support::{DeviceState, DeviceStateHandler};

#[test]
fn removed_cable_ends_the_host_session() {
    let state = DeviceState::new();
    let mut handler = DeviceStateHandler(&state);
    handler.configured(true);
    handler.suspended(true);
    let session = state.host_session();

    handler.enabled(false);
    assert!(!state.is_configured() && !state.is_suspended());
    assert_ne!(state.host_session(), session);
    assert_eq!(state.configured_for_ms(), None);
}
