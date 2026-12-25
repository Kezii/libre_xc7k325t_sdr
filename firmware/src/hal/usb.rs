//! Custom `embassy_usb_driver` implementation for Cypress CYUSB3014 (FX3) UIB:
//! - USB 3.0 SuperSpeed (5 Gbps, 1024 B bulk, `bMaxBurst = 7` -> burst of 8, LPM U1/U2 disabled)
//! - USB 2.0 HighSpeed (480 Mbps, 512 B bulk) automatic fallback with transparent descriptor translation
//! - Interrupt-driven EP0 control DMA (up to 512 B in SS, 64 B in HS) via `AtomicWaker`
//! - Hardware AUTO-DMA endpoint configuration for B200 Slave FIFO EPs (`0x02`, `0x86`, `0x04`, `0x88`)
//! - General software-DMA Bulk/Interrupt endpoints so `embassy_usb::class::cdc_acm::CdcAcmClass`
//!   attaches cleanly under `--features cdc-debug`!

#![allow(dead_code)]

use core::cell::UnsafeCell;
use core::future::poll_fn;
use core::marker::PhantomData;
use core::task::Poll;

use embassy_sync::waitqueue::AtomicWaker;
use embassy_usb_driver::{
    Bus, Direction, Driver, Endpoint, EndpointAddress, EndpointAllocError, EndpointConfig,
    EndpointDisabledError, EndpointError, EndpointIn, EndpointInfo, EndpointOut, EndpointType,
    Event, Speed, Unsupported,
};
use portable_atomic::{AtomicU8, AtomicU16, AtomicU32, Ordering};

use crate::b200_logic::{translate_ss_config_desc_to_hs, translate_ss_device_desc_to_hs};
use crate::boot;
use crate::hal::{delay_ms, delay_us, gpif_dma};
use crate::regs::{self, dma, gctl, uib, vic};

// ---------------------------------------------------------------------------
// Static DMA buffers (32-byte aligned in `.dma_buffers`) and descriptors
// ---------------------------------------------------------------------------

const DESC_EP0: u16 = 1;
const DESC_SW_OUT_BASE: u16 = 32; // + ep_idx (1..15)
const DESC_SW_IN_BASE: u16 = 48;  // + ep_idx (1..15)

const EP0_DMA_CAP: usize = 512;
const SW_DMA_CAP: usize = 1024;
const NUM_SW_SLOTS: usize = 4; // Up to 4 concurrent software-DMA endpoints (CDC-ACM uses 3)

#[repr(C, align(32))]
struct UsbDmaBufs {
    ep0: [u8; EP0_DMA_CAP],
    sw_out: [[u8; SW_DMA_CAP]; NUM_SW_SLOTS],
    sw_in: [[u8; SW_DMA_CAP]; NUM_SW_SLOTS],
}

struct SyncUsbDmaBufs(UnsafeCell<UsbDmaBufs>);
unsafe impl Sync for SyncUsbDmaBufs {}

#[unsafe(link_section = ".dma_buffers")]
static USB_DMA_BUFS: SyncUsbDmaBufs = SyncUsbDmaBufs(UnsafeCell::new(UsbDmaBufs {
    ep0: [0; EP0_DMA_CAP],
    sw_out: [[0; SW_DMA_CAP]; NUM_SW_SLOTS],
    sw_in: [[0; SW_DMA_CAP]; NUM_SW_SLOTS],
}));

// ---------------------------------------------------------------------------
// Shared IRQ <-> Async State
// ---------------------------------------------------------------------------

const EVT_POWER_DETECTED: u32 = 1 << 0;
const EVT_POWER_REMOVED: u32 = 1 << 1;
const EVT_RESET_SS: u32 = 1 << 2;
const EVT_RESET_HS: u32 = 1 << 3;
const EVT_SUSPEND: u32 = 1 << 4;
const EVT_RESUME: u32 = 1 << 5;
const EVT_SETUP: u32 = 1 << 6;

const SPEED_NONE: u8 = 0;
const SPEED_HS: u8 = 2;
const SPEED_SS: u8 = 3;

static PENDING_EVENTS: AtomicU32 = AtomicU32::new(0);
static CURRENT_SPEED: AtomicU8 = AtomicU8::new(SPEED_NONE);
static SETUP_GEN: AtomicU32 = AtomicU32::new(0);
static SETUP_WORD0: AtomicU32 = AtomicU32::new(0);
static SETUP_WORD1: AtomicU32 = AtomicU32::new(0);

static EP_OUT_ENABLED_MASK: AtomicU16 = AtomicU16::new(0);
static EP_IN_ENABLED_MASK: AtomicU16 = AtomicU16::new(0);
static EP_OUT_STALLED_MASK: AtomicU16 = AtomicU16::new(0);
static EP_IN_STALLED_MASK: AtomicU16 = AtomicU16::new(0);

static DMA_OUT_DONE_MASK: AtomicU16 = AtomicU16::new(0);
static DMA_IN_DONE_MASK: AtomicU16 = AtomicU16::new(0);
static DMA_OUT_ERR_MASK: AtomicU16 = AtomicU16::new(0);
static DMA_IN_ERR_MASK: AtomicU16 = AtomicU16::new(0);

static BUS_WAKER: AtomicWaker = AtomicWaker::new();
static EP0_DMA_WAKER: AtomicWaker = AtomicWaker::new();
static EP_OUT_WAKERS: [AtomicWaker; 16] = [const { AtomicWaker::new() }; 16];
static EP_IN_WAKERS: [AtomicWaker; 16] = [const { AtomicWaker::new() }; 16];

/// Return current negotiated USB speed (`3` = SuperSpeed, `2` = HighSpeed, `1` = disconnected/other),
/// directly matching `B200_VREQ_GET_USB_SPEED` (`0x80`).
pub fn current_usb_speed_code() -> u8 {
    match CURRENT_SPEED.load(Ordering::Acquire) {
        SPEED_SS => 3,
        SPEED_HS => 2,
        _ => 1,
    }
}

/// Return maximum control request payload size for the current USB speed (512 in SS, 64 in HS).
pub fn current_vreq_max_size() -> usize {
    if CURRENT_SPEED.load(Ordering::Acquire) == SPEED_SS {
        512
    } else {
        64
    }
}

// ---------------------------------------------------------------------------
// FX3 Low-level PHY / Link / Endpoint Helpers (ported from fx3lafw/bsp/usb.c)
// ---------------------------------------------------------------------------

fn write_ss_phy_reg(phy_addr: u16, phy_val: u16) {
    if (regs::read_reg(uib::OTG_CTRL) & uib::OTG_CTRL_SSDEV_ENABLE) == 0 {
        return;
    }
    let addr = phy_addr as u32;
    let val = phy_val as u32;
    let poll_bit = |want_set: bool| {
        let mut g = 0u32;
        while ((regs::read_reg(uib::LNK_PHY_MPLL_STAT_RD) & (1 << 16)) != 0) != want_set {
            g += 1;
            if g > 100_000 {
                break;
            }
        }
    };

    regs::write_reg(uib::LNK_PHY_MPLL_CTRL, addr);
    regs::write_reg(uib::LNK_PHY_MPLL_CTRL, addr | (1 << 16));
    poll_bit(true);
    regs::write_reg(uib::LNK_PHY_MPLL_CTRL, addr);
    poll_bit(false);
    regs::write_reg(uib::LNK_PHY_MPLL_CTRL, val);
    regs::write_reg(uib::LNK_PHY_MPLL_CTRL, val | (1 << 17));
    poll_bit(true);
    regs::write_reg(uib::LNK_PHY_MPLL_CTRL, val);
    poll_bit(false);
    regs::write_reg(uib::LNK_PHY_MPLL_CTRL, val | (1 << 19));
    poll_bit(true);
    regs::write_reg(uib::LNK_PHY_MPLL_CTRL, val);
    poll_bit(false);
}

fn disable_lpm_u1_u2() {
    // Reject host U1/U2 requests (LXU) and disable autonomous U1/U2 entry for streaming stability
    regs::write_reg(
        uib::LNK_DEVICE_POWER_CONTROL,
        uib::LNK_PWR_NO_U1 | uib::LNK_PWR_NO_U2,
    );
}

fn connect_superspeed_isr() {
    // B200 tuned TX swing = 65, de-emphasis 3.5dB = 0x11 (matches b200_main.c)
    let tx_trim = (0x0B << 24)
        | (65u32 << uib::LNK_PHY_TX_SWING_FULL_SHIFT)
        | (0x11u32 << uib::LNK_PHY_TX_DEEMPH_3P5DB_SHIFT)
        | (0x11u32 << uib::LNK_PHY_TX_DEEMPH_6DB_SHIFT);
    regs::write_reg(uib::LNK_PHY_TX_TRIM, tx_trim);
    write_ss_phy_reg(0x1006, 0x0180);
    write_ss_phy_reg(0x1024, 0x0080);

    // Switch EPM clock to USB 3.0 mode
    regs::clear_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);
    regs::write_reg(
        gctl::UIB_CORE_CLK,
        (1 << gctl::UIB_CORE_CLK_PCLK_SRC_SHIFT) | (1 << gctl::UIB_CORE_CLK_EPMCLK_SRC_SHIFT),
    );
    regs::set_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);

    regs::write_reg(
        uib::LNK_PHY_CONF,
        uib::LNK_PHY_CONF_RX_TERM_EN
            | uib::LNK_PHY_CONF_RX_TERM_OVR_VAL
            | uib::LNK_PHY_CONF_RX_TERM_OVR
            | 1,
    );
    regs::set_reg(uib::OTG_CTRL, uib::OTG_CTRL_SSEPM_ENABLE);

    // Reset EPM mux
    regs::set_reg(
        uib::IEPM_CS,
        uib::IEPM_CS_EPM_MUX_RESET | uib::IEPM_CS_EPM_FLUSH,
    );
    delay_us(1);
    regs::clear_reg(
        uib::IEPM_CS,
        uib::IEPM_CS_EPM_MUX_RESET | uib::IEPM_CS_EPM_FLUSH,
    );
    delay_us(1);

    write_ss_phy_reg(0x0030, 0x00C0);
    write_ss_phy_reg(0x1010, 0x0080);

    // EP0 packet size = 512 bytes in SuperSpeed
    regs::write_reg(uib::EEPM_ENDPOINT, 512);
    regs::write_reg(uib::IEPM_ENDPOINT, 512);

    disable_lpm_u1_u2();
}

