//! UHD USRP B200/B210 USB vendor request protocol (`embassy_usb::Handler`).

#![allow(dead_code)]

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_usb::Handler;
use embassy_usb::control::{InResponse, OutResponse, Request, RequestType};
use portable_atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use crate::b200_logic::{
    B200StateMachine, FX3_COMPAT_MAJOR, FX3_COMPAT_MINOR, Fx3State, VREQ_BITSTREAM_DATA,
    VREQ_BITSTREAM_DATA_COMMIT, VREQ_BITSTREAM_DATA_FILL, VREQ_BITSTREAM_START, VREQ_EEPROM_READ,
    VREQ_EEPROM_WRITE, VREQ_FLUSH_DATA_EPS, VREQ_FPGA_CONFIG, VREQ_GET_COMPAT, VREQ_GET_FPGA_HASH,
    VREQ_GET_FW_HASH, VREQ_GET_STATUS, VREQ_GET_USB_SPEED, VREQ_GPIF_RESET, VREQ_LOOP,
    VREQ_RESET_DEVICE, VREQ_SET_FPGA_HASH, VREQ_SET_FW_HASH, VREQ_TOGGLE_FPGA_RESET,
    eeprom_transfer_bounds_ok,
};
use crate::hal::{gpif_dma, gpio, i2c, spi, usb};

/// Commands dispatched from USB EP0 control callbacks to the async FPGA/system task.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum FpgaCmd {
    ConfigStart,
    BitstreamStart,
    BitstreamDone,
    ResetDevice,
}

pub static FPGA_CMD_SIGNAL: Signal<CriticalSectionRawMutex, FpgaCmd> = Signal::new();

static SHARED_STATE: AtomicU8 = AtomicU8::new(Fx3State::Unconfigured as u8);
static SHARED_WRITE_COUNT: AtomicU32 = AtomicU32::new(0);
static APP_CONFIGURED: AtomicBool = AtomicBool::new(false);

pub fn get_fx3_state() -> Fx3State {
    Fx3State::from_u8(SHARED_STATE.load(Ordering::Acquire))
}

pub fn set_fx3_state(st: Fx3State) {
    SHARED_STATE.store(st as u8, Ordering::Release);
}

pub fn fpga_write_count() -> u32 {
    SHARED_WRITE_COUNT.load(Ordering::Acquire)
}

/// `embassy_usb::Handler` implementing the full UHD USRP B200/B210 FX3 protocol.
pub struct B200Handler {
    sm: B200StateMachine,
    staging_buf: [u8; 512],
    staging_len: usize,
    loop_buf: [u8; 512],
}

impl B200Handler {
    pub const fn new() -> Self {
        Self {
            sm: B200StateMachine::new(),
            staging_buf: [0; 512],
            staging_len: 0,
            loop_buf: [0; 512],
        }
    }

    fn sync_state_from_shared(&mut self) {
        self.sm.state = get_fx3_state();
        self.sm.write_count = SHARED_WRITE_COUNT.load(Ordering::Acquire);
    }
}

impl Handler for B200Handler {
    fn reset(&mut self) {
        if APP_CONFIGURED.swap(false, Ordering::AcqRel) {
            gpif_dma::stop_dma_channels();
        }
    }

    fn configured(&mut self, configured: bool) {
        if configured {
            if APP_CONFIGURED.swap(true, Ordering::AcqRel) {
                gpif_dma::stop_dma_channels();
            }
            gpif_dma::start_dma_channels();
        } else if APP_CONFIGURED.swap(false, Ordering::AcqRel) {
            gpif_dma::stop_dma_channels();
        }
    }

    fn u1_enabled(&mut self, _enabled: bool) -> bool {
        // Reject device-initiated U1 low-power entry for SDR streaming stability
        false
    }

    fn u2_enabled(&mut self, _enabled: bool) -> bool {
        // Reject device-initiated U2 low-power entry for SDR streaming stability
        false
    }

