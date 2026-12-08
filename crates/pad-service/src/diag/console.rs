//! Runs the diagnostic commands against the pad and logs the results.

use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::i2c::I2c;
use i2c_hid::{I2cHid, ReportType};

use super::DiagCommand;
use crate::pump::restore_config;
use crate::{FEATURE_READ_LEN, GET_REPORT_OVERHEAD, Link, log_hex};

/// Fits the largest read a command can ask for.
pub(crate) const SCRATCH_LEN: usize = 2048;

/// Lists the registers that Linux's `elan_i2c_i2c.c` names, all 2 bytes long.
const ELAN_REGISTERS: &[(u16, &str)] = &[
    (0x0100, "pattern"),
    (0x0101, "unique id"),
    (0x0102, "fw version"),
    (0x0103, "ic type / osm version"),
    (0x0104, "nsm version"),
    (0x0105, "x/y trace count"),
    (0x0106, "max x"),
    (0x0107, "max y"),
    (0x0108, "resolution"),
    (0x0109, "0x0109"),
    (0x010A, "pressure format"),
    (0x010B, "0x010B"),
    (0x010C, "0x010C"),
    (0x010D, "0x010D"),
    (0x010E, "0x010E"),
    (0x010F, "fw checksum? (0x010F)"),
    (0x0110, "iap version / ic type p0"),
    (0x0111, "iap version p0"),
    (0x0300, "set (mode)"),
    (0x0304, "iap type"),
    (0x0306, "0x0306"),
    (0x0307, "power"),
    (0x030F, "fw checksum"),
    (0x0310, "iap ctrl"),
    (0x0315, "iap checksum"),
    (0x0317, "max baseline"),
    (0x0318, "min baseline"),
];

/// Carries register commands and replies, as in fwupd and Linux's hid-elan.
const ELAN_MAILBOX_REPORT: u8 = 0x0D;
const MAILBOX_READ_REGISTER: [u8; 2] = [0x05, 0x03];
const MAILBOX_REPLY_LEN: usize = 16;
const TUNNEL_REPLY_LEN: usize = 4;
const MODE_REGISTER: u16 = 0x0300;
const NATIVE_INPUT_LEN: u16 = 48;
const SCAN_FEATURE_IDS: core::ops::RangeInclusive<u8> = 1..=0x0F;
/// Reads into the whole buffer because the report may exceed
/// its declaration.
const SCAN_UNBOUNDED_FEATURE: u8 = 0x0C;
const SCAN_PREVIEW_LEN: usize = 64;
const REPORT_SWEEP_PREVIEW_LEN: usize = 32;
const SWEEP_READ_LEN: usize = 4;

fn status(ok: bool) -> &'static str {
    if ok { "ok" } else { "FAILED" }
}

pub(crate) struct Console<'a, I, P, D> {
    pub(crate) pad: &'a mut I2cHid<I, P, D>,
    pub(crate) link: &'a Link,
    pub(crate) buf: &'a mut [u8; SCRATCH_LEN],
}

