//! Pure Rust volatile MMIO register definitions for Cypress CYUSB3014 (FX3).
//!
//! Register addresses and bitfields ported from MIT-licensed `fx3lafw/rdb/*.h`
//! and the Cypress EZ-USB FX3 Technical Reference Manual.

#![allow(dead_code)]

use core::ptr::{read_volatile, write_volatile};

#[inline(always)]
pub fn read_reg(addr: usize) -> u32 {
    // SAFETY: Caller passes valid FX3 MMIO register address.
    unsafe { read_volatile(addr as *const u32) }
}

#[inline(always)]
pub fn write_reg(addr: usize, val: u32) {
    // SAFETY: Caller passes valid FX3 MMIO register address.
    unsafe { write_volatile(addr as *mut u32, val) }
}

#[inline(always)]
pub fn set_reg(addr: usize, mask: u32) {
    write_reg(addr, read_reg(addr) | mask);
}

#[inline(always)]
pub fn clear_reg(addr: usize, mask: u32) {
    write_reg(addr, read_reg(addr) & !mask);
}

#[inline(always)]
pub fn modify_reg(addr: usize, clear_mask: u32, set_mask: u32) {
    write_reg(addr, (read_reg(addr) & !clear_mask) | set_mask);
}

/// Global Control (GCTL) registers (`0xE005_0000`).
pub mod gctl {
    pub const CONTROL: usize = 0xE005_0000;
    pub const WAKEUP_EN: usize = 0xE005_0004;
    pub const WAKEUP_POLARITY: usize = 0xE005_0008;
    pub const WAKEUP_EVENT: usize = 0xE005_000C;
    pub const FREEZE: usize = 0xE005_0010;
    pub const WATCHDOG_CS: usize = 0xE005_0014;
    pub const WATCHDOG_TIMER0: usize = 0xE005_0018;
    pub const WATCHDOG_TIMER1: usize = 0xE005_001C;
    pub const IOMATRIX: usize = 0xE005_1008;
    pub const GPIO_SIMPLE0: usize = 0xE005_100C;
    pub const GPIO_SIMPLE1: usize = 0xE005_1010;
    pub const GPIO_COMPLEX0: usize = 0xE005_1014;
    pub const GPIO_COMPLEX1: usize = 0xE005_1018;
    pub const DS: usize = 0xE005_101C;
    pub const WPU_CFG0: usize = 0xE005_1020;
    pub const WPU_CFG1: usize = 0xE005_1024;
    pub const WPD_CFG0: usize = 0xE005_1028;
    pub const WPD_CFG1: usize = 0xE005_102C;
    pub const IOPOWER: usize = 0xE005_1030;
    pub const IOPOWER_INTR: usize = 0xE005_1034;
    pub const IOPOWER_INTR_MASK: usize = 0xE005_1038;
    pub const SW_INT: usize = 0xE005_104C;
    pub const PLL_CFG: usize = 0xE005_2000;
    pub const CPU_CLK_CFG: usize = 0xE005_2004;
    pub const UIB_CORE_CLK: usize = 0xE005_2008;
    pub const PIB_CORE_CLK: usize = 0xE005_200C;
    pub const GPIO_FAST_CLK: usize = 0xE005_2018;
    pub const GPIO_SLOW_CLK: usize = 0xE005_201C;
    pub const I2C_CORE_CLK: usize = 0xE005_2020;
    pub const UART_CORE_CLK: usize = 0xE005_2024;
    pub const SPI_CORE_CLK: usize = 0xE005_202C;

    pub const CONTROL_HARD_RESET_N: u32 = 1 << 31;
    pub const CONTROL_CPU_RESET_N: u32 = 1 << 30;
    pub const CONTROL_BOOTROM_EN: u32 = 1 << 28;
    pub const CONTROL_MAIN_POWER_EN: u32 = 1 << 26;
    pub const CONTROL_MAIN_CLOCK_EN: u32 = 1 << 25;
    pub const CONTROL_USB_POWER_EN: u32 = 1 << 21;
    pub const CONTROL_WAKEUP_CPU_INT: u32 = 1 << 12;
    pub const CONTROL_WAKEUP_CLK: u32 = 1 << 4;
    pub const CONTROL_POR: u32 = 1 << 0;

    pub const IOMATRIX_S1CFG_SHIFT: u32 = 8;
    pub const IOMATRIX_S1CFG_MASK: u32 = 0x7 << 8;
    pub const IOMATRIX_S0CFG: u32 = 1 << 4;

    pub const ALTFUNC_GPIO: u32 = 0;
    pub const ALTFUNC_GPIO_UART: u32 = 1;
    pub const ALTFUNC_GPIO_SPI: u32 = 2;
    pub const ALTFUNC_GPIO_I2S: u32 = 3;
    pub const ALTFUNC_UART_SPI_I2S: u32 = 4;
    pub const ALTFUNC_GPIF32BIT_UART_I2S: u32 = 5;

