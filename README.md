# libre_xc7k325t_sdr

**100% open-source, blob-free firmware (Rust + Embassy) and FPGA gateware (Yosys + OpenXC7) for the OpenSourceSDRLab USRP B210 Kintex-7 (`XC7K325T-2FBG676I` + `CYUSB3014` FX3 + `AD9361`).**

- **Zero Vivado. Zero Xilinx proprietary `.xci`/`.edif` IP cores.**
- **Zero Cypress FX3 SDK. Zero ThreadX RTOS blobs.**
- **100% drop-in compatible** with stock **UHD** (`uhd_usrp_probe`, `multi_usrp`) and stock **SoapySDR** (`driver=uhd`, including `wirefmt=sc12` and `sc16`).
- **Proven on real hardware** up to **384.84 MB/s full-duplex** (96.2% of the 400 MB/s GPIF II 32-bit @ 100 MHz bus ceiling) with **zero overflows, zero underruns, zero sequence errors, zero timestamp gaps**, plus real over-the-air WBFM stereo demodulation (`19.000 kHz` stereo pilot at **+39.9 dB SNR**).

---

## Architecture Overview

```
Host PC (Linux / UHD / SoapySDR)
        │  USB 3.0 SuperSpeed (5 Gbps, bMaxBurst=15, 256 KB AUTO DMA rings)
        ▼
┌──────────────────────────────────────────────────────────┐
│ Cypress CYUSB3014 (FX3, ARM926EJ-S, 512 KB SRAM)         │
│ Pure Rust `no_std` + `embassy-executor` + `embassy-usb`  │
│  • 39.9 KB firmware (4.5× smaller than stock 182 KB)     │
│  • Zero-copy AUTO DMA (8×16 KB TX + 8×16 KB RX)          │
│  • Optional composite USB CDC-ACM debug serial console   │
│  • Full UHD B200 vendor protocol (VREQ 1:1 parity)       │
└───────────────────────────┬──────────────────────────────┘
                            │  32-bit @ 100 MHz GPIF II (400 MB/s)
                            ▼
┌──────────────────────────────────────────────────────────┐
│ Xilinx Kintex-7 XC7K325T-2FBG676I                        │
│ Yosys + OpenXC7 `nextpnr-xilinx` + `prjxray`             │
│  • Clean-room IP: MMCME2_ADV clock gen, BUFG/BUFGCE I/O, │
│    async FWFT BRAM/LUTRAM FIFOs, 47-tap symmetric        │
│    half-band decimators (`hbdec1`/`hbdec2`), DSP macros  │
│  • Fixed lossless `sc12` packing (fixes upstream Ettus   │
│    `12'h3FF -> 12'h7FF` saturation bug + unpacker reset) │
│  • Zero SRL primitives (`RAM32M` FWFT + reg shift regs)  │
│  • Auto-baud GNSS UART (`ENABLE_GNSS_UART=1`) + 1PPS     │
└───────────────────────────┬──────────────────────────────┘
                            │  12-bit CMOS DDR (up to 61.44 MHz)
                            ▼
                 Analog Devices AD9361 (2T2R)
```

---

## Repository Layout

| Path | Description |
|---|---|
| `firmware/` | Pure Rust `no_std` + Embassy FX3 USB 3.0 firmware (`armv5te-fx3-none-eabi`), bare-metal HAL (`gctl`, `gpio`, `i2c`, `spi`, `gpif_dma`, `usb`), UHD B200 protocol handler, GPIF II state table, Intel HEX validator |
| `gateware/rtl/open_ip/` | Clean-room open-source replacements for all Xilinx/CoreGen IP cores (`b200_clk_gen`, `b200_io`, `open_async_fifo_fwft`, `fifo_4k_2clk`, `fifo_short_2clk`, `open_hbdec47`, `hbdec1`, `hbdec2`, `MULT_MACRO`, `add_then_mac`, `axi_fifo_short`, `srl`, plus fixed `chdr_16sc_to_12sc`, `chdr_12sc_to_16sc`, `clip_reg`, `ram_2port`) |
| `gateware/rtl/top/b200.v` | Clean-room adapted Kintex-7 top-level (141 active pins with GNSS UART enabled by default) |
| `gateware/rtl/usrp3/` | Vendored LGPL-3.0-or-later Ettus USRP3 core/DSP/VITA/GPIF2 Verilog modules |
| `gateware/rtl/board/` | OpenSourceSDRLab B210 Kintex-7 board helpers (`edge_detect.v`, `pps_switch.v`) |
| `gateware/constraints/` | OpenXC7 XDC constraints (`b210_openxc7.xdc` + optional `b210_openxc7_gnss.xdc`) |
| `gateware/tb/` | Self-checking Icarus Verilog testbenches (8 testbenches + `hb47.coe` bit-exact verifier) |
| `tools/` | `gpif_gen.py` (GPIF II XML-to-Rust compiler), `bit2bin.py` (`.bit` → raw `.bin` + `bitread` verifier), `audit_fasm.py` (electrical/pinout safety auditor), `gnss_ubx_init.py` (u-blox MAX-M10S UHD/1PPS setup), `bench_b210.cpp` (UHD throughput & integrity benchmark) |

