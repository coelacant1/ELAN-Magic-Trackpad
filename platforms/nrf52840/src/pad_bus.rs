//! Works around two behaviors of the embassy-nrf 0.11 TWIM driver on the pad bus.
//!
//! - A failed transfer returns before its STOP completes. The next transfer then takes the
//!   stale STOPPED event for its own and reports the earlier result. So a bus scan finds the
//!   device one address late.
//! - Adjacent writes go out as separate DMA bursts across a SUSPEND. The ELAN pad doesn't take
//!   them as one message, so it acknowledges SET_REPORT and ignores it. The writes are
//!   therefore joined into one buffer first.

use embassy_nrf::twim::{Error, Twim};
use embassy_time::{Duration, Timer};
use embedded_hal_async::i2c::{ErrorType, I2c, Operation};

const STOP_SETTLE: Duration = Duration::from_millis(1);
/// Fits a SET_REPORT of the longest feature report.
const MAX_JOINED_WRITE: usize = 300;

pub struct SettlingTwim<'d>(Twim<'d>);

impl<'d> SettlingTwim<'d> {
    pub fn new(twim: Twim<'d>) -> Self {
        Self(twim)
    }
}

/// Joins the bytes of two or more writes with no read.
fn join_writes(operations: &[Operation<'_>]) -> Option<heapless::Vec<u8, MAX_JOINED_WRITE>> {
    if operations.len() < 2 {
        return None;
    }
    let mut joined = heapless::Vec::new();
    for operation in operations {
        match operation {
            Operation::Write(bytes) => joined.extend_from_slice(bytes).ok()?,
            Operation::Read(_) => return None,
        }
    }
    Some(joined)
}

impl ErrorType for SettlingTwim<'_> {
    type Error = Error;
}

impl I2c for SettlingTwim<'_> {
    async fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Error> {
        let result = match join_writes(operations) {
            Some(joined) => self.0.write(address, &joined).await,
            None => self.0.transaction(address, operations).await,
        };
        if result.is_err() {
            Timer::after(STOP_SETTLE).await;
        }
        result
    }
}
