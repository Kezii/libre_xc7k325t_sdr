//! Pure-Rust, target-independent USRP B200/B210 protocol logic:
//! - UHD B200 EEPROM identity parser (Rev 0 & Rev 1 AT24C256C layout)
//! - FX3 state machine & vendor request constants
//! - SuperSpeed -> HighSpeed USB 2.0 fallback descriptor translator
//! - Intel HEX record & address-range validator (for unit testing / host tools)

#![allow(dead_code)]

// ---------------------------------------------------------------------------
// UHD B200 Firmware Compatibility & Vendor Request Constants (`b200_const.h`)
// ---------------------------------------------------------------------------

pub const FX3_COMPAT_MAJOR: u8 = 8;
pub const FX3_COMPAT_MINOR: u8 = 1;

pub const VREQ_BITSTREAM_START: u8 = 0x02;
pub const VREQ_BITSTREAM_DATA: u8 = 0x12;
pub const VREQ_BITSTREAM_DATA_FILL: u8 = 0x13;
pub const VREQ_BITSTREAM_DATA_COMMIT: u8 = 0x14;
pub const VREQ_GET_COMPAT: u8 = 0x15;
pub const VREQ_SET_FPGA_HASH: u8 = 0x1C;
pub const VREQ_GET_FPGA_HASH: u8 = 0x1D;
pub const VREQ_SET_FW_HASH: u8 = 0x1E;
pub const VREQ_GET_FW_HASH: u8 = 0x1F;
pub const VREQ_LOOP: u8 = 0x22;
pub const VREQ_FLUSH_DATA_EPS: u8 = 0x31;
pub const VREQ_FPGA_CONFIG: u8 = 0x55;
pub const VREQ_TOGGLE_FPGA_RESET: u8 = 0x62;
pub const VREQ_GPIF_RESET: u8 = 0x72;
pub const VREQ_GET_USB_SPEED: u8 = 0x80;
pub const VREQ_GET_STATUS: u8 = 0x83;
pub const VREQ_RESET_DEVICE: u8 = 0x99;
pub const VREQ_EEPROM_WRITE: u8 = 0xBA;
pub const VREQ_EEPROM_READ: u8 = 0xBB;

/// FX3 firmware state codes reported by `B200_VREQ_GET_STATUS` (`0x83`).
#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Fx3State {
    Undefined = 0x00,
    FpgaReady = 0x01,
    ConfiguringFpga = 0x02,
    Busy = 0x03,
    Running = 0x04,
    Unconfigured = 0x05,
    Error = 0x06,
}

impl Fx3State {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            0x01 => Self::FpgaReady,
            0x02 => Self::ConfiguringFpga,
            0x03 => Self::Busy,
            0x04 => Self::Running,
            0x05 => Self::Unconfigured,
            0x06 => Self::Error,
            _ => Self::Undefined,
        }
    }
}

/// Pure B200 state machine transitions for host & firmware verification.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct B200StateMachine {
    pub state: Fx3State,
    pub fpga_hash: [u8; 4],
    pub fw_hash: [u8; 4],
    pub write_count: u32,
}

impl B200StateMachine {
    pub const fn new() -> Self {
        Self {
            state: Fx3State::Unconfigured,
            fpga_hash: [0; 4],
            fw_hash: [0; 4],
            write_count: 0,
        }
    }

    pub fn on_fpga_config_begin(&mut self) -> Result<(), Fx3State> {
        if self.state == Fx3State::Error {
            return Err(self.state);
        }
        self.state = Fx3State::Busy;
        Ok(())
    }

    pub fn on_fpga_ready(&mut self) {
        self.state = Fx3State::FpgaReady;
    }

    pub fn on_bitstream_start(&mut self) -> bool {
        if self.state == Fx3State::FpgaReady {
            self.write_count = 0;
            true
        } else {
            false
        }
    }

    pub fn on_init_b_high(&mut self) {
        if self.state == Fx3State::FpgaReady {
            self.state = Fx3State::ConfiguringFpga;
        }
    }

    pub fn on_bitstream_chunk(&mut self) -> bool {
        if self.state == Fx3State::ConfiguringFpga {
            self.write_count = self.write_count.wrapping_add(1);
            true
        } else {
            false
        }
    }

    pub fn on_fpga_done(&mut self) {
        if self.state == Fx3State::ConfiguringFpga {
            self.state = Fx3State::Busy;
        }
    }

    pub fn on_gpif_started(&mut self) {
        self.state = Fx3State::Running;
    }