---

## Key Improvements & Bug Fixes Over Stock

1. **Fixed `sc12` (12-bit packed) saturation bug (`gateware/rtl/open_ip/chdr_16sc_to_12sc.v`):**
   Upstream Ettus RTL saturates `q1`/`i1` (every second sample) to `12'h3FF` (+1023) instead of `12'h7FF` (+2047), clipping half of positive full-scale dynamic range on strong signals. Fixed to `12'h7FF`, removed inferred latch (`default:` branch), and added missing `in_exline`/`has_exline` reset in `chdr_12sc_to_16sc.v`.
2. **Full-rate Full-Duplex via `sc12`:**
   Because the AD9361 ADC/DAC is natively 12-bit, `sc16` wastes 25% of USB/GPIF bandwidth on 4 padding bits per I/Q component at `decim=1`. Lossless `sc12` cuts wire bandwidth by 25%, unlocking **full 61.44 MS/s 1R1T** and **full 30.72 MS/s × 2 2R2T simultaneous RX+TX** (`369.47 MB/s` over USB 3.0) with zero errors.
3. **Lightweight, Flexible Rust + Embassy FX3 Firmware (`39.9 KB`):**
   - `bMaxBurst = 15` (16 KB USB 3.0 SuperSpeed bursts) and `8 × 16 KB` AUTO DMA rings in both directions (`256 KB` SRAM total).
   - **Composite USB devices:** Build with `--features cdc-debug` (`make -C firmware cdc`) to expose a Linux `/dev/ttyACM0` debug console alongside all 5 UHD interfaces over the same USB 3.0 link.
4. **Onboard GNSS (`u-blox MAX-M10S`) with Auto-Baud UART & Hardware 1PPS:**
   - Enabled by default (`ENABLE_GNSS_UART=1`, pins `A14`/`B14` with `PULLTYPE PULLUP`).
   - `gateware/rtl/open_ip/cvita_uart.v` passively auto-detects `9600 / 38400 / 115200 bps`, locking automatically onto the factory 9600 bps MAX-M10S NMEA stream even though UHD sends 115200 bps, while remaining 100% compatible with 115200 bps Jackson Labs GPSDOs.
   - `tools/gnss_ubx_init.py` sends a volatile RAM-only `UBX-CFG-VALSET` switching the MAX-M10S talker ID from `$GN` to `$GP` (enabling stock UHD `gps_gpgga`, `gps_gprmc`, `gps_time`, `gps_locked` sensors) and optionally enabling unlocked 1PPS (`--unlocked-pps`).
5. **OpenXC7 / Yosys Clean-Room Hardening:**
   - Avoids `nextpnr-xilinx` `SRLC32E` `WEMUX.CE`/`DOUTMUX.MC31` silicon bugs via `RAM32M` FWFT `axi_fifo_short`, register `srl`, and `-nosrl`.
   - Fixes Yosys unconnected `.reset` X-propagation on `clip_reg` (which otherwise folds `ddc_chain` strobe to `0`).
   - Replaces `BUFR` (missing from Kintex-7 chipdb) with balanced `IBUF -> BUFG / BUFGCE` clocking.

---

## Building From Source

### 1. FX3 Firmware (Rust + Embassy)

**Prerequisites:**
- Rust toolchain with `rust-src` component (`rustup component add rust-src`)
- GNU Arm Embedded binutils (`arm-none-eabi-ld`, `arm-none-eabi-objcopy`, `arm-none-eabi-size`)
- Python 3

```bash
# Build both standard UHD firmware (usrp_b200_fw.hex) and composite CDC-ACM firmware (usrp_b200_fw_cdc.hex)
make -C firmware all

# Run host unit tests and Intel HEX address/checksum validation
make -C firmware test
```

Outputs:
- `firmware/build/usrp_b200_fw.hex` (~39.9 KB payload, `FW Version: 8.1`)
- `firmware/build/usrp_b200_fw_cdc.hex` (~45.3 KB payload, UHD + `/dev/ttyACM0` CDC-ACM)

### 2. Kintex-7 Gateware (Yosys + OpenXC7)

