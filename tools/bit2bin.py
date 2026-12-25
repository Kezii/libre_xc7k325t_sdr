#!/usr/bin/env python3
"""
Convert a Xilinx 7-series .bit file (from xc7frames2bit / Vivado) into a raw
headerless .bin bitstream (e.g., usrp_b210_fpga.bin for FX3 Slave Serial boot).

Performs strict structural validation:
  - Parses Xilinx .bit TLV header (fields 'a'..'e')
  - Verifies exact payload byte length and 32-bit word alignment
  - Verifies 7-series bus-width autodetect (0x000000BB 0x11220044) & sync word (0xAA995566)
  - Inspects Type-1 configuration packets for IDCODE, START, and DESYNC commands
  - Verifies trailing NOPs (0x20000000) after DESYNC for clean DONE startup
  - Optional round-trip verification via prjxray `bitread`
"""

import argparse
import os
import struct
import subprocess
import sys
import tempfile

XILINX_BIT_MAGIC = bytes.fromhex("00090ff00ff00ff00ff0000001")
BUS_WIDTH_DETECT = bytes.fromhex("000000bb11220044")
SYNC_WORD = bytes.fromhex("aa995566")
NOP_WORD = 0x20000000
XC7K325T_IDCODE = 0x03651093


def parse_bit_file(data: bytes):
    """Parse Xilinx .bit TLV header and return (metadata_dict, raw_bin_bytes)."""
    if len(data) < len(XILINX_BIT_MAGIC) + 16:
        raise ValueError(f"File too short to be a Xilinx .bit file ({len(data)} bytes)")

    if not data.startswith(XILINX_BIT_MAGIC):
        raise ValueError(
            f"Invalid Xilinx .bit header magic: got {data[:13].hex()}, "
            f"expected {XILINX_BIT_MAGIC.hex()}"
        )

    pos = len(XILINX_BIT_MAGIC)
    meta = {}
    payload = None

    while pos < len(data):
        key = chr(data[pos])
        pos += 1
        if key in ("a", "b", "c", "d"):
            if pos + 2 > len(data):
                raise ValueError(f"Truncated TLV length for field '{key}'")
            (length,) = struct.unpack(">H", data[pos : pos + 2])
            pos += 2
            if pos + length > len(data):
                raise ValueError(f"Truncated TLV value for field '{key}'")
            val = data[pos : pos + length].rstrip(b"\x00").decode("ascii", errors="replace")
            pos += length
            meta[key] = val
        elif key == "e":
            if pos + 4 > len(data):
                raise ValueError("Truncated length for field 'e' (bitstream payload)")
            (length,) = struct.unpack(">I", data[pos : pos + 4])
            pos += 4
            if pos + length != len(data):
                raise ValueError(
                    f"Field 'e' length mismatch: header declares {length} bytes, "
                    f"but {len(data) - pos} bytes remain"
                )
            payload = data[pos : pos + length]
            pos += length
            break
        else:
            raise ValueError(f"Unexpected Xilinx .bit TLV field key: 0x{ord(key):02x} ('{key}') at offset {pos - 1}")

    if payload is None:
        raise ValueError("Missing field 'e' (raw bitstream payload) in .bit file")

    return meta, payload