    pub const DS_PDS_SHIFT: u32 = 0;
    pub const DS_PDS_MASK: u32 = 0x3 << 0;
    pub const DS_PDS_G_SHIFT: u32 = 10;
    pub const DS_PDS_G_MASK: u32 = 0x3 << 10;

    pub const IOPOWER_VBUS: u32 = 1 << 10;
    pub const IOPOWER_INTR_VBUS: u32 = 1 << 10;

    pub const PLL_CFG_PLL_LOCK: u32 = 1 << 19;
    pub const PLL_CFG_FSLC_SHIFT: u32 = 16;
    pub const PLL_CFG_FSLC_MASK: u32 = 0x7 << 16;
    pub const PLL_CFG_FBDIV_SHIFT: u32 = 0;
    pub const PLL_CFG_FBDIV_MASK: u32 = 0x3F << 0;

    pub const CPU_CLK_MMIO_DIV_SHIFT: u32 = 12;
    pub const CPU_CLK_DMA_DIV_SHIFT: u32 = 8;
    pub const CPU_CLK_SRC_SHIFT: u32 = 4;
    pub const CPU_CLK_CPU_DIV_SHIFT: u32 = 0;

    pub const UIB_CORE_CLK_EN: u32 = 1 << 31;
    pub const UIB_CORE_CLK_PCLK_SRC_SHIFT: u32 = 2;
    pub const UIB_CORE_CLK_EPMCLK_SRC_SHIFT: u32 = 0;

    pub const PIB_CORE_CLK_EN: u32 = 1 << 31;
    pub const PIB_CORE_CLK_SRC_SHIFT: u32 = 11;
    pub const PIB_CORE_CLK_HALFDIV: u32 = 1 << 10;
    pub const PIB_CORE_CLK_DIV_SHIFT: u32 = 0;

    pub const GPIO_FAST_CLK_EN: u32 = 1 << 31;
    pub const GPIO_FAST_CLK_SIMPLE_SHIFT: u32 = 7;
    pub const GPIO_FAST_CLK_SRC_SHIFT: u32 = 5;
    pub const GPIO_FAST_CLK_HALFDIV: u32 = 1 << 4;
    pub const GPIO_FAST_CLK_DIV_SHIFT: u32 = 0;

    pub const GPIO_SLOW_CLK_EN: u32 = 1 << 31;
    pub const GPIO_SLOW_CLK_DIV_SHIFT: u32 = 0;

    pub const I2C_CORE_CLK_EN: u32 = 1 << 31;
    pub const I2C_CORE_CLK_SRC_SHIFT: u32 = 13;
    pub const I2C_CORE_CLK_HALFDIV: u32 = 1 << 12;
    pub const I2C_CORE_CLK_DIV_SHIFT: u32 = 0;

    pub const SPI_CORE_CLK_EN: u32 = 1 << 31;
    pub const SPI_CORE_CLK_SRC_SHIFT: u32 = 17;
    pub const SPI_CORE_CLK_HALFDIV: u32 = 1 << 16;
    pub const SPI_CORE_CLK_DIV_SHIFT: u32 = 0;
}

/// Vectored Interrupt Controller (VIC, PL192-compatible, `0xFFFF_F000`).
pub mod vic {
    pub const IRQ_STATUS: usize = 0xFFFF_F000;
    pub const FIQ_STATUS: usize = 0xFFFF_F004;
    pub const RAW_STATUS: usize = 0xFFFF_F008;
    pub const INT_SELECT: usize = 0xFFFF_F00C;
    pub const INT_ENABLE: usize = 0xFFFF_F010;
    pub const INT_CLEAR: usize = 0xFFFF_F014;
    pub const PRIORITY_MASK: usize = 0xFFFF_F024;
    pub const VEC_ADDRESS: usize = 0xFFFF_F100;
    pub const VECT_PRIORITY: usize = 0xFFFF_F200;
    pub const ADDRESS: usize = 0xFFFF_FF00;

    pub const IRQ_GCTL_CORE: u32 = 0;
    pub const IRQ_SW_INTR: u32 = 1;
    pub const IRQ_WATCHDOG_TIMER: u32 = 4;
    pub const IRQ_GPIF_DMA: u32 = 6;
    pub const IRQ_GPIF_CORE: u32 = 7;
    pub const IRQ_USB_DMA: u32 = 8;
    pub const IRQ_USB_CORE: u32 = 9;
    pub const IRQ_I2C_CORE: u32 = 15;
    pub const IRQ_SPI_CORE: u32 = 17;
    pub const IRQ_UART_CORE: u32 = 18;
    pub const IRQ_GPIO_CORE: u32 = 19;
    pub const IRQ_PERIPH_DMA: u32 = 20;
    pub const IRQ_GCTL_POWER: u32 = 21;
}

