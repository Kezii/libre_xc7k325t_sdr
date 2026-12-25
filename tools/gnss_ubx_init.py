#!/usr/bin/env python3
"""
Configure the onboard u-blox MAX-M10S GNSS receiver on OpenSourceSDRLab B210 Kintex-7
over the FPGA CHDR UART (EP 0x04 / EP 0x88) using strictly volatile RAM-only UBX commands.

By default, configures:
  - CFG-NMEA-MAINTALKERID = 1 (GP) so stock UHD 4.x `gps_gpgga`, `gps_gprmc`,
    `gps_time`, and `gps_locked` sensors work out of the box without patching UHD.
  - Optionally (`--unlocked-pps`), enables a 100 ms 1PPS pulse on TIMEPULSE even
    before satellite lock (useful for indoor PPS verification without a GPS antenna).
"""

from __future__ import annotations

import argparse
import ctypes
import struct
import sys
import time


B200_VID = 0x2500
B200_PID = 0x0020
B200_TX_GPS_UART_SID = 0x00000030
CHDR_CTX_HDR_BASE = 0x80000010  # CONTEXT packet, no VITA time, 16 bytes
HOST_BAUD_DIV_115200 = 868      # Auto-scaled to 9600/38400/115200 by cvita_uart.v


def ubx_frame(cls: int, mid: int, payload: bytes) -> bytes:
    body = bytes([cls, mid]) + struct.pack("<H", len(payload)) + payload
    ck_a = 0
    ck_b = 0
    for b in body:
        ck_a = (ck_a + b) & 0xFF
        ck_b = (ck_b + ck_a) & 0xFF
    return b"\xb5\x62" + body + bytes([ck_a, ck_b])


def main() -> int:
    ap = argparse.ArgumentParser(description="Volatile RAM-only u-blox MAX-M10S UHD setup")
    ap.add_argument(
        "--unlocked-pps",
        action="store_true",
        help="Also enable 100 ms 1PPS output on TIMEPULSE before satellite lock (RAM-only)",
    )
    ap.add_argument(
        "--dump-nmea",
        action="store_true",
        help="Print ~2 seconds of live NMEA output after configuration",
    )
    args = ap.parse_args()

    # UBX-CFG-VALSET (0x06 0x8A): version=0, layers=0x01 (RAM only — volatile!)
    payload = struct.pack("<BBH", 0x00, 0x01, 0x0000)
    payload += struct.pack("<IB", 0x20930031, 1)  # CFG-NMEA-MAINTALKERID = GP
    if args.unlocked_pps:
        payload += struct.pack("<II", 0x40050004, 100_000)  # CFG-TP-LEN_TP1 = 100 ms
    frame = ubx_frame(0x06, 0x8A, payload)

    lib = ctypes.CDLL("libusb-1.0.so.0")
    lib.libusb_init.argtypes = [ctypes.POINTER(ctypes.c_void_p)]
    lib.libusb_open_device_with_vid_pid.argtypes = [ctypes.c_void_p, ctypes.c_uint16, ctypes.c_uint16]
    lib.libusb_open_device_with_vid_pid.restype = ctypes.c_void_p
    lib.libusb_claim_interface.argtypes = [ctypes.c_void_p, ctypes.c_int]
    lib.libusb_release_interface.argtypes = [ctypes.c_void_p, ctypes.c_int]
    lib.libusb_bulk_transfer.argtypes = [
        ctypes.c_void_p, ctypes.c_uint8, ctypes.c_void_p,
        ctypes.c_int, ctypes.POINTER(ctypes.c_int), ctypes.c_uint,
    ]
    lib.libusb_close.argtypes = [ctypes.c_void_p]
    lib.libusb_exit.argtypes = [ctypes.c_void_p]

    ctx = ctypes.c_void_p()
    if lib.libusb_init(ctypes.byref(ctx)) != 0:
        print("ERROR: libusb_init failed", file=sys.stderr)
        return 1

    h = lib.libusb_open_device_with_vid_pid(ctx, B200_VID, B200_PID)
    if not h:
        print("ERROR: USRP B210 (2500:0020) not found", file=sys.stderr)
        lib.libusb_exit(ctx)
        return 1

    try:
        if lib.libusb_claim_interface(h, 3) != 0 or lib.libusb_claim_interface(h, 4) != 0:
            print("ERROR: failed to claim CTRL/RESP interfaces (3, 4)", file=sys.stderr)
            return 1

        xfer = ctypes.c_int(0)
        for seq, ch in enumerate(frame):
            pkt = struct.pack(
                "<IIII",
                CHDR_CTX_HDR_BASE | ((seq & 0xFFF) << 16),
                B200_TX_GPS_UART_SID,
                HOST_BAUD_DIV_115200,
                ch,
            )
            cbuf = (ctypes.c_uint8 * 16)(*pkt)
            rc = lib.libusb_bulk_transfer(h, 0x04, cbuf, 16, ctypes.byref(xfer), 500)
            if rc != 0 or xfer.value != 16:
                print(f"ERROR: UART TX failed at byte {seq} (rc={rc})", file=sys.stderr)
                return 1
            time.sleep(0.002)

        raw = bytearray()
        rbuf = (ctypes.c_uint8 * 512)()
        t0 = time.monotonic()
        while time.monotonic() - t0 < (2.2 if args.dump_nmea else 1.2) and len(raw) < 1024:
            rc = lib.libusb_bulk_transfer(h, 0x88, rbuf, 512, ctypes.byref(xfer), 200)
            if rc == 0 and xfer.value >= 21:
                raw.append(rbuf[20])

        ack_ok = b"\xb5\x62\x05\x01" in raw
        print(f"UBX-CFG-VALSET (RAM-only): {'ACK OK' if ack_ok else 'no ACK observed (check FPGA loaded)'}")
        if args.dump_nmea:
            print(raw.decode("ascii", errors="replace"))
        return 0 if ack_ok else 1
    finally:
        lib.libusb_release_interface(h, 4)
        lib.libusb_release_interface(h, 3)
        lib.libusb_close(h)
        lib.libusb_exit(ctx)


if __name__ == "__main__":
    raise SystemExit(main())
