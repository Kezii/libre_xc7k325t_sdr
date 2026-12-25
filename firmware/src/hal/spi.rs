//! FX3 20 MHz SPI Master driver (GPIO[53..56]) and Xilinx Kintex-7 Slave Serial loader.

#![allow(dead_code)]

use crate::hal::{delay_ms, delay_us, gctl, gpio, SYS_CLK_HZ};
use crate::regs::{self, gctl as r_gctl, spi};

const SPI_SCLK_HZ: u32 = 20_000_000;
const SPI_POLL_LIMIT: u32 = 200_000;

/// Initialize the FX3 SPI master at ~20 MHz, MSB-first, 8-bit words, CPOL=0, CPHA=0.
/// Follows the Cypress FX3 TRM (`CyU3PSpiSetConfig`) sequence:
///   1. Enable SPI core clock (2 * SCLK)
///   2. Reset & activate SPI power block
///   3. Write `SPI_CONFIG` with `ENABLE=0` (`WL=7`, hardware SSN active-low, no deselect)
///   4. Pulse `TX_CLEAR | RX_CLEAR` while `ENABLE=0`
///   5. Set `SPI_CONFIG_ENABLE=1`
pub fn init() {
    gpio::ensure_lpp_power();

    // FX3 SPI core clock = 2 * SCLK (~40 MHz from 403.2 MHz SYS_CLK -> div = 9 -> 20.16 MHz SCLK)
    let core_clk_hz = SPI_SCLK_HZ * 2;
    let div = (SYS_CLK_HZ / core_clk_hz).saturating_sub(1);
    regs::write_reg(
        r_gctl::SPI_CORE_CLK,
        r_gctl::SPI_CORE_CLK_EN | (3 << r_gctl::SPI_CORE_CLK_SRC_SHIFT) | (div & 0xFFFF),
    );
    delay_us(10);

    // Power-reset and activate SPI block
    regs::write_reg(spi::POWER, 0);
    delay_us(10);
    regs::write_reg(spi::POWER, spi::POWER_RESETN);
    let mut guard = 0u32;
    while (regs::read_reg(spi::POWER) & spi::POWER_ACTIVE) == 0 {
        guard += 1;
        if guard > 100_000 {
            break;
        }
    }

    // Configure SPI while ENABLE=0:
    //   WL = 8 (6-bit field encodes actual word length 4..32 directly -> 8 = 8-bit!),
    //   MSB-first (ENDIAN=0), CPOL=0, CPHA=0,
    //   SSNCTRL = 1 (FW-controlled SSN), SSPOL = 0 (active-low), SSN_BIT = 0 (asserted low),
    //   LEAD = 0, LAG = 0 for continuous zero-gap bitstream clocking.
    regs::write_reg(spi::INTR_MASK, 0);
    regs::write_reg(spi::INTR, !0u32);
    let base_cfg = (8 << spi::CONFIG_WL_SHIFT) | (1 << spi::CONFIG_SSNCTRL_SHIFT);
    regs::write_reg(spi::CONFIG, base_cfg);
    delay_us(2);

    // Clear TX/RX FIFOs while ENABLE=0
    regs::write_reg(spi::CONFIG, base_cfg | spi::CONFIG_TX_CLEAR | spi::CONFIG_RX_CLEAR);
    delay_us(2);
    regs::write_reg(spi::CONFIG, base_cfg);
    delay_us(2);

    // Enable SPI block in register mode (TX_BYTE_COUNT is DMA-only per FX3 TRM)
    regs::write_reg(spi::TX_BYTE_COUNT, 0);
    regs::write_reg(spi::CONFIG, base_cfg | spi::CONFIG_ENABLE | spi::CONFIG_TX_ENABLE);
    delay_us(2);
}

/// Tear down the SPI master block so GPIO[53..56] can return to Slave FIFO / GPIO mode.
pub fn deinit() {
    regs::write_reg(spi::CONFIG, 0);
    regs::write_reg(spi::POWER, 0);
    delay_us(5);
    regs::clear_reg(r_gctl::SPI_CORE_CLK, r_gctl::SPI_CORE_CLK_EN);
}

/// Transmit raw bitstream bytes over SPI (20 MHz MSB-first, register mode) to the Kintex-7 FPGA.
pub fn transmit_bytes(data: &[u8]) -> Result<(), ()> {
    if data.is_empty() {
        return Ok(());
    }

    for &b in data {
        let mut guard = 0u32;
        while (regs::read_reg(spi::STATUS) & spi::STATUS_TX_SPACE) == 0 {
            guard += 1;
            if guard > SPI_POLL_LIMIT {
                return Err(());
            }
        }
        regs::write_reg(spi::EGRESS_DATA, b as u32);
    }

    // Drain the 4-byte hardware TX FIFO (4 bytes @ 20 MHz = 1.6 us)
    let mut guard = 0u32;
    while (regs::read_reg(spi::STATUS) & spi::STATUS_BUSY) != 0 {
        guard += 1;
        if guard > 10_000 {
            break;
        }
    }
    Ok(())
}

/// Pulse `PROGRAM_B` (`GPIO[45]`) low for 20 ms, release high, and wait for `INIT_B`
/// (`GPIO[50]`) to go high (up to `timeout_ms`, default ~1000 ms).
pub fn fpga_reset_start(timeout_ms: u32) -> bool {
    gpio::clear_fpga_edge_flags();
    gpio::set(gctl::GPIO_PROGRAM_B, false);
    delay_ms(20);
    gpio::set(gctl::GPIO_PROGRAM_B, true);

    for _ in 0..timeout_ms {
        if gpio::init_b_ready() {
            return true;
        }
        delay_ms(1);
    }
    gpio::get(gctl::GPIO_INIT_B)
}

/// Stream a chunk of the FPGA `.bin` bitstream over 20 MHz SPI.
#[inline]
pub fn fpga_write_chunk(data: &[u8]) -> Result<(), ()> {
    transmit_bytes(data)
}

/// Check whether Xilinx Kintex-7 `DONE` (`GPIO[27]`) has gone high (and clock a few
/// extra startup CCLKs if needed).
pub fn fpga_finish_check_done() -> bool {
    if gpio::done_ready() {
        return true;
    }
    // Clock 8 extra dummy bytes (64 CCLK cycles) to complete Kintex-7 startup sequence if pending
    let _ = transmit_bytes(&[0xFF; 8]);
    gpio::done_ready()
}