def validate_7series_bin(payload: bytes, expect_idcode: int | None = XC7K325T_IDCODE):
    """Validate raw 7-series .bin bitstream structure and configuration packets."""
    if len(payload) == 0 or (len(payload) % 4) != 0:
        raise ValueError(f"Raw bitstream size ({len(payload)} bytes) must be a non-zero multiple of 4")

    bwd_off = payload.find(BUS_WIDTH_DETECT)
    if bwd_off < 0:
        raise ValueError("Missing 7-series bus-width autodetect sequence (0x000000BB 0x11220044)")
    if bwd_off % 4 != 0:
        raise ValueError(f"Bus-width autodetect sequence not 32-bit aligned (offset {bwd_off})")

    sync_off = payload.find(SYNC_WORD)
    if sync_off < 0:
        raise ValueError("Missing 7-series sync word (0xAA995566)")
    if sync_off % 4 != 0:
        raise ValueError(f"Sync word 0xAA995566 not 32-bit aligned (offset {sync_off})")
    if bwd_off >= sync_off:
        raise ValueError(f"Bus-width autodetect (offset {bwd_off}) must precede sync word (offset {sync_off})")

    # Walk 32-bit packets after the sync word
    n_words = len(payload) // 4
    words = struct.unpack(f">{n_words}I", payload)
    idx = (sync_off // 4) + 1

    found_idcode = None
    found_start = False
    found_desync = False
    desync_word_idx = None
    last_reg = None

    while idx < n_words:
        w = words[idx]
        idx += 1
        pkt_type = (w >> 29) & 0x7
        opcode = (w >> 27) & 0x3

        if pkt_type == 1:
            reg = (w >> 13) & 0x1F
            wcount = w & 0x7FF
            last_reg = reg
            if opcode == 2 and wcount > 0:  # Write
                if idx + wcount > n_words:
                    raise ValueError(f"Truncated Type-1 packet at word {idx - 1}")
                if reg == 12 and wcount == 1:  # IDCODE
                    found_idcode = words[idx]
                elif reg == 4 and wcount == 1:  # CMD
                    cmd = words[idx]
                    if cmd == 0x05:  # START
                        found_start = True
                    elif cmd == 0x0D:  # DESYNC
                        found_desync = True
                        desync_word_idx = idx
                idx += wcount
        elif pkt_type == 2:
            wcount = w & 0x07FFFFFF
            if opcode == 2 and wcount > 0:
                if idx + wcount > n_words:
                    raise ValueError(f"Truncated Type-2 packet at word {idx - 1}")
                idx += wcount
        elif w == NOP_WORD:
            continue
        elif w == 0xFFFFFFFF:
            continue
        else:
            # After DESYNC, ignore trailing padding if any; before DESYNC, tolerate dummy/CRC words
            if found_desync:
                break

    if found_idcode is None:
        raise ValueError("No IDCODE write packet found in bitstream")
    if expect_idcode is not None and (found_idcode & 0x0FFFFFFF) != (expect_idcode & 0x0FFFFFFF):
        raise ValueError(
            f"IDCODE mismatch: bitstream has 0x{found_idcode:08X}, "
            f"expected 0x{expect_idcode:08X} (XC7K325T)"
        )
    if not found_start:
        raise ValueError("Missing CMD=START (0x05) packet; FPGA will not enter startup/DONE sequence")
    if not found_desync or desync_word_idx is None:
        raise ValueError("Missing CMD=DESYNC (0x0D) packet; FPGA will not release DONE")

    trailing_words = words[desync_word_idx + 1 :]
    trailing_nops = sum(1 for w in trailing_words if w == NOP_WORD)
    if trailing_nops < 8:
        raise ValueError(
            f"Insufficient trailing NOP words after DESYNC: found {trailing_nops}, need >= 8 for DONE startup"
        )

    return {
        "size_bytes": len(payload),
        "bwd_offset": bwd_off,
        "sync_offset": sync_off,
        "idcode": found_idcode,
        "found_start": found_start,
        "found_desync": found_desync,
        "trailing_nops": trailing_nops,
    }


def verify_with_bitread(bin_path: str, bitread_path: str, part_yaml: str):
    """Verify round-trip readability of the .bin using prjxray bitread."""
    with tempfile.NamedTemporaryFile(suffix=".bits", delete=False) as tf:
        bits_out = tf.name
    try:
        cmd = [
            bitread_path,
            "--part_file",
            part_yaml,
            "-o",
            bits_out,
            "-z",
            "-y",
            bin_path,
        ]
        res = subprocess.run(cmd, capture_output=True, text=True)
        if res.returncode != 0:
            raise RuntimeError(
                f"bitread verification failed (rc={res.returncode}):\n{res.stderr}\n{res.stdout}"
            )
        with open(bits_out, "r", encoding="utf-8") as fh:
            bit_lines = sum(1 for line in fh if line.startswith("bit_"))
        return bit_lines
    finally:
        if os.path.exists(bits_out):
            os.unlink(bits_out)


def main():
    ap = argparse.ArgumentParser(description="Convert Xilinx .bit to validated raw 7-series .bin")
    ap.add_argument("input_bit", help="Input Xilinx .bit file")
    ap.add_argument("output_bin", help="Output raw .bin file (e.g. usrp_b210_fpga.bin)")
    ap.add_argument(
        "--expect-idcode",
        default=f"0x{XC7K325T_IDCODE:08X}",
        help="Expected 28-bit device IDCODE (use 'none' to skip; default: XC7K325T 0x03651093)",
    )
    ap.add_argument("--verify", action="store_true", help="Run bitread round-trip verification on output .bin")
    ap.add_argument("--bitread", default=None, help="Path to prjxray bitread binary")
    ap.add_argument("--part-yaml", default=None, help="Path to prjxray part.yaml")
    args = ap.parse_args()

    expect_idcode = None if args.expect_idcode.lower() == "none" else int(args.expect_idcode, 0)

    with open(args.input_bit, "rb") as fh:
        raw_bit = fh.read()

    meta, payload = parse_bit_file(raw_bit)
    info = validate_7series_bin(payload, expect_idcode=expect_idcode)

    out_dir = os.path.dirname(os.path.abspath(args.output_bin))
    if out_dir:
        os.makedirs(out_dir, exist_ok=True)
    tmp_out = args.output_bin + ".tmp"
    with open(tmp_out, "wb") as fh:
        fh.write(payload)
    os.replace(tmp_out, args.output_bin)

    print(f"[bit2bin] Input  : {args.input_bit} ({len(raw_bit)} bytes)")
    print(f"[bit2bin] Header : design='{meta.get('a', '')}' part='{meta.get('b', '')}' "
          f"date='{meta.get('c', '')} {meta.get('d', '')}'")
    print(f"[bit2bin] Output : {args.output_bin} ({info['size_bytes']} bytes)")
    print(
        f"[bit2bin] Checks : BWD@0x{info['bwd_offset']:X}, SYNC@0x{info['sync_offset']:X}, "
        f"IDCODE=0x{info['idcode']:08X}, START=OK, DESYNC=OK, trailing_NOPs={info['trailing_nops']}"
    )

    if args.verify:
        if not args.bitread or not args.part_yaml:
            ap.error("--verify requires both --bitread and --part-yaml")
        n_bits = verify_with_bitread(args.output_bin, args.bitread, args.part_yaml)
        print(f"[bit2bin] bitread round-trip verification PASSED ({n_bits} set config bits decoded)")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print(f"[bit2bin] ERROR: {exc}", file=sys.stderr)
        sys.exit(1)