/// Low Performance Peripherals (LPP) block (`0xE000_7F00`).
pub mod lpp {
    pub const ID: usize = 0xE000_7F00;
    pub const POWER: usize = 0xE000_7F04;
    pub const POWER_RESETN: u32 = 1 << 31;
    pub const POWER_ACTIVE: u32 = 1 << 0;
}

/// GPIO block (`0xE000_1000`).
pub mod gpio {
    pub const PIN_STATUS: usize = 0xE000_1000;
    pub const SIMPLE: usize = 0xE000_1100;
    pub const INVALUE0: usize = 0xE000_13D0;
    pub const INVALUE1: usize = 0xE000_13D4;
    pub const INTR0: usize = 0xE000_13E0;
    pub const INTR1: usize = 0xE000_13E4;
    pub const INTR: usize = 0xE000_13E8;
    pub const ID: usize = 0xE000_13F0;
    pub const POWER: usize = 0xE000_13F4;

    pub const SIMPLE_ENABLE: u32 = 1 << 31;
    pub const SIMPLE_INTR: u32 = 1 << 27;
    pub const SIMPLE_INTRMODE_SHIFT: u32 = 24;
    pub const SIMPLE_INTRMODE_MASK: u32 = 0x7 << 24;
    pub const SIMPLE_INPUT_EN: u32 = 1 << 6;
    pub const SIMPLE_DRIVE_HI_EN: u32 = 1 << 5;
    pub const SIMPLE_DRIVE_LO_EN: u32 = 1 << 4;
    pub const SIMPLE_IN_VALUE: u32 = 1 << 1;
    pub const SIMPLE_OUT_VALUE: u32 = 1 << 0;

    pub const INTRMODE_NONE: u32 = 0;
    pub const INTRMODE_POS_EDGE: u32 = 1;
    pub const INTRMODE_NEG_EDGE: u32 = 2;
    pub const INTRMODE_BOTH_EDGE: u32 = 3;
    pub const INTRMODE_LOW_LEVEL: u32 = 4;
    pub const INTRMODE_HIGH_LEVEL: u32 = 5;

    pub const POWER_RESETN: u32 = 1 << 31;
    pub const POWER_ACTIVE: u32 = 1 << 0;
}

/// I2C Master block (`0xE000_0400`).
pub mod i2c {
    pub const CONFIG: usize = 0xE000_0400;
    pub const STATUS: usize = 0xE000_0404;
    pub const INTR: usize = 0xE000_0408;
    pub const INTR_MASK: usize = 0xE000_040C;
    pub const TIMEOUT: usize = 0xE000_0410;
    pub const DMA_TIMEOUT: usize = 0xE000_0414;
    pub const PREAMBLE_CTRL: usize = 0xE000_0418;
    pub const PREAMBLE_DATA0: usize = 0xE000_041C;
    pub const PREAMBLE_DATA1: usize = 0xE000_0420;
    pub const PREAMBLE_RPT: usize = 0xE000_0424;
    pub const COMMAND: usize = 0xE000_0428;
    pub const EGRESS_DATA: usize = 0xE000_042C;
    pub const INGRESS_DATA: usize = 0xE000_0430;
    pub const CLOCK_LOW_COUNT: usize = 0xE000_0434;
    pub const BYTE_COUNT: usize = 0xE000_0438;
    pub const BYTES_TRANSFERRED: usize = 0xE000_043C;
    pub const SOCKET: usize = 0xE000_0440;
    pub const ID: usize = 0xE000_07F0;
    pub const POWER: usize = 0xE000_07F4;

    pub const CONFIG_ENABLE: u32 = 1 << 31;
    pub const CONFIG_TX_CLEAR: u32 = 1 << 30;
    pub const CONFIG_RX_CLEAR: u32 = 1 << 29;
    pub const CONFIG_I2C_100KHZ: u32 = 1 << 2;
    pub const CONFIG_CONTINUE_ON_NACK: u32 = 1 << 1;
    pub const CONFIG_DMA_MODE: u32 = 1 << 0;

    pub const STATUS_BUS_BUSY: u32 = 1 << 29;
    pub const STATUS_BUSY: u32 = 1 << 28;
    pub const STATUS_ERROR_CODE_SHIFT: u32 = 24;
    pub const STATUS_ERROR_CODE_MASK: u32 = 0xF << 24;
    pub const STATUS_ERROR: u32 = 1 << 8;
    pub const STATUS_LOST_ARBITRATION: u32 = 1 << 7;
    pub const STATUS_TIMEOUT: u32 = 1 << 6;
    pub const STATUS_TX_HALF: u32 = 1 << 5;
    pub const STATUS_TX_SPACE: u32 = 1 << 4;
    pub const STATUS_TX_DONE: u32 = 1 << 3;
    pub const STATUS_RX_HALF: u32 = 1 << 2;
    pub const STATUS_RX_DATA: u32 = 1 << 1;
    pub const STATUS_RX_DONE: u32 = 1 << 0;