**Prerequisites:**
- [OSS CAD Suite](https://github.com/YosysHQ/oss-cad-suite-build) (`yosys`, `iverilog`, `vvp`)
- [OpenXC7 Toolchain](https://github.com/openXC7/toolchain-nix) (`nextpnr-xilinx`, `fasm2frames`, `xc7frames2bit`, `bitread`, `prjxray-db/kintex7`, `chipdb-xc7k325t.bin`)
- Python 3

```bash
# 1. Run all 8 self-checking Verilog testbenches + hb47.coe verification
make -C gateware sim OSS_CAD_BIN=/path/to/oss-cad-suite/bin

# 2. Synthesize, Place & Route, generate raw .bin, and run pinout safety audit
make -C gateware bin audit \
  OSS_CAD_BIN=/path/to/oss-cad-suite/bin \
  OPENXC7_DIR=/path/to/openxc7 \
  THREADS=$(nproc)

# Optional: disable onboard GNSS UART (revert to stock 139-pin footprint)
make -C gateware bin audit ENABLE_GNSS_UART=0 ...
```

Output:
- `gateware/build/usrp_b210_fpga.bin` (11,443,612 bytes, verified via `bitread` round-trip and `audit_fasm.py`)

---

## Installing System-Wide (UHD & SoapySDR)

UHD automatically loads `usrp_b200_fw.hex` and `usrp_b210_fpga.bin` from `/usr/share/uhd/images/` whenever any UHD or SoapySDR application opens the B210. To make these open-source binaries the system-wide default (keeping backups of the stock files):

```bash
# Back up original stock images (once)
sudo cp -n /usr/share/uhd/images/usrp_b200_fw.hex /usr/share/uhd/images/usrp_b200_fw.stock.hex
sudo cp -n /usr/share/uhd/images/usrp_b210_fpga.bin /usr/share/uhd/images/usrp_b210_fpga.kintex7-stock.bin

# Install the open-source FX3 firmware and Kintex-7 gateware
sudo install -m 0644 firmware/build/usrp_b200_fw.hex /usr/share/uhd/images/usrp_b200_fw.hex
sudo install -m 0644 gateware/build/usrp_b210_fpga.bin /usr/share/uhd/images/usrp_b210_fpga.bin

# Optional: also install the composite UHD + CDC-ACM firmware
sudo install -m 0644 firmware/build/usrp_b200_fw_cdc.hex /usr/share/uhd/images/usrp_b200_fw_cdc.hex
```

After installation, all tools (`uhd_usrp_probe`, GNU Radio, SoapySDR, SDR++, Gqrx, etc.) pick them up automatically without extra arguments:

```bash
# Reset FX3 if another firmware is currently loaded, then probe
/usr/lib/uhd/utils/b2xx_fx3_utils -D
uhd_usrp_probe

# Optional: configure onboard u-blox MAX-M10S talker ID ($GP) for stock UHD gps_gpgga/gps_gprmc sensors
python3 tools/gnss_ubx_init.py
```

Or load directly from the build tree without installing system-wide:

```bash
uhd_usrp_probe --args="fw=$(pwd)/firmware/build/usrp_b200_fw.hex,fpga=$(pwd)/gateware/build/usrp_b210_fpga.bin"
```

### Stock SoapySDR Usage (`wirefmt=sc12`)

```python
import SoapySDR
from SoapySDR import SOAPY_SDR_RX, SOAPY_SDR_CS16

sdr = SoapySDR.Device(dict(
    driver="uhd", type="b200",
    fpga="gateware/build/usrp_b210_fpga.bin",
    recv_frame_size="8200", num_recv_frames="256",
))
sdr.setMasterClockRate(61.44e6)
sdr.setSampleRate(SOAPY_SDR_RX, 0, 61.44e6)
stream = sdr.setupStream(SOAPY_SDR_RX, SOAPY_SDR_CS16, [0], {"wirefmt": "sc12"})
```

> **Note on `recv_frame_size` with `sc12`:** Keep `recv_frame_size <= 8200` (the B200 USB 3.0 default). Requesting `16360` with `sc12` expands to ~21.8 KB of pre-pack `sc16` words, exceeding the 16 KB `DATA_RX_FIFO` packet gate inside the FPGA.

---

## Hardware Verification & Benchmarks

Measured on real OpenSourceSDRLab B210 Kintex-7 hardware (`XC7K325T-2FBG676I`, USB 3.0 SuperSpeed) using `tools/bench_b210.cpp` (3 seconds per point, `recv_frame_size=8200, send_frame_size=8200, num_recv_frames=256, num_send_frames=256`):

| Mode | Ch | OTW | Rate | Wire Throughput | Errors (`O/D/GAP/TO/U/S/L`) | Result |
|---|---:|---|---:|---:|---|---|
| RX half-duplex | 1 | `sc16` | 61.44 MS/s | 245.79 MB/s | `0/0/0/0/0/0/0` | **PASS** |
| RX half-duplex | 1 | `sc12` | 61.44 MS/s | 184.33 MB/s | `0/0/0/0/0/0/0` | **PASS** |
| TX half-duplex | 1 | `sc16` | 61.44 MS/s | 246.57 MB/s | `0/0/0/0/0/0/0` | **PASS** |
| TX half-duplex | 1 | `sc12` | 61.44 MS/s | 185.13 MB/s | `0/0/0/0/0/0/0` | **PASS** |
| RX MIMO | 2 | `sc16` | 30.72 MS/s ×2 | 245.78 MB/s | `0/0/0/0/0/0/0` | **PASS** |
| RX MIMO | 2 | `sc12` | 30.72 MS/s ×2 | 184.34 MB/s | `0/0/0/0/0/0/0` | **PASS** |
| TX MIMO | 2 | `sc16` | 30.72 MS/s ×2 | 246.58 MB/s | `0/0/0/0/0/0/0` | **PASS** |
| TX MIMO | 2 | `sc12` | 30.72 MS/s ×2 | 185.15 MB/s | `0/0/0/0/0/0/0` | **PASS** |
| Full-duplex 1R1T | 1 | `sc16` | 48.00 MS/s | **384.84 MB/s** | `0/0/0/0/0/0/0` | **PASS** |
| **Full-duplex 1R1T** | **1** | **`sc12`** | **61.44 MS/s** | **369.47 MB/s** | **`0/0/0/0/0/0/0`** | **PASS** |
| **Full-duplex 2R2T** | **2** | **`sc12`** | **30.72 MS/s ×2** | **369.47 MB/s** | **`0/0/0/0/0/0/0`** | **PASS** |

- **10-Minute Continuous Stability Soak Test (184.3 GB total, 0 errors):**
  - 5 min full-bandwidth RX `61.44 MS/s` `sc16` (`245.76 MB/s`, 73.7 GB): **`O=0, D=0, GAP=0, TO=0`** (`AD9361`: `36.7 °C -> 41.6 °C`)
  - 5 min full-bandwidth Full-Duplex `61.44 MS/s` `sc12` (`368.65 MB/s`, 110.6 GB): **`O=0, D=0, GAP=0, TO=0, U=0, S=0, L=0`** (`AD9361`: `41.6 °C -> 48.7 °C`)
- **Over-the-Air RF Verification (`104.311 MHz` FM broadcast, `CH=0 RX2`, `decim=16` via `open_hbdec47` + CIC + CORDIC):**
  - `sc16`: `19.000 kHz` stereo pilot locked at **+39.9 dB SNR** (57 kHz RDS `+4.6 dB`)
  - `sc12`: `19.000 kHz` stereo pilot locked at **+39.4 dB SNR** (57 kHz RDS `+3.1 dB`)
- **Onboard GNSS (`u-blox MAX-M10S`, `ENABLE_GNSS_UART=1`):**
  - Passive auto-baud locked at 9600 bps -> UHD detects `[GPS] Found a generic NMEA GPS device`
  - Bidirectional UART verified (`UBX-CFG-VALSET` -> `UBX-ACK-ACK`), stock UHD reads `gps_gpgga` (`$GPGGA,...`), `gps_gprmc` (`$GPRMC,...`), `gps_locked`, and live 1PPS edges via `PPS_IN_INT -> pps_switch -> get_time_last_pps()`.
- **FX3 Protocol 1:1 Parity:** `VREQ_GET_COMPAT` (`8.1`), `VREQ_LOOP` (`0x22`, 512 B OUT+IN bit-exact), `CLEAR_FEATURE(ENDPOINT_HALT)` on `0x02/0x86/0x04/0x88`, panic auto-recovery hard-reset, and composite USB CDC-ACM (`/dev/ttyACM0`) verified on hardware.
- **Stock SoapySDR (`driver=uhd`):** `decim=1/2/4`, `wirefmt=sc12` and `sc16` up to `61.44 MS/s` — **0 errors**.

Compile the benchmark tool locally with:
```bash
g++ -O2 -std=c++17 tools/bench_b210.cpp -luhd -pthread -o tools/bench_b210
```

---

## License & Credits

See [LICENSE](LICENSE) for full details:
- New Rust/Embassy FX3 firmware (`firmware/`), clean-room FPGA IP (`gateware/rtl/open_ip/`), and build/audit tools (`tools/`): **MIT OR Apache-2.0**.
- Ettus Research USRP3 RTL modules (`gateware/rtl/usrp3/` and derived modules): **LGPL-3.0-or-later**.
- Built with [Yosys](https://github.com/YosysHQ/yosys), [OpenXC7 / nextpnr](https://github.com/openXC7/nextpnr), [Project X-Ray](https://github.com/f4pga/prjxray), and [Embassy](https://github.com/embassy-rs/embassy).
