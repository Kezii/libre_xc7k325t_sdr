//! FX3 PIB / GPIF II Slave FIFO driver and 4 zero-copy AUTO DMA channels for USRP B200/B210.
//!
//! Zero-copy AUTO DMA channel mapping (`b200_const.h` & `b200_main.c`):
//!   - Ch 0 (TX Data): USB EP `0x02` OUT (`UIBIN_SCK(2)`) -> `PIB_SCK(0)` (Thread 0, watermark 5)
//!   - Ch 1 (RX Data): `PIB_SCK(1)` (Thread 1, watermark 6) -> USB EP `0x86` IN (`UIB_SCK(6)`)
//!   - Ch 2 (CTRL):    USB EP `0x04` OUT (`UIBIN_SCK(4)`) -> `PIB_SCK(2)` (Thread 2, watermark 5)
//!   - Ch 3 (RESP):    `PIB_SCK(3)` (Thread 3, watermark 6) -> USB EP `0x88` IN (`UIB_SCK(8)`)

#![allow(dead_code)]

use core::cell::UnsafeCell;

use portable_atomic::{AtomicBool, AtomicU32, Ordering};

use crate::boot;
use crate::gpif_table::{
    ALPHA_RESET, GPIF_REG_VALUES, GPIF_TRANSITION_FUNCTIONS, GPIF_WAVEDATA,
    GPIF_WAVEDATA_POSITION, STATE_RESET,
};
use crate::hal::{delay_ms, delay_us, gctl as hal_gctl, gpio};
use crate::regs::{self, dma, gctl, gpif, pib, uib, vic};

pub const EP_DATA_OUT: u8 = 0x02;
pub const EP_DATA_IN: u8 = 0x86;
pub const EP_CTRL_OUT: u8 = 0x04;
pub const EP_CTRL_IN: u8 = 0x88;

const DATA_DMA_BUF_SIZE: usize = 16 * 1024; // 16 KB (= 1 full 16-packet SS burst)
const DATA_DMA_BUF_COUNT: usize = 8;        // 8 x 16 KB = 128 KB ring per data channel!
const CTRL_DMA_BUF_SIZE: usize = 1024;      // 1 KB (SS max packet size)
const CTRL_DMA_BUF_COUNT: usize = 2;        // 2 x 1 KB for low-latency control/resp

// Fixed hardware DMA descriptor indices in 0x4000_0000..0x4000_2FFF
const DESC_TX_DATA: [u16; DATA_DMA_BUF_COUNT] = [10, 11, 12, 13, 14, 15, 16, 17];
const DESC_RX_DATA: [u16; DATA_DMA_BUF_COUNT] = [18, 19, 20, 21, 22, 23, 24, 25];
const DESC_CTRL_OUT: [u16; CTRL_DMA_BUF_COUNT] = [26, 27];
const DESC_CTRL_IN: [u16; CTRL_DMA_BUF_COUNT] = [28, 29];

#[repr(C, align(32))]
struct DmaPool {
    tx_data: [[u8; DATA_DMA_BUF_SIZE]; DATA_DMA_BUF_COUNT],
    rx_data: [[u8; DATA_DMA_BUF_SIZE]; DATA_DMA_BUF_COUNT],
    ctrl_out: [[u8; CTRL_DMA_BUF_SIZE]; CTRL_DMA_BUF_COUNT],
    ctrl_in: [[u8; CTRL_DMA_BUF_SIZE]; CTRL_DMA_BUF_COUNT],
}

struct SyncDmaPool(UnsafeCell<DmaPool>);
unsafe impl Sync for SyncDmaPool {}

#[unsafe(link_section = ".dma_buffers")]
static DMA_POOL: SyncDmaPool = SyncDmaPool(UnsafeCell::new(DmaPool {
    tx_data: [[0; DATA_DMA_BUF_SIZE]; DATA_DMA_BUF_COUNT],
    rx_data: [[0; DATA_DMA_BUF_SIZE]; DATA_DMA_BUF_COUNT],
    ctrl_out: [[0; CTRL_DMA_BUF_SIZE]; CTRL_DMA_BUF_COUNT],
    ctrl_in: [[0; CTRL_DMA_BUF_SIZE]; CTRL_DMA_BUF_COUNT],
}));

static CHANNELS_ACTIVE: AtomicBool = AtomicBool::new(false);
static GPIF_LOADED: AtomicBool = AtomicBool::new(false);
static PIB_ERROR_COUNT: AtomicU32 = AtomicU32::new(0);

