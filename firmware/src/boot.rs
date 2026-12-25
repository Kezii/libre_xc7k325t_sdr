//! ARM926EJ-S startup, vector table, CP15 cache/TCM helpers, VIC dispatch,
//! and `critical-section` implementation for Cypress FX3 (CYUSB3014).

#![allow(dead_code)]

use core::arch::{asm, global_asm};

use crate::regs::{self, vic};

// ARM926EJ-S vector table + `_start` entry point + IRQ trampolines.
//
// When installed to ITCM base `0x0000_0000`, the IRQ vector at `0x0000_0018`
// executes `ldr pc, [pc, #-0x120]` which loads `*(uint32_t *)0xFFFF_FF00`
// (`FX3_VIC_ADDRESS`) directly into PC!
global_asm!(
    r#"
    .section .vectors, "ax"
    .arm
    .align 4
    .global _start
    .global __fx3_vectors_start
    .global __fx3_vectors_end

__fx3_vectors_start:
_start:
    ldr pc, ._vec_reset
    b .
    b .
    b .
    b .
    b .
    ldr pc, [pc, #-0x120]   @ 0x18 + 8 - 0x120 = 0xFFFFFF00 (FX3_VIC_ADDRESS)
    b .

._vec_reset:
    .word __fx3_reset_entry
__fx3_vectors_end:

    .text
    .arm
    .align 4
    .global __fx3_reset_entry
__fx3_reset_entry:
    @ Disable IRQ and FIQ, enter FIQ mode
    msr cpsr_c, #0xD1

    @ Enable DTCM at 0x10000000 (size=4 => 512 << 4 = 8 KB)
    mov r0, #0x10000000
    orr r0, r0, #0x11
    mcr p15, 0, r0, c9, c1, 0

    @ Enable ITCM at 0x00000000 (size=5 => 512 << 5 = 16 KB)
    mov r0, #0x00000000
    orr r0, r0, #0x15
    mcr p15, 0, r0, c9, c1, 1

    @ Initialize stacks for all ARM modes in DTCM (8-byte aligned)
    ldr sp, =__stack_firq
    msr cpsr_c, #0xD7       @ Abort
    ldr sp, =__stack_abort
    msr cpsr_c, #0xDB       @ Undefined
    ldr sp, =__stack_undef
    msr cpsr_c, #0xD2       @ IRQ
    ldr sp, =__stack_irq
    msr cpsr_c, #0xD3       @ Supervisor
    ldr sp, =__stack_super
    msr cpsr_c, #0xDF       @ System (used by Rust main / Embassy)
    ldr sp, =__stack_sys

    @ Zero .bss section
    ldr r0, =__bss_start__
    ldr r1, =__bss_end__
    mov r2, #0
1:
    cmp r0, r1
    strlo r2, [r0], #4
    blo 1b

    @ Branch to Rust entry point (never returns)
    bl __fx3_rust_main
2:
    b 2b

    @ Generic ARM926EJ-S IRQ trampoline macro:
    @ Saves caller-saved registers (6 regs = 24 bytes => preserves 8-byte SP alignment),
    @ calls a Rust `extern "C"` ISR, then restores CPSR and returns from IRQ.
    .macro FX3_IRQ_TRAMPOLINE tramp_name, rust_fn
    .arm
    .align 4
    .global \tramp_name
\tramp_name:
    sub lr, lr, #4
    stmfd sp!, {{r0-r3, r12, lr}}
    bl \rust_fn
    ldmfd sp!, {{r0-r3, r12, pc}}^
    .endm

    FX3_IRQ_TRAMPOLINE __fx3_irq_usb_core,   fx3_isr_usb_core
    FX3_IRQ_TRAMPOLINE __fx3_irq_usb_dma,    fx3_isr_usb_dma
    FX3_IRQ_TRAMPOLINE __fx3_irq_gctl_power, fx3_isr_gctl_power
    FX3_IRQ_TRAMPOLINE __fx3_irq_pib_core,   fx3_isr_pib_core
    FX3_IRQ_TRAMPOLINE __fx3_irq_gpio_core,  fx3_isr_gpio_core
    "#
);

unsafe extern "C" {
    static __fx3_vectors_start: u32;
    static __fx3_vectors_end: u32;
    pub fn __fx3_irq_usb_core();
    pub fn __fx3_irq_usb_dma();
    pub fn __fx3_irq_gctl_power();
    pub fn __fx3_irq_pib_core();
    pub fn __fx3_irq_gpio_core();
}

/// Clean entire D-cache using ARM926EJ-S test-and-clean loop.
#[inline(always)]
pub fn clean_dcache_all() {
    unsafe {
        asm!(
            "1: mrc p15, 0, apsr_nzcv, c7, c10, 3",
            "bne 1b",
            options(nomem, nostack)
        );
    }
}

/// Invalidate entire I-cache and D-cache.
#[inline(always)]
pub fn invalidate_caches_all() {
    unsafe {
        asm!("mcr p15, 0, {z}, c7, c7, 0", z = in(reg) 0u32, options(nomem, nostack));
    }
}

/// Invalidate entire I-cache.
#[inline(always)]
pub fn invalidate_icache_all() {
    unsafe {
        asm!("mcr p15, 0, {z}, c7, c5, 0", z = in(reg) 0u32, options(nomem, nostack));
    }
}

/// Clean a single 32-byte D-cache line by MVA (for DMA TX coherency).
#[inline(always)]
pub fn clean_dcache_line(addr: usize) {
    let aligned = (addr as u32) & !0x1F;
    unsafe {
        asm!("mcr p15, 0, {a}, c7, c10, 1", a = in(reg) aligned, options(nostack));
    }
}

/// Invalidate a single 32-byte D-cache line by MVA (for DMA RX coherency).
#[inline(always)]
pub fn invalidate_dcache_line(addr: usize) {
    let aligned = (addr as u32) & !0x1F;
    unsafe {
        asm!("mcr p15, 0, {a}, c7, c6, 1", a = in(reg) aligned, options(nostack));
    }
}

/// Clean a memory range by 32-byte cache lines and drain write buffer.
pub fn clean_dcache_range(addr: usize, len: usize) {
    if len == 0 {
        return;
    }
    let mut cur = addr & !0x1F;
    let end = addr.saturating_add(len);
    while cur < end {
        clean_dcache_line(cur);
        cur += 32;
    }
    drain_write_buffer();
}

/// Invalidate a memory range by 32-byte cache lines.
pub fn invalidate_dcache_range(addr: usize, len: usize) {
    if len == 0 {
        return;
    }
    let mut cur = addr & !0x1F;
    let end = addr.saturating_add(len);
    while cur < end {
        invalidate_dcache_line(cur);
        cur += 32;
    }
}

/// Drain ARM926EJ-S write buffer (DSB equivalent on ARMv5TE).
#[inline(always)]
pub fn drain_write_buffer() {
    unsafe {
        asm!("mcr p15, 0, {z}, c7, c10, 4", z = in(reg) 0u32, options(nostack));
    }
}

/// Initialize ARM926EJ-S caches: enable I-cache, disable D-cache (matching stock B200 FW
/// for deterministic DMA coherency without extra cache maintenance overhead).
pub fn init_caches() {
    clean_dcache_all();
    invalidate_caches_all();
    unsafe {
        let mut creg: u32;
        asm!("mrc p15, 0, {r}, c1, c0, 0", r = out(reg) creg, options(nomem, nostack));
        // Enable I-cache (bit 12), disable D-cache (bit 2), low vectors at 0x00000000 (bit 13 = 0)
        creg |= 1 << 12;
        creg &= !((1 << 2) | (1 << 13));
        asm!("mcr p15, 0, {r}, c1, c0, 0", r = in(reg) creg, options(nomem, nostack));
    }
}

/// Copy exception vector table into ITCM `0x0000_0000` and initialize VIC.
pub fn init_vic() {
    regs::write_reg(vic::INT_CLEAR, !0u32);
    regs::write_reg(vic::INT_SELECT, 0); // All IRQs (not FIQ)
    regs::write_reg(vic::PRIORITY_MASK, 0xFFFF);

    // Copy vector table to ITCM at 0x0000_0000
    unsafe {
        let src = &raw const __fx3_vectors_start;
        let end = &raw const __fx3_vectors_end;
        let count = end.offset_from(src) as usize;
        let dst = 0x0000_0000usize as *mut u32;
        for i in 0..count {
            core::ptr::write_volatile(dst.add(i), core::ptr::read_volatile(src.add(i)));
        }
    }

    clean_dcache_all();
    invalidate_icache_all();

    // Ensure CP15 V bit (bit 13) is 0 so vectors are at 0x0000_0000
    unsafe {
        let mut creg: u32;
        asm!("mrc p15, 0, {r}, c1, c0, 0", r = out(reg) creg, options(nomem, nostack));
        creg &= !(1 << 13);
        asm!("mcr p15, 0, {r}, c1, c0, 0", r = in(reg) creg, options(nomem, nostack));
    }
}

/// Install a vectored IRQ trampoline address into the VIC table.
pub fn vic_set_vector(irq: u32, handler: unsafe extern "C" fn()) {
    let addr = handler as usize as u32;
    regs::write_reg(vic::VEC_ADDRESS + ((irq as usize) << 2), addr);
    regs::write_reg(vic::VECT_PRIORITY + ((irq as usize) << 2), 8);
}

/// Enable a VIC interrupt line.
#[inline(always)]
pub fn vic_enable(irq: u32) {
    regs::write_reg(vic::INT_ENABLE, 1u32 << irq);
}

/// Disable a VIC interrupt line.
#[inline(always)]
pub fn vic_disable(irq: u32) {
    regs::write_reg(vic::INT_CLEAR, 1u32 << irq);
}

/// Acknowledge end of IRQ to VIC.
#[inline(always)]
pub fn vic_ack() {
    regs::write_reg(vic::ADDRESS, 0);
}

/// Enable CPSR IRQ (and FIQ) interrupts globally.
#[inline(always)]
pub fn enable_irq() {
    unsafe {
        let mut cpsr: u32;
        asm!("mrs {r}, cpsr", r = out(reg) cpsr, options(nostack, preserves_flags));
        cpsr &= !0x80; // Clear I bit (enable IRQ)
        asm!("msr cpsr_c, {r}", r = in(reg) cpsr, options(nostack, preserves_flags));
    }
}

/// Disable CPSR IRQ and FIQ interrupts globally.
#[inline(always)]
pub fn disable_irq() {
    unsafe {
        let mut cpsr: u32;
        asm!("mrs {r}, cpsr", r = out(reg) cpsr, options(nostack, preserves_flags));
        cpsr |= 0xC0;
        asm!("msr cpsr_c, {r}", r = in(reg) cpsr, options(nostack, preserves_flags));
    }
}

/// `critical-section` implementation for ARM926EJ-S using CPSR I|F bits.
struct Fx3CriticalSection;
critical_section::set_impl!(Fx3CriticalSection);

unsafe impl critical_section::Impl for Fx3CriticalSection {
    #[inline]
    unsafe fn acquire() -> critical_section::RawRestoreState {
        let cpsr: u32;
        unsafe {
            // Do NOT pass `nomem`: LLVM must treat IRQ disable as a full memory barrier
            // so loads/stores inside the critical section are never hoisted outside it.
            asm!(
                "mrs {cpsr}, cpsr",
                "orr {tmp}, {cpsr}, #0xC0",
                "msr cpsr_c, {tmp}",
                cpsr = out(reg) cpsr,
                tmp = out(reg) _,
                options(nostack, preserves_flags)
            );
        }
        cpsr
    }

    #[inline]
    unsafe fn release(restore_state: critical_section::RawRestoreState) {
        unsafe {
            // Do NOT pass `nomem`: prevent LLVM from sinking memory accesses past IRQ enable.
            asm!(
                "msr cpsr_c, {cpsr}",
                cpsr = in(reg) restore_state,
                options(nostack, preserves_flags)
            );
        }
    }
}

// ---------------------------------------------------------------------------
// ARMv5TE libatomic shims for `core::sync::atomic` load/store used by
// upstream crates (e.g. `embassy-usb` CDC-ACM `AtomicBool`).
// Single-core ARM926EJ-S executes aligned 1/2/4-byte loads/stores atomically
// and we wrap with `critical_section::with` + compiler fence for full ordering.
// ---------------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __atomic_load_1(src: *const u8, _ordering: i32) -> u8 {
    critical_section::with(|_| unsafe { core::ptr::read_volatile(src) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __atomic_store_1(dst: *mut u8, val: u8, _ordering: i32) {
    critical_section::with(|_| unsafe { core::ptr::write_volatile(dst, val) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __atomic_load_2(src: *const u16, _ordering: i32) -> u16 {
    critical_section::with(|_| unsafe { core::ptr::read_volatile(src) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __atomic_store_2(dst: *mut u16, val: u16, _ordering: i32) {
    critical_section::with(|_| unsafe { core::ptr::write_volatile(dst, val) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __atomic_load_4(src: *const u32, _ordering: i32) -> u32 {
    critical_section::with(|_| unsafe { core::ptr::read_volatile(src) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __atomic_store_4(dst: *mut u32, val: u32, _ordering: i32) {
    critical_section::with(|_| unsafe { core::ptr::write_volatile(dst, val) })
}