    pub const COMMAND_READ: u32 = 1 << 28;
    pub const COMMAND_START_FIRST: u32 = 1 << 7;
    pub const COMMAND_STOP_LAST: u32 = 1 << 6;
    pub const COMMAND_NAK_LAST: u32 = 1 << 5;
    pub const COMMAND_PREAMBLE_VALID: u32 = 1 << 4;

    pub const POWER_RESETN: u32 = 1 << 31;
    pub const POWER_ACTIVE: u32 = 1 << 0;
}

/// SPI Master block (`0xE000_0C00`).
pub mod spi {
    pub const CONFIG: usize = 0xE000_0C00;
    pub const STATUS: usize = 0xE000_0C04;
    pub const INTR: usize = 0xE000_0C08;
    pub const INTR_MASK: usize = 0xE000_0C0C;
    pub const EGRESS_DATA: usize = 0xE000_0C10;
    pub const INGRESS_DATA: usize = 0xE000_0C14;
    pub const SOCKET: usize = 0xE000_0C18;
    pub const RX_BYTE_COUNT: usize = 0xE000_0C1C;
    pub const TX_BYTE_COUNT: usize = 0xE000_0C20;
    pub const ID: usize = 0xE000_0FF0;
    pub const POWER: usize = 0xE000_0FF4;

    pub const CONFIG_ENABLE: u32 = 1 << 31;
    pub const CONFIG_TX_CLEAR: u32 = 1 << 30;
    pub const CONFIG_RX_CLEAR: u32 = 1 << 29;
    pub const CONFIG_DESELECT: u32 = 1 << 23;
    pub const CONFIG_WL_SHIFT: u32 = 17;
    pub const CONFIG_SSPOL: u32 = 1 << 16;
    pub const CONFIG_LAG_SHIFT: u32 = 14;
    pub const CONFIG_LEAD_SHIFT: u32 = 12;
    pub const CONFIG_CPHA: u32 = 1 << 11;
    pub const CONFIG_CPOL: u32 = 1 << 10;
    pub const CONFIG_SSNCTRL_SHIFT: u32 = 8;
    pub const CONFIG_SSN_BIT: u32 = 1 << 4;
    pub const CONFIG_ENDIAN_LSB: u32 = 1 << 3;
    pub const CONFIG_DMA_MODE: u32 = 1 << 2;
    pub const CONFIG_TX_ENABLE: u32 = 1 << 1;
    pub const CONFIG_RX_ENABLE: u32 = 1 << 0;

    pub const STATUS_BUSY: u32 = 1 << 28;
    pub const STATUS_ERROR: u32 = 1 << 6;
    pub const STATUS_TX_HALF: u32 = 1 << 5;
    pub const STATUS_TX_SPACE: u32 = 1 << 4;
    pub const STATUS_TX_DONE: u32 = 1 << 3;
    pub const STATUS_RX_DATA: u32 = 1 << 1;
    pub const STATUS_RX_DONE: u32 = 1 << 0;

    pub const POWER_RESETN: u32 = 1 << 31;
    pub const POWER_ACTIVE: u32 = 1 << 0;
}

/// PIB block (`0xE001_0000`).
pub mod pib {
    pub const CONFIG: usize = 0xE001_0000;
    pub const INTR: usize = 0xE001_0004;
    pub const INTR_MASK: usize = 0xE001_0008;
    pub const ERROR: usize = 0xE001_0020;
    pub const DLL_CTRL: usize = 0xE001_0028;
    pub const ID: usize = 0xE001_7F00;
    pub const POWER: usize = 0xE001_7F04;

    pub const INTR_GPIF_ERR: u32 = 1 << 31;
    pub const INTR_PIB_ERR: u32 = 1 << 29;
    pub const INTR_GPIF_INTERRUPT: u32 = 1 << 4;

    pub const DLL_CTRL_ENABLE: u32 = 1 << 0;
    pub const POWER_RESETN: u32 = 1 << 31;
    pub const POWER_ACTIVE: u32 = 1 << 0;
}

/// GPIF II block (`0xE001_4000`).
pub mod gpif {
    pub const CONFIG: usize = 0xE001_4000;
    pub const INTR: usize = 0xE001_4014;
    pub const INTR_MASK: usize = 0xE001_4018;
    pub const THREAD_CONFIG: usize = 0xE001_40FC;
    pub const WAVEFORM_CTRL_STAT: usize = 0xE001_4118;
    pub const WAVEFORM_SWITCH: usize = 0xE001_411C;
    pub const FUNCTION: usize = 0xE001_4130;
    pub const LEFT_WAVEFORM: usize = 0xE001_5000;
    pub const RIGHT_WAVEFORM: usize = 0xE001_6000;

    pub const THREAD_CONFIG_ENABLE: u32 = 1 << 31;
    pub const THREAD_CONFIG_WATERMARK_SHIFT: u32 = 16;
    pub const THREAD_CONFIG_BURST_SIZE_SHIFT: u32 = 8;
    pub const THREAD_CONFIG_WM_CFG: u32 = 1 << 7;
    pub const THREAD_CONFIG_SOCK_SHIFT: u32 = 0;