#[derive(Copy, Clone)]
struct AutoChannel {
    prod_sck: usize,
    cons_sck: usize,
    descs: &'static [u16],
    buf_base: u32,
    buf_len: u16,
}

fn channel_defs() -> [AutoChannel; 4] {
    let base = DMA_POOL.0.get();
    // SAFETY: Computing raw base addresses of contiguous buffer arrays inside static `DMA_POOL`.
    unsafe {
        let tx_base = (&raw const (*base).tx_data[0]) as u32;
        let rx_base = (&raw const (*base).rx_data[0]) as u32;
        let co_base = (&raw const (*base).ctrl_out[0]) as u32;
        let ci_base = (&raw const (*base).ctrl_in[0]) as u32;

        [
            // Ch 0: TX Data (USB EP 0x02 OUT -> PIB socket 0, 8 x 16 KB = 128 KB ring)
            AutoChannel {
                prod_sck: dma::uibin_sck(2),
                cons_sck: dma::pib_sck(0),
                descs: &DESC_TX_DATA,
                buf_base: tx_base,
                buf_len: DATA_DMA_BUF_SIZE as u16,
            },
            // Ch 1: RX Data (PIB socket 1 -> USB EP 0x86 IN, 8 x 16 KB = 128 KB ring)
            AutoChannel {
                prod_sck: dma::pib_sck(1),
                cons_sck: dma::uib_sck(6),
                descs: &DESC_RX_DATA,
                buf_base: rx_base,
                buf_len: DATA_DMA_BUF_SIZE as u16,
            },
            // Ch 2: CTRL (USB EP 0x04 OUT -> PIB socket 2, 2 x 1 KB)
            AutoChannel {
                prod_sck: dma::uibin_sck(4),
                cons_sck: dma::pib_sck(2),
                descs: &DESC_CTRL_OUT,
                buf_base: co_base,
                buf_len: CTRL_DMA_BUF_SIZE as u16,
            },
            // Ch 3: RESP (PIB socket 3 -> USB EP 0x88 IN, 2 x 1 KB)
            AutoChannel {
                prod_sck: dma::pib_sck(3),
                cons_sck: dma::uib_sck(8),
                descs: &DESC_CTRL_IN,
                buf_base: ci_base,
                buf_len: CTRL_DMA_BUF_SIZE as u16,
            },
        ]
    }
}

/// Abort a DMA socket cleanly and wait until disabled.
pub fn abort_socket(sck: usize) {
    regs::clear_reg(
        sck + dma::SCK_STATUS,
        dma::SCK_STATUS_GO_ENABLE | dma::SCK_STATUS_WRAPUP,
    );
    regs::write_reg(sck + dma::SCK_INTR, !0u32);
    let mut guard = 0u32;
    while (regs::read_reg(sck + dma::SCK_STATUS) & dma::SCK_STATUS_ENABLED) != 0 {
        guard += 1;
        if guard > 200_000 {
            break;
        }
    }
}

fn fill_auto_descriptor(
    dscr_idx: u16,
    prod_sck: usize,
    cons_sck: usize,
    buf_addr: u32,
    buf_len: u16,
    next_idx: u16,
) {
    let sync = dma::DSCR_SYNC_EN_PROD_EVENT
        | (dma::sck_ip(prod_sck) << dma::DSCR_SYNC_PROD_IP_SHIFT)
        | (dma::sck_num(prod_sck) << dma::DSCR_SYNC_PROD_SCK_SHIFT)
        | dma::DSCR_SYNC_EN_CONS_EVENT
        | (dma::sck_ip(cons_sck) << dma::DSCR_SYNC_CONS_IP_SHIFT)
        | (dma::sck_num(cons_sck) << dma::DSCR_SYNC_CONS_SCK_SHIFT);

    let chain = ((next_idx as u32) << dma::DSCR_CHAIN_WR_NEXT_SHIFT)
        | ((next_idx as u32) << dma::DSCR_CHAIN_RD_NEXT_SHIFT);

    let mut size = ((buf_len as u32) + 15) & dma::DSCR_SIZE_BUFFER_SIZE_MASK;
    if size == 0 {
        size = 1 << dma::DSCR_SIZE_BUFFER_SIZE_SHIFT;
    }

    let dscr_ptr = dma::dscr_addr(dscr_idx) as *mut dma::DmaDescriptor;
    unsafe {
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_buffer, buf_addr);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_sync, sync);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_chain, chain);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_size, size);
    }
    boot::clean_dcache_line(dscr_ptr as usize);
    boot::drain_write_buffer();
}