fn connect_highspeed_isr() {
    write_ss_phy_reg(0x1005, 0x0000);
    // Force LTSSM into SS.Disabled
    regs::write_reg(uib::LNK_LTSSM_STATE, uib::LNK_LTSSM_OVERRIDE_EN);

    // Switch EPM clock to USB 2.0 mode
    regs::clear_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);
    regs::write_reg(
        gctl::UIB_CORE_CLK,
        (2 << gctl::UIB_CORE_CLK_PCLK_SRC_SHIFT) | (2 << gctl::UIB_CORE_CLK_EPMCLK_SRC_SHIFT),
    );
    regs::set_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);

    // Disable SS PHY and remove SS Rx termination
    regs::clear_reg(uib::OTG_CTRL, uib::OTG_CTRL_SSDEV_ENABLE);
    delay_us(5);
    regs::clear_reg(uib::OTG_CTRL, uib::OTG_CTRL_SSEPM_ENABLE);

    regs::clear_reg(
        uib::INTR_MASK,
        uib::INTR_DEV_CTL_INT
            | uib::INTR_DEV_EP_INT
            | uib::INTR_LNK_INT
            | uib::INTR_PROT_INT
            | uib::INTR_PROT_EP_INT
            | uib::INTR_EPM_URUN,
    );

    regs::modify_reg(uib::LNK_PHY_CONF, 0xE000_0000, 0);
    regs::write_reg(uib::LNK_PHY_MPLL_STATUS, 0x0091_0410);

    // Power-cycle USB PHY blocks
    regs::clear_reg(gctl::CONTROL, gctl::CONTROL_USB_POWER_EN);
    delay_us(5);
    regs::set_reg(gctl::CONTROL, gctl::CONTROL_USB_POWER_EN);
    delay_us(10);

    // Clear USB 2.0 interrupts; disable USB 3.0 interrupts
    regs::write_reg(uib::DEV_CTRL_INTR, !0u32);
    regs::write_reg(uib::DEV_EP_INTR, !0u32);
    regs::write_reg(uib::OTG_INTR, !0u32);
    regs::write_reg(uib::LNK_INTR_MASK, 0);
    regs::write_reg(uib::LNK_INTR, !0u32);
    regs::write_reg(uib::PROT_INTR_MASK, 0);
    regs::write_reg(uib::PROT_INTR, !0u32);

    regs::set_reg(
        uib::INTR_MASK,
        uib::INTR_DEV_CTL_INT | uib::INTR_DEV_EP_INT | uib::INTR_EPM_URUN,
    );

    // EP0 packet size = 64 bytes in USB 2.0
    regs::write_reg(uib::EEPM_ENDPOINT, 64);
    regs::write_reg(uib::IEPM_ENDPOINT, 64);

    regs::write_reg(uib::EHCI_PORTSC, 1 << 22);
    regs::write_reg(uib::DEV_PWR_CS, uib::DEV_PWR_CS_NOSYNSOF | uib::DEV_PWR_CS_DISCON);

    // Enable USB 2.0 device PHY
    delay_us(2);
    regs::set_reg(uib::OTG_CTRL, uib::OTG_CTRL_DEV_ENABLE);
    delay_us(100);
    regs::write_reg(uib::PHY_CONF, 0x00D4_A480);
    regs::write_reg(uib::PHY_CLK_AND_TEST, 0xA000_0011);
    delay_us(80);

    regs::clear_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);
    regs::write_reg(
        gctl::UIB_CORE_CLK,
        (2 << gctl::UIB_CORE_CLK_PCLK_SRC_SHIFT) | (0 << gctl::UIB_CORE_CLK_EPMCLK_SRC_SHIFT),
    );
    regs::set_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);

    // Connect D+ pull-up
    regs::clear_reg(uib::DEV_PWR_CS, uib::DEV_PWR_CS_DISCON);
}

fn enable_ss_phy() {
    regs::write_reg(uib::OTG_INTR, !0u32);
    regs::write_reg(uib::LNK_INTR, !0u32);
    regs::write_reg(
        uib::LNK_INTR_MASK,
        uib::LNK_INTR_LTSSM_RESET
            | uib::LNK_INTR_LTSSM_DISCONNECT
            | uib::LNK_INTR_LTSSM_CONNECT
            | uib::LNK_INTR_LGO_U3
            | uib::LNK_INTR_LGO_U1
            | uib::LNK_INTR_LGO_U2
            | uib::LNK_INTR_LTSSM_STATE_CHG,
    );
    regs::write_reg(uib::PROT_EP_INTR_MASK, 0);
    regs::write_reg(uib::PROT_INTR, !0u32);
    regs::write_reg(
        uib::PROT_INTR_MASK,
        uib::PROT_INTR_STATUS_STAGE
            | uib::PROT_INTR_SUTOK_EV
            | uib::PROT_INTR_TIMEOUT_PORT_CFG
            | uib::PROT_INTR_TIMEOUT_PORT_CAP
            | uib::PROT_INTR_LMP_PORT_CFG
            | uib::PROT_INTR_LMP_PORT_CAP
            | uib::PROT_INTR_LMP_RCV,
    );
    regs::write_reg(uib::DEV_CTRL_INTR, !0u32);
    regs::write_reg(
        uib::DEV_CTRL_INTR_MASK,
        uib::DEV_CTRL_URESUME
            | uib::DEV_CTRL_SUDAV
            | uib::DEV_CTRL_HSGRANT
            | uib::DEV_CTRL_URESET
            | uib::DEV_CTRL_SUSP,
    );
    regs::write_reg(uib::DEV_EP_INTR, !0u32);
    regs::write_reg(uib::DEV_EP_INTR_MASK, 0);
    regs::write_reg(
        uib::INTR_MASK,
        uib::INTR_PROT_INT | uib::INTR_LNK_INT | uib::INTR_DEV_CTL_INT,
    );
    boot::vic_enable(vic::IRQ_USB_CORE);
    boot::vic_enable(vic::IRQ_USB_DMA);
    regs::set_reg(gctl::CONTROL, gctl::CONTROL_USB_POWER_EN);

    // Disable LPM U1/U2 autonomous transitions
    disable_lpm_u1_u2();

    // Undocumented FX3 SS PHY timing registers required by silicon (per fx3lafw)
    regs::write_reg(0xE003_309C, 10000);
    regs::write_reg(0xE003_3080, 10000);
    regs::write_reg(0xE003_3084, 0x00FA_004B);
    regs::write_reg(0xE003_30C4, 0x0000_0177);
    regs::write_reg(0xE003_3078, 0x58);
    regs::write_reg(uib::PROT_LMP_PORT_CAPABILITY_TIMER, 2312);
    regs::write_reg(uib::PROT_LMP_PORT_CONFIGURATION_TIMER, 2312);
    regs::set_reg(uib::LNK_COMPLIANCE_PATTERN_8, uib::LNK_CP8_LFPS);
    regs::write_reg(uib::LNK_PHY_CONF, uib::LNK_PHY_CONF_RX_TERM_OVR | 1);

    let saved_vic = regs::read_reg(vic::INT_ENABLE);
    regs::write_reg(vic::INT_CLEAR, !0u32);

    regs::clear_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);
    regs::write_reg(
        gctl::UIB_CORE_CLK,
        (2 << gctl::UIB_CORE_CLK_PCLK_SRC_SHIFT) | (2 << gctl::UIB_CORE_CLK_EPMCLK_SRC_SHIFT),
    );
    regs::set_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);

    regs::write_reg(uib::LNK_LTSSM_STATE, uib::LNK_LTSSM_OVERRIDE_EN);
    regs::set_reg(uib::OTG_CTRL, uib::OTG_CTRL_SSDEV_ENABLE);
    delay_us(100);

    regs::modify_reg(
        uib::LNK_CONF,
        uib::LNK_CONF_EPM_FIRST_DELAY_MASK,
        (15 << uib::LNK_CONF_EPM_FIRST_DELAY_SHIFT) | uib::LNK_CONF_LDN_DETECTION,
    );
    regs::write_reg(
        uib::LNK_PHY_MPLL_STATUS,
        uib::LNK_PHY_MPLL_REF_SSP_EN
            | (136 << uib::LNK_PHY_MPLL_SSC_REF_CLK_SEL_SHIFT)
            | uib::LNK_PHY_MPLL_SSC_EN
            | (3 << uib::LNK_PHY_MPLL_MULTIPLIER_SHIFT),
    );
    write_ss_phy_reg(0x0030, 0x00C0);
    regs::clear_reg(uib::LNK_LTSSM_STATE, uib::LNK_LTSSM_OVERRIDE_EN);
    regs::write_reg(
        uib::LNK_PHY_CONF,
        uib::LNK_PHY_CONF_RX_TERM_EN
            | uib::LNK_PHY_CONF_RX_TERM_OVR_VAL
            | uib::LNK_PHY_CONF_RX_TERM_OVR
            | 1,
    );
    delay_us(100);

    regs::write_reg(
        gctl::UIB_CORE_CLK,
        gctl::UIB_CORE_CLK_EN
            | (1 << gctl::UIB_CORE_CLK_PCLK_SRC_SHIFT)
            | (1 << gctl::UIB_CORE_CLK_EPMCLK_SRC_SHIFT),
    );
    regs::write_reg(vic::INT_ENABLE, saved_vic);
}

