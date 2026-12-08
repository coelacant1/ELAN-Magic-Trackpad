//! Host side of Microsoft's HID over I2C protocol (v1.0), on `embedded-hal-async`.

#![no_std]

use embassy_futures::select::{Either, select};
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::i2c::{I2c, Operation};

/// Descriptor registers that shipping touchpads use (ELAN 0x0001, Synaptics and others 0x0020).
pub const DEFAULT_DESCRIPTOR_REGISTERS: &[u16] = &[
    0x0001, 0x0020, 0x0000, 0x0030, 0x0010, 0x0002, 0x0005, 0x0100,
];

const RESET_ACK_TIMEOUT_MS: u32 = 1000;
/// As Linux i2c-hid.
const POWER_ON_SETTLE_MS: u32 = 60;
const POWER_ON_RETRY_DELAY_US: u32 = 500;
const DRAIN_POLL_US: u32 = 1000;
const MAX_DRAINED_REPORTS: usize = 16;
const RESET_SCRATCH_LEN: usize = 256;

const HID_DESCRIPTOR_LEN: usize = 30;
const HID_OVER_I2C_VERSION_1_0: u16 = 0x0100;
const LENGTH_PREFIX_LEN: usize = 2;
const LENGTH_RESET: u16 = 0x0000;
const LENGTH_NO_DATA: u16 = 0xFFFF;
/// Marks a report ID sent in an extra byte (15 and up).
const EXTENDED_REPORT_ID: u8 = 0x0F;
/// Fits the command register, command, data register, length and report ID.
const MAX_COMMAND_LEN: usize = 10;

const POWER_ON: u8 = 0;
const POWER_SLEEP: u8 = 1;