fn start_socket_auto(sck: usize, first_dscr: u16, is_producer: bool) {
    abort_socket(sck);

    let status = dma::SCK_STATUS_SUSP_TRANS
        | dma::SCK_STATUS_TRUNCATE
        | if is_producer {
            dma::SCK_STATUS_EN_PROD_EVENTS
        } else {
            dma::SCK_STATUS_EN_CONS_EVENTS
        };

    regs::write_reg(sck + dma::SCK_STATUS, status);
    regs::write_reg(sck + dma::SCK_INTR_MASK, 0);
    regs::write_reg(sck + dma::SCK_INTR, !0u32);
    regs::write_reg(sck + dma::SCK_DSCR, first_dscr as u32);
    regs::write_reg(sck + dma::SCK_SIZE, 0); // Infinite transfer
    regs::write_reg(sck + dma::SCK_COUNT, 0);
    regs::set_reg(sck + dma::SCK_STATUS, dma::SCK_STATUS_GO_ENABLE);
}

fn start_auto_channel(ch: &AutoChannel) {
    abort_socket(ch.prod_sck);
    abort_socket(ch.cons_sck);

    let count = ch.descs.len();
    for i in 0..count {
        let next = ch.descs[(i + 1) % count];
        let buf_addr = ch.buf_base + (i as u32) * (ch.buf_len as u32);
        fill_auto_descriptor(
            ch.descs[i],
            ch.prod_sck,
            ch.cons_sck,
            buf_addr,
            ch.buf_len,
            next,
        );
    }

    start_socket_auto(ch.prod_sck, ch.descs[0], true);
    start_socket_auto(ch.cons_sck, ch.descs[0], false);
}

fn stop_auto_channel(ch: &AutoChannel) {
    abort_socket(ch.prod_sck);
    abort_socket(ch.cons_sck);
}

fn flush_usb_ep(ep_addr: u8) {
    let ep_idx = (ep_addr & 0x0F) as usize;
    if (ep_addr & 0x80) != 0 {
        let reg = uib::EEPM_ENDPOINT + (ep_idx << 2);
        regs::set_reg(reg, uib::EEPM_EP_SOCKET_FLUSH);
        delay_us(5);
        regs::clear_reg(reg, uib::EEPM_EP_SOCKET_FLUSH);
    } else {
        let reg = uib::IEPM_ENDPOINT + (ep_idx << 2);
        regs::set_reg(reg, uib::IEPM_EP_SOCKET_FLUSH);
        delay_us(5);
        regs::clear_reg(reg, uib::IEPM_EP_SOCKET_FLUSH);
    }
}

/// Start all 4 zero-copy Slave FIFO AUTO DMA channels (called on `SET_CONFIGURATION`).
pub fn start_dma_channels() {
    let channels = channel_defs();
    for ch in &channels {
        start_auto_channel(ch);
    }
    flush_usb_ep(EP_DATA_OUT);
    flush_usb_ep(EP_DATA_IN);
    flush_usb_ep(EP_CTRL_OUT);
    flush_usb_ep(EP_CTRL_IN);
    CHANNELS_ACTIVE.store(true, Ordering::Release);
}

/// Stop and flush all 4 Slave FIFO AUTO DMA channels (called on USB reset/disconnect).
pub fn stop_dma_channels() {
    CHANNELS_ACTIVE.store(false, Ordering::Release);
    flush_usb_ep(EP_DATA_OUT);
    flush_usb_ep(EP_DATA_IN);
    flush_usb_ep(EP_CTRL_OUT);
    flush_usb_ep(EP_CTRL_IN);
    let channels = channel_defs();
    for ch in &channels {
        stop_auto_channel(ch);
    }
}

/// Reset a single Slave FIFO endpoint's AUTO DMA channel (called on `CLEAR_FEATURE(ENDPOINT_HALT)`).
pub fn reset_endpoint_channel(ep_addr: u8) {
    if !CHANNELS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let idx = match ep_addr {
        EP_DATA_OUT => 0,
        EP_DATA_IN => 1,
        EP_CTRL_OUT => 2,
        EP_CTRL_IN => 3,
        _ => return,
    };
    let channels = channel_defs();
    stop_auto_channel(&channels[idx]);
    flush_usb_ep(ep_addr);
    start_auto_channel(&channels[idx]);
}

/// Flush RX data endpoint & reset Ch 1 (`PIB_1 -> EP 0x86`), matching `B200_VREQ_FLUSH_DATA_EPS`.
pub fn flush_data_eps() {
    reset_endpoint_channel(EP_DATA_IN);
}

