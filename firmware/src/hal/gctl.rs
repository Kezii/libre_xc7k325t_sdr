//! FX3 Global Control (GCTL): 19.2 MHz crystal PLL init, I/O matrix, and reset.

#![allow(dead_code)]

use crate::hal::delay_us;
use crate::regs::{self, gctl};

// USRP B200/B210 GPIO pin assignments (verified against `b200_const.h` & schematic)
pub const GPIO_FPGA_SB_SDA: u8 = 23; // CTL[6]
pub const GPIO_FPGA_SB_SCL: u8 = 25; // CTL[8]
pub const GPIO_FPGA_RESET: u8 = 26;  // CTL[9]
pub const GPIO_DONE: u8 = 27;        // CTL[10]
pub const GPIO_PROGRAM_B: u8 = 45;
pub const GPIO_INIT_B: u8 = 50;
pub const GPIO_AUX_PWR_ON: u8 = 51;
pub const GPIO_SHDN_SW: u8 = 52;
pub const GPIO_FX3_SCLK: u8 = 53;
pub const GPIO_FX3_CE: u8 = 54;
pub const GPIO_FX3_MISO: u8 = 55;
pub const GPIO_FX3_MOSI: u8 = 56;

const PLL_FBDIV_403_2MHZ: u32 = 21; // 19.2 MHz * 21 = 403.2 MHz

/// Initialize FX3 PLL and system clocks for a 19.2 MHz crystal (`FSLC = 000`):
/// - SYS_CLK  = 403.2 MHz (`FBDIV = 21`)
/// - CPU_CLK  = 201.6 MHz (`CPU_DIV = 2`)
/// - DMA_CLK  = 100.8 MHz (`DMA_DIV = 2` of CPU_CLK)
/// - MMIO_CLK = 100.8 MHz (`MMIO_DIV = 2` of CPU_CLK)
pub fn init_clock() {
    // Configure dividers (value N encodes divide-by-(N+1)) and select SYS_CLK (SRC=3)
    regs::write_reg(
        gctl::CPU_CLK_CFG,
        (1 << gctl::CPU_CLK_MMIO_DIV_SHIFT)
            | (1 << gctl::CPU_CLK_DMA_DIV_SHIFT)
            | (3 << gctl::CPU_CLK_SRC_SHIFT)
            | (1 << gctl::CPU_CLK_CPU_DIV_SHIFT),
    );
    delay_us(10);

    let pll = regs::read_reg(gctl::PLL_CFG);
    let cur_fbdiv = (pll & gctl::PLL_CFG_FBDIV_MASK) >> gctl::PLL_CFG_FBDIV_SHIFT;
    if cur_fbdiv != PLL_FBDIV_403_2MHZ {
        regs::modify_reg(
            gctl::PLL_CFG,
            gctl::PLL_CFG_FBDIV_MASK,
            PLL_FBDIV_403_2MHZ << gctl::PLL_CFG_FBDIV_SHIFT,
        );
        delay_us(10);
        let mut guard = 0u32;
        while (regs::read_reg(gctl::PLL_CFG) & gctl::PLL_CFG_PLL_LOCK) == 0 {
            guard += 1;
            if guard > 1_000_000 {
                break;
            }
        }
        delay_us(10);
    }
}

/// Configure the FX3 I/O matrix for either:
/// - `fpga_config_mode = true`: 16-bit GPIF + hardware SPI on GPIO[53..56] + I2C + FPGA config GPIOs
/// - `fpga_config_mode = false`: 32-bit GPIF DQ[31:0] + I2C + Slave FIFO GPIOs (bit-bang SPI pins as GPIO)
pub fn configure_io_matrix(fpga_config_mode: bool) {
    // Clear complex overrides; simple overrides will be configured cleanly
    regs::write_reg(gctl::GPIO_COMPLEX0, 0);
    regs::write_reg(gctl::GPIO_COMPLEX1, 0);
    regs::write_reg(gctl::GPIO_SIMPLE0, 0);
    regs::write_reg(gctl::GPIO_SIMPLE1, 0);
    delay_us(1);

    let iomatrix = if fpga_config_mode {
        // S0CFG = 0 (non-32-bit DQ), S1CFG = GPIO_SPI (2) -> SPI on GPIO[53..56]
        gctl::ALTFUNC_GPIO_SPI << gctl::IOMATRIX_S1CFG_SHIFT
    } else {
        // S0CFG = 1 (32-bit DQ[31:0]), S1CFG = GPIF32BIT_UART_I2S (5)
        gctl::IOMATRIX_S0CFG | (gctl::ALTFUNC_GPIF32BIT_UART_I2S << gctl::IOMATRIX_S1CFG_SHIFT)
    };
    regs::write_reg(gctl::IOMATRIX, iomatrix);

    // P-port three-quarter drive strength (matching B200 g_config.pport_drive_strength)
    regs::modify_reg(
        gctl::DS,
        gctl::DS_PDS_MASK | gctl::DS_PDS_G_MASK,
        (2 << gctl::DS_PDS_SHIFT) | (2 << gctl::DS_PDS_G_SHIFT),
    );

    // Simple GPIO overrides for pins 0..31 (shared in both modes)
    let simple0 = (1u32 << GPIO_FPGA_SB_SDA)
        | (1u32 << GPIO_FPGA_SB_SCL)
        | (1u32 << GPIO_FPGA_RESET)
        | (1u32 << GPIO_DONE);

    // Simple GPIO overrides for pins 32..60
    let mut simple1 = (1u32 << (GPIO_PROGRAM_B - 32)) | (1u32 << (GPIO_INIT_B - 32));
    if !fpga_config_mode {
        simple1 |= (1u32 << (GPIO_AUX_PWR_ON - 32))
            | (1u32 << (GPIO_SHDN_SW - 32))
            | (1u32 << (GPIO_FX3_SCLK - 32))
            | (1u32 << (GPIO_FX3_CE - 32))
            | (1u32 << (GPIO_FX3_MISO - 32))
            | (1u32 << (GPIO_FX3_MOSI - 32));
    }

    regs::write_reg(gctl::GPIO_SIMPLE0, simple0);
    regs::write_reg(gctl::GPIO_SIMPLE1, simple1);
    delay_us(1);
}

/// Perform a full FX3 chip hard reset (returns to EEPROM bootloader).
pub fn hard_reset() -> ! {
    delay_us(5);
    regs::clear_reg(gctl::CONTROL, gctl::CONTROL_HARD_RESET_N);
    delay_us(5);
    loop {
        core::hint::spin_loop();
    }
}