    pub fn on_timeout_abort(&mut self) {
        self.state = Fx3State::Unconfigured;
    }
}

// ---------------------------------------------------------------------------
// UHD B200 EEPROM Identity Parser (`common_const.h` & `common_helpers.c`)
// ---------------------------------------------------------------------------

pub const EEPROM_MAX_CAPACITY: usize = 32 * 1024; // AT24C256C = 32 KB
pub const EEPROM_PAGE_SIZE: usize = 64;

pub const EEPROM_SIGNATURE_ADDR: u16 = 0x0000;
pub const EEPROM_REV0_SIGNATURE: u32 = 0xB214_5943;
pub const EEPROM_REV1_SIGNATURE: u32 = 0xB01A_5943;

pub const EEPROM_REV0_PID_ADDR: u16 = 0x0004;
pub const EEPROM_REV0_VID_ADDR: u16 = 0x0006;
pub const EEPROM_REV0_SERIAL_ADDR: u16 = 0x04F7;

pub const EEPROM_REV1_MAGIC_ADDR: u16 = 0x7F00;
pub const EEPROM_REV1_REV_ADDR: u16 = 0x7F02;
pub const EEPROM_REV1_COMPAT_ADDR: u16 = 0x7F04;
pub const EEPROM_REV1_VID_ADDR: u16 = 0x7F06;
pub const EEPROM_REV1_PID_ADDR: u16 = 0x7F08;
pub const EEPROM_REV1_SERIAL_ADDR: u16 = 0x7F25;

pub const EEPROM_EXPECTED_MAGIC: u16 = 0xB200;
pub const EEPROM_EXPECTED_COMPAT: u16 = 1;
pub const EEPROM_SERIAL_LEN: usize = 9;

pub const VID_ETTUS_RESEARCH: u16 = 0x2500;
pub const VID_NATIONAL_INSTRUMENTS: u16 = 0x3923;
pub const VID_CYPRESS: u16 = 0x04B4;

pub const PID_ETTUS_B200_B210: u16 = 0x0020;
pub const PID_ETTUS_B200_MINI: u16 = 0x0021;
pub const PID_ETTUS_B205_MINI: u16 = 0x0022;
pub const PID_ETTUS_B206_MINI: u16 = 0x0023;
pub const PID_NI_USRP_2900: u16 = 0x7813;
pub const PID_NI_USRP_2901: u16 = 0x7814;

/// Parsed B200/B210 EEPROM identity record.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct EepromIdentity {
    pub rev: Option<u8>,
    pub vid: u16,
    pub pid: u16,
    pub serial_buf: [u8; EEPROM_SERIAL_LEN],
    pub serial_len: usize,
}

impl EepromIdentity {
    /// Default fallback identity for an unprogrammed or unreadable EEPROM.
    pub const fn default_b210() -> Self {
        Self {
            rev: None,
            vid: VID_ETTUS_RESEARCH,
            pid: PID_ETTUS_B200_B210,
            serial_buf: *b"000000000",
            serial_len: 9,
        }
    }

    /// Parse EEPROM identity using any byte-range reader callback.
    pub fn read_from<E, F>(mut read_fn: F) -> Self
    where
        F: FnMut(u16, &mut [u8]) -> Result<(), E>,
    {
        let mut sig_buf = [0u8; 4];
        if read_fn(EEPROM_SIGNATURE_ADDR, &mut sig_buf).is_err() {
            return Self::default_b210();
        }
        let sig = u32::from_le_bytes(sig_buf);

        let rev = if sig == EEPROM_REV0_SIGNATURE {
            0u8
        } else if sig == EEPROM_REV1_SIGNATURE {
            let mut hdr = [0u8; 6];
            if read_fn(EEPROM_REV1_MAGIC_ADDR, &mut hdr).is_err() {
                return Self::default_b210();
            }
            let magic = u16::from_le_bytes([hdr[0], hdr[1]]);
            let compat = u16::from_le_bytes([hdr[4], hdr[5]]);
            if magic != EEPROM_EXPECTED_MAGIC || compat > EEPROM_EXPECTED_COMPAT {
                return Self::default_b210();
            }
            1u8
        } else {
            return Self::default_b210();
        };

        let (vid_addr, pid_addr, ser_addr) = if rev == 0 {
            (EEPROM_REV0_VID_ADDR, EEPROM_REV0_PID_ADDR, EEPROM_REV0_SERIAL_ADDR)
        } else {
            (EEPROM_REV1_VID_ADDR, EEPROM_REV1_PID_ADDR, EEPROM_REV1_SERIAL_ADDR)
        };

        let mut vid_b = [0u8; 2];
        let mut pid_b = [0u8; 2];
        let mut ser_b = [0u8; EEPROM_SERIAL_LEN];
        if read_fn(vid_addr, &mut vid_b).is_err()
            || read_fn(pid_addr, &mut pid_b).is_err()
            || read_fn(ser_addr, &mut ser_b).is_err()
        {
            return Self::default_b210();
        }

        let vid = u16::from_le_bytes(vid_b);
        let pid = u16::from_le_bytes(pid_b);

        // Trim trailing NUL / 0xFF padding, keeping printable ASCII characters
        let mut len = 0usize;
        while len < EEPROM_SERIAL_LEN {
            let b = ser_b[len];
            if b == 0x00 || b == 0xFF || !b.is_ascii_graphic() {
                break;
            }
            len += 1;
        }
        if len == 0 {
            ser_b = *b"000000000";
            len = 9;
        }

        Self {
            rev: Some(rev),
            vid,
            pid,
            serial_buf: ser_b,
            serial_len: len,
        }
    }