/// Configure a GPIF II thread-to-PIB-socket binding and watermark.
fn configure_thread_socket(thread: usize, socket: u32, watermark: u32, flag_on_data: bool, burst: u32) {
    let reg = gpif::THREAD_CONFIG + (thread << 2);
    let val = gpif::THREAD_CONFIG_ENABLE
        | ((watermark & 0x3FFF) << gpif::THREAD_CONFIG_WATERMARK_SHIFT)
        | ((burst & 0xF) << gpif::THREAD_CONFIG_BURST_SIZE_SHIFT)
        | if flag_on_data { gpif::THREAD_CONFIG_WM_CFG } else { 0 }
        | (socket & 0x1F);
    regs::write_reg(reg, val);
}

/// Start the GPIF II state machine at `(initial_state, initial_alpha)`.
pub fn start_sm(initial_state: u8, initial_alpha: u8) {
    regs::write_reg(gpif::INTR, regs::read_reg(gpif::INTR));
    regs::modify_reg(
        gpif::WAVEFORM_CTRL_STAT,
        gpif::WAVEFORM_CTRL_STAT_ALPHA_INIT_MASK | gpif::WAVEFORM_CTRL_STAT_PAUSE,
        ((initial_alpha as u32) << gpif::WAVEFORM_CTRL_STAT_ALPHA_INIT_SHIFT)
            | gpif::WAVEFORM_CTRL_STAT_WAVEFORM_VALID,
    );
    regs::modify_reg(
        gpif::WAVEFORM_SWITCH,
        gpif::WAVEFORM_SWITCH_DEST_MASK
            | gpif::WAVEFORM_SWITCH_TERM_MASK
            | gpif::WAVEFORM_SWITCH_SWITCH_NOW
            | gpif::WAVEFORM_SWITCH_WAVEFORM_SWITCH,
        (initial_state as u32) << gpif::WAVEFORM_SWITCH_DEST_SHIFT,
    );
    regs::set_reg(
        gpif::WAVEFORM_SWITCH,
        gpif::WAVEFORM_SWITCH_SWITCH_NOW | gpif::WAVEFORM_SWITCH_WAVEFORM_SWITCH,
    );
}

/// Pause/stop the GPIF II state machine.
pub fn stop_sm() {
    regs::set_reg(gpif::WAVEFORM_CTRL_STAT, gpif::WAVEFORM_CTRL_STAT_PAUSE);
    delay_us(10);
    regs::write_reg(gpif::WAVEFORM_CTRL_STAT, 0);
}

/// Fully disable GPIF II and power down PIB (called before re-entering FPGA SPI config mode).
pub fn disable_gpif() {
    stop_sm();
    regs::write_reg(pib::INTR_MASK, 0);
    boot::vic_disable(vic::IRQ_GPIF_CORE);
    regs::write_reg(pib::INTR, !0u32);
    regs::write_reg(pib::POWER, 0);
    delay_us(10);
    regs::clear_reg(gctl::PIB_CORE_CLK, gctl::PIB_CORE_CLK_EN);
    GPIF_LOADED.store(false, Ordering::Release);
}