fn hw_usb_init() {
    // Select UIB bus clock
    regs::clear_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);
    regs::write_reg(
        gctl::UIB_CORE_CLK,
        (2 << gctl::UIB_CORE_CLK_PCLK_SRC_SHIFT) | (2 << gctl::UIB_CORE_CLK_EPMCLK_SRC_SHIFT),
    );
    regs::set_reg(gctl::UIB_CORE_CLK, gctl::UIB_CORE_CLK_EN);
    delay_us(5);

    regs::write_reg(
        gctl::CONTROL,
        gctl::CONTROL_HARD_RESET_N
            | gctl::CONTROL_CPU_RESET_N
            | gctl::CONTROL_BOOTROM_EN
            | (1 << 27)
            | gctl::CONTROL_MAIN_POWER_EN
            | gctl::CONTROL_MAIN_CLOCK_EN
            | gctl::CONTROL_WAKEUP_CPU_INT
            | gctl::CONTROL_WAKEUP_CLK
            | gctl::CONTROL_POR,
    );

    // Reset UIB block cleanly
    regs::clear_reg(uib::POWER, uib::POWER_RESETN);
    delay_us(50);
    regs::set_reg(uib::POWER, uib::POWER_RESETN);
    delay_us(100);
    let mut guard = 0u32;
    while (regs::read_reg(uib::POWER) & uib::POWER_ACTIVE) == 0 {
        delay_us(10);
        guard += 1;
        if guard > 1000 {
            break;
        }
    }

    // Ensure disconnected for 100 ms so host sees clean bootloader -> firmware re-enumeration
    regs::write_reg(uib::OTG_CTRL, 0);
    regs::write_reg(
        uib::PHY_CLK_AND_TEST,
        (1 << 31) | uib::PHY_CLK_SUSPEND_N | uib::PHY_CLK_VLOAD | uib::PHY_CLK_DATABUS16_8,
    );
    regs::set_reg(uib::DEV_PWR_CS, uib::DEV_PWR_CS_DISCON);
    regs::write_reg(gctl::WAKEUP_EN, 0);
    regs::write_reg(gctl::WAKEUP_POLARITY, 0);
    delay_ms(100);

    regs::write_reg(
        uib::LNK_PHY_CONF,
        uib::LNK_PHY_CONF_RX_TERM_EN
            | uib::LNK_PHY_CONF_RX_TERM_OVR_VAL
            | uib::LNK_PHY_CONF_RX_TERM_OVR
            | 1,
    );
    regs::write_reg(uib::LNK_ERROR_CONF, !0u32);
    regs::write_reg(uib::LNK_INTR, !0u32);
    regs::write_reg(uib::PROT_EP_INTR_MASK, 0);
    regs::write_reg(uib::PROT_INTR, !0u32);
    regs::write_reg(uib::PHY_CONF, 0x00D4_A480);
    regs::write_reg(uib::DEV_CTRL_INTR, !0u32);
    regs::write_reg(uib::DEV_EP_INTR, !0u32);
    regs::write_reg(uib::DEV_EP_INTR_MASK, 0);

    // Enable EP0 in USB 3.0 (Control = type 3) and USB 2.0 (Control = type 0, 64B)
    regs::write_reg(uib::PROT_EPO_CS1, uib::PROT_EP_CS1_VALID);
    regs::write_reg(uib::PROT_EPI_CS1, uib::PROT_EP_CS1_VALID);
    regs::write_reg(
        uib::PROT_EPO_CS2,
        (16 << uib::PROT_EP_CS2_ISOINPKS_SHIFT) | (3 << uib::PROT_EP_CS2_TYPE_SHIFT),
    );
    regs::write_reg(
        uib::PROT_EPI_CS2,
        (16 << uib::PROT_EP_CS2_ISOINPKS_SHIFT) | (3 << uib::PROT_EP_CS2_TYPE_SHIFT),
    );
    regs::write_reg(uib::DEV_EPI_CS, uib::DEV_EP_VALID | 64);
    regs::write_reg(uib::DEV_EPO_CS, uib::DEV_EP_VALID | 64);
    regs::write_reg(uib::EEPM_ENDPOINT, 64);
    regs::write_reg(uib::IEPM_ENDPOINT, 64);

    // Invalidate all non-EP0 endpoints
    for i in 1..16usize {
        regs::clear_reg(uib::DEV_EPO_CS + (i << 2), uib::DEV_EP_VALID);
        regs::write_reg(uib::PROT_EPO_CS1 + (i << 2), 0);
        regs::clear_reg(uib::DEV_EPI_CS + (i << 2), uib::DEV_EP_VALID);
        regs::write_reg(uib::PROT_EPI_CS1 + (i << 2), 0);
    }

    regs::write_reg(uib::INTR_MASK, 0);

    // Register VIC vectors
    boot::vic_set_vector(vic::IRQ_USB_CORE, boot::__fx3_irq_usb_core);
    boot::vic_set_vector(vic::IRQ_USB_DMA, boot::__fx3_irq_usb_dma);
    boot::vic_set_vector(vic::IRQ_GCTL_POWER, boot::__fx3_irq_gctl_power);

    // Enable VBUS monitoring and bring up SuperSpeed PHY if VBUS is present
    regs::write_reg(gctl::IOPOWER_INTR, !0u32);
    regs::write_reg(gctl::IOPOWER_INTR_MASK, gctl::IOPOWER_INTR_VBUS);
    boot::vic_enable(vic::IRQ_GCTL_POWER);

    if (regs::read_reg(gctl::IOPOWER) & gctl::IOPOWER_VBUS) != 0 {
        enable_ss_phy();
    }
}

fn hw_usb_disable() {
    boot::vic_disable(vic::IRQ_USB_CORE);
    boot::vic_disable(vic::IRQ_USB_DMA);
    regs::write_reg(uib::INTR_MASK, 0);
    regs::clear_reg(uib::OTG_CTRL, uib::OTG_CTRL_SSDEV_ENABLE | uib::OTG_CTRL_SSEPM_ENABLE);
    regs::set_reg(uib::DEV_PWR_CS, uib::DEV_PWR_CS_DISCON);
    EP_OUT_ENABLED_MASK.store(0, Ordering::Release);
    EP_IN_ENABLED_MASK.store(0, Ordering::Release);
}

fn ep0_clear_busy(is_ss: bool) {
    if is_ss {
        regs::clear_reg(uib::PROT_EPI_CS1, uib::PROT_EP_CS1_STALL);
        regs::clear_reg(uib::PROT_EPO_CS1, uib::PROT_EP_CS1_STALL);
        delay_us(1);
        regs::set_reg(uib::PROT_CS, uib::PROT_CS_SETUP_CLR_BUSY);
    } else {
        regs::clear_reg(uib::DEV_EPI_CS, uib::DEV_EP_STALL);
        regs::clear_reg(uib::DEV_EPO_CS, uib::DEV_EP_STALL);
        delay_us(1);
        regs::set_reg(uib::DEV_CS, uib::DEV_CS_SETUP_CLR_BUSY);
    }
}

fn ep0_stall(is_ss: bool) {
    if is_ss {
        regs::set_reg(uib::PROT_EPI_CS1, uib::PROT_EP_CS1_STALL);
        regs::set_reg(uib::PROT_EPO_CS1, uib::PROT_EP_CS1_STALL);
        delay_us(1);
        regs::set_reg(uib::PROT_CS, uib::PROT_CS_SETUP_CLR_BUSY);
    } else {
        regs::set_reg(uib::DEV_EPI_CS, uib::DEV_EP_STALL);
        regs::set_reg(uib::DEV_EPO_CS, uib::DEV_EP_STALL);
        delay_us(1);
        regs::set_reg(uib::DEV_CS, uib::DEV_CS_SETUP_CLR_BUSY);
    }
}

/// Arm a single-descriptor CPU-to-USB IN DMA transfer on `uib_sck(ep)` with IRQ notification.
fn arm_dma_in(ep: usize, dscr_idx: u16, buf_addr: u32, len: u16) {
    let sck = dma::uib_sck(ep);
    gpif_dma::abort_socket(sck);

    let sync = dma::DSCR_SYNC_EN_PROD_INT
        | dma::DSCR_SYNC_EN_PROD_EVENT
        | (0x3F << dma::DSCR_SYNC_PROD_IP_SHIFT)
        | dma::DSCR_SYNC_EN_CONS_INT
        | dma::DSCR_SYNC_EN_CONS_EVENT
        | (dma::sck_ip(sck) << dma::DSCR_SYNC_CONS_IP_SHIFT)
        | (dma::sck_num(sck) << dma::DSCR_SYNC_CONS_SCK_SHIFT);

    let mut buf_sz = ((len as u32) + 15) & dma::DSCR_SIZE_BUFFER_SIZE_MASK;
    if buf_sz == 0 {
        buf_sz = 1 << dma::DSCR_SIZE_BUFFER_SIZE_SHIFT;
    }
    let size = ((len as u32) << dma::DSCR_SIZE_BYTE_COUNT_SHIFT)
        | buf_sz
        | dma::DSCR_SIZE_BUFFER_OCCUPIED
        | dma::DSCR_SIZE_EOP;

    let dscr_ptr = dma::dscr_addr(dscr_idx) as *mut dma::DmaDescriptor;
    unsafe {
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_buffer, buf_addr);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_sync, sync);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_chain, 0xFFFF_FFFF);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_size, size);
    }
    boot::clean_dcache_line(dscr_ptr as usize);
    boot::clean_dcache_range(buf_addr as usize, len as usize);

    DMA_IN_DONE_MASK.fetch_and(!(1u16 << ep), Ordering::SeqCst);
    DMA_IN_ERR_MASK.fetch_and(!(1u16 << ep), Ordering::SeqCst);

    let status = dma::SCK_STATUS_SUSP_TRANS
        | dma::SCK_STATUS_EN_CONS_EVENTS
        | dma::SCK_STATUS_EN_PROD_EVENTS
        | dma::SCK_STATUS_TRUNCATE
        | dma::SCK_STATUS_UNIT;
    regs::write_reg(sck + dma::SCK_STATUS, status);
    regs::write_reg(sck + dma::SCK_INTR, !0u32);
    regs::write_reg(
        sck + dma::SCK_INTR_MASK,
        dma::SCK_INTR_CONSUME_EVENT | dma::SCK_INTR_ERROR,
    );
    regs::write_reg(sck + dma::SCK_DSCR, dscr_idx as u32);
    regs::write_reg(sck + dma::SCK_SIZE, 1);
    regs::write_reg(sck + dma::SCK_COUNT, 0);
    regs::set_reg(sck + dma::SCK_STATUS, dma::SCK_STATUS_GO_ENABLE);
}