    pub fn serial_str(&self) -> &str {
        core::str::from_utf8(&self.serial_buf[..self.serial_len]).unwrap_or("000000000")
    }

    pub fn manufacturer_str(&self) -> &'static str {
        match self.vid {
            VID_ETTUS_RESEARCH => "Ettus Research LLC",
            VID_NATIONAL_INSTRUMENTS => "National Instruments Corp.",
            _ => "Ettus Research LLC",
        }
    }

    pub fn product_str(&self) -> &'static str {
        match self.pid {
            PID_ETTUS_B200_B210 => "USRP B210",
            PID_ETTUS_B200_MINI => "USRP B200 mini",
            PID_ETTUS_B205_MINI => "USRP B205 mini",
            PID_ETTUS_B206_MINI => "USRP B206 mini",
            PID_NI_USRP_2900 => "NI USRP-2900",
            PID_NI_USRP_2901 => "NI USRP-2901",
            _ => "USRP B210",
        }
    }
}

/// Validate EEPROM read/write bounds (mirrors `b200_main.c` safety checks).
pub const fn eeprom_transfer_bounds_ok(offset: u16, length: u16, max_ep0_buf: usize) -> bool {
    let len = length as usize;
    let off = offset as usize;
    len > 0 && len <= max_ep0_buf && off.saturating_add(len) <= EEPROM_MAX_CAPACITY
}

// ---------------------------------------------------------------------------
// SuperSpeed -> HighSpeed USB 2.0 Descriptor Translator
// ---------------------------------------------------------------------------

/// Translate an `embassy-usb` SuperSpeed Device Descriptor (18 B) into a valid
/// USB 2.1 HighSpeed Device Descriptor (`bcdUSB = 0x0210`, `bMaxPacketSize0 = 64`).
pub fn translate_ss_device_desc_to_hs(ss: &[u8], out: &mut [u8; 18]) -> bool {
    if ss.len() != 18 || ss[0] != 18 || ss[1] != 0x01 {
        return false;
    }
    out.copy_from_slice(ss);
    // bcdUSB = 0x0210 (USB 2.10 so host still fetches BOS if desired)
    out[2] = 0x10;
    out[3] = 0x02;
    // bMaxPacketSize0 = 64 bytes (literal, not exponent 9)
    out[7] = 64;
    true
}