/// Initialize PIB (external 100 MHz FPGA `IFCLK`, DLL disabled per `b200_gpif_init`),
/// load the generated `gpif_table.rs` state machine, configure all 4 thread watermarks,
/// and start the GPIF II state machine.
pub fn init_gpif() {
    // PIB core clock = SYS_CLK / 2 (~201.6 MHz), matching CyU3PPibInit(clkDiv=2, SYS_CLK, dll=false)
    regs::write_reg(
        gctl::PIB_CORE_CLK,
        (1 << gctl::PIB_CORE_CLK_DIV_SHIFT) | (3 << gctl::PIB_CORE_CLK_SRC_SHIFT),
    );
    regs::set_reg(gctl::PIB_CORE_CLK, gctl::PIB_CORE_CLK_EN);
    delay_us(10);

    // Power-cycle PIB block
    regs::write_reg(pib::POWER, 0);
    delay_us(10);
    regs::write_reg(pib::POWER, pib::POWER_RESETN);
    let mut guard = 0u32;
    while (regs::read_reg(pib::POWER) & pib::POWER_ACTIVE) == 0 {
        guard += 1;
        if guard > 100_000 {
            break;
        }
    }

    // Disable PIB DLL for external synchronous IFCLK Slave FIFO mode
    regs::clear_reg(pib::DLL_CTRL, pib::DLL_CTRL_ENABLE);
    delay_us(2);

    // Invalidate all 256 waveform slots before loading
    regs::write_reg(gpif::CONFIG, 0x0000_0220);
    for i in 0..256usize {
        regs::write_reg(gpif::LEFT_WAVEFORM + i * 16 + 8, 0);
        regs::write_reg(gpif::RIGHT_WAVEFORM + i * 16 + 8, 0);
    }

    // Load waveform descriptors via position map
    for (state_idx, &wave_idx) in GPIF_WAVEDATA_POSITION.iter().enumerate() {
        let w = &GPIF_WAVEDATA[wave_idx as usize];
        let l_base = gpif::LEFT_WAVEFORM + state_idx * 16;
        let r_base = gpif::RIGHT_WAVEFORM + state_idx * 16;
        regs::write_reg(l_base, w.left[0]);
        regs::write_reg(l_base + 4, w.left[1]);
        regs::write_reg(l_base + 8, w.left[2]);
        regs::write_reg(r_base, w.right[0]);
        regs::write_reg(r_base + 4, w.right[1]);
        regs::write_reg(r_base + 8, w.right[2]);
    }

    // Load transition function LUTs
    for (i, &func) in GPIF_TRANSITION_FUNCTIONS.iter().enumerate() {
        regs::write_reg(gpif::FUNCTION + i * 4, func as u32);
    }

    // Load GPIF II configuration registers in reverse order so GPIF_CONFIG (index 0, ENABLE)
    // is written last
    for i in (0..GPIF_REG_VALUES.len()).rev() {
        regs::write_reg(gpif::CONFIG + i * 4, GPIF_REG_VALUES[i]);
    }

    // Configure thread watermarks matching b200_gpif_init():
    //   Thread 0 -> PIB socket 0 (TX Data), watermark 5, burst 1
    //   Thread 1 -> PIB socket 1 (RX Data), watermark 6, burst 1
    //   Thread 2 -> PIB socket 2 (CTRL),    watermark 5, burst 1
    //   Thread 3 -> PIB socket 3 (RESP),    watermark 6, burst 1
    configure_thread_socket(0, 0, 5, false, 1);
    configure_thread_socket(1, 1, 6, false, 1);
    configure_thread_socket(2, 2, 5, false, 1);
    configure_thread_socket(3, 3, 6, false, 1);

    // Enable PIB error interrupt handling
    boot::vic_set_vector(vic::IRQ_GPIF_CORE, boot::__fx3_irq_pib_core);
    regs::write_reg(pib::INTR, !0u32);
    regs::write_reg(pib::INTR_MASK, pib::INTR_GPIF_ERR | pib::INTR_PIB_ERR);
    boot::vic_enable(vic::IRQ_GPIF_CORE);

    GPIF_LOADED.store(true, Ordering::Release);

    // Start the GPIF II Slave FIFO state machine
    start_sm(STATE_RESET, ALPHA_RESET);
}

/// Reset FPGA, GPIF II state machine, all 4 AUTO DMA channels, and USB endpoints
/// matching `reset_gpif()` in `b200_main.c` (`B200_VREQ_GPIF_RESET` = `0x72`).
pub fn gpif_reset() {
    // Assert FPGA reset
    gpio::set(hal_gctl::GPIO_FPGA_RESET, true);

    // Stop GPIF SM
    if GPIF_LOADED.load(Ordering::Acquire) {
        stop_sm();
    }

    // Reset and re-arm all 4 AUTO DMA channels + flush USB endpoints
    if CHANNELS_ACTIVE.load(Ordering::Acquire) {
        start_dma_channels();
    }

    // Deassert FPGA reset and allow settling (10 ms)
    gpio::set(hal_gctl::GPIO_FPGA_RESET, false);
    delay_ms(10);

    if GPIF_LOADED.load(Ordering::Acquire) {
        start_sm(STATE_RESET, ALPHA_RESET);
    } else {
        init_gpif();
    }
}

/// PIB/GPIF core ISR invoked from `__fx3_irq_pib_core`.
#[unsafe(no_mangle)]
pub extern "C" fn fx3_isr_pib_core() {
    let req = regs::read_reg(pib::INTR) & regs::read_reg(pib::INTR_MASK);
    regs::write_reg(pib::INTR, req);

    if (req & (pib::INTR_GPIF_ERR | pib::INTR_PIB_ERR)) != 0 {
        let _err = regs::read_reg(pib::ERROR);
        PIB_ERROR_COUNT.fetch_add(1, Ordering::Relaxed);
    }

    if (req & pib::INTR_GPIF_INTERRUPT) != 0 {
        let g = regs::read_reg(gpif::INTR) & regs::read_reg(gpif::INTR_MASK);
        regs::write_reg(gpif::INTR, g);
    }

    boot::vic_ack();
}