    pub const WAVEFORM_CTRL_STAT_ALPHA_INIT_SHIFT: u32 = 16;
    pub const WAVEFORM_CTRL_STAT_ALPHA_INIT_MASK: u32 = 0xFF << 16;
    pub const WAVEFORM_CTRL_STAT_GPIF_STAT_SHIFT: u32 = 8;
    pub const WAVEFORM_CTRL_STAT_GPIF_STAT_MASK: u32 = 0x7 << 8;
    pub const WAVEFORM_CTRL_STAT_PAUSE: u32 = 1 << 1;
    pub const WAVEFORM_CTRL_STAT_WAVEFORM_VALID: u32 = 1 << 0;

    pub const WAVEFORM_SWITCH_DEST_SHIFT: u32 = 16;
    pub const WAVEFORM_SWITCH_DEST_MASK: u32 = 0xFF << 16;
    pub const WAVEFORM_SWITCH_TERM_MASK: u32 = 0xFF << 8;
    pub const WAVEFORM_SWITCH_SWITCH_NOW: u32 = 1 << 2;
    pub const WAVEFORM_SWITCH_WAVEFORM_SWITCH: u32 = 1 << 0;
}

/// DMA adapter sockets and descriptors.
pub mod dma {
    pub const LPP_SCK_BASE: usize = 0xE000_8000;
    pub const PIB_SCK_BASE: usize = 0xE001_8000;
    pub const UIB_SCK_BASE: usize = 0xE003_8000;
    pub const UIBIN_SCK_BASE: usize = 0xE004_8000;

    pub const UIB_DMA_GLOBL: usize = 0xE003_FF00;
    pub const UIBIN_DMA_GLOBL: usize = 0xE004_FF00;
    pub const PIB_DMA_GLOBL: usize = 0xE001_FF00;

    pub const DSCR_TABLE_BASE: usize = 0x4000_0000;

    #[inline(always)]
    pub const fn lpp_sck(n: usize) -> usize {
        LPP_SCK_BASE + (n << 7)
    }

    #[inline(always)]
    pub const fn pib_sck(n: usize) -> usize {
        PIB_SCK_BASE + (n << 7)
    }

    /// UIB Egress (FX3 -> USB host IN) DMA socket.
    #[inline(always)]
    pub const fn uib_sck(n: usize) -> usize {
        UIB_SCK_BASE + (n << 7)
    }

    /// UIBIN Ingress (USB host OUT -> FX3) DMA socket.
    #[inline(always)]
    pub const fn uibin_sck(n: usize) -> usize {
        UIBIN_SCK_BASE + (n << 7)
    }

    #[inline(always)]
    pub const fn sck_ip(sck: usize) -> u32 {
        ((sck >> 16) & 0x3F) as u32
    }

    #[inline(always)]
    pub const fn sck_num(sck: usize) -> u32 {
        ((sck >> 7) & 0xFF) as u32
    }

    #[inline(always)]
    pub const fn dscr_addr(idx: u16) -> usize {
        DSCR_TABLE_BASE + ((idx as usize) << 4)
    }

    // Per-socket register offsets
    pub const SCK_DSCR: usize = 0x00;
    pub const SCK_SIZE: usize = 0x04;
    pub const SCK_COUNT: usize = 0x08;
    pub const SCK_STATUS: usize = 0x0C;
    pub const SCK_INTR: usize = 0x10;
    pub const SCK_INTR_MASK: usize = 0x14;

    pub const SCK_STATUS_GO_ENABLE: u32 = 1 << 31;
    pub const SCK_STATUS_GO_SUSPEND: u32 = 1 << 30;
    pub const SCK_STATUS_UNIT: u32 = 1 << 29;
    pub const SCK_STATUS_WRAPUP: u32 = 1 << 28;
    pub const SCK_STATUS_SUSP_EOP: u32 = 1 << 27;
    pub const SCK_STATUS_SUSP_TRANS: u32 = 1 << 26;
    pub const SCK_STATUS_EN_CONS_EVENTS: u32 = 1 << 23;
    pub const SCK_STATUS_EN_PROD_EVENTS: u32 = 1 << 22;
    pub const SCK_STATUS_TRUNCATE: u32 = 1 << 21;
    pub const SCK_STATUS_ENABLED: u32 = 1 << 20;

    pub const SCK_INTR_TRANS_DONE: u32 = 1 << 7;
    pub const SCK_INTR_ERROR: u32 = 1 << 6;
    pub const SCK_INTR_CONSUME_EVENT: u32 = 1 << 1;
    pub const SCK_INTR_PRODUCE_EVENT: u32 = 1 << 0;

