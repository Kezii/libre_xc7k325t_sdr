/*
 * Linker script for Cypress CYUSB3014-BZXC (FX3, ARM926EJ-S, 512 KB SRAM)
 * OpenSourceSDRLab USRP B210 Kintex-7 open-source Rust/Embassy firmware.
 *
 * Memory Map (compatible with stock B200 FX3 EEPROM bootloader):
 *   ITCM:        0x00000000 .. 0x00003FFF (16 KB, vectors installed at 0x00000000 at boot)
 *   DTCM:        0x10000000 .. 0x10001FFF (8 KB, ARM mode stacks)
 *   DMA Descr:   0x40000000 .. 0x40002FFF (12 KB, 768 x 16-byte hardware DMA descriptors)
 *   System RAM:  0x40003000 .. 0x4002FFFF (180 KB, .text / .rodata / .data / .bss)
 *   DMA Buffers: 0x40030000 .. 0x4007FFFF (320 KB, 32-byte aligned NOLOAD DMA buffers)
 */

ENTRY(_start)

MEMORY
{
    ITCM (rwx)       : ORIGIN = 0x00000100, LENGTH = 16K - 0x100
    DTCM (rw)        : ORIGIN = 0x10000000, LENGTH = 8K
    SYSRAM (rwx)     : ORIGIN = 0x40003000, LENGTH = 0x0002D000
    DMABUF (rw)      : ORIGIN = 0x40030000, LENGTH = 0x00050000
}

/* ARM926EJ-S stacks in DTCM (8-byte aligned for AAPCS) */
__stack_super = 0x10000200; /* 512 B */
__stack_irq   = 0x10000600; /* 1 KB  */
__stack_firq  = 0x10000700; /* 256 B */
__stack_abort = 0x10000780; /* 128 B */
__stack_undef = 0x10000800; /* 128 B */
__stack_sys   = 0x10002000; /* 6 KB  */

PHDRS
{
    text   PT_LOAD FLAGS(5); /* R_X */
    data   PT_LOAD FLAGS(6); /* RW_ */
    dmabuf PT_LOAD FLAGS(6); /* RW_ */
}

SECTIONS
{
    .text :
    {
        KEEP(*(.vectors*))
        *(.init*)
        *(.text*)
        *(.fini*)
        *(.rodata*)
        . = ALIGN(4);
    } > SYSRAM :text

    .data :
    {
        *(.init_array*)
        *(.fini_array*)
        *(.got*)
        *(.data*)
        . = ALIGN(4);
    } > SYSRAM :data

    .bss (NOLOAD) :
    {
        . = ALIGN(4);
        __bss_start__ = .;
        *(.bss*)
        *(COMMON)
        . = ALIGN(4);
        __bss_end__ = .;
    } > SYSRAM :data

    .dma_buffers (NOLOAD) :
    {
        . = ALIGN(32);
        __dma_buf_start__ = .;
        *(.dma_buffers*)
        . = ALIGN(32);
        __dma_buf_end__ = .;
    } > DMABUF :dmabuf

    /DISCARD/ :
    {
        *(.ARM.exidx*)
        *(.ARM.extab*)
        *(.eh_frame*)
        *(.comment*)
    }
}
