//! FX3 Simple GPIO driver and B200/B210 FPGA control pin helpers.

#![allow(dead_code)]

use embassy_sync::waitqueue::AtomicWaker;
use portable_atomic::{AtomicBool, Ordering};

use crate::boot;
use crate::hal::delay_us;
use crate::hal::gctl::{
    GPIO_AUX_PWR_ON, GPIO_DONE, GPIO_FPGA_RESET, GPIO_FPGA_SB_SCL, GPIO_FPGA_SB_SDA, GPIO_FX3_CE,
    GPIO_FX3_MISO, GPIO_FX3_MOSI, GPIO_FX3_SCLK, GPIO_INIT_B, GPIO_PROGRAM_B, GPIO_SHDN_SW,
};
use crate::regs::{self, gctl, gpio, lpp, vic};

static INIT_B_ROSE: AtomicBool = AtomicBool::new(false);
static DONE_ROSE: AtomicBool = AtomicBool::new(false);
static GPIO_WAKER: AtomicWaker = AtomicWaker::new();

/// Ensure LPP (Low-Performance Peripherals) power domain is active.
pub fn ensure_lpp_power() {
    if (regs::read_reg(lpp::POWER) & lpp::POWER_ACTIVE) == 0 {
        regs::write_reg(lpp::POWER, lpp::POWER_RESETN);
        let mut guard = 0u32;
        while (regs::read_reg(lpp::POWER) & lpp::POWER_ACTIVE) == 0 {
            guard += 1;
            if guard > 100_000 {
                break;
            }
        }
    }
}

/// Initialize GPIO clocks, GPIO block power, and VIC interrupt vector.
pub fn init() {
    ensure_lpp_power();

    // Fast clock = SYS_CLK / 2, simple clock = fast / 2 (matching b200_gpio_init)
    regs::write_reg(
        gctl::GPIO_FAST_CLK,
        gctl::GPIO_FAST_CLK_EN
            | (1 << gctl::GPIO_FAST_CLK_SIMPLE_SHIFT) // div by 2
            | (3 << gctl::GPIO_FAST_CLK_SRC_SHIFT)    // SYS_CLK
            | (1 << gctl::GPIO_FAST_CLK_DIV_SHIFT),   // div by 2
    );
    delay_us(10);

    // Slow clock = fast / 32 (not actively used, kept running cleanly)
    regs::write_reg(gctl::GPIO_SLOW_CLK, gctl::GPIO_SLOW_CLK_EN | 31);
    delay_us(10);

    // Power up GPIO block
    regs::write_reg(gpio::POWER, gpio::POWER_RESETN);
    let mut guard = 0u32;
    while (regs::read_reg(gpio::POWER) & gpio::POWER_ACTIVE) == 0 {
        guard += 1;
        if guard > 100_000 {
            break;
        }
    }

    // Install VIC vector for GPIO interrupts (`INIT_B` and `DONE` rising edges)
    boot::vic_set_vector(vic::IRQ_GPIO_CORE, boot::__fx3_irq_gpio_core);
    boot::vic_enable(vic::IRQ_GPIO_CORE);
}

/// Configure a simple GPIO pin as push-pull output with initial level.
pub fn configure_output(pin: u8, high: bool) {
    if pin >= 61 {
        return;
    }
    let reg = gpio::SIMPLE + ((pin as usize) << 2);
    let val = gpio::SIMPLE_ENABLE
        | gpio::SIMPLE_DRIVE_HI_EN
        | gpio::SIMPLE_DRIVE_LO_EN
        | gpio::SIMPLE_INTR // W1C stale interrupt
        | if high { gpio::SIMPLE_OUT_VALUE } else { 0 };
    regs::write_reg(reg, val);
    enable_simple_override(pin);
}

/// Configure a simple GPIO pin as input with optional interrupt mode (`gpio::INTRMODE_*`).
pub fn configure_input(pin: u8, intr_mode: u32) {
    if pin >= 61 {
        return;
    }
    let reg = gpio::SIMPLE + ((pin as usize) << 2);
    let val = gpio::SIMPLE_ENABLE
        | gpio::SIMPLE_INPUT_EN
        | gpio::SIMPLE_INTR // W1C stale interrupt
        | ((intr_mode & 0x7) << gpio::SIMPLE_INTRMODE_SHIFT);
    regs::write_reg(reg, val);
    enable_simple_override(pin);
}

fn enable_simple_override(pin: u8) {
    if pin < 32 {
        regs::set_reg(gctl::GPIO_SIMPLE0, 1u32 << pin);
    } else {
        regs::set_reg(gctl::GPIO_SIMPLE1, 1u32 << (pin - 32));
    }
}