mod opcode {
    pub const RESET: u8 = 1;
    pub const GET_REPORT: u8 = 2;
    pub const SET_REPORT: u8 = 3;
    pub const SET_POWER: u8 = 8;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ReportType {
    Input = 1,
    Output = 2,
    Feature = 3,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    I2c(E),
    BufferTooSmall,
    ReportTooLong,
    BadLength(u16),
    WrongReportId(u8),
}

impl<E> From<E> for Error<E> {
    fn from(error: E) -> Self {
        Error::I2c(error)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Input<'b> {
    /// Starts with the report ID if the device uses IDs.
    Report(&'b [u8]),
    /// The device reset and lost its configuration (on request or unprompted).
    Reset,
    Empty,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HidDescriptor {
    pub bcd_version: u16,
    pub report_desc_length: u16,
    pub report_desc_register: u16,
    pub input_register: u16,
    pub max_input_length: u16,
    pub output_register: u16,
    pub max_output_length: u16,
    pub command_register: u16,
    pub data_register: u16,
    pub vendor_id: u16,
    pub product_id: u16,
    pub version_id: u16,
}

impl HidDescriptor {
    pub fn parse(raw: &[u8; HID_DESCRIPTOR_LEN]) -> Option<Self> {
        let word = |at: usize| u16::from_le_bytes([raw[at], raw[at + 1]]);
        let descriptor = Self {
            bcd_version: word(2),
            report_desc_length: word(4),
            report_desc_register: word(6),
            input_register: word(8),
            max_input_length: word(10),
            output_register: word(12),
            max_output_length: word(14),
            command_register: word(16),
            data_register: word(18),
            vendor_id: word(20),
            product_id: word(22),
            version_id: word(24),
        };
        let is_valid = usize::from(word(0)) == HID_DESCRIPTOR_LEN
            && descriptor.bcd_version == HID_OVER_I2C_VERSION_1_0
            && descriptor.report_desc_length > 0
            && usize::from(descriptor.max_input_length) > LENGTH_PREFIX_LEN;
        is_valid.then_some(descriptor)
    }
}

pub struct I2cHid<I, P, D> {
    i2c: I,
    interrupt: P,
    delay: D,
    address: u8,
    descriptor: HidDescriptor,
    input_len_override: Option<u16>,
}

pub async fn ping<I: I2c>(i2c: &mut I, address: u8) -> bool {
    i2c.read(address, &mut [0]).await.is_ok()
}

impl<I: I2c, P: Wait, D: DelayNs> I2cHid<I, P, D> {
    /// Hands the parts back when no register holds a valid descriptor.
    pub async fn probe(
        mut i2c: I,
        interrupt: P,
        delay: D,
        address: u8,
        registers: &[u16],
    ) -> Result<Self, (I, P, D)> {
        for register in registers {
            let mut raw = [0; HID_DESCRIPTOR_LEN];
            let read = i2c
                .write_read(address, &register.to_le_bytes(), &mut raw)
                .await;
            let Some(descriptor) = read.ok().and_then(|()| HidDescriptor::parse(&raw)) else {
                continue;
            };
            let input_len_override = None;
            return Ok(Self {
                i2c,
                interrupt,
                delay,
                address,
                descriptor,
                input_len_override,
            });
        }
        Err((i2c, interrupt, delay))
    }

    pub fn address(&self) -> u8 {
        self.address
    }

    pub fn descriptor(&self) -> &HidDescriptor {
        &self.descriptor
    }

    /// A missing reset acknowledgement is logged, not an error.
    ///
    /// No SET_POWER(on) follows the reset, because Linux sets
    /// `I2C_HID_QUIRK_NO_WAKEUP_AFTER_RESET` for every ELAN (0x04F3) device and Windows
    /// doesn't send one either.
    pub async fn power_on_and_reset(&mut self) -> Result<(), Error<I::Error>> {
        self.set_power(true).await?;
        let mut scratch = [0; RESET_SCRATCH_LEN];
        let read_len = usize::from(self.descriptor.max_input_length).min(RESET_SCRATCH_LEN);
        let scratch = &mut scratch[..read_len];
        self.drain_pending_reports(scratch).await;
        let reset = self.command(opcode::RESET, 0, 0);
        self.i2c.write(self.address, reset.as_slice()).await?;
        let ack = wait_reset_ack(&mut self.i2c, &mut self.interrupt, self.address, scratch);
        if let Either::Second(()) = select(ack, self.delay.delay_ms(RESET_ACK_TIMEOUT_MS)).await {
            log::warn!("i2c-hid: no reset ack within {RESET_ACK_TIMEOUT_MS} ms, continuing");
        }
        Ok(())
    }

    /// Reads off stale reports because they would pass for the reset ack.
    async fn drain_pending_reports(&mut self, scratch: &mut [u8]) {
        for _ in 0..MAX_DRAINED_REPORTS {
            let is_pending = self.wait_interrupt_us(DRAIN_POLL_US).await;
            if !is_pending || self.i2c.read(self.address, scratch).await.is_err() {
                break;
            }
        }
    }

    pub async fn set_power(&mut self, on: bool) -> Result<(), Error<I::Error>> {
        let [low, high] = self.descriptor.command_register.to_le_bytes();
        let state = if on { POWER_ON } else { POWER_SLEEP };
        let command = [low, high, state, opcode::SET_POWER];
        if !on {
            return Ok(self.i2c.write(self.address, &command).await?);
        }
        if self.i2c.write(self.address, &command).await.is_err() {
            self.delay.delay_us(POWER_ON_RETRY_DELAY_US).await;
            self.i2c.write(self.address, &command).await?;
        }
        self.delay.delay_ms(POWER_ON_SETTLE_MS).await;
        Ok(())
    }

    pub async fn read_report_descriptor(
        &mut self,
        buf: &mut [u8],
    ) -> Result<usize, Error<I::Error>> {
        let len = usize::from(self.descriptor.report_desc_length);
        let dst = buf.get_mut(..len).ok_or(Error::BufferTooSmall)?;
        let register = self.descriptor.report_desc_register.to_le_bytes();
        self.i2c.write_read(self.address, &register, dst).await?;
        Ok(len)
    }

    /// Returns the payload without its length or report ID. It's empty if the device answered
    /// with length <= 2. `buf` needs room for the payload plus 3 bytes.
    pub async fn get_report<'b>(
        &mut self,
        kind: ReportType,
        id: u8,
        buf: &'b mut [u8],
    ) -> Result<&'b [u8], Error<I::Error>> {
        if buf.len() <= LENGTH_PREFIX_LEN {
            return Err(Error::BufferTooSmall);
        }
        let mut command = self.command(opcode::GET_REPORT, kind as u8, id);
        command.extend(&self.descriptor.data_register.to_le_bytes());
        self.i2c
            .write_read(self.address, command.as_slice(), buf)
            .await?;
        let length = u16::from_le_bytes([buf[0], buf[1]]);
        if usize::from(length) <= LENGTH_PREFIX_LEN || length == LENGTH_NO_DATA {
            return Ok(&[]);
        }
        let end = usize::from(length).min(buf.len());
        if id == 0 {
            return Ok(&buf[LENGTH_PREFIX_LEN..end]);
        }
        match buf[LENGTH_PREFIX_LEN] {
            echoed if echoed == id => Ok(&buf[LENGTH_PREFIX_LEN + 1..end]),
            other => Err(Error::WrongReportId(other)),
        }
    }

    pub async fn set_report(
        &mut self,
        kind: ReportType,
        id: u8,
        data_without_id: &[u8],
    ) -> Result<(), Error<I::Error>> {
        let id_len = usize::from(id != 0);
        let length = LENGTH_PREFIX_LEN + id_len + data_without_id.len();
        let length = u16::try_from(length).map_err(|_| Error::ReportTooLong)?;
        let mut header = self.command(opcode::SET_REPORT, kind as u8, id);
        header.extend(&self.descriptor.data_register.to_le_bytes());
        header.extend(&length.to_le_bytes());
        header.extend(&[id][..id_len]);
        // join both writes in one transaction so no restart separates them
        let mut writes = [
            Operation::Write(header.as_slice()),
            Operation::Write(data_without_id),
        ];
        self.i2c.transaction(self.address, &mut writes).await?;
        Ok(())
    }

    pub async fn read_register(
        &mut self,
        register: u16,
        buf: &mut [u8],
    ) -> Result<(), Error<I::Error>> {
        self.i2c
            .write_read(self.address, &register.to_le_bytes(), buf)
            .await?;
        Ok(())
    }

    pub async fn write_raw(&mut self, data: &[u8]) -> Result<(), Error<I::Error>> {
        self.i2c.write(self.address, data).await?;
        Ok(())
    }

    /// Returns whether the interrupt asserted before the timeout.
    pub async fn wait_interrupt_us(&mut self, timeout_us: u32) -> bool {
        let asserted = self.interrupt.wait_for_low();
        matches!(
            select(asserted, self.delay.delay_us(timeout_us)).await,
            Either::First(_)
        )
    }

    pub async fn delay_ms(&mut self, ms: u32) {
        self.delay.delay_ms(ms).await;
    }

    /// Replaces `max_input_length` because ELAN native mode sends 39-byte reports.
    pub fn set_input_length(&mut self, len: Option<u16>) {
        self.input_len_override = len;
    }

    /// A report too long for `buf` is consumed and returned as [`Error::BufferTooSmall`].
    pub async fn read_input<'b>(
        &mut self,
        buf: &'b mut [u8],
    ) -> Result<Input<'b>, Error<I::Error>> {
        let max_len = self
            .input_len_override
            .unwrap_or(self.descriptor.max_input_length);
        let read_len = usize::from(max_len).min(buf.len());
        if read_len < LENGTH_PREFIX_LEN {
            return Err(Error::BufferTooSmall);
        }
        let dst = &mut buf[..read_len];
        self.i2c.read(self.address, dst).await?;
        let length = u16::from_le_bytes([dst[0], dst[1]]);
        match usize::from(length) {
            _ if length == LENGTH_RESET => Ok(Input::Reset),
            _ if length == LENGTH_NO_DATA => Ok(Input::Empty),
            LENGTH_PREFIX_LEN => Ok(Input::Empty),
            len if len < LENGTH_PREFIX_LEN || length > max_len => Err(Error::BadLength(length)),
            len if len > read_len => Err(Error::BufferTooSmall),
            len => Ok(Input::Report(&buf[LENGTH_PREFIX_LEN..len])),
        }
    }