/// Arm a single-descriptor USB-to-CPU OUT DMA transfer on `uibin_sck(ep)` with IRQ notification.
fn arm_dma_out(ep: usize, dscr_idx: u16, buf_addr: u32, max_len: u16) {
    let sck = dma::uibin_sck(ep);
    gpif_dma::abort_socket(sck);

    let sync = dma::DSCR_SYNC_EN_PROD_INT
        | dma::DSCR_SYNC_EN_PROD_EVENT
        | (dma::sck_ip(sck) << dma::DSCR_SYNC_PROD_IP_SHIFT)
        | (dma::sck_num(sck) << dma::DSCR_SYNC_PROD_SCK_SHIFT)
        | dma::DSCR_SYNC_EN_CONS_INT
        | dma::DSCR_SYNC_EN_CONS_EVENT
        | (0x3F << dma::DSCR_SYNC_CONS_IP_SHIFT);

    let mut buf_sz = ((max_len as u32) + 15) & dma::DSCR_SIZE_BUFFER_SIZE_MASK;
    if buf_sz == 0 {
        buf_sz = 1 << dma::DSCR_SIZE_BUFFER_SIZE_SHIFT;
    }

    let dscr_ptr = dma::dscr_addr(dscr_idx) as *mut dma::DmaDescriptor;
    unsafe {
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_buffer, buf_addr);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_sync, sync);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_chain, 0xFFFF_FFFF);
        core::ptr::write_volatile(&raw mut (*dscr_ptr).dscr_size, buf_sz);
    }
    boot::clean_dcache_line(dscr_ptr as usize);
    boot::invalidate_dcache_range(buf_addr as usize, max_len as usize);

    DMA_OUT_DONE_MASK.fetch_and(!(1u16 << ep), Ordering::SeqCst);
    DMA_OUT_ERR_MASK.fetch_and(!(1u16 << ep), Ordering::SeqCst);

    let status = dma::SCK_STATUS_SUSP_TRANS
        | dma::SCK_STATUS_EN_CONS_EVENTS
        | dma::SCK_STATUS_EN_PROD_EVENTS
        | dma::SCK_STATUS_TRUNCATE
        | dma::SCK_STATUS_UNIT;
    regs::write_reg(sck + dma::SCK_STATUS, status);
    regs::write_reg(sck + dma::SCK_INTR, !0u32);
    regs::write_reg(
        sck + dma::SCK_INTR_MASK,
        dma::SCK_INTR_PRODUCE_EVENT | dma::SCK_INTR_ERROR,
    );
    regs::write_reg(sck + dma::SCK_DSCR, dscr_idx as u32);
    regs::write_reg(sck + dma::SCK_SIZE, 1);
    regs::write_reg(sck + dma::SCK_COUNT, 0);
    regs::set_reg(sck + dma::SCK_STATUS, dma::SCK_STATUS_GO_ENABLE);
}

fn dscr_received_bytes(dscr_idx: u16) -> usize {
    let dscr_ptr = dma::dscr_addr(dscr_idx) as *const dma::DmaDescriptor;
    boot::invalidate_dcache_line(dscr_ptr as usize);
    let sz = unsafe { core::ptr::read_volatile(&raw const (*dscr_ptr).dscr_size) };
    ((sz >> dma::DSCR_SIZE_BYTE_COUNT_SHIFT) & 0xFFFF) as usize
}

// ---------------------------------------------------------------------------
// Interrupt Service Routines (invoked from `boot.rs` ARM IRQ trampolines)
// ---------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn fx3_isr_usb_core() {
    let req = regs::read_reg(uib::INTR) & regs::read_reg(uib::INTR_MASK);
    regs::write_reg(uib::INTR, req);

    // 1. USB 3.0 Protocol Layer
    if (req & uib::INTR_PROT_INT) != 0 {
        let prot_req = regs::read_reg(uib::PROT_INTR) & regs::read_reg(uib::PROT_INTR_MASK);
        regs::write_reg(uib::PROT_INTR, prot_req);

        if (prot_req & uib::PROT_INTR_LMP_PORT_CFG) != 0 {
            regs::write_reg(uib::PROT_LMP_PORT_CONFIGURATION_TIMER, 0x8000_8000);
            regs::write_reg(uib::PROT_INTR, uib::PROT_INTR_TIMEOUT_PORT_CFG);
        }
        if (prot_req & uib::PROT_INTR_LMP_PORT_CAP) != 0 {
            regs::write_reg(uib::PROT_LMP_PORT_CAPABILITY_TIMER, 0x8000_8000);
            regs::write_reg(uib::PROT_INTR, uib::PROT_INTR_TIMEOUT_PORT_CAP);
        }
        if (prot_req & uib::PROT_INTR_SUTOK_EV) != 0 {
            regs::write_reg(uib::PROT_EPO_CS1, uib::PROT_EP_CS1_VALID);
            regs::write_reg(uib::PROT_EPI_CS1, uib::PROT_EP_CS1_VALID);
            gpif_dma::abort_socket(dma::uib_sck(0));
            gpif_dma::abort_socket(dma::uibin_sck(0));
            regs::set_reg(uib::EEPM_ENDPOINT, uib::EEPM_EP_SOCKET_FLUSH);
            delay_us(5);
            regs::clear_reg(uib::EEPM_ENDPOINT, uib::EEPM_EP_SOCKET_FLUSH);

            let w0 = regs::read_reg(uib::PROT_SETUP_DAT0);
            let w1 = regs::read_reg(uib::PROT_SETUP_DAT1);
            SETUP_WORD0.store(w0, Ordering::Release);
            SETUP_WORD1.store(w1, Ordering::Release);
            SETUP_GEN.fetch_add(1, Ordering::SeqCst);
            CURRENT_SPEED.store(SPEED_SS, Ordering::Release);
            PENDING_EVENTS.fetch_or(EVT_SETUP, Ordering::Release);
            EP0_DMA_WAKER.wake();
            BUS_WAKER.wake();
        }
    }

    // 2. USB 3.0 Link Layer (LTSSM)
    if (req & uib::INTR_LNK_INT) != 0 {
        let lnk_req = regs::read_reg(uib::LNK_INTR) & regs::read_reg(uib::LNK_INTR_MASK);
        regs::write_reg(uib::LNK_INTR, lnk_req);

        if (lnk_req & (uib::LNK_INTR_LGO_U1 | uib::LNK_INTR_LGO_U2)) != 0 {
            // Actively reject U1/U2 entry
            disable_lpm_u1_u2();
            regs::set_reg(uib::LNK_DEVICE_POWER_CONTROL, uib::LNK_PWR_TX_LXU);
        }
        if (lnk_req & uib::LNK_INTR_LTSSM_CONNECT) != 0 {
            connect_superspeed_isr();
            CURRENT_SPEED.store(SPEED_SS, Ordering::Release);
            EP_OUT_ENABLED_MASK.store(0, Ordering::Release);
            EP_IN_ENABLED_MASK.store(0, Ordering::Release);
            PENDING_EVENTS.fetch_or(EVT_RESET_SS, Ordering::Release);
            EP0_DMA_WAKER.wake();
            BUS_WAKER.wake();
        }
        if (lnk_req & uib::LNK_INTR_LTSSM_RESET) != 0 {
            CURRENT_SPEED.store(SPEED_SS, Ordering::Release);
            EP_OUT_ENABLED_MASK.store(0, Ordering::Release);
            EP_IN_ENABLED_MASK.store(0, Ordering::Release);
            PENDING_EVENTS.fetch_or(EVT_RESET_SS, Ordering::Release);
            EP0_DMA_WAKER.wake();
            BUS_WAKER.wake();
        }
        if (lnk_req & uib::LNK_INTR_LTSSM_DISCONNECT) != 0 {
            // SuperSpeed training failed or unplugged -> fall back to USB 2.0 HighSpeed
            connect_highspeed_isr();
        }
        if (lnk_req & uib::LNK_INTR_LGO_U3) != 0 {
            PENDING_EVENTS.fetch_or(EVT_SUSPEND, Ordering::Release);
            EP0_DMA_WAKER.wake();
            BUS_WAKER.wake();
        }
    }

    // 3. USB 2.0 Device Controller
    if (req & uib::INTR_DEV_CTL_INT) != 0 {
        let dev_req = regs::read_reg(uib::DEV_CTRL_INTR) & regs::read_reg(uib::DEV_CTRL_INTR_MASK);
        regs::write_reg(uib::DEV_CTRL_INTR, dev_req);

        if (dev_req & uib::DEV_CTRL_URESET) != 0 {
            CURRENT_SPEED.store(SPEED_HS, Ordering::Release);
            EP_OUT_ENABLED_MASK.store(0, Ordering::Release);
            EP_IN_ENABLED_MASK.store(0, Ordering::Release);
            PENDING_EVENTS.fetch_or(EVT_RESET_HS, Ordering::Release);
            EP0_DMA_WAKER.wake();
            BUS_WAKER.wake();
        }
        if (dev_req & uib::DEV_CTRL_HSGRANT) != 0 {
            CURRENT_SPEED.store(SPEED_HS, Ordering::Release);
            PENDING_EVENTS.fetch_or(EVT_RESET_HS, Ordering::Release);
            BUS_WAKER.wake();
        }
        if (dev_req & uib::DEV_CTRL_SUSP) != 0 {
            PENDING_EVENTS.fetch_or(EVT_SUSPEND, Ordering::Release);
            EP0_DMA_WAKER.wake();
            BUS_WAKER.wake();
        }
        if (dev_req & uib::DEV_CTRL_URESUME) != 0 {
            PENDING_EVENTS.fetch_or(EVT_RESUME, Ordering::Release);
            BUS_WAKER.wake();
        }
        if (dev_req & uib::DEV_CTRL_SUDAV) != 0 {
            regs::write_reg(uib::DEV_EPO_CS, uib::DEV_EP_VALID | 64);
            regs::write_reg(uib::DEV_EPI_CS, uib::DEV_EP_VALID | 64);
            gpif_dma::abort_socket(dma::uib_sck(0));
            gpif_dma::abort_socket(dma::uibin_sck(0));
            regs::set_reg(uib::EEPM_ENDPOINT, uib::EEPM_EP_SOCKET_FLUSH);
            delay_us(5);
            regs::clear_reg(uib::EEPM_ENDPOINT, uib::EEPM_EP_SOCKET_FLUSH);

            let w0 = regs::read_reg(uib::DEV_SETUPDAT0);
            let w1 = regs::read_reg(uib::DEV_SETUPDAT1);
            SETUP_WORD0.store(w0, Ordering::Release);
            SETUP_WORD1.store(w1, Ordering::Release);
            SETUP_GEN.fetch_add(1, Ordering::SeqCst);
            CURRENT_SPEED.store(SPEED_HS, Ordering::Release);
            PENDING_EVENTS.fetch_or(EVT_SETUP, Ordering::Release);
            EP0_DMA_WAKER.wake();
            BUS_WAKER.wake();
        }
    }

    boot::vic_ack();
}

