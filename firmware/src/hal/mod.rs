//! Pure-Rust bare-metal Hardware Abstraction Layer (HAL) for Cypress CYUSB3014 (FX3).

pub mod gctl;
pub mod gpif_dma;
pub mod gpio;
pub mod i2c;
pub mod spi;
pub mod usb;

use core::arch::asm;

/// System PLL frequency: 19.2 MHz crystal * 21 = 403.2 MHz.
pub const SYS_CLK_HZ: u32 = 19_200_000 * 21;
/// ARM926EJ-S CPU frequency: SYS_CLK / 2 = 201.6 MHz.
pub const CPU_CLK_HZ: u32 = SYS_CLK_HZ / 2;

/// Busy-wait microsecond delay calibrated for 201.6 MHz ARM926EJ-S.
/// Each loop iteration (`subs` + `bcs`) takes ~4 cycles at 201.6 MHz (~50 loops/us).
#[inline(never)]
pub fn delay_us(us: u32) {
    if us == 0 {
        return;
    }
    let loops = us.saturating_mul(CPU_CLK_HZ / 4 / 1_000_000);
    unsafe {
        asm!(
            "1: subs {c}, {c}, #1",
            "bcs 1b",
            c = inout(reg) loops => _,
            options(nomem, nostack)
        );
    }
}

/// Busy-wait millisecond delay.
pub fn delay_ms(ms: u32) {
    for _ in 0..ms {
        delay_us(1000);
    }
}