/// Translate an `embassy-usb` SuperSpeed Configuration Descriptor into a valid
/// USB 2.0 HighSpeed Configuration Descriptor:
/// - Strips `SS_ENDPOINT_COMPANION` (type `0x30`) descriptors
/// - Clamps Bulk endpoint `wMaxPacketSize` from 1024 -> 512
/// - Converts `bMaxPower` from 8 mA units -> 2 mA units (clamped to 250 = 500 mA)
/// - Updates `wTotalLength` in the configuration header
pub fn translate_ss_config_desc_to_hs(ss: &[u8], out: &mut [u8]) -> Option<usize> {
    if ss.len() < 9 || ss[0] != 9 || ss[1] != 0x02 {
        return None;
    }
    let mut r = 0usize;
    let mut w = 0usize;
    while r < ss.len() {
        let blen = ss[r] as usize;
        if blen < 2 || r + blen > ss.len() {
            return None;
        }
        let btype = ss[r + 1];
        if btype == 0x30 {
            // Strip SuperSpeed Endpoint Companion descriptor
            r += blen;
            continue;
        }
        if w + blen > out.len() {
            return None;
        }
        out[w..w + blen].copy_from_slice(&ss[r..r + blen]);
        if btype == 0x02 && blen >= 9 && w == 0 {
            // Convert bMaxPower from 8mA units to 2mA units (4x, max 250 = 500mA)
            let pwr_2ma = (out[w + 8] as u16).saturating_mul(4).min(250) as u8;
            out[w + 8] = pwr_2ma;
        } else if btype == 0x05 && blen >= 7 {
            // Endpoint descriptor: if Bulk (bmAttributes & 3 == 2), clamp MPS 1024 -> 512
            if (out[w + 3] & 0x03) == 0x02 {
                let mps = u16::from_le_bytes([out[w + 4], out[w + 5]]);
                if mps > 512 {
                    out[w + 4] = 0x00;
                    out[w + 5] = 0x02; // 512
                }
            }
        }
        w += blen;
        r += blen;
    }
    if w >= 9 {
        let total = (w as u16).to_le_bytes();
        out[2] = total[0];
        out[3] = total[1];
        Some(w)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Intel HEX Address-Range Validator (for stock FX3 B200 bootloader safety)
// ---------------------------------------------------------------------------

/// Check whether an FX3 RAM address range `[start, end)` is accepted by the
/// stock B200 FX3 EEPROM bootloader (ITCM `0x0000_0100..0x0000_4000` or
/// System SRAM `0x4000_3000..0x4005_0000`, never touching DMA descriptors at
/// `0x4000_0000..0x4000_2FFF` or DMA buffers at `0x4005_0000..0x4007_FFFF`).
pub const fn fx3_bootloader_range_ok(start: u32, end: u32) -> bool {
    if end <= start {
        return false;
    }
    let in_itcm = start >= 0x0000_0100 && end <= 0x0000_4000;
    let in_sysram = start >= 0x4000_3000 && end <= 0x4005_0000;
    in_itcm || in_sysram
}

// ---------------------------------------------------------------------------
// Host-side unit tests (`rustc --test`)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_b200_state_machine_full_flow() {
        let mut sm = B200StateMachine::new();
        assert_eq!(sm.state, Fx3State::Unconfigured);
        assert!(!sm.on_bitstream_chunk());

        assert!(sm.on_fpga_config_begin().is_ok());
        assert_eq!(sm.state, Fx3State::Busy);

        sm.on_fpga_ready();
        assert_eq!(sm.state, Fx3State::FpgaReady);
        assert!(sm.on_bitstream_start());

        sm.on_init_b_high();
        assert_eq!(sm.state, Fx3State::ConfiguringFpga);
        assert!(sm.on_bitstream_chunk());
        assert!(sm.on_bitstream_chunk());
        assert_eq!(sm.write_count, 2);

        sm.on_fpga_done();
        assert_eq!(sm.state, Fx3State::Busy);

        sm.on_gpif_started();
        assert_eq!(sm.state, Fx3State::Running);

        // Re-configuration from Running is allowed
        assert!(sm.on_fpga_config_begin().is_ok());
        sm.on_timeout_abort();
        assert_eq!(sm.state, Fx3State::Unconfigured);
    }

    #[test]
    fn test_eeprom_parser_rev0_and_rev1() {
        // Test Rev 0 image (like stock B210 AT24C256C with serial "31B92DD")
        let mut mem0 = [0xFFu8; 0x600];
        mem0[0..4].copy_from_slice(&EEPROM_REV0_SIGNATURE.to_le_bytes());
        mem0[4..6].copy_from_slice(&PID_ETTUS_B200_B210.to_le_bytes());
        mem0[6..8].copy_from_slice(&VID_ETTUS_RESEARCH.to_le_bytes());
        mem0[0x04F7..0x04F7 + 7].copy_from_slice(b"31B92DD");
        mem0[0x04F7 + 7] = 0x00;

        let id0 = EepromIdentity::read_from(|addr, dst| -> Result<(), ()> {
            let a = addr as usize;
            dst.copy_from_slice(&mem0[a..a + dst.len()]);
            Ok(())
        });
        assert_eq!(id0.rev, Some(0));
        assert_eq!(id0.vid, 0x2500);
        assert_eq!(id0.pid, 0x0020);
        assert_eq!(id0.serial_str(), "31B92DD");
        assert_eq!(id0.manufacturer_str(), "Ettus Research LLC");
        assert_eq!(id0.product_str(), "USRP B210");

        // Test Rev 1 image
        let mut mem1 = [0xFFu8; 0x8000];
        mem1[0..4].copy_from_slice(&EEPROM_REV1_SIGNATURE.to_le_bytes());
        mem1[0x7F00..0x7F02].copy_from_slice(&EEPROM_EXPECTED_MAGIC.to_le_bytes());
        mem1[0x7F02..0x7F04].copy_from_slice(&1u16.to_le_bytes());
        mem1[0x7F04..0x7F06].copy_from_slice(&1u16.to_le_bytes());
        mem1[0x7F06..0x7F08].copy_from_slice(&VID_NATIONAL_INSTRUMENTS.to_le_bytes());
        mem1[0x7F08..0x7F0A].copy_from_slice(&PID_NI_USRP_2901.to_le_bytes());
        mem1[0x7F25..0x7F25 + 9].copy_from_slice(b"31B92DD01");

        let id1 = EepromIdentity::read_from(|addr, dst| -> Result<(), ()> {
            let a = addr as usize;
            dst.copy_from_slice(&mem1[a..a + dst.len()]);
            Ok(())
        });
        assert_eq!(id1.rev, Some(1));
        assert_eq!(id1.vid, VID_NATIONAL_INSTRUMENTS);
        assert_eq!(id1.pid, PID_NI_USRP_2901);
        assert_eq!(id1.serial_str(), "31B92DD01");
        assert_eq!(id1.product_str(), "NI USRP-2901");

        // Test unreadable / blank EEPROM fallback
        let id_fallback = EepromIdentity::read_from(|_addr, _dst| -> Result<(), ()> { Err(()) });
        assert_eq!(id_fallback.vid, 0x2500);
        assert_eq!(id_fallback.pid, 0x0020);
        assert_eq!(id_fallback.rev, None);
    }

    #[test]
    fn test_eeprom_bounds_and_ihex_ranges() {
        assert!(eeprom_transfer_bounds_ok(0, 64, 512));
        assert!(eeprom_transfer_bounds_ok(32768 - 64, 64, 512));
        assert!(!eeprom_transfer_bounds_ok(0, 0, 512));
        assert!(!eeprom_transfer_bounds_ok(0, 513, 512));
        assert!(!eeprom_transfer_bounds_ok(32768 - 32, 64, 512));

        assert!(fx3_bootloader_range_ok(0x4000_3000, 0x4001_8000));
        assert!(fx3_bootloader_range_ok(0x0000_0100, 0x0000_2628));
        assert!(!fx3_bootloader_range_ok(0x4000_0000, 0x4000_3000)); // DMA descriptors!
        assert!(!fx3_bootloader_range_ok(0x4005_0000, 0x4006_0000)); // DMA buffers!
    }

    #[test]
    fn test_ss_to_hs_descriptor_translation() {
        let ss_dev = [
            18, 1, 0x00, 0x03, 0xFF, 0, 0, 9, 0x00, 0x25, 0x20, 0x00, 0x10, 0x00, 1, 2, 3, 1,
        ];
        let mut hs_dev = [0u8; 18];
        assert!(translate_ss_device_desc_to_hs(&ss_dev, &mut hs_dev));
        assert_eq!(hs_dev[2], 0x10);
        assert_eq!(hs_dev[3], 0x02);
        assert_eq!(hs_dev[7], 64);

        // Config(9) + Interface(9) + Bulk EP 0x02 MPS=1024(7) + SS Companion(6) = 31 bytes
        let ss_cfg = [
            9, 2, 31, 0, 1, 1, 0, 0x80, 10, // Config (80 mA)
            9, 4, 0, 0, 1, 0xFF, 0, 0, 0,   // Interface 0
            7, 5, 0x02, 0x02, 0x00, 0x04, 0, // Bulk OUT 0x02, 1024 B
            6, 0x30, 7, 0, 0, 0,             // SS Companion
        ];
        let mut hs_cfg = [0u8; 64];
        let n = translate_ss_config_desc_to_hs(&ss_cfg, &mut hs_cfg).unwrap();
        assert_eq!(n, 25); // 31 - 6
        assert_eq!(u16::from_le_bytes([hs_cfg[2], hs_cfg[3]]), 25);
        assert_eq!(hs_cfg[8], 40); // 10 * 4 = 40 (80 mA in 2 mA units)
        assert_eq!(u16::from_le_bytes([hs_cfg[22], hs_cfg[23]]), 512);
    }
}