    pub const DSCR_SYNC_EN_PROD_INT: u32 = 1 << 31;
    pub const DSCR_SYNC_EN_PROD_EVENT: u32 = 1 << 30;
    pub const DSCR_SYNC_PROD_IP_SHIFT: u32 = 24;
    pub const DSCR_SYNC_PROD_SCK_SHIFT: u32 = 16;
    pub const DSCR_SYNC_EN_CONS_INT: u32 = 1 << 15;
    pub const DSCR_SYNC_EN_CONS_EVENT: u32 = 1 << 14;
    pub const DSCR_SYNC_CONS_IP_SHIFT: u32 = 8;
    pub const DSCR_SYNC_CONS_SCK_SHIFT: u32 = 0;

    pub const DSCR_CHAIN_WR_NEXT_SHIFT: u32 = 16;
    pub const DSCR_CHAIN_RD_NEXT_SHIFT: u32 = 0;

    pub const DSCR_SIZE_BYTE_COUNT_SHIFT: u32 = 16;
    pub const DSCR_SIZE_BUFFER_SIZE_SHIFT: u32 = 4;
    pub const DSCR_SIZE_BUFFER_SIZE_MASK: u32 = 0xFFF << 4;
    pub const DSCR_SIZE_BUFFER_OCCUPIED: u32 = 1 << 3;
    pub const DSCR_SIZE_EOP: u32 = 1 << 1;

    /// Hardware 16-byte DMA descriptor at `0x4000_0000 + (idx << 4)`.
    #[repr(C)]
    pub struct DmaDescriptor {
        pub dscr_buffer: u32,
        pub dscr_sync: u32,
        pub dscr_chain: u32,
        pub dscr_size: u32,
    }
}

/// UIB (USB 2.0 / 3.0 Interface Block, `0xE003_0000`).
pub mod uib {
    pub const INTR: usize = 0xE003_0000;
    pub const INTR_MASK: usize = 0xE003_0004;

    pub const PHY_CLK_AND_TEST: usize = 0xE003_1008;
    pub const PHY_CONF: usize = 0xE003_100C;

    pub const DEV_CS: usize = 0xE003_1400;
    pub const DEV_PWR_CS: usize = 0xE003_1408;
    pub const DEV_SETUPDAT0: usize = 0xE003_140C;
    pub const DEV_SETUPDAT1: usize = 0xE003_1410;
    pub const DEV_TOGGLE: usize = 0xE003_1414;
    pub const DEV_EPI_CS: usize = 0xE003_1418;
    pub const DEV_EPI_XFER_CNT: usize = 0xE003_1458;
    pub const DEV_EPO_CS: usize = 0xE003_1498;
    pub const DEV_EPO_XFER_CNT: usize = 0xE003_14D8;
    pub const DEV_CTRL_INTR_MASK: usize = 0xE003_1518;
    pub const DEV_CTRL_INTR: usize = 0xE003_151C;
    pub const DEV_EP_INTR_MASK: usize = 0xE003_1520;
    pub const DEV_EP_INTR: usize = 0xE003_1524;

    pub const OTG_CTRL: usize = 0xE003_180C;
    pub const OTG_INTR: usize = 0xE003_1810;

    pub const EEPM_CS: usize = 0xE003_1C00;
    pub const IEPM_CS: usize = 0xE003_1C04;
    pub const EEPM_ENDPOINT: usize = 0xE003_1C40;
    pub const IEPM_ENDPOINT: usize = 0xE003_1C80;

    pub const EHCI_PORTSC: usize = 0xE003_2074;

    pub const LNK_CONF: usize = 0xE003_3000;
    pub const LNK_INTR: usize = 0xE003_3004;
    pub const LNK_INTR_MASK: usize = 0xE003_3008;
    pub const LNK_ERROR_CONF: usize = 0xE003_300C;
    pub const LNK_PHY_CONF: usize = 0xE003_301C;
    pub const LNK_PHY_MPLL_CTRL: usize = 0xE003_3024;
    pub const LNK_PHY_MPLL_STAT_RD: usize = 0xE003_3028;
    pub const LNK_PHY_MPLL_STATUS: usize = 0xE003_302C;
    pub const LNK_PHY_TX_TRIM: usize = 0xE003_303C;
    pub const LNK_PHY_ERROR_STATUS: usize = 0xE003_3044;
    pub const LNK_DEVICE_POWER_CONTROL: usize = 0xE003_3050;
    pub const LNK_LTSSM_STATE: usize = 0xE003_3054;
    pub const LNK_COMPLIANCE_PATTERN_8: usize = 0xE003_3158;