#[unsafe(no_mangle)]
pub extern "C" fn fx3_isr_usb_dma() {
    // Check UIB Egress (IN endpoints 0..15)
    let in_mask = regs::read_reg(dma::UIB_DMA_GLOBL) & 0xFFFF;
    let mut m = in_mask;
    while m != 0 {
        let ep = m.trailing_zeros() as usize;
        m &= m - 1;
        let sck = dma::uib_sck(ep);
        let intr = regs::read_reg(sck + dma::SCK_INTR) & regs::read_reg(sck + dma::SCK_INTR_MASK);
        regs::write_reg(sck + dma::SCK_INTR, intr);
        if (intr & dma::SCK_INTR_ERROR) != 0 {
            DMA_IN_ERR_MASK.fetch_or(1u16 << ep, Ordering::Release);
        }
        if (intr & (dma::SCK_INTR_CONSUME_EVENT | dma::SCK_INTR_ERROR)) != 0 {
            DMA_IN_DONE_MASK.fetch_or(1u16 << ep, Ordering::Release);
            if ep == 0 {
                EP0_DMA_WAKER.wake();
            } else {
                EP_IN_WAKERS[ep].wake();
            }
        }
    }

    // Check UIBIN Ingress (OUT endpoints 0..15)
    let out_mask = regs::read_reg(dma::UIBIN_DMA_GLOBL) & 0xFFFF;
    let mut m = out_mask;
    while m != 0 {
        let ep = m.trailing_zeros() as usize;
        m &= m - 1;
        let sck = dma::uibin_sck(ep);
        let intr = regs::read_reg(sck + dma::SCK_INTR) & regs::read_reg(sck + dma::SCK_INTR_MASK);
        regs::write_reg(sck + dma::SCK_INTR, intr);
        if (intr & dma::SCK_INTR_ERROR) != 0 {
            DMA_OUT_ERR_MASK.fetch_or(1u16 << ep, Ordering::Release);
        }
        if (intr & (dma::SCK_INTR_PRODUCE_EVENT | dma::SCK_INTR_ERROR)) != 0 {
            DMA_OUT_DONE_MASK.fetch_or(1u16 << ep, Ordering::Release);
            if ep == 0 {
                EP0_DMA_WAKER.wake();
            } else {
                EP_OUT_WAKERS[ep].wake();
            }
        }
    }

    boot::vic_ack();
}

#[unsafe(no_mangle)]
pub extern "C" fn fx3_isr_gctl_power() {
    let req = regs::read_reg(gctl::IOPOWER_INTR) & regs::read_reg(gctl::IOPOWER_INTR_MASK);
    regs::write_reg(gctl::IOPOWER_INTR, req);

    if (req & gctl::IOPOWER_INTR_VBUS) != 0 {
        if (regs::read_reg(gctl::IOPOWER) & gctl::IOPOWER_VBUS) != 0 {
            PENDING_EVENTS.fetch_or(EVT_POWER_DETECTED, Ordering::Release);
        } else {
            PENDING_EVENTS.fetch_or(EVT_POWER_REMOVED, Ordering::Release);
        }
        EP0_DMA_WAKER.wake();
        BUS_WAKER.wake();
    }

    boot::vic_ack();
}

// ---------------------------------------------------------------------------
// Endpoint Allocation & Driver Trait
// ---------------------------------------------------------------------------

#[derive(Copy, Clone)]
struct EpAllocEntry {
    allocated: bool,
    ep_type: EndpointType,
    max_packet_size: u16,
    max_burst: u8,
    sw_slot: Option<usize>,
}

impl EpAllocEntry {
    const fn empty() -> Self {
        Self {
            allocated: false,
            ep_type: EndpointType::Bulk,
            max_packet_size: 0,
            max_burst: 0,
            sw_slot: None,
        }
    }
}

/// Cypress FX3 USB 3.0 / 2.0 `embassy_usb_driver::Driver`.
pub struct Fx3UsbDriver<'d> {
    out_eps: [EpAllocEntry; 16],
    in_eps: [EpAllocEntry; 16],
    next_sw_out_slot: usize,
    next_sw_in_slot: usize,
    _marker: PhantomData<&'d ()>,
}

impl<'d> Fx3UsbDriver<'d> {
    pub fn new() -> Self {
        Self {
            out_eps: [EpAllocEntry::empty(); 16],
            in_eps: [EpAllocEntry::empty(); 16],
            next_sw_out_slot: 0,
            next_sw_in_slot: 0,
            _marker: PhantomData,
        }
    }

    fn is_reserved_b200_ep(idx: usize, dir: Direction) -> bool {
        matches!(
            (idx, dir),
            (2, Direction::Out)
                | (4, Direction::Out)
                | (6, Direction::In)
                | (8, Direction::In)
        )
    }

    fn pick_ep(&self, dir: Direction, requested: Option<EndpointAddress>) -> Result<usize, EndpointAllocError> {
        let table = match dir {
            Direction::Out => &self.out_eps,
            Direction::In => &self.in_eps,
        };
        if let Some(addr) = requested {
            if addr.direction() != dir {
                return Err(EndpointAllocError);
            }
            let idx = addr.index();
            if idx == 0 || idx >= 16 || table[idx].allocated {
                return Err(EndpointAllocError);
            }
            return Ok(idx);
        }
        // Dynamic allocation (e.g. CDC-ACM): skip B200's fixed Slave FIFO endpoint numbers
        for idx in 1..16usize {
            if !table[idx].allocated && !Self::is_reserved_b200_ep(idx, dir) {
                return Ok(idx);
            }
        }
        Err(EndpointAllocError)
    }
}

impl<'d> Driver<'d> for Fx3UsbDriver<'d> {
    type EndpointOut = Fx3EndpointOut<'d>;
    type EndpointIn = Fx3EndpointIn<'d>;
    type Bus = Fx3Bus<'d>;

    fn max_speed(&self) -> Speed {
        Speed::Super
    }

    fn alloc_endpoint_out(
        &mut self,
        config: &EndpointConfig,
    ) -> Result<Self::EndpointOut, EndpointAllocError> {
        let idx = self.pick_ep(Direction::Out, config.addr)?;
        let sw_slot = if Self::is_reserved_b200_ep(idx, Direction::Out) {
            None
        } else {
            if self.next_sw_out_slot >= NUM_SW_SLOTS {
                return Err(EndpointAllocError);
            }
            let s = self.next_sw_out_slot;
            self.next_sw_out_slot += 1;
            Some(s)
        };

        let burst = config.max_burst.min(15);
        self.out_eps[idx] = EpAllocEntry {
            allocated: true,
            ep_type: config.ep_type,
            max_packet_size: config.max_packet_size,
            max_burst: burst,
            sw_slot,
        };

        let mut info = EndpointInfo::new(
            EndpointAddress::from_parts(idx, Direction::Out),
            config.ep_type,
            config.max_packet_size,
            config.interval,
        );
        info.max_burst = burst;
        Ok(Fx3EndpointOut {
            info,
            sw_slot,
            _marker: PhantomData,
        })
    }

    fn alloc_endpoint_in(
        &mut self,
        config: &EndpointConfig,
    ) -> Result<Self::EndpointIn, EndpointAllocError> {
        let idx = self.pick_ep(Direction::In, config.addr)?;
        let sw_slot = if Self::is_reserved_b200_ep(idx, Direction::In) {
            None
        } else {
            if self.next_sw_in_slot >= NUM_SW_SLOTS {
                return Err(EndpointAllocError);
            }
            let s = self.next_sw_in_slot;
            self.next_sw_in_slot += 1;
            Some(s)
        };

        let burst = config.max_burst.min(15);
        self.in_eps[idx] = EpAllocEntry {
            allocated: true,
            ep_type: config.ep_type,
            max_packet_size: config.max_packet_size,
            max_burst: burst,
            sw_slot,
        };

        let mut info = EndpointInfo::new(
            EndpointAddress::from_parts(idx, Direction::In),
            config.ep_type,
            config.max_packet_size,
            config.interval,
        );
        info.max_burst = burst;
        Ok(Fx3EndpointIn {
            info,
            sw_slot,
            _marker: PhantomData,
        })
    }

    fn start(self, _control_max_packet_size: u16) -> Self::Bus {
        Fx3Bus {
            out_eps: self.out_eps,
            in_eps: self.in_eps,
            power_reported: false,
            last_setup: [0; 8],
            active_setup_gen: 0,
            busy_cleared_for_setup: false,
            _marker: PhantomData,
        }
    }
}