    fn command(&self, opcode: u8, kind: u8, id: u8) -> CommandBytes {
        let mut command = CommandBytes::default();
        command.extend(&self.descriptor.command_register.to_le_bytes());
        if id >= EXTENDED_REPORT_ID {
            command.extend(&[(kind << 4) | EXTENDED_REPORT_ID, opcode, id]);
        } else {
            command.extend(&[(kind << 4) | id, opcode]);
        }
        command
    }
}

/// Never returns without an ack: the caller bounds the wait.
async fn wait_reset_ack<I: I2c, P: Wait>(
    i2c: &mut I,
    interrupt: &mut P,
    address: u8,
    buf: &mut [u8],
) {
    loop {
        // read on a pin error too because the length identifies an ack
        let _ = interrupt.wait_for_low().await;
        if i2c.read(address, buf).await.is_err() {
            continue;
        }
        match u16::from_le_bytes([buf[0], buf[1]]) {
            LENGTH_RESET => return,
            LENGTH_NO_DATA => {}
            len => log::debug!("i2c-hid: discarding {len}-byte input while waiting for reset ack"),
        }
    }
}

#[derive(Default)]
struct CommandBytes {
    buf: [u8; MAX_COMMAND_LEN],
    len: usize,
}

impl CommandBytes {
    fn extend(&mut self, bytes: &[u8]) {
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
    }

    fn as_slice(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}