    pub const PROT_CS: usize = 0xE003_3400;
    pub const PROT_INTR: usize = 0xE003_3404;
    pub const PROT_INTR_MASK: usize = 0xE003_3408;
    pub const PROT_LMP_PORT_CAPABILITY_TIMER: usize = 0xE003_3418;
    pub const PROT_LMP_PORT_CONFIGURATION_TIMER: usize = 0xE003_341C;
    pub const PROT_SETUP_DAT0: usize = 0xE003_3438;
    pub const PROT_SETUP_DAT1: usize = 0xE003_343C;
    pub const PROT_SEQ_NUM: usize = 0xE003_3440;
    pub const PROT_EP_INTR: usize = 0xE003_3474;
    pub const PROT_EP_INTR_MASK: usize = 0xE003_3478;
    pub const PROT_EPI_CS1: usize = 0xE003_3500;
    pub const PROT_EPI_CS2: usize = 0xE003_3540;
    pub const PROT_EPO_CS1: usize = 0xE003_3600;
    pub const PROT_EPO_CS2: usize = 0xE003_3640;

    pub const ID: usize = 0xE003_7F00;
    pub const POWER: usize = 0xE003_7F04;

    // UIB_INTR / UIB_INTR_MASK bits
    pub const INTR_EPM_URUN: u32 = 1 << 11;
    pub const INTR_PROT_EP_INT: u32 = 1 << 10;
    pub const INTR_PROT_INT: u32 = 1 << 9;
    pub const INTR_LNK_INT: u32 = 1 << 8;
    pub const INTR_DEV_CTL_INT: u32 = 1 << 5;
    pub const INTR_DEV_EP_INT: u32 = 1 << 4;

    // PHY_CLK_AND_TEST bits
    pub const PHY_CLK_SUSPEND_N: u32 = 1 << 29;
    pub const PHY_CLK_VLOAD: u32 = 1 << 4;
    pub const PHY_CLK_DATABUS16_8: u32 = 1 << 0;

    // DEV_CS bits
    pub const DEV_CS_SETUP_CLR_BUSY: u32 = 1 << 26;
    pub const DEV_CS_DEVICEADDR_SHIFT: u32 = 16;
    pub const DEV_CS_DEVICEADDR_MASK: u32 = 0x7F << 16;

    // DEV_PWR_CS bits
    pub const DEV_PWR_CS_HSM: u32 = 1 << 7;
    pub const DEV_PWR_CS_DISCON: u32 = 1 << 3;
    pub const DEV_PWR_CS_NOSYNSOF: u32 = 1 << 2;

    // DEV_TOGGLE bits
    pub const DEV_TOGGLE_VALID: u32 = 1 << 8;
    pub const DEV_TOGGLE_R: u32 = 1 << 5;
    pub const DEV_TOGGLE_IO: u32 = 1 << 4;

    // DEV_EPI_CS / DEV_EPO_CS bits
    pub const DEV_EP_STALL: u32 = 1 << 16;
    pub const DEV_EP_NAK: u32 = 1 << 15;
    pub const DEV_EP_VALID: u32 = 1 << 14;
    pub const DEV_EP_TYPE_SHIFT: u32 = 10;
    pub const DEV_EP_PAYLOAD_SHIFT: u32 = 0;

    // DEV_CTRL_INTR bits
    pub const DEV_CTRL_STATUS_STAGE: u32 = 1 << 11;
    pub const DEV_CTRL_URESUME: u32 = 1 << 8;
    pub const DEV_CTRL_ERRLIMIT: u32 = 1 << 7;
    pub const DEV_CTRL_SUDAV: u32 = 1 << 6;
    pub const DEV_CTRL_HSGRANT: u32 = 1 << 4;
    pub const DEV_CTRL_URESET: u32 = 1 << 3;
    pub const DEV_CTRL_SUSP: u32 = 1 << 2;

    // OTG_CTRL bits
    pub const OTG_CTRL_SSEPM_ENABLE: u32 = 1 << 15;
    pub const OTG_CTRL_SSDEV_ENABLE: u32 = 1 << 14;
    pub const OTG_CTRL_DEV_ENABLE: u32 = 1 << 13;

    // IEPM / EEPM bits
    pub const IEPM_CS_EPM_MUX_RESET: u32 = 1 << 29;
    pub const IEPM_CS_EPM_FLUSH: u32 = 1 << 28;
    pub const EEPM_EP_SOCKET_FLUSH: u32 = 1 << 31;
    pub const EEPM_EP_ZLP: u32 = 1 << 27;
    pub const EEPM_EP_PACKET_SIZE_MASK: u32 = 0x7FF;
    pub const IEPM_EP_SOCKET_FLUSH: u32 = 1 << 31;
    pub const IEPM_EP_PACKET_SIZE_MASK: u32 = 0x7FF;

    // LNK_CONF bits
    pub const LNK_CONF_EPM_FIRST_DELAY_SHIFT: u32 = 12;
    pub const LNK_CONF_EPM_FIRST_DELAY_MASK: u32 = 0xF << 12;
    pub const LNK_CONF_LDN_DETECTION: u32 = 1 << 9;