// ---------------------------------------------------------------------------
// Bus Implementation (Control Pipe + Bus Events + Endpoint Configuration)
// ---------------------------------------------------------------------------

pub struct Fx3Bus<'d> {
    out_eps: [EpAllocEntry; 16],
    in_eps: [EpAllocEntry; 16],
    power_reported: bool,
    last_setup: [u8; 8],
    active_setup_gen: u32,
    busy_cleared_for_setup: bool,
    _marker: PhantomData<&'d ()>,
}

impl<'d> Fx3Bus<'d> {
    fn is_superspeed(&self) -> bool {
        CURRENT_SPEED.load(Ordering::Acquire) == SPEED_SS
    }

    fn control_aborted(&self) -> bool {
        let pend = PENDING_EVENTS.load(Ordering::Acquire);
        if (pend & (EVT_POWER_REMOVED | EVT_RESET_SS | EVT_RESET_HS | EVT_SUSPEND | EVT_SETUP)) != 0
        {
            return true;
        }
        SETUP_GEN.load(Ordering::Acquire) != self.active_setup_gen
    }

    fn configure_hw_endpoint(&self, addr: EndpointAddress, enabled: bool) {
        let idx = addr.index();
        if idx == 0 || idx >= 16 {
            return;
        }
        let is_in = addr.is_in();
        let entry = if is_in {
            self.in_eps[idx]
        } else {
            self.out_eps[idx]
        };
        let is_ss = self.is_superspeed();

        // FX3 USB 3.0 type encoding: 0=Iso, 1=Int, 2=Bulk, 3=Control
        let ss_type: u32 = match entry.ep_type {
            EndpointType::Isochronous => 0,
            EndpointType::Interrupt => 1,
            EndpointType::Bulk => 2,
            EndpointType::Control => 3,
        };
        // FX3 USB 2.0 type encoding: 0=Ctrl, 1=Iso, 2=Bulk, 3=Int
        let hs_type: u32 = match entry.ep_type {
            EndpointType::Control => 0,
            EndpointType::Isochronous => 1,
            EndpointType::Bulk => 2,
            EndpointType::Interrupt => 3,
        };

        let active_mps: u32 = if is_ss {
            entry.max_packet_size as u32
        } else if entry.ep_type == EndpointType::Bulk {
            512
        } else {
            (entry.max_packet_size as u32).min(64)
        };

        let reg_off = idx << 2;
        if is_in {
            if enabled {
                regs::write_reg(uib::PROT_EPI_CS1 + reg_off, uib::PROT_EP_CS1_VALID);
                regs::write_reg(
                    uib::PROT_EPI_CS2 + reg_off,
                    ((entry.max_burst as u32) << uib::PROT_EP_CS2_MAXBURST_SHIFT)
                        | (16 << uib::PROT_EP_CS2_ISOINPKS_SHIFT)
                        | (ss_type << uib::PROT_EP_CS2_TYPE_SHIFT),
                );
                regs::write_reg(
                    uib::DEV_EPI_CS + reg_off,
                    uib::DEV_EP_VALID
                        | (hs_type << uib::DEV_EP_TYPE_SHIFT)
                        | (active_mps & 0x3FF),
                );
                regs::write_reg(
                    uib::EEPM_ENDPOINT + reg_off,
                    active_mps & uib::EEPM_EP_PACKET_SIZE_MASK,
                );
                EP_IN_STALLED_MASK.fetch_and(!(1u16 << idx), Ordering::Release);
                EP_IN_ENABLED_MASK.fetch_or(1u16 << idx, Ordering::Release);
            } else {
                regs::write_reg(uib::PROT_EPI_CS1 + reg_off, 0);
                regs::clear_reg(uib::DEV_EPI_CS + reg_off, uib::DEV_EP_VALID);
                EP_IN_ENABLED_MASK.fetch_and(!(1u16 << idx), Ordering::Release);
            }
            EP_IN_WAKERS[idx].wake();
        } else {
            if enabled {
                regs::write_reg(uib::PROT_EPO_CS1 + reg_off, uib::PROT_EP_CS1_VALID);
                regs::write_reg(
                    uib::PROT_EPO_CS2 + reg_off,
                    ((entry.max_burst as u32) << uib::PROT_EP_CS2_MAXBURST_SHIFT)
                        | (16 << uib::PROT_EP_CS2_ISOINPKS_SHIFT)
                        | (ss_type << uib::PROT_EP_CS2_TYPE_SHIFT),
                );
                regs::write_reg(
                    uib::DEV_EPO_CS + reg_off,
                    uib::DEV_EP_VALID
                        | (hs_type << uib::DEV_EP_TYPE_SHIFT)
                        | (active_mps & 0x3FF),
                );
                regs::write_reg(
                    uib::IEPM_ENDPOINT + reg_off,
                    active_mps & uib::IEPM_EP_PACKET_SIZE_MASK,
                );
                EP_OUT_STALLED_MASK.fetch_and(!(1u16 << idx), Ordering::Release);
                EP_OUT_ENABLED_MASK.fetch_or(1u16 << idx, Ordering::Release);
            } else {
                regs::write_reg(uib::PROT_EPO_CS1 + reg_off, 0);
                regs::clear_reg(uib::DEV_EPO_CS + reg_off, uib::DEV_EP_VALID);
                EP_OUT_ENABLED_MASK.fetch_and(!(1u16 << idx), Ordering::Release);
            }
            EP_OUT_WAKERS[idx].wake();
        }
    }

    async fn send_ep0_bytes(&mut self, payload: &[u8], needs_zlp: bool) -> Result<(), EndpointDisabledError> {
        let is_ss = self.is_superspeed();
        let max_pkt = self.control_max_packet_size();

        // Program USB 2.0 EP0 transfer count register
        regs::write_reg(uib::DEV_EPI_XFER_CNT, payload.len() as u32);

        let buf_ptr = unsafe { (&raw mut (*USB_DMA_BUFS.0.get()).ep0) as *mut u8 };
        let mut offset = 0usize;

        while offset < payload.len() || (payload.is_empty() && offset == 0) {
            if self.control_aborted() {
                gpif_dma::abort_socket(dma::uib_sck(0));
                return Err(EndpointDisabledError);
            }
            let chunk_len = (payload.len() - offset).min(EP0_DMA_CAP);
            if chunk_len > 0 {
                unsafe {
                    core::ptr::copy_nonoverlapping(payload.as_ptr().add(offset), buf_ptr, chunk_len);
                }
            }

            arm_dma_in(0, DESC_EP0, buf_ptr as u32, chunk_len as u16);

            if !self.busy_cleared_for_setup {
                ep0_clear_busy(is_ss);
                self.busy_cleared_for_setup = true;
            }

            let res = poll_fn(|cx| {
                EP0_DMA_WAKER.register(cx.waker());
                if self.control_aborted() {
                    return Poll::Ready(Err(EndpointDisabledError));
                }
                if (DMA_IN_DONE_MASK.load(Ordering::Acquire) & 1) != 0 {
                    DMA_IN_DONE_MASK.fetch_and(!1, Ordering::AcqRel);
                    return Poll::Ready(Ok(()));
                }
                Poll::Pending
            })
            .await;

            if res.is_err() {
                gpif_dma::abort_socket(dma::uib_sck(0));
                return Err(EndpointDisabledError);
            }

            offset += chunk_len;
            if payload.is_empty() {
                break;
            }
        }

        if needs_zlp && !payload.is_empty() && (payload.len() % max_pkt) == 0 {
            if self.control_aborted() {
                return Err(EndpointDisabledError);
            }
            regs::set_reg(uib::EEPM_ENDPOINT, uib::EEPM_EP_ZLP);
        }

        Ok(())
    }
}

impl<'d> Bus for Fx3Bus<'d> {
    async fn enable(&mut self) {
        hw_usb_init();
    }

    async fn disable(&mut self) {
        hw_usb_disable();
    }