impl<I: I2c, P: Wait, D: DelayNs> Console<'_, I, P, D> {
    pub(crate) async fn execute(&mut self, command: DiagCommand) {
        match command {
            DiagCommand::ReadRegister { reg, len } => self.read_register(reg, len).await,
            DiagCommand::GetFeature { id, len } => {
                self.get_report(ReportType::Feature, id, len).await
            }
            DiagCommand::GetInput { id, len } => self.get_report(ReportType::Input, id, len).await,
            DiagCommand::SetFeature { id, data } => self.set_feature(id, &data).await,
            DiagCommand::WriteRaw { data } => self.write_raw(&data).await,
            DiagCommand::Scan => {
                self.scan_registers().await;
                self.scan_features().await;
            }
            DiagCommand::RawDump(on) => {
                self.link.set_raw_dump(on);
                log::info!("diag: raw dump {}", if on { "on" } else { "off" });
            }
            DiagCommand::Power { on } => self.set_power(on).await,
            DiagCommand::Latency { high } => self.set_latency(high),
            DiagCommand::Reinit | DiagCommand::NativeOff => self.reinit().await,
            DiagCommand::Sweep { start, end } => self.sweep_registers(start, end).await,
            DiagCommand::ReportSweep => self.sweep_reports().await,
            DiagCommand::Watch { secs, regs } => self.watch(secs, &regs).await,
            DiagCommand::TunnelRead { start, end } => self.tunnel_sweep(start, end).await,
            DiagCommand::Native { value, tunnel } => self.enter_native_mode(value, tunnel).await,
        }
    }

    async fn read_register(&mut self, reg: u16, len: u16) {
        let data = &mut self.buf[..usize::from(len).clamp(1, SCRATCH_LEN)];
        match self.pad.read_register(reg, data).await {
            Ok(()) => log_hex(format_args!("reg 0x{reg:04x}"), data),
            Err(_) => log::warn!("diag: reg 0x{reg:04x} read failed"),
        }
    }

    /// Reads up to `len` bytes; 0 asks for the largest feature report.
    async fn get_report(&mut self, kind: ReportType, id: u8, len: u16) {
        let read_len = match len {
            0 => FEATURE_READ_LEN,
            len => (usize::from(len) + GET_REPORT_OVERHEAD).min(SCRATCH_LEN),
        };
        match self
            .pad
            .get_report(kind, id, &mut self.buf[..read_len])
            .await
        {
            Ok(data) => {
                log::info!("diag: {kind:?} {id} -> {} bytes", data.len());
                log_hex("diag", data);
            }
            Err(_) => log::warn!("diag: GET {kind:?} {id} failed"),
        }
    }

    async fn set_feature(&mut self, id: u8, data: &[u8]) {
        let written = self.pad.set_report(ReportType::Feature, id, data).await;
        let result = status(written.is_ok());
        log::info!("diag: SET feature {id} {data:02x?} -> {result}");
    }

    async fn write_raw(&mut self, data: &[u8]) {
        let written = self.pad.write_raw(data).await;
        let result = if written.is_ok() { "ok" } else { "NAK" };
        log::info!("diag: raw write {data:02x?} -> {result}");
    }

    async fn set_power(&mut self, on: bool) {
        let result = status(self.pad.set_power(on).await.is_ok());
        log::info!(
            "diag: power {} -> {result}",
            if on { "on" } else { "sleep" }
        );
    }

    fn set_latency(&self, high: bool) {
        let mode = if high { "high" } else { "normal" };
        let is_supported = self.link.set_latency_mode(high);
        let result = if is_supported {
            "queued"
        } else {
            "unsupported"
        };
        log::info!("diag: latency {mode} -> {result}");
    }

    async fn reinit(&mut self) {
        self.pad.set_input_length(None);
        let result = status(self.pad.power_on_and_reset().await.is_ok());
        log::info!("diag: reset -> {result}");
        restore_config(self.pad, self.link).await;
    }

    pub(super) async fn read_word(&mut self, reg: u16) -> Option<[u8; 2]> {
        let mut word = [0; 2];
        let read = self.pad.read_register(reg, &mut word).await;
        read.is_ok().then_some(word)
    }

    async fn scan_registers(&mut self) {
        log::info!("diag: ---- ELAN registers ----");
        for &(reg, name) in ELAN_REGISTERS {
            match self.read_word(reg).await {
                Some(word) => {
                    let [low, high] = word;
                    let value = u16::from_le_bytes(word);
                    log::info!("diag: 0x{reg:04x} {name:<24} = {low:02x} {high:02x} ({value})");
                }
                None => log::info!("diag: 0x{reg:04x} {name:<24} = NAK"),
            }
        }
    }

    async fn scan_features(&mut self) {
        log::info!("diag: ---- feature reports ----");
        for id in SCAN_FEATURE_IDS {
            let read_len = match id {
                SCAN_UNBOUNDED_FEATURE => SCRATCH_LEN,
                _ => FEATURE_READ_LEN,
            };
            let buf = &mut self.buf[..read_len];
            let Ok(data) = self.pad.get_report(ReportType::Feature, id, buf).await else {
                continue;
            };
            if !data.is_empty() {
                log::info!("diag: feature {id} ({} bytes)", data.len());
                log_hex("diag", &data[..data.len().min(SCAN_PREVIEW_LEN)]);
            }
        }
        log::info!("diag: ---- scan done ----");
    }

    async fn sweep_registers(&mut self, start: u16, end: u16) {
        log::info!("diag: ---- register sweep 0x{start:04x}..=0x{end:04x} ----");
        let (mut found, mut failed, mut zero) = (0u32, 0u32, 0u32);
        for reg in start..=end {
            let mut data = [0; SWEEP_READ_LEN];
            match self.pad.read_register(reg, &mut data).await {
                Ok(()) if data == [0; SWEEP_READ_LEN] => zero += 1,
                Ok(()) => {
                    found += 1;
                    let [a, b, c, d] = data;
                    log::info!("diag: sweep 0x{reg:04x} = {a:02x} {b:02x} {c:02x} {d:02x}");
                }
                Err(_) => failed += 1,
            }
        }
        log::info!("diag: ---- sweep done: {found} with data, {zero} all-zero, {failed} NAK ----");
    }

    async fn sweep_reports(&mut self) {
        log::info!("diag: ---- report sweep ----");
        for kind in [ReportType::Feature, ReportType::Input] {
            for id in 1..=u8::MAX {
                let buf = &mut self.buf[..FEATURE_READ_LEN];
                let Ok(data) = self.pad.get_report(kind, id, buf).await else {
                    continue;
                };
                if !data.is_empty() {
                    log::info!("diag: {kind:?} {id} (0x{id:02x}): {} bytes", data.len());
                    log_hex("diag", &data[..data.len().min(REPORT_SWEEP_PREVIEW_LEN)]);
                }
            }
        }
        log::info!("diag: ---- report sweep done ----");
    }

    async fn tunnel_sweep(&mut self, start: u16, end: u16) {
        for reg in start..=end {
            match self.tunnel_read(reg).await {
                Some([a, b, c, d]) => {
                    log::info!("diag: tunnel 0x{reg:04x} -> {a:02x} {b:02x} {c:02x} {d:02x}")
                }
                None => log::info!("diag: tunnel 0x{reg:04x} -> failed"),
            }
        }
    }

    /// Returns the mailbox reply's first bytes, zero-filled if short.
    async fn tunnel_read(&mut self, reg: u16) -> Option<[u8; TUNNEL_REPLY_LEN]> {
        let [low, high] = reg.to_le_bytes();
        let [request, kind] = MAILBOX_READ_REGISTER;
        let request = [request, kind, low, high];
        let feature = ReportType::Feature;
        let sent = self.pad.set_report(feature, ELAN_MAILBOX_REPORT, &request);
        sent.await.ok()?;
        let mut buf = [0; MAILBOX_REPLY_LEN];
        let reply = self.pad.get_report(feature, ELAN_MAILBOX_REPORT, &mut buf);
        let reply = reply.await.ok()?;
        let mut start = [0; TUNNEL_REPLY_LEN];
        for (byte, sent) in start.iter_mut().zip(reply) {
            *byte = *sent;
        }
        Some(start)
    }

    async fn enter_native_mode(&mut self, value: u16, tunnel: bool) {
        let [reg_low, reg_high] = MODE_REGISTER.to_le_bytes();
        let [low, high] = value.to_le_bytes();
        let write = [reg_low, reg_high, low, high];
        let written = if tunnel {
            let feature = ReportType::Feature;
            let sent = self.pad.set_report(feature, ELAN_MAILBOX_REPORT, &write);
            sent.await.is_ok()
        } else {
            self.pad.write_raw(&write).await.is_ok()
        };
        let woke = self.pad.set_power(true).await.is_ok();
        self.pad.set_input_length(Some(NATIVE_INPUT_LEN));
        let mode = self.read_word(MODE_REGISTER).await.map(u16::from_le_bytes);
        log::info!(
            "diag: native mode 0x{value:04x} via {} -> {}, wake {}, 0x0300 now {mode:?}; \
             reading 48-byte reports",
            if tunnel { "feature 0x0D" } else { "register" },
            status(written),
            status(woke),
        );
    }
}
