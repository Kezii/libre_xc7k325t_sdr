//! Open-source, blob-free Rust + Embassy firmware for OpenSourceSDRLab USRP B210 Kintex-7
//! Cypress CYUSB3014-BZXC (FX3, ARM926EJ-S, 512 KB SRAM, 19.2 MHz crystal).

#![no_std]
#![no_main]

mod b200_logic;
mod b200_proto;
mod boot;
mod gpif_table;
mod hal;
mod regs;

use core::panic::PanicInfo;

use embassy_executor::{Executor, Spawner};
use embassy_usb::{Builder, Config, EndpointOptions, UsbDevice, UsbVersion};
use embassy_usb_driver::{Direction, EndpointAddress};
use static_cell::StaticCell;

use crate::b200_logic::{EepromIdentity, Fx3State};
use crate::b200_proto::{
    B200Handler, FPGA_CMD_SIGNAL, FpgaCmd, get_fx3_state, set_fx3_state,
};
use crate::hal::usb::Fx3UsbDriver;
use crate::hal::{delay_ms, gctl, gpif_dma, gpio, i2c, spi};

#[cfg(feature = "cdc-debug")]
use embassy_usb::class::cdc_acm::device::{CdcAcmClass, Config as CdcConfig, State as CdcState};

static EXECUTOR: StaticCell<Executor> = StaticCell::new();
static IDENTITY: StaticCell<EepromIdentity> = StaticCell::new();
static CONFIG_DESC_BUF: StaticCell<[u8; 256]> = StaticCell::new();
static BOS_DESC_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static MSOS_DESC_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static CONTROL_BUF: StaticCell<[u8; 512]> = StaticCell::new();
static B200_HANDLER: StaticCell<B200Handler> = StaticCell::new();

#[cfg(feature = "cdc-debug")]
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    boot::disable_irq();
    // Auto-recover to the stock EEPROM bootloader instead of hanging the USB port.
    gctl::hard_reset();
}

/// Rust entry point invoked from `boot.rs` (`__fx3_reset_entry`) after TCM, stacks,
/// and `.bss` initialization.
#[unsafe(no_mangle)]
pub extern "C" fn __fx3_rust_main() -> ! {
    // 1. CPU caches (I-cache on, D-cache off for deterministic DMA coherency) & VIC vectors
    boot::init_caches();
    boot::init_vic();

    // 2. 19.2 MHz crystal PLL -> SYS_CLK 403.2 MHz, CPU 201.6 MHz, DMA/MMIO 100.8 MHz
    gctl::init_clock();
    gctl::configure_io_matrix(true);

    // 3. GPIO & I2C init + read AT24C256C EEPROM identity (VID, PID, serial)
    gpio::init();
    i2c::init();
    let id: &'static EepromIdentity = IDENTITY.init(i2c::read_b200_identity());

    // 4. Enable global ARM IRQs so Embassy tasks and USB/DMA/GPIO ISRs operate
    boot::enable_irq();

    // 5. Launch Embassy async executor
    let executor = EXECUTOR.init(Executor::new());
    executor.run(|spawner| {
        spawner.spawn(app_init_task(spawner, id).unwrap());
    });
}