    // LNK_INTR bits
    pub const LNK_INTR_LTSSM_RESET: u32 = 1 << 17;
    pub const LNK_INTR_LTSSM_DISCONNECT: u32 = 1 << 16;
    pub const LNK_INTR_LTSSM_CONNECT: u32 = 1 << 15;
    pub const LNK_INTR_LGO_U3: u32 = 1 << 7;
    pub const LNK_INTR_LGO_U2: u32 = 1 << 6;
    pub const LNK_INTR_LGO_U1: u32 = 1 << 5;
    pub const LNK_INTR_LTSSM_STATE_CHG: u32 = 1 << 0;

    // LNK_PHY_CONF bits
    pub const LNK_PHY_CONF_RX_TERM_EN: u32 = 1 << 31;
    pub const LNK_PHY_CONF_RX_TERM_OVR_VAL: u32 = 1 << 30;
    pub const LNK_PHY_CONF_RX_TERM_OVR: u32 = 1 << 29;

    // LNK_PHY_MPLL_STATUS bits
    pub const LNK_PHY_MPLL_REF_SSP_EN: u32 = 1 << 21;
    pub const LNK_PHY_MPLL_SSC_REF_CLK_SEL_SHIFT: u32 = 13;
    pub const LNK_PHY_MPLL_SSC_EN: u32 = 1 << 10;
    pub const LNK_PHY_MPLL_MULTIPLIER_SHIFT: u32 = 3;

    // LNK_PHY_TX_TRIM bits
    pub const LNK_PHY_TX_SWING_LOW_SHIFT: u32 = 21;
    pub const LNK_PHY_TX_SWING_FULL_SHIFT: u32 = 14;
    pub const LNK_PHY_TX_DEEMPH_6DB_SHIFT: u32 = 7;
    pub const LNK_PHY_TX_DEEMPH_3P5DB_SHIFT: u32 = 0;

    // LNK_DEVICE_POWER_CONTROL bits
    pub const LNK_PWR_NO_U2: u32 = 1 << 29;
    pub const LNK_PWR_NO_U1: u32 = 1 << 28;
    pub const LNK_PWR_AUTO_U2: u32 = 1 << 27;
    pub const LNK_PWR_AUTO_U1: u32 = 1 << 26;
    pub const LNK_PWR_EXIT_LP: u32 = 1 << 9;
    pub const LNK_PWR_TX_LXU: u32 = 1 << 8;

    // LNK_LTSSM_STATE bits
    pub const LNK_LTSSM_OVERRIDE_VAL_SHIFT: u32 = 6;
    pub const LNK_LTSSM_OVERRIDE_EN: u32 = 1 << 12;

    // LNK_COMPLIANCE_PATTERN_8
    pub const LNK_CP8_LFPS: u32 = 1 << 11;

    // PROT_CS bits
    pub const PROT_CS_SETUP_CLR_BUSY: u32 = 1 << 16;
    pub const PROT_CS_DEVICEADDR_MASK: u32 = 0x7F;

    // PROT_INTR bits
    pub const PROT_INTR_STATUS_STAGE: u32 = 1 << 11;
    pub const PROT_INTR_SUTOK_EV: u32 = 1 << 9;
    pub const PROT_INTR_TIMEOUT_PORT_CFG: u32 = 1 << 5;
    pub const PROT_INTR_TIMEOUT_PORT_CAP: u32 = 1 << 4;
    pub const PROT_INTR_LMP_PORT_CFG: u32 = 1 << 3;
    pub const PROT_INTR_LMP_PORT_CAP: u32 = 1 << 2;
    pub const PROT_INTR_LMP_RCV: u32 = 1 << 0;

    // PROT_SEQ_NUM bits
    pub const PROT_SEQ_VALID: u32 = 1 << 31;
    pub const PROT_SEQ_COMMAND: u32 = 1 << 30;
    pub const PROT_SEQ_DIR_IN: u32 = 1 << 4;

    // PROT_EPI_CS1 / PROT_EPO_CS1 bits
    pub const PROT_EP_CS1_EP_RESET: u32 = 1 << 4;
    pub const PROT_EP_CS1_STALL: u32 = 1 << 2;
    pub const PROT_EP_CS1_NRDY: u32 = 1 << 1;
    pub const PROT_EP_CS1_VALID: u32 = 1 << 0;

    // PROT_EPI_CS2 / PROT_EPO_CS2 bits
    pub const PROT_EP_CS2_MAXBURST_SHIFT: u32 = 8;
    pub const PROT_EP_CS2_ISOINPKS_SHIFT: u32 = 2;
    pub const PROT_EP_CS2_TYPE_SHIFT: u32 = 0;

    pub const POWER_RESETN: u32 = 1 << 31;
    pub const POWER_ACTIVE: u32 = 1 << 0;
}

/// UIBIN (USB Ingress power/id, `0xE004_0000`).
pub mod uibin {
    pub const ID: usize = 0xE004_0000;
    pub const POWER: usize = 0xE004_0004;
    pub const POWER_RESETN: u32 = 1 << 31;
    pub const POWER_ACTIVE: u32 = 1 << 0;
}
