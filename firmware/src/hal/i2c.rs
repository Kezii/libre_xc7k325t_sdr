//! FX3 100 kHz I2C Master driver (register/FIFO mode) for AT24C256C EEPROM (`0xA0`).

#![allow(dead_code)]

use crate::b200_logic::{EEPROM_PAGE_SIZE, EepromIdentity};
use crate::hal::{delay_ms, delay_us, gpio, SYS_CLK_HZ};
use crate::regs::{self, gctl, i2c};

/// I2C transfer error.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum I2cError {
    Timeout,
    BusError(u8),
    LostArbitration,
    InvalidLength,
}

const I2C_BITRATE_HZ: u32 = 100_000;
const I2C_POLL_LIMIT: u32 = 2_000_000;

/// Initialize the FX3 I2C master block at 100 kHz (10x oversampled core clock = 1 MHz).
pub fn init() {
    gpio::ensure_lpp_power();

    // Core clock = 10 * 100 kHz = 1 MHz from SYS_CLK (403.2 MHz / 403 ~= 1.0005 MHz)
    let div = (SYS_CLK_HZ / (10 * I2C_BITRATE_HZ)).saturating_sub(1);
    regs::write_reg(
        gctl::I2C_CORE_CLK,
        gctl::I2C_CORE_CLK_EN | (3 << gctl::I2C_CORE_CLK_SRC_SHIFT) | (div & 0xFFF),
    );
    delay_us(10);

    // Power-cycle and activate I2C block
    regs::write_reg(i2c::POWER, 0);
    delay_us(10);
    regs::write_reg(i2c::POWER, i2c::POWER_RESETN);
    let mut guard = 0u32;
    while (regs::read_reg(i2c::POWER) & i2c::POWER_ACTIVE) == 0 {
        guard += 1;
        if guard > 100_000 {
            break;
        }
    }

    // Clear FIFOs and configure 100 kHz register mode
    regs::write_reg(
        i2c::CONFIG,
        i2c::CONFIG_TX_CLEAR | i2c::CONFIG_RX_CLEAR | i2c::CONFIG_I2C_100KHZ,
    );
    delay_us(5);
    regs::write_reg(i2c::TIMEOUT, 0xFFFF_FFFF);
    regs::write_reg(i2c::CLOCK_LOW_COUNT, 0xFFFF_FFFF);
    regs::write_reg(i2c::INTR_MASK, 0);
    regs::write_reg(i2c::INTR, !0u32);
    regs::write_reg(i2c::CONFIG, i2c::CONFIG_ENABLE | i2c::CONFIG_I2C_100KHZ);
}

fn wait_idle() -> Result<(), I2cError> {
    let mut guard = 0u32;
    while (regs::read_reg(i2c::STATUS) & (i2c::STATUS_BUSY | i2c::STATUS_BUS_BUSY)) != 0 {
        guard += 1;
        if guard > I2C_POLL_LIMIT {
            return Err(I2cError::Timeout);
        }
    }
    Ok(())
}

fn check_status_errors(st: u32) -> Result<(), I2cError> {
    if (st & i2c::STATUS_LOST_ARBITRATION) != 0 {
        return Err(I2cError::LostArbitration);
    }
    if (st & i2c::STATUS_TIMEOUT) != 0 {
        return Err(I2cError::Timeout);
    }
    if (st & i2c::STATUS_ERROR) != 0 {
        let code = ((st & i2c::STATUS_ERROR_CODE_MASK) >> i2c::STATUS_ERROR_CODE_SHIFT) as u8;
        return Err(I2cError::BusError(code));
    }
    Ok(())
}

fn reset_fifos() {
    regs::set_reg(i2c::CONFIG, i2c::CONFIG_TX_CLEAR | i2c::CONFIG_RX_CLEAR);
    delay_us(2);
    regs::clear_reg(i2c::CONFIG, i2c::CONFIG_TX_CLEAR | i2c::CONFIG_RX_CLEAR);
    regs::write_reg(i2c::INTR, !0u32);
}

/// Read `buf.len()` bytes from a 16-bit addressed I2C EEPROM (`dev_addr` e.g. `0xA0`),
/// split across 64-byte chunks matching `b200_i2c.c`.
pub fn eeprom_read(dev_addr: u8, mut byte_addr: u16, buf: &mut [u8]) -> Result<(), I2cError> {
    if buf.is_empty() {
        return Ok(());
    }
    let mut offset = 0usize;
    while offset < buf.len() {
        let chunk_len = (buf.len() - offset).min(EEPROM_PAGE_SIZE);
        read_chunk(dev_addr, byte_addr, &mut buf[offset..offset + chunk_len])?;
        delay_ms(1);
        offset += chunk_len;
        byte_addr = byte_addr.wrapping_add(chunk_len as u16);
    }
    Ok(())
}