#[embassy_executor::task]
async fn app_init_task(spawner: Spawner, id: &'static EepromIdentity) {
    set_fx3_state(Fx3State::Busy);

    let driver = Fx3UsbDriver::new();

    let mut config = Config::new(id.vid, id.pid);
    config.bcd_usb = UsbVersion::Three;
    config.max_packet_size_0 = 9; // 2^9 = 512 bytes for SuperSpeed EP0
    config.manufacturer = Some(id.manufacturer_str());
    config.product = Some(id.product_str());
    config.serial_number = Some(id.serial_str());
    config.self_powered = false;
    config.max_power = 8; // 8 mA (1 unit at SS, matching stock B200 descriptor)

    #[cfg(not(feature = "cdc-debug"))]
    {
        config.composite_with_iads = false;
        config.device_class = 0xFF;
        config.device_sub_class = 0x00;
        config.device_protocol = 0x00;
    }
    #[cfg(feature = "cdc-debug")]
    {
        config.composite_with_iads = true;
        config.device_class = 0xEF;
        config.device_sub_class = 0x02;
        config.device_protocol = 0x01;
    }

    let mut builder = Builder::new(
        driver,
        config,
        CONFIG_DESC_BUF.init([0; 256]),
        BOS_DESC_BUF.init([0; 64]),
        MSOS_DESC_BUF.init([0; 64]),
        CONTROL_BUF.init([0; 512]),
    );

    // Register UHD USRP B200/B210 vendor request handler
    let handler = B200_HANDLER.init(B200Handler::new());
    builder.handler(handler);

    // 5 Vendor-specific interfaces matching `b200_usb_descriptors.c`:
    //   IF0: control / no endpoints
    //   IF1: Bulk OUT 0x02 (TX Data, burst 16 — max USB 3.0 AN86947 throughput)
    //   IF2: Bulk IN  0x86 (RX Data, burst 16 — max USB 3.0 AN86947 throughput)
    //   IF3: Bulk OUT 0x04 (CTRL,    burst 8)
    //   IF4: Bulk IN  0x88 (RESP,    burst 8)
    let mut data_bulk_opts = EndpointOptions::new();
    data_bulk_opts.max_burst = 15; // bMaxBurst = 15 => 16 packets/burst (16 KB/burst, AN86947 max)

    let mut ctrl_bulk_opts = EndpointOptions::new();
    ctrl_bulk_opts.max_burst = 7; // bMaxBurst = 7 => 8 packets/burst

    {
        let mut func = builder.function(0xFF, 0x00, 0x00);

        // Interface 0: 0 endpoints
        {
            let mut iface = func.interface();
            let _alt = iface.alt_setting(0xFF, 0x00, 0x00, None);
        }
        // Interface 1: EP 0x02 OUT (DATA TX)
        {
            let mut iface = func.interface();
            let mut alt = iface.alt_setting(0xFF, 0x00, 0x00, None);
            let _ep = alt.endpoint_bulk_out(
                Some(EndpointAddress::from_parts(2, Direction::Out)),
                data_bulk_opts,
            );
        }
        // Interface 2: EP 0x86 IN (DATA RX)
        {
            let mut iface = func.interface();
            let mut alt = iface.alt_setting(0xFF, 0x00, 0x00, None);
            let _ep = alt.endpoint_bulk_in(
                Some(EndpointAddress::from_parts(6, Direction::In)),
                data_bulk_opts,
            );
        }
        // Interface 3: EP 0x04 OUT (CTRL)
        {
            let mut iface = func.interface();
            let mut alt = iface.alt_setting(0xFF, 0x00, 0x00, None);
            let _ep = alt.endpoint_bulk_out(
                Some(EndpointAddress::from_parts(4, Direction::Out)),
                ctrl_bulk_opts,
            );
        }
        // Interface 4: EP 0x88 IN (RESP)
        {
            let mut iface = func.interface();
            let mut alt = iface.alt_setting(0xFF, 0x00, 0x00, None);
            let _ep = alt.endpoint_bulk_in(
                Some(EndpointAddress::from_parts(8, Direction::In)),
                ctrl_bulk_opts,
            );
        }
    }

    // Optional USB CDC-ACM debug serial interface (`--features cdc-debug`)
    #[cfg(feature = "cdc-debug")]
    let cdc = {
        let state = CDC_STATE.init(CdcState::new());
        CdcAcmClass::new(&mut builder, state, CdcConfig::new())
    };

    let usb = builder.build();
    set_fx3_state(Fx3State::Unconfigured);

    spawner.spawn(usb_task(usb).unwrap());
    spawner.spawn(fpga_config_task().unwrap());

    #[cfg(feature = "cdc-debug")]
    spawner.spawn(cdc_debug_task(cdc).unwrap());
}

#[embassy_executor::task]
async fn usb_task(mut usb: UsbDevice<'static, Fx3UsbDriver<'static>>) {
    usb.run().await;
}

/// Async FPGA Slave Serial programming & GPIF II bring-up state machine task.
#[embassy_executor::task]
async fn fpga_config_task() {
    loop {
        match FPGA_CMD_SIGNAL.wait().await {
            FpgaCmd::ConfigStart => {
                let prev = get_fx3_state();
                if prev == Fx3State::Error {
                    continue;
                }
                if prev == Fx3State::Running {
                    gpif_dma::disable_gpif();
                }
                set_fx3_state(Fx3State::Busy);
                gpio::configure_for_fpga_programming();
                spi::init();
                set_fx3_state(Fx3State::FpgaReady);
            }
            FpgaCmd::BitstreamStart => {
                if get_fx3_state() != Fx3State::FpgaReady {
                    continue;
                }
                if spi::fpga_reset_start(1000) {
                    set_fx3_state(Fx3State::ConfiguringFpga);
                } else {
                    set_fx3_state(Fx3State::Unconfigured);
                }
            }
            FpgaCmd::BitstreamDone => {
                if get_fx3_state() != Fx3State::ConfiguringFpga {
                    continue;
                }
                set_fx3_state(Fx3State::Busy);
                spi::deinit();
                gpio::configure_for_slfifo();
                gpif_dma::init_gpif();
                set_fx3_state(Fx3State::Running);
            }
            FpgaCmd::ResetDevice => {
                // Allow EP0 STATUS stage to complete before hard reset
                delay_ms(50);
                gctl::hard_reset();
            }
        }
    }
}

#[cfg(feature = "cdc-debug")]
#[embassy_executor::task]
async fn cdc_debug_task(mut cdc: CdcAcmClass<'static, Fx3UsbDriver<'static>>) {
    let mut rx_buf = [0u8; 512];
    loop {
        cdc.wait_connection().await;
        let _ = cdc
            .write_packet(b"\r\n[B210-FX3-RS] Embassy USB 3.0 debug console ready\r\n")
            .await;

        while let Ok(n) = cdc.read_packet(&mut rx_buf).await {
            if n == 0 {
                continue;
            }
            match rx_buf[0] {
                b's' | b'S' => {
                    let st = get_fx3_state() as u8;
                    let spd = hal::usb::current_usb_speed_code();
                    let msg = [
                        b'S', b'T', b'=', b'0' + (st & 0x0F), b' ',
                        b'U', b'S', b'B', b'=', b'0' + (spd & 0x0F), b'\r', b'\n',
                    ];
                    let _ = cdc.write_packet(&msg).await;
                }
                b'r' | b'R' => {
                    gpif_dma::gpif_reset();
                    let _ = cdc.write_packet(b"GPIF reset OK\r\n").await;
                }
                _ => {
                    let _ = cdc.write_packet(b"cmds: [s]tatus [r]eset-gpif\r\n").await;
                }
            }
        }
    }
}