    async fn poll(&mut self) -> Event {
        // Trigger initial PowerDetected so `embassy-usb` calls `enable().await`
        if !self.power_reported {
            self.power_reported = true;
            if (regs::read_reg(gctl::IOPOWER) & gctl::IOPOWER_VBUS) != 0 {
                return Event::PowerDetected;
            }
        }

        poll_fn(|cx| {
            BUS_WAKER.register(cx.waker());
            let pend = PENDING_EVENTS.load(Ordering::Acquire);
            if pend == 0 {
                return Poll::Pending;
            }

            // Priority order: bus events before SETUP (per embassy-usb-driver contract)
            if (pend & EVT_POWER_REMOVED) != 0 {
                PENDING_EVENTS.fetch_and(!EVT_POWER_REMOVED, Ordering::AcqRel);
                return Poll::Ready(Event::PowerRemoved);
            }
            if (pend & EVT_POWER_DETECTED) != 0 {
                PENDING_EVENTS.fetch_and(!EVT_POWER_DETECTED, Ordering::AcqRel);
                return Poll::Ready(Event::PowerDetected);
            }
            if (pend & EVT_RESET_SS) != 0 {
                PENDING_EVENTS.fetch_and(!(EVT_RESET_SS | EVT_SETUP), Ordering::AcqRel);
                return Poll::Ready(Event::Reset(Speed::Super));
            }
            if (pend & EVT_RESET_HS) != 0 {
                PENDING_EVENTS.fetch_and(!(EVT_RESET_HS | EVT_SETUP), Ordering::AcqRel);
                return Poll::Ready(Event::Reset(Speed::High));
            }
            if (pend & EVT_SUSPEND) != 0 {
                PENDING_EVENTS.fetch_and(!EVT_SUSPEND, Ordering::AcqRel);
                return Poll::Ready(Event::Suspend);
            }
            if (pend & EVT_RESUME) != 0 {
                PENDING_EVENTS.fetch_and(!EVT_RESUME, Ordering::AcqRel);
                return Poll::Ready(Event::Resume);
            }
            if (pend & EVT_SETUP) != 0 {
                PENDING_EVENTS.fetch_and(!EVT_SETUP, Ordering::AcqRel);
                let w0 = SETUP_WORD0.load(Ordering::Acquire).to_le_bytes();
                let w1 = SETUP_WORD1.load(Ordering::Acquire).to_le_bytes();
                let mut pkt = [0u8; 8];
                pkt[0..4].copy_from_slice(&w0);
                pkt[4..8].copy_from_slice(&w1);
                self.last_setup = pkt;
                self.active_setup_gen = SETUP_GEN.load(Ordering::Acquire);
                self.busy_cleared_for_setup = false;
                return Poll::Ready(Event::Setup(pkt));
            }

            Poll::Pending
        })
        .await
    }

    fn control_max_packet_size(&self) -> usize {
        if self.is_superspeed() {
            512
        } else {
            64
        }
    }

    async fn control_data_out(&mut self, buf: &mut [u8]) -> Result<usize, EndpointError> {
        if buf.is_empty() {
            return Ok(0);
        }
        if buf.len() > EP0_DMA_CAP {
            return Err(EndpointError::BufferOverflow);
        }
        if self.control_aborted() {
            return Err(EndpointError::Disabled);
        }

        let is_ss = self.is_superspeed();
        regs::write_reg(uib::DEV_EPO_XFER_CNT, buf.len() as u32);

        let buf_ptr = unsafe { (&raw mut (*USB_DMA_BUFS.0.get()).ep0) as *mut u8 };
        arm_dma_out(0, DESC_EP0, buf_ptr as u32, buf.len() as u16);

        if !self.busy_cleared_for_setup {
            ep0_clear_busy(is_ss);
            self.busy_cleared_for_setup = true;
        }

        let res = poll_fn(|cx| {
            EP0_DMA_WAKER.register(cx.waker());
            if self.control_aborted() {
                return Poll::Ready(Err(EndpointError::Disabled));
            }
            if (DMA_OUT_DONE_MASK.load(Ordering::Acquire) & 1) != 0 {
                DMA_OUT_DONE_MASK.fetch_and(!1, Ordering::AcqRel);
                return Poll::Ready(Ok(()));
            }
            Poll::Pending
        })
        .await;

        if let Err(e) = res {
            gpif_dma::abort_socket(dma::uibin_sck(0));
            return Err(e);
        }

        let n = dscr_received_bytes(DESC_EP0).min(buf.len());
        boot::invalidate_dcache_range(buf_ptr as usize, n);
        unsafe {
            core::ptr::copy_nonoverlapping(buf_ptr, buf.as_mut_ptr(), n);
        }
        Ok(n)
    }

    async fn control_data_in(
        &mut self,
        data: &[u8],
        needs_zlp: bool,
    ) -> Result<(), EndpointDisabledError> {
        // Transparent USB 2.0 HighSpeed descriptor fallback when connected at HS:
        // `embassy-usb` builds SuperSpeed descriptors when `max_speed() == Speed::Super`;
        // translate DEVICE / CONFIGURATION descriptors on the fly for USB 2.0 hosts.
        if !self.is_superspeed()
            && self.last_setup[0] == 0x80
            && self.last_setup[1] == 0x06
        {
            let desc_type = self.last_setup[3];
            let req_len = u16::from_le_bytes([self.last_setup[6], self.last_setup[7]]) as usize;
            if desc_type == 0x01 && data.len() == 18 {
                let mut hs_dev = [0u8; 18];
                if translate_ss_device_desc_to_hs(data, &mut hs_dev) {
                    let len = hs_dev.len().min(req_len);
                    return self.send_ep0_bytes(&hs_dev[..len], needs_zlp).await;
                }
            } else if desc_type == 0x02 && data.len() >= 9 {
                let mut hs_cfg = [0u8; 256];
                if let Some(full_len) = translate_ss_config_desc_to_hs(data, &mut hs_cfg) {
                    let len = full_len.min(req_len);
                    let hs_zlp = len != req_len && (len % 64) == 0;
                    return self.send_ep0_bytes(&hs_cfg[..len], hs_zlp).await;
                }
            }
        }

        self.send_ep0_bytes(data, needs_zlp).await
    }

    async fn control_accept(&mut self) {
        if self.control_aborted() {
            return;
        }
        if !self.busy_cleared_for_setup {
            ep0_clear_busy(self.is_superspeed());
            self.busy_cleared_for_setup = true;
        }
    }

    async fn control_reject(&mut self) {
        if self.control_aborted() {
            return;
        }
        ep0_stall(self.is_superspeed());
        self.busy_cleared_for_setup = true;
    }

    async fn control_accept_set_address(&mut self, addr: u8) {
        // FX3 handles SET_ADDRESS in hardware, but update register & accept if ever delivered
        if self.is_superspeed() {
            regs::modify_reg(uib::PROT_CS, uib::PROT_CS_DEVICEADDR_MASK, (addr as u32) & 0x7F);
        } else {
            regs::modify_reg(
                uib::DEV_CS,
                uib::DEV_CS_DEVICEADDR_MASK,
                ((addr as u32) & 0x7F) << uib::DEV_CS_DEVICEADDR_SHIFT,
            );
        }
        self.control_accept().await;
    }

    async fn endpoint_set_enabled(&mut self, ep_addr: EndpointAddress, enabled: bool) {
        self.configure_hw_endpoint(ep_addr, enabled);
    }

    fn endpoint_is_enabled(&mut self, ep_addr: EndpointAddress) -> bool {
        let idx = ep_addr.index();
        if idx >= 16 {
            return false;
        }
        let mask = if ep_addr.is_in() {
            EP_IN_ENABLED_MASK.load(Ordering::Acquire)
        } else {
            EP_OUT_ENABLED_MASK.load(Ordering::Acquire)
        };
        (mask & (1u16 << idx)) != 0
    }

    async fn endpoint_set_stalled(&mut self, ep_addr: EndpointAddress, stalled: bool) {
        let idx = ep_addr.index();
        if idx == 0 || idx >= 16 {
            return;
        }
        let reg_off = idx << 2;
        if ep_addr.is_in() {
            if stalled {
                regs::set_reg(uib::PROT_EPI_CS1 + reg_off, uib::PROT_EP_CS1_STALL);
                regs::set_reg(uib::DEV_EPI_CS + reg_off, uib::DEV_EP_STALL);
                EP_IN_STALLED_MASK.fetch_or(1u16 << idx, Ordering::Release);
            } else {
                // Clear STALL, reset sequence number (SS) & data toggle (HS), flush EPM
                regs::clear_reg(uib::PROT_EPI_CS1 + reg_off, uib::PROT_EP_CS1_STALL);
                regs::set_reg(uib::PROT_EPI_CS1 + reg_off, uib::PROT_EP_CS1_EP_RESET);
                delay_us(1);
                regs::clear_reg(uib::PROT_EPI_CS1 + reg_off, uib::PROT_EP_CS1_EP_RESET);
                regs::write_reg(
                    uib::PROT_SEQ_NUM,
                    uib::PROT_SEQ_VALID | uib::PROT_SEQ_COMMAND | uib::PROT_SEQ_DIR_IN | (idx as u32),
                );
                regs::clear_reg(uib::DEV_EPI_CS + reg_off, uib::DEV_EP_STALL);
                regs::write_reg(
                    uib::DEV_TOGGLE,
                    uib::DEV_TOGGLE_VALID | uib::DEV_TOGGLE_R | uib::DEV_TOGGLE_IO | (idx as u32),
                );
                EP_IN_STALLED_MASK.fetch_and(!(1u16 << idx), Ordering::Release);
                // Reset B200 Slave FIFO AUTO DMA channel if applicable
                gpif_dma::reset_endpoint_channel(u8::from(ep_addr));
            }
        } else if stalled {
            regs::set_reg(uib::PROT_EPO_CS1 + reg_off, uib::PROT_EP_CS1_STALL);
            regs::set_reg(uib::DEV_EPO_CS + reg_off, uib::DEV_EP_STALL);
            EP_OUT_STALLED_MASK.fetch_or(1u16 << idx, Ordering::Release);
        } else {
            regs::clear_reg(uib::PROT_EPO_CS1 + reg_off, uib::PROT_EP_CS1_STALL);
            regs::set_reg(uib::PROT_EPO_CS1 + reg_off, uib::PROT_EP_CS1_EP_RESET);
            delay_us(1);
            regs::clear_reg(uib::PROT_EPO_CS1 + reg_off, uib::PROT_EP_CS1_EP_RESET);
            regs::write_reg(
                uib::PROT_SEQ_NUM,
                uib::PROT_SEQ_VALID | uib::PROT_SEQ_COMMAND | (idx as u32),
            );
            regs::clear_reg(uib::DEV_EPO_CS + reg_off, uib::DEV_EP_STALL);
            regs::write_reg(
                uib::DEV_TOGGLE,
                uib::DEV_TOGGLE_VALID | uib::DEV_TOGGLE_R | (idx as u32),
            );
            EP_OUT_STALLED_MASK.fetch_and(!(1u16 << idx), Ordering::Release);
            gpif_dma::reset_endpoint_channel(u8::from(ep_addr));
        }
    }