fn read_chunk(dev_addr: u8, byte_addr: u16, dst: &mut [u8]) -> Result<(), I2cError> {
    wait_idle()?;
    reset_fifos();

    let b0 = (dev_addr & 0xFE) as u32;
    let b1 = ((byte_addr >> 8) & 0xFF) as u32;
    let b2 = (byte_addr & 0xFF) as u32;
    let b3 = (dev_addr | 0x01) as u32;

    regs::write_reg(i2c::PREAMBLE_DATA0, b0 | (b1 << 8) | (b2 << 16) | (b3 << 24));
    regs::write_reg(i2c::PREAMBLE_DATA1, 0);
    // Repeated START after byte 2 (before byte 3 = dev_addr | 1), matching ctrlMask = 0x0004
    regs::write_reg(i2c::PREAMBLE_CTRL, 0x0004);
    regs::write_reg(i2c::PREAMBLE_RPT, 0);
    regs::write_reg(i2c::BYTE_COUNT, dst.len() as u32);
    regs::write_reg(
        i2c::COMMAND,
        i2c::COMMAND_READ
            | i2c::COMMAND_START_FIRST
            | i2c::COMMAND_STOP_LAST
            | i2c::COMMAND_NAK_LAST
            | i2c::COMMAND_PREAMBLE_VALID
            | 4,
    );

    for slot in dst.iter_mut() {
        let mut guard = 0u32;
        loop {
            let st = regs::read_reg(i2c::STATUS);
            check_status_errors(st)?;
            if (st & i2c::STATUS_RX_DATA) != 0 {
                *slot = (regs::read_reg(i2c::INGRESS_DATA) & 0xFF) as u8;
                break;
            }
            guard += 1;
            if guard > I2C_POLL_LIMIT {
                return Err(I2cError::Timeout);
            }
        }
    }

    // Wait for RX_DONE / STOP completion
    let mut guard = 0u32;
    while (regs::read_reg(i2c::STATUS) & i2c::STATUS_BUSY) != 0 {
        check_status_errors(regs::read_reg(i2c::STATUS))?;
        guard += 1;
        if guard > I2C_POLL_LIMIT {
            return Err(I2cError::Timeout);
        }
    }
    Ok(())
}

/// Write `data` to a 16-bit addressed AT24C256C EEPROM, respecting 64-byte page boundaries
/// and performing ACK polling after each page write.
pub fn eeprom_write(dev_addr: u8, mut byte_addr: u16, data: &[u8]) -> Result<(), I2cError> {
    if data.is_empty() {
        return Ok(());
    }
    let mut offset = 0usize;
    while offset < data.len() {
        // Respect physical 64-byte EEPROM page boundary so writes never wrap within a page
        let page_rem = EEPROM_PAGE_SIZE - ((byte_addr as usize) % EEPROM_PAGE_SIZE);
        let chunk_len = (data.len() - offset).min(page_rem);
        write_chunk(dev_addr, byte_addr, &data[offset..offset + chunk_len])?;
        ack_poll(dev_addr, 200)?;
        delay_ms(1);
        offset += chunk_len;
        byte_addr = byte_addr.wrapping_add(chunk_len as u16);
    }
    Ok(())
}

fn write_chunk(dev_addr: u8, byte_addr: u16, src: &[u8]) -> Result<(), I2cError> {
    wait_idle()?;
    reset_fifos();

    let b0 = (dev_addr & 0xFE) as u32;
    let b1 = ((byte_addr >> 8) & 0xFF) as u32;
    let b2 = (byte_addr & 0xFF) as u32;

    regs::write_reg(i2c::PREAMBLE_DATA0, b0 | (b1 << 8) | (b2 << 16));
    regs::write_reg(i2c::PREAMBLE_DATA1, 0);
    regs::write_reg(i2c::PREAMBLE_CTRL, 0x0000);
    regs::write_reg(i2c::PREAMBLE_RPT, 0);
    regs::write_reg(i2c::BYTE_COUNT, src.len() as u32);
    regs::write_reg(
        i2c::COMMAND,
        i2c::COMMAND_START_FIRST | i2c::COMMAND_STOP_LAST | i2c::COMMAND_PREAMBLE_VALID | 3,
    );

    for &byte in src {
        let mut guard = 0u32;
        loop {
            let st = regs::read_reg(i2c::STATUS);
            check_status_errors(st)?;
            if (st & i2c::STATUS_TX_SPACE) != 0 {
                regs::write_reg(i2c::EGRESS_DATA, byte as u32);
                break;
            }
            guard += 1;
            if guard > I2C_POLL_LIMIT {
                return Err(I2cError::Timeout);
            }
        }
    }

    let mut guard = 0u32;
    while (regs::read_reg(i2c::STATUS) & i2c::STATUS_TX_DONE) == 0 {
        check_status_errors(regs::read_reg(i2c::STATUS))?;
        guard += 1;
        if guard > I2C_POLL_LIMIT {
            return Err(I2cError::Timeout);
        }
    }
    Ok(())
}

/// Poll EEPROM slave address until it ACKs completion of internal write cycle.
fn ack_poll(dev_addr: u8, max_retries: u32) -> Result<(), I2cError> {
    for _ in 0..max_retries {
        wait_idle()?;
        reset_fifos();
        regs::write_reg(i2c::PREAMBLE_DATA0, (dev_addr & 0xFE) as u32);
        regs::write_reg(i2c::PREAMBLE_DATA1, 0);
        regs::write_reg(i2c::PREAMBLE_CTRL, 0);
        regs::write_reg(i2c::BYTE_COUNT, 0);
        regs::write_reg(
            i2c::COMMAND,
            i2c::COMMAND_START_FIRST | i2c::COMMAND_STOP_LAST | i2c::COMMAND_PREAMBLE_VALID | 1,
        );
        let mut guard = 0u32;
        while (regs::read_reg(i2c::STATUS) & i2c::STATUS_BUSY) != 0 {
            guard += 1;
            if guard > I2C_POLL_LIMIT {
                return Err(I2cError::Timeout);
            }
        }
        if (regs::read_reg(i2c::STATUS) & i2c::STATUS_ERROR) == 0 {
            return Ok(());
        }
        delay_us(100);
    }
    Err(I2cError::Timeout)
}

/// Read and parse the UHD B200/B210 EEPROM identity from AT24C256C at `0xA0`.
pub fn read_b200_identity() -> EepromIdentity {
    EepromIdentity::read_from(|addr, buf| eeprom_read(0xA0, addr, buf))
}