    fn control_out(&mut self, req: Request, data: &[u8]) -> Option<OutResponse> {
        if req.request_type != RequestType::Vendor {
            return None;
        }
        self.sync_state_from_shared();

        match req.request {
            VREQ_FPGA_CONFIG => {
                FPGA_CMD_SIGNAL.signal(FpgaCmd::ConfigStart);
                Some(OutResponse::Accepted)
            }
            VREQ_BITSTREAM_START => {
                SHARED_WRITE_COUNT.store(0, Ordering::Release);
                self.sm.write_count = 0;
                FPGA_CMD_SIGNAL.signal(FpgaCmd::BitstreamStart);
                Some(OutResponse::Accepted)
            }
            VREQ_BITSTREAM_DATA => {
                if self.sm.state == Fx3State::ConfiguringFpga {
                    let _ = spi::fpga_write_chunk(data);
                    let cnt = SHARED_WRITE_COUNT.fetch_add(1, Ordering::AcqRel) + 1;
                    self.sm.write_count = cnt;
                    if gpio::done_ready() {
                        FPGA_CMD_SIGNAL.signal(FpgaCmd::BitstreamDone);
                    }
                }
                Some(OutResponse::Accepted)
            }
            VREQ_BITSTREAM_DATA_FILL => {
                let n = data.len().min(self.staging_buf.len());
                self.staging_buf[..n].copy_from_slice(&data[..n]);
                self.staging_len = n;
                Some(OutResponse::Accepted)
            }
            VREQ_SET_FPGA_HASH => {
                if data.len() >= 4 {
                    self.sm.fpga_hash.copy_from_slice(&data[..4]);
                }
                Some(OutResponse::Accepted)
            }
            VREQ_SET_FW_HASH => {
                if data.len() >= 4 {
                    self.sm.fw_hash.copy_from_slice(&data[..4]);
                }
                Some(OutResponse::Accepted)
            }
            VREQ_LOOP => {
                let n = data.len().min(self.loop_buf.len());
                self.loop_buf[..n].copy_from_slice(&data[..n]);
                Some(OutResponse::Accepted)
            }
            VREQ_FLUSH_DATA_EPS => {
                gpif_dma::flush_data_eps();
                Some(OutResponse::Accepted)
            }
            VREQ_TOGGLE_FPGA_RESET => {
                // Intentionally a no-op matching stock b200_main.c
                Some(OutResponse::Accepted)
            }
            VREQ_GPIF_RESET => {
                set_fx3_state(Fx3State::Busy);
                gpif_dma::gpif_reset();
                set_fx3_state(Fx3State::Running);
                Some(OutResponse::Accepted)
            }
            VREQ_RESET_DEVICE => {
                // Defer hard reset until EP0 STATUS stage completes
                FPGA_CMD_SIGNAL.signal(FpgaCmd::ResetDevice);
                Some(OutResponse::Accepted)
            }
            VREQ_EEPROM_WRITE => {
                // Safety guard: EEPROM writes are disabled by default (STALL) unless
                // explicitly compiled with `--features allow-eeprom-write`.
                #[cfg(feature = "allow-eeprom-write")]
                {
                    if !eeprom_transfer_bounds_ok(req.index, data.len() as u16, 512) {
                        return Some(OutResponse::Rejected);
                    }
                    let i2c_addr = 0xA0 | (((req.value & 0x0007) as u8) << 1);
                    if i2c::eeprom_write(i2c_addr, req.index, data).is_ok() {
                        Some(OutResponse::Accepted)
                    } else {
                        Some(OutResponse::Rejected)
                    }
                }
                #[cfg(not(feature = "allow-eeprom-write"))]
                {
                    let _ = data;
                    Some(OutResponse::Rejected)
                }
            }
            _ => None,
        }
    }

    fn control_in<'a>(&'a mut self, req: Request, buf: &'a mut [u8]) -> Option<InResponse<'a>> {
        if req.request_type != RequestType::Vendor {
            return None;
        }
        self.sync_state_from_shared();

        match req.request {
            VREQ_GET_COMPAT => {
                if buf.len() < 2 {
                    return Some(InResponse::Rejected);
                }
                buf[0] = FX3_COMPAT_MAJOR;
                buf[1] = FX3_COMPAT_MINOR;
                Some(InResponse::Accepted(&buf[..2]))
            }
            VREQ_GET_FPGA_HASH => {
                if buf.len() < 4 {
                    return Some(InResponse::Rejected);
                }
                buf[..4].copy_from_slice(&self.sm.fpga_hash);
                Some(InResponse::Accepted(&buf[..4]))
            }
            VREQ_GET_FW_HASH => {
                if buf.len() < 4 {
                    return Some(InResponse::Rejected);
                }
                buf[..4].copy_from_slice(&self.sm.fw_hash);
                Some(InResponse::Accepted(&buf[..4]))
            }
            VREQ_LOOP => {
                // Returns firmware's current EP0 VREQ buffer size (512 in SS, 64 in HS)
                let vreq_sz = usb::current_vreq_max_size().min(buf.len());
                buf[..vreq_sz].copy_from_slice(&self.loop_buf[..vreq_sz]);
                Some(InResponse::Accepted(&buf[..vreq_sz]))
            }
            VREQ_GET_USB_SPEED => {
                if buf.is_empty() {
                    return Some(InResponse::Rejected);
                }
                buf[0] = usb::current_usb_speed_code();
                Some(InResponse::Accepted(&buf[..1]))
            }
            VREQ_GET_STATUS => {
                if buf.is_empty() {
                    return Some(InResponse::Rejected);
                }
                // If host finished streaming bitstream chunks and is polling GET_STATUS,
                // check DONE (clocking extra startup CCLKs if needed) and kick FPGA task.
                let st = get_fx3_state();
                if st == Fx3State::ConfiguringFpga
                    && SHARED_WRITE_COUNT.load(Ordering::Acquire) > 0
                    && spi::fpga_finish_check_done()
                {
                    FPGA_CMD_SIGNAL.signal(FpgaCmd::BitstreamDone);
                }
                buf[0] = get_fx3_state() as u8;
                Some(InResponse::Accepted(&buf[..1]))
            }
            VREQ_BITSTREAM_DATA_COMMIT => {
                if buf.len() < 4 {
                    return Some(InResponse::Rejected);
                }
                let res: i32 = if self.sm.state == Fx3State::ConfiguringFpga {
                    let r = spi::fpga_write_chunk(&self.staging_buf[..self.staging_len]);
                    SHARED_WRITE_COUNT.fetch_add(1, Ordering::AcqRel);
                    if gpio::done_ready() {
                        FPGA_CMD_SIGNAL.signal(FpgaCmd::BitstreamDone);
                    }
                    if r.is_ok() { 0 } else { -1 }
                } else {
                    -1
                };
                buf[..4].copy_from_slice(&res.to_le_bytes());
                Some(InResponse::Accepted(&buf[..4]))
            }
            VREQ_EEPROM_READ => {
                let len = req.length as usize;
                if !eeprom_transfer_bounds_ok(req.index, req.length, buf.len()) {
                    return Some(InResponse::Rejected);
                }
                let i2c_addr = 0xA0 | (((req.value & 0x0007) as u8) << 1);
                buf[..len].fill(0);
                if i2c::eeprom_read(i2c_addr, req.index, &mut buf[..len]).is_ok() {
                    Some(InResponse::Accepted(&buf[..len]))
                } else {
                    Some(InResponse::Rejected)
                }
            }
            _ => None,
        }
    }
}