    fn endpoint_is_stalled(&mut self, ep_addr: EndpointAddress) -> bool {
        let idx = ep_addr.index();
        if idx >= 16 {
            return false;
        }
        let mask = if ep_addr.is_in() {
            EP_IN_STALLED_MASK.load(Ordering::Acquire)
        } else {
            EP_OUT_STALLED_MASK.load(Ordering::Acquire)
        };
        (mask & (1u16 << idx)) != 0
    }

    async fn remote_wakeup(&mut self) -> Result<(), Unsupported> {
        Err(Unsupported)
    }
}

// ---------------------------------------------------------------------------
// Endpoint / EndpointOut / EndpointIn Implementations (for CDC-ACM & SW EPs)
// ---------------------------------------------------------------------------

pub struct Fx3EndpointOut<'d> {
    info: EndpointInfo,
    sw_slot: Option<usize>,
    _marker: PhantomData<&'d ()>,
}

impl<'d> Endpoint for Fx3EndpointOut<'d> {
    fn info(&self) -> EndpointInfo {
        let mut info = self.info;
        if CURRENT_SPEED.load(Ordering::Acquire) == SPEED_HS && info.ep_type == EndpointType::Bulk {
            info.max_packet_size = 512;
            info.max_burst = 0;
        }
        info
    }

    async fn wait_enabled(&mut self) {
        let idx = self.info.addr.index();
        poll_fn(|cx| {
            EP_OUT_WAKERS[idx].register(cx.waker());
            if (EP_OUT_ENABLED_MASK.load(Ordering::Acquire) & (1u16 << idx)) != 0 {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }

    fn is_enabled(&self) -> bool {
        let idx = self.info.addr.index();
        (EP_OUT_ENABLED_MASK.load(Ordering::Acquire) & (1u16 << idx)) != 0
    }

    async fn set_stalled(&mut self, stalled: bool) {
        let idx = self.info.addr.index();
        let reg_off = idx << 2;
        if stalled {
            regs::set_reg(uib::PROT_EPO_CS1 + reg_off, uib::PROT_EP_CS1_STALL);
            regs::set_reg(uib::DEV_EPO_CS + reg_off, uib::DEV_EP_STALL);
            EP_OUT_STALLED_MASK.fetch_or(1u16 << idx, Ordering::Release);
        } else {
            regs::clear_reg(uib::PROT_EPO_CS1 + reg_off, uib::PROT_EP_CS1_STALL);
            regs::clear_reg(uib::DEV_EPO_CS + reg_off, uib::DEV_EP_STALL);
            EP_OUT_STALLED_MASK.fetch_and(!(1u16 << idx), Ordering::Release);
        }
    }

    fn is_stalled(&self) -> bool {
        let idx = self.info.addr.index();
        (EP_OUT_STALLED_MASK.load(Ordering::Acquire) & (1u16 << idx)) != 0
    }
}

impl<'d> EndpointOut for Fx3EndpointOut<'d> {
    async fn read_transfer(&mut self, buf: &mut [u8]) -> Result<usize, EndpointError> {
        let idx = self.info.addr.index();
        let Some(slot) = self.sw_slot else {
            return Err(EndpointError::Disabled);
        };
        if !self.is_enabled() {
            return Err(EndpointError::Disabled);
        }
        let max_pkt = self.info().max_packet_size as usize;
        if buf.len() < max_pkt {
            return Err(EndpointError::BufferOverflow);
        }

        let dscr = DESC_SW_OUT_BASE + (idx as u16);
        let dma_ptr = unsafe { (&raw mut (*USB_DMA_BUFS.0.get()).sw_out[slot]) as *mut u8 };
        let req_len = buf.len().min(SW_DMA_CAP);

        regs::write_reg(uib::DEV_EPO_XFER_CNT + (idx << 2), req_len as u32);
        arm_dma_out(idx, dscr, dma_ptr as u32, req_len as u16);

        let res = poll_fn(|cx| {
            EP_OUT_WAKERS[idx].register(cx.waker());
            if !self.is_enabled() {
                return Poll::Ready(Err(EndpointError::Disabled));
            }
            if (DMA_OUT_DONE_MASK.load(Ordering::Acquire) & (1u16 << idx)) != 0 {
                DMA_OUT_DONE_MASK.fetch_and(!(1u16 << idx), Ordering::AcqRel);
                return Poll::Ready(Ok(()));
            }
            Poll::Pending
        })
        .await;

        if let Err(e) = res {
            gpif_dma::abort_socket(dma::uibin_sck(idx));
            return Err(e);
        }

        let n = dscr_received_bytes(dscr);
        if n > buf.len() {
            return Err(EndpointError::BufferOverflow);
        }
        boot::invalidate_dcache_range(dma_ptr as usize, n);
        unsafe {
            core::ptr::copy_nonoverlapping(dma_ptr, buf.as_mut_ptr(), n);
        }
        Ok(n)
    }
}

pub struct Fx3EndpointIn<'d> {
    info: EndpointInfo,
    sw_slot: Option<usize>,
    _marker: PhantomData<&'d ()>,
}

impl<'d> Endpoint for Fx3EndpointIn<'d> {
    fn info(&self) -> EndpointInfo {
        let mut info = self.info;
        if CURRENT_SPEED.load(Ordering::Acquire) == SPEED_HS && info.ep_type == EndpointType::Bulk {
            info.max_packet_size = 512;
            info.max_burst = 0;
        }
        info
    }

    async fn wait_enabled(&mut self) {
        let idx = self.info.addr.index();
        poll_fn(|cx| {
            EP_IN_WAKERS[idx].register(cx.waker());
            if (EP_IN_ENABLED_MASK.load(Ordering::Acquire) & (1u16 << idx)) != 0 {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }

    fn is_enabled(&self) -> bool {
        let idx = self.info.addr.index();
        (EP_IN_ENABLED_MASK.load(Ordering::Acquire) & (1u16 << idx)) != 0
    }

    async fn set_stalled(&mut self, stalled: bool) {
        let idx = self.info.addr.index();
        let reg_off = idx << 2;
        if stalled {
            regs::set_reg(uib::PROT_EPI_CS1 + reg_off, uib::PROT_EP_CS1_STALL);
            regs::set_reg(uib::DEV_EPI_CS + reg_off, uib::DEV_EP_STALL);
            EP_IN_STALLED_MASK.fetch_or(1u16 << idx, Ordering::Release);
        } else {
            regs::clear_reg(uib::PROT_EPI_CS1 + reg_off, uib::PROT_EP_CS1_STALL);
            regs::clear_reg(uib::DEV_EPI_CS + reg_off, uib::DEV_EP_STALL);
            EP_IN_STALLED_MASK.fetch_and(!(1u16 << idx), Ordering::Release);
        }
    }

    fn is_stalled(&self) -> bool {
        let idx = self.info.addr.index();
        (EP_IN_STALLED_MASK.load(Ordering::Acquire) & (1u16 << idx)) != 0
    }
}

impl<'d> EndpointIn for Fx3EndpointIn<'d> {
    async fn write_transfer(&mut self, buf: &[u8], needs_zlp: bool) -> Result<(), EndpointError> {
        let idx = self.info.addr.index();
        let Some(slot) = self.sw_slot else {
            return Err(EndpointError::Disabled);
        };
        if !self.is_enabled() {
            return Err(EndpointError::Disabled);
        }

        let max_pkt = self.info().max_packet_size as usize;
        let dscr = DESC_SW_IN_BASE + (idx as u16);
        let dma_ptr = unsafe { (&raw mut (*USB_DMA_BUFS.0.get()).sw_in[slot]) as *mut u8 };

        let mut offset = 0usize;
        while offset < buf.len() || (buf.is_empty() && offset == 0) {
            if !self.is_enabled() {
                return Err(EndpointError::Disabled);
            }
            let chunk = (buf.len() - offset).min(SW_DMA_CAP);
            if chunk > 0 {
                unsafe {
                    core::ptr::copy_nonoverlapping(buf.as_ptr().add(offset), dma_ptr, chunk);
                }
            }
            regs::write_reg(uib::DEV_EPI_XFER_CNT + (idx << 2), chunk as u32);
            arm_dma_in(idx, dscr, dma_ptr as u32, chunk as u16);

            let res = poll_fn(|cx| {
                EP_IN_WAKERS[idx].register(cx.waker());
                if !self.is_enabled() {
                    return Poll::Ready(Err(EndpointError::Disabled));
                }
                if (DMA_IN_DONE_MASK.load(Ordering::Acquire) & (1u16 << idx)) != 0 {
                    DMA_IN_DONE_MASK.fetch_and(!(1u16 << idx), Ordering::AcqRel);
                    return Poll::Ready(Ok(()));
                }
                Poll::Pending
            })
            .await;

            if let Err(e) = res {
                gpif_dma::abort_socket(dma::uib_sck(idx));
                return Err(e);
            }

            offset += chunk;
            if buf.is_empty() {
                break;
            }
        }

        if needs_zlp && !buf.is_empty() && (buf.len() % max_pkt) == 0 {
            regs::set_reg(uib::EEPM_ENDPOINT + (idx << 2), uib::EEPM_EP_ZLP);
        }

        Ok(())
    }
}