/// Drive a simple GPIO output pin.
#[inline]
pub fn set(pin: u8, high: bool) {
    if pin >= 61 {
        return;
    }
    let reg = gpio::SIMPLE + ((pin as usize) << 2);
    let cur = regs::read_reg(reg) & !(gpio::SIMPLE_INTR | gpio::SIMPLE_OUT_VALUE);
    regs::write_reg(reg, cur | if high { gpio::SIMPLE_OUT_VALUE } else { 0 });
}

/// Read the logic level of a simple GPIO pin.
#[inline]
pub fn get(pin: u8) -> bool {
    if pin >= 61 {
        return false;
    }
    let reg = gpio::SIMPLE + ((pin as usize) << 2);
    (regs::read_reg(reg) & gpio::SIMPLE_IN_VALUE) != 0
}

/// Configure all B200/B210 GPIOs for FPGA Slave Serial programming mode.
pub fn configure_for_fpga_programming() {
    crate::hal::gctl::configure_io_matrix(true);

    INIT_B_ROSE.store(false, Ordering::SeqCst);
    DONE_ROSE.store(false, Ordering::SeqCst);

    // Outputs
    configure_output(GPIO_FPGA_RESET, false);
    configure_output(GPIO_PROGRAM_B, true);
    configure_output(GPIO_FPGA_SB_SCL, true);
    configure_output(GPIO_FPGA_SB_SDA, true);

    // Inputs with rising-edge interrupts
    configure_input(GPIO_DONE, gpio::INTRMODE_POS_EDGE);
    configure_input(GPIO_INIT_B, gpio::INTRMODE_POS_EDGE);
}

/// Configure all B200/B210 GPIOs for normal 32-bit Slave FIFO runtime mode.
pub fn configure_for_slfifo() {
    crate::hal::gctl::configure_io_matrix(false);

    // Outputs
    configure_output(GPIO_FPGA_RESET, false);
    configure_output(GPIO_SHDN_SW, true);
    configure_output(GPIO_FX3_SCLK, false);
    configure_output(GPIO_FX3_CE, true);
    configure_output(GPIO_FX3_MOSI, false);
    configure_output(GPIO_FPGA_SB_SCL, true);
    configure_output(GPIO_FPGA_SB_SDA, true);

    // Inputs (no interrupts needed in SLFIFO runtime mode)
    configure_input(GPIO_FX3_MISO, gpio::INTRMODE_NONE);
    configure_input(GPIO_AUX_PWR_ON, gpio::INTRMODE_NONE);
    configure_input(GPIO_PROGRAM_B, gpio::INTRMODE_NONE);
    configure_input(GPIO_INIT_B, gpio::INTRMODE_NONE);
    configure_input(GPIO_DONE, gpio::INTRMODE_NONE);
}

pub fn clear_fpga_edge_flags() {
    INIT_B_ROSE.store(false, Ordering::SeqCst);
    DONE_ROSE.store(false, Ordering::SeqCst);
}

pub fn init_b_ready() -> bool {
    INIT_B_ROSE.load(Ordering::Acquire) || get(GPIO_INIT_B)
}

pub fn done_ready() -> bool {
    DONE_ROSE.load(Ordering::Acquire) || get(GPIO_DONE)
}

/// GPIO core ISR invoked from `__fx3_irq_gpio_core`.
#[unsafe(no_mangle)]
pub extern "C" fn fx3_isr_gpio_core() {
    let intr0 = regs::read_reg(gpio::INTR0);
    let intr1 = regs::read_reg(gpio::INTR1);

    if (intr0 & (1u32 << GPIO_DONE)) != 0 {
        let reg = gpio::SIMPLE + ((GPIO_DONE as usize) << 2);
        regs::set_reg(reg, gpio::SIMPLE_INTR);
        if get(GPIO_DONE) {
            DONE_ROSE.store(true, Ordering::Release);
            GPIO_WAKER.wake();
        }
    }

    if (intr1 & (1u32 << (GPIO_INIT_B - 32))) != 0 {
        let reg = gpio::SIMPLE + ((GPIO_INIT_B as usize) << 2);
        regs::set_reg(reg, gpio::SIMPLE_INTR);
        if get(GPIO_INIT_B) {
            INIT_B_ROSE.store(true, Ordering::Release);
            GPIO_WAKER.wake();
        }
    }

    // Acknowledge VIC
    boot::vic_ack();
}
