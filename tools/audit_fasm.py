#!/usr/bin/env python3
"""
Electrical Safety & Pinout Audit Tool for OpenSourceSDRLab B210 Kintex-7 OpenXC7 FASM.

Checks performed before a bitstream is ever allowed near physical SDR hardware:
  1. Complete RTL port <-> XDC pin mapping audit (every top-level port mapped to exact BGA pin).
  2. Schematic VCCO bank voltage & IOSTANDARD enforcement (B210-Kintex-7_Schematic.pdf):
       - Bank 14 (HR, LIOB33): 1.8V -> LVCMOS18 only (must have STEPDOWN / no 3.3V/2.5V bits)
       - Bank 16 (HR, LIOB33): 3.3V -> LVCMOS33 only (must NOT have STEPDOWN or LVCMOS18 bits)
       - Bank 32 (HP, RIOB18): 1.8V -> LVCMOS18 + LVDS on AA17/AA18 (with DIFF_TERM TRUE on AA17)
       - Bank 33 (HP, RIOB18): 1.8V -> LVCMOS18 only
       - Bank 34 (HP, RIOB18): 1.8V -> LVCMOS18 only
  3. Zero bus-contention check: EVERY input-only pin (codec_data_clk_p, cat_miso, rx_codec_d[*],
     rx_frame_p, codec_ctrl_out[*], pll_lock, GPIF_CTL4/5/6/8/9, PPS_IN_*, codec_main_clk_p/n,
     FX3_EXTINT, cat_clkout_fpga, and gps_txd if enabled) MUST have ZERO output drivers enabled
     in the generated FASM (no .DRIVE., .OUT, or OBUF_HP_BANK_GLUE).
  4. Stray driver check: NO unmapped BGA pin anywhere on XC7K325T may have an active output driver.
  5. Stock bitstream comparison: compares active IOB sites and driver directions against the
     decoded stock bitstream (risorse/fpga-kintex7/usrp_b210_fpga.bin).
"""

import argparse
import csv
import json
import os
import re
import subprocess
import sys
import tempfile

# Schematic-verified VCCO bank rules for OpenSourceSDRLab B210 Kintex-7 (XC7K325T-2FBG676I)
BANK_RULES = {
    "14": {"vcco": "1.8V", "kind": "HR", "allowed_iostds": {"LVCMOS18"}},
    "16": {"vcco": "3.3V", "kind": "HR", "allowed_iostds": {"LVCMOS33"}},
    "32": {"vcco": "1.8V", "kind": "HP", "allowed_iostds": {"LVCMOS18", "LVDS"}},
    "33": {"vcco": "1.8V", "kind": "HP", "allowed_iostds": {"LVCMOS18"}},
    "34": {"vcco": "1.8V", "kind": "HP", "allowed_iostds": {"LVCMOS18"}},
}

LVDS_ALLOWED_PINS = {"AA17", "AA18"}

# Critical input-only pins called out explicitly for electrical contention checks
CRITICAL_INPUT_PORTS = [
    "codec_data_clk_p",
    "cat_miso",
    "rx_frame_p",
    "pll_lock",
    "GPIF_CTL4",
    "GPIF_CTL5",
    "GPIF_CTL6",
    "GPIF_CTL8",
    "GPIF_CTL9",
    "PPS_IN_EXT",
    "PPS_IN_INT",
    "codec_main_clk_p",
    "codec_main_clk_n",
    "FX3_EXTINT",
    "cat_clkout_fpga",
    *[f"rx_codec_d[{i}]" for i in range(12)],
    *[f"codec_ctrl_out[{i}]" for i in range(8)],
]


def load_package_pins(pins_csv: str, tilegrid_json: str):
    """Load pin metadata and resolve exact prjxray FASM (tile, iob_y) coordinates."""
    with open(tilegrid_json, "r", encoding="utf-8") as fh:
        tilegrid = json.load(fh)

    pin_info = {}
    tile_iob_to_pin = {}

    with open(pins_csv, "r", encoding="utf-8") as fh:
        for row in csv.DictReader(fh):
            pin = row["pin"].strip()
            bank = row["bank"].strip()
            site = row["site"].strip()
            tile = row["tile"].strip()
            func = row["pin_function"].strip()

            iob_y = None
            site_type = None
            if site.startswith("IOB_") and tile in tilegrid:
                sites = tilegrid[tile].get("sites", {})
                site_type = sites.get(site, "")
                # Verified prjxray-db / nextpnr-xilinx mapping for 7-series IOB tiles:
                #   - Single IOB tiles (*_SING): IOB_Y0
                #   - Dual IOB tiles (LIOB33 / RIOB18): Master (*M) -> IOB_Y0, Slave (*S) -> IOB_Y1
                if "SING" in tile:
                    iob_y = "IOB_Y0"
                elif site_type.endswith("M"):
                    iob_y = "IOB_Y0"
                elif site_type.endswith("S"):
                    iob_y = "IOB_Y1"
                else:
                    # Fallback by site Y parity within tile
                    ty = int(tile.split("Y")[1])
                    sy = int(site.split("Y")[1])
                    iob_y = "IOB_Y1" if sy == ty else "IOB_Y0"

            entry = {
                "pin": pin,
                "bank": bank,
                "site": site,
                "site_type": site_type,
                "tile": tile,
                "iob_y": iob_y,
                "pin_function": func,
            }
            pin_info[pin] = entry
            if iob_y is not None:
                tile_iob_to_pin[(tile, iob_y)] = entry

    return pin_info, tile_iob_to_pin


def parse_xdc(xdc_paths):
    """Parse set_property -dict {...} [get_ports ...] lines from XDC files."""
    port_constraints = {}
    pin_to_port = {}
    errors = []

    line_re = re.compile(
        r"set_property\s+-dict\s+\{([^}]+)\}\s+\[get_ports\s+(?:\{([^}]+)\}|([^\s\]]+))\]"
    )

    for path in xdc_paths:
        with open(path, "r", encoding="utf-8") as fh:
            for lineno, raw in enumerate(fh, 1):
                line = raw.split("#", 1)[0].strip()
                if not line:
                    continue
                m = line_re.search(line)
                if not m:
                    continue
                tokens = m.group(1).split()
                if len(tokens) % 2 != 0:
                    errors.append(f"{path}:{lineno}: odd number of tokens in -dict: {m.group(1)}")
                    continue
                props = dict(zip(tokens[0::2], tokens[1::2]))
                port = (m.group(2) or m.group(3)).strip()
                pin = props.get("PACKAGE_PIN") or props.get("LOC")
                if not pin:
                    errors.append(f"{path}:{lineno}: missing PACKAGE_PIN/LOC for port '{port}'")
                    continue
                if port in port_constraints:
                    errors.append(f"{path}:{lineno}: duplicate constraint for port '{port}'")
                if pin in pin_to_port:
                    errors.append(
                        f"{path}:{lineno}: duplicate pin '{pin}' assigned to both "
                        f"'{pin_to_port[pin]}' and '{port}'"
                    )
                port_constraints[port] = props
                pin_to_port[pin] = port

    return port_constraints, pin_to_port, errors


def parse_rtl_ports(rtl_path: str, defines: set[str]):
    """Parse top-level module b200 ports respecting simple `ifdef / `else / `endif blocks."""
    with open(rtl_path, "r", encoding="utf-8") as fh:
        lines = fh.readlines()

    # Minimal preprocessor for `ifdef / `ifndef / `else / `endif
    active_stack = [True]
    filtered = []
    for line in lines:
        s = line.strip()
        m_ifdef = re.match(r"`ifdef\s+(\w+)", s)
        m_ifndef = re.match(r"`ifndef\s+(\w+)", s)
        if m_ifdef:
            cond = m_ifdef.group(1) in defines
            active_stack.append(active_stack[-1] and cond)
            continue
        if m_ifndef:
            cond = m_ifndef.group(1) not in defines
            active_stack.append(active_stack[-1] and cond)
            continue
        if s.startswith("`else"):
            parent = active_stack[-2] if len(active_stack) >= 2 else True
            active_stack[-1] = parent and (not active_stack[-1])
            continue
        if s.startswith("`endif"):
            active_stack.pop()
            continue
        if active_stack[-1]:
            filtered.append(line)

    text = "".join(filtered)
    text = re.sub(r"//.*", "", text)
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)

    m = re.search(r"\bmodule\s+b200\s*\((.*?)\)\s*;", text, flags=re.S)
    if not m:
        raise ValueError(f"Could not find module b200 port list in {rtl_path}")

    ports = {}
    for item in m.group(1).split(","):
        item = item.strip()
        if not item:
            continue
        pm = re.match(
            r"^(input|output|inout)\s+(?:(?:wire|reg)\s+)?(?:\[\s*(\d+)\s*:\s*(\d+)\s*\]\s+)?(\w+)$",
            item,
        )
        if not pm:
            raise ValueError(f"Could not parse port declaration: '{item}'")
        direction, hi, lo, name = pm.groups()
        if hi is not None:
            hi_i, lo_i = int(hi), int(lo)
            step = -1 if hi_i >= lo_i else 1
            for bit in range(hi_i, lo_i + step, step):
                ports[f"{name}[{bit}]"] = direction
        else:
            ports[name] = direction
    return ports


def parse_fasm_iobs(fasm_path: str):
    """Extract all LIOB/RIOB features keyed by (tile, iob_y)."""
    iob_feats = {}
    with open(fasm_path, "r", encoding="utf-8") as fh:
        for raw in fh:
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            if not line.startswith(("LIOB", "RIOB")):
                continue
            parts = line.split(".")
            if len(parts) < 3 or not parts[1].startswith("IOB_Y"):
                continue
            tile = parts[0]
            iob_y = parts[1]
            feat = ".".join(parts[2:])
            iob_feats.setdefault((tile, iob_y), set()).add(feat)
    return iob_feats


def classify_iob_features(feats: set[str]):
    """Classify a set of prjxray FASM features on an IOB site."""
    if not feats:
        return "UNUSED", False, False

    has_drive = any(
        (".DRIVE." in f) or f.endswith(".OUT") or (f == "OBUF_HP_BANK_GLUE")
        for f in feats
    )
    has_in_only = any(f.endswith(".IN_ONLY") for f in feats)
    has_in = any(
        f.endswith(".IN")
        or f.endswith(".IN_USE")
        or (f == "IBUFDS_BANK_GLUE")
        or (f == "LVDS_SSTL12_SSTL135_SSTL15.IN_DIFF")
        or (f == "LVDS_25_SSTL135_SSTL15.IN_DIFF")
        for f in feats
    )

    if has_drive and (has_in and not has_in_only):
        return "INOUT", True, True
    if has_drive:
        return "OUTPUT", True, False
    if has_in or has_in_only:
        return "INPUT", False, True

    # Pads with only passive/default bits (PULLTYPE.PULLDOWN, SLEW.*, IN_TERM.NONE, STEPDOWN,
    # IBUF_HP_BANK_GLUE, LVDS.IN_DIFF without IN/IN_ONLY/DRIVE) have neither input nor output active.
    return "UNUSED", False, False


def decode_stock_bin_to_fasm(stock_bin, bit2fasm, bitread, db_root, part):
    """Decode stock usrp_b210_fpga.bin to a temporary FASM file."""
    tf = tempfile.NamedTemporaryFile(suffix=".fasm", delete=False)
    tf.close()
    cmd = [
        bit2fasm,
        "--db-root",
        db_root,
        "--part",
        part,
        "--bitread",
        bitread,
        stock_bin,
    ]
    with open(tf.name, "w", encoding="utf-8") as out_fh:
        res = subprocess.run(cmd, stdout=out_fh, stderr=subprocess.PIPE, text=True)
    if res.returncode != 0:
        os.unlink(tf.name)
        raise RuntimeError(f"bit2fasm failed on stock bin: {res.stderr}")
    return tf.name


def main():
    ap = argparse.ArgumentParser(description="Electrical safety audit for OpenXC7 B210 Kintex-7 FASM")
    ap.add_argument("--fasm", required=True, help="Generated FASM file to audit")
    ap.add_argument("--xdc", required=True, help="Primary XDC constraints file (b210_openxc7.xdc)")
    ap.add_argument("--gnss-xdc", default=None, help="Optional GNSS XDC fragment (b210_openxc7_gnss.xdc)")
    ap.add_argument("--rtl", required=True, help="Top-level Verilog file (gateware/rtl/top/b200.v)")
    ap.add_argument("--pins", required=True, help="prjxray package_pins.csv for xc7k325tffg676-1")
    ap.add_argument("--tilegrid", required=True, help="prjxray tilegrid.json for xc7k325t")
    ap.add_argument("--stock-fasm", default=None, help="Pre-decoded stock FASM for IOB site comparison")
    ap.add_argument("--stock-bin", default=None, help="Stock usrp_b210_fpga.bin (decoded via bit2fasm)")
    ap.add_argument("--bit2fasm", default=None, help="Path to bit2fasm binary (with --stock-bin)")
    ap.add_argument("--bitread", default=None, help="Path to bitread binary (with --stock-bin)")
    ap.add_argument("--db-root", default=None, help="Path to prjxray kintex7 db (with --stock-bin)")
    ap.add_argument("--part", default="xc7k325tffg676-1", help="Target part name")
    ap.add_argument("--gnss", action="store_true", help="Audit with ENABLE_GNSS_UART defined")
    ap.add_argument("--debug-uart", action="store_true", help="Audit with DEBUG_UART defined")
    ap.add_argument("--allow-partial", action="store_true",
                    help="Allow auditing a partial/test FASM (warns instead of failing on missing ports)")
    args = ap.parse_args()

    errors = []
    warnings = []

    defines = {"TARGET_B210"}
    if args.gnss:
        defines.add("ENABLE_GNSS_UART")
    if args.debug_uart:
        defines.add("DEBUG_UART")

    pin_info, tile_iob_to_pin = load_package_pins(args.pins, args.tilegrid)
    xdc_files = [args.xdc] + ([args.gnss_xdc] if args.gnss and args.gnss_xdc else [])
    port_constraints, pin_to_port, xdc_errs = parse_xdc(xdc_files)
    errors.extend(xdc_errs)

    rtl_ports = parse_rtl_ports(args.rtl, defines)
    fasm_iobs = parse_fasm_iobs(args.fasm)

    # 1. Check RTL <-> XDC 1:1 port mapping & bank rules
    for port in sorted(rtl_ports):
        if port not in port_constraints:
            errors.append(f"[PINMAP] Top-level RTL port '{port}' has no XDC pin constraint!")
    for port in sorted(port_constraints):
        if port not in rtl_ports:
            errors.append(f"[PINMAP] XDC constrains unknown port '{port}' not present in RTL b200!")

    mapped_tile_iobs = {}
    for port, props in sorted(port_constraints.items()):
        pin = props.get("PACKAGE_PIN") or props.get("LOC")
        iostd = props.get("IOSTANDARD", "")
        if pin not in pin_info:
            errors.append(f"[PINMAP] Pin '{pin}' for port '{port}' not found in package_pins.csv")
            continue
        pinfo = pin_info[pin]
        bank = pinfo["bank"]
        rule = BANK_RULES.get(bank)
        if not rule:
            errors.append(f"[BANK] Port '{port}' on pin '{pin}' uses unexpected FPGA bank {bank}!")
        else:
            if iostd not in rule["allowed_iostds"]:
                errors.append(
                    f"[VOLTAGE] Port '{port}' ({pin}, Bank {bank} VCCO={rule['vcco']}) has "
                    f"IOSTANDARD '{iostd}', allowed: {sorted(rule['allowed_iostds'])}"
                )
            if iostd == "LVDS" and pin not in LVDS_ALLOWED_PINS:
                errors.append(f"[LVDS] Port '{port}' on pin '{pin}' uses LVDS outside AA17/AA18!")
            if pin == "AA17" and props.get("DIFF_TERM", "").upper() != "TRUE":
                errors.append(f"[LVDS] codec_main_clk_p (AA17) missing DIFF_TERM TRUE in XDC!")

        key = (pinfo["tile"], pinfo["iob_y"])
        mapped_tile_iobs[key] = (port, rtl_ports.get(port, "UNKNOWN"), props, pinfo)

    # 2. Audit every constrained port against FASM electrical state
    checked_inputs = 0
    checked_outputs = 0
    checked_inouts = 0

    for key, (port, rtl_dir, props, pinfo) in sorted(mapped_tile_iobs.items()):
        feats = fasm_iobs.get(key, set())
        cls, has_drive, has_in = classify_iob_features(feats)
        pin = pinfo["pin"]
        bank = pinfo["bank"]
        iostd = props.get("IOSTANDARD", "")

        if cls == "UNUSED":
            msg = f"[FASM] Port '{port}' ({pin}, {key[0]}.{key[1]}, dir={rtl_dir}) is UNUSED in FASM"
            if args.allow_partial:
                warnings.append(msg)
            else:
                errors.append(msg)
            continue

        # 2a. Bus-contention check: INPUT pins MUST NEVER enable any output driver!
        if rtl_dir == "input":
            checked_inputs += 1
            if has_drive:
                errors.append(
                    f"[CONTENTION] CRITICAL! Input-only port '{port}' ({pin}, {key[0]}.{key[1]}) "
                    f"has OUTPUT DRIVER enabled in FASM! Features: {sorted(feats)}"
                )
            if not any(f.endswith(".IN_ONLY") for f in feats):
                errors.append(
                    f"[CONTENTION] Input-only port '{port}' ({pin}, {key[0]}.{key[1]}) "
                    f"missing IN_ONLY feature in FASM! Features: {sorted(feats)}"
                )
        elif rtl_dir == "output":
            checked_outputs += 1
            if not has_drive:
                errors.append(
                    f"[DRIVER] Output port '{port}' ({pin}, {key[0]}.{key[1]}) has NO output driver in FASM!"
                )
        elif rtl_dir == "inout":
            checked_inouts += 1
            if not (has_drive and has_in):
                errors.append(
                    f"[IOBUF] Bidirectional port '{port}' ({pin}, {key[0]}.{key[1]}) "
                    f"expected both IN and DRIVE features, got class={cls} ({sorted(feats)})"
                )

        # 2b. Voltage / IOSTANDARD FASM verification per bank
        if bank == "14":  # HR 1.8V LIOB33
            if any(("LVCMOS33" in f and "LVCMOS18" not in f) or ("LVCMOS25" in f and "LVCMOS18" not in f) for f in feats):
                errors.append(f"[VOLTAGE-FASM] Bank 14 (1.8V) port '{port}' ({pin}) has 2.5V/3.3V feature: {sorted(feats)}")
            if has_drive and not any("STEPDOWN" in f for f in feats):
                errors.append(f"[VOLTAGE-FASM] Bank 14 (1.8V) output '{port}' ({pin}) missing STEPDOWN feature: {sorted(feats)}")
            if has_drive and not any("LVCMOS18" in f and ".DRIVE." in f for f in feats):
                errors.append(f"[VOLTAGE-FASM] Bank 14 (1.8V) output '{port}' ({pin}) missing LVCMOS18.DRIVE: {sorted(feats)}")
        elif bank == "16":  # HR 3.3V LIOB33
            if any("STEPDOWN" in f for f in feats):
                errors.append(f"[VOLTAGE-FASM] Bank 16 (3.3V) port '{port}' ({pin}) unexpectedly has STEPDOWN: {sorted(feats)}")
            if has_drive and not any("LVCMOS33" in f and ".DRIVE." in f for f in feats):
                errors.append(f"[VOLTAGE-FASM] Bank 16 (3.3V) output '{port}' ({pin}) missing LVCMOS33 drive: {sorted(feats)}")
            if rtl_dir == "input" and not any("LVCMOS33" in f and ".IN" in f for f in feats):
                errors.append(f"[VOLTAGE-FASM] Bank 16 (3.3V) input '{port}' ({pin}) missing LVCMOS33 input feature: {sorted(feats)}")
        elif bank in ("32", "33", "34"):  # HP 1.8V RIOB18
            if pin == "AA17":
                if not any("IN_DIFF" in f for f in feats):
                    errors.append(f"[LVDS-FASM] codec_main_clk_p (AA17) missing IN_DIFF in FASM: {sorted(feats)}")
                if "IBUFDS_BANK_GLUE" not in feats:
                    errors.append(f"[LVDS-FASM] codec_main_clk_p (AA17) missing IBUFDS_BANK_GLUE in FASM: {sorted(feats)}")
            elif pin == "AA18":
                if has_drive:
                    errors.append(f"[LVDS-FASM] codec_main_clk_n (AA18) has output driver in FASM: {sorted(feats)}")
            else:
                if has_drive and not any("LVCMOS18" in f and ".DRIVE." in f for f in feats):
                    errors.append(f"[VOLTAGE-FASM] Bank {bank} (1.8V) output '{port}' ({pin}) missing LVCMOS18.DRIVE: {sorted(feats)}")

    # 3. Explicitly verify every critical input port was present and safe
    crit_list = list(CRITICAL_INPUT_PORTS) + (["gps_txd"] if args.gnss else [])
    for cport in crit_list:
        if cport not in rtl_ports:
            errors.append(f"[CRITICAL] Expected critical input port '{cport}' missing from RTL!")
        elif rtl_ports[cport] != "input":
            errors.append(f"[CRITICAL] Port '{cport}' must be 'input', found '{rtl_ports[cport]}'!")

    # 4. Stray IOB check: ensure NO unmapped BGA pin has any active IOB in FASM
    stray_active = []
    for key, feats in sorted(fasm_iobs.items()):
        if key in mapped_tile_iobs:
            continue
        cls, has_drive, has_in = classify_iob_features(feats)
        if cls != "UNUSED":
            pinfo = tile_iob_to_pin.get(key)
            pin_str = pinfo["pin"] if pinfo else "UNKNOWN_PIN"
            pin_func = pinfo["pin_function"] if pinfo else ""
            # Dedicated PUDC_B config pin (B25) with input-only PULLUP is standard in Vivado/fasm2frames
            if "PUDC_B" in pin_func and not has_drive:
                warnings.append(
                    f"[PUDC_B] Dedicated config pin {pin_str} ({pin_func}) has safe input-only PULLUP"
                )
                continue
            stray_active.append((pin_str, key, cls, sorted(feats)))
            if has_drive:
                errors.append(
                    f"[STRAY-DRIVER] CRITICAL! Unconstrained pin {pin_str} ({key[0]}.{key[1]}) "
                    f"has OUTPUT DRIVER enabled in FASM: {sorted(feats)}"
                )
            else:
                errors.append(
                    f"[STRAY-IOB] Unconstrained pin {pin_str} ({key[0]}.{key[1]}) "
                    f"is active ({cls}) in FASM: {sorted(feats)}"
                )

    # 5. Optional comparison against decoded stock bitstream
    temp_stock_fasm = None
    stock_fasm_path = args.stock_fasm
    try:
        if not stock_fasm_path and args.stock_bin:
            if not (args.bit2fasm and args.bitread and args.db_root):
                ap.error("--stock-bin requires --bit2fasm, --bitread, and --db-root")
            print(f"[audit] Decoding stock bitstream {args.stock_bin} via bit2fasm...")
            temp_stock_fasm = decode_stock_bin_to_fasm(
                args.stock_bin, args.bit2fasm, args.bitread, args.db_root, args.part
            )
            stock_fasm_path = temp_stock_fasm

        if stock_fasm_path:
            stock_iobs = parse_fasm_iobs(stock_fasm_path)
            stock_active = {}
            for key, feats in stock_iobs.items():
                cls, has_drive, has_in = classify_iob_features(feats)
                if cls != "UNUSED":
                    stock_active[key] = (cls, has_drive, has_in)

            our_active = {}
            for key, feats in fasm_iobs.items():
                cls, has_drive, has_in = classify_iob_features(feats)
                if cls != "UNUSED":
                    our_active[key] = (cls, has_drive, has_in)

            all_keys = sorted(set(stock_active) | set(our_active))
            matched_sites = 0
            for key in all_keys:
                pinfo = tile_iob_to_pin.get(key)
                pin = pinfo["pin"] if pinfo else "?"
                port = mapped_tile_iobs[key][0] if key in mapped_tile_iobs else "<unmapped>"
                s_val = stock_active.get(key)
                o_val = our_active.get(key)
                if s_val and o_val:
                    if s_val[1] != o_val[1]:  # output driver mismatch!
                        errors.append(
                            f"[STOCK-DIFF] Output driver mismatch on {port} ({pin}, {key[0]}.{key[1]}): "
                            f"stock={s_val[0]} vs ours={o_val[0]}"
                        )
                    else:
                        matched_sites += 1
                elif s_val and not o_val:
                    if pinfo and "PUDC_B" in pinfo.get("pin_function", "") and not s_val[1]:
                        warnings.append(
                            f"[STOCK-DIFF] Stock PUDC_B pin ({pin}) has default input-only PULLUP (safe)"
                        )
                        continue
                    msg = f"[STOCK-DIFF] Active in stock ({s_val[0]}) but unused in ours: {port} ({pin}, {key[0]}.{key[1]})"
                    if args.allow_partial:
                        warnings.append(msg)
                    else:
                        errors.append(msg)
                elif o_val and not s_val:
                    # Expected for unused top-level inputs pruned by Vivado (FX3_EXTINT, cat_clkout_fpga,
                    # codec_ctrl_out[5:0]) or GNSS pins when --gnss is enabled.
                    allowed_extra_inputs = {
                        "FX3_EXTINT", "cat_clkout_fpga",
                        *[f"codec_ctrl_out[{i}]" for i in range(6)],
                    }
                    allowed_gnss = {"gps_txd", "gps_rxd"} if args.gnss else set()
                    if port in allowed_extra_inputs and not o_val[1]:
                        warnings.append(
                            f"[STOCK-DIFF] Input-only {port} ({pin}) kept as IBUF by Yosys (pruned by Vivado stock) - SAFE"
                        )
                    elif port in allowed_gnss:
                        warnings.append(
                            f"[STOCK-DIFF] GNSS port {port} ({pin}) active under --gnss (not enabled in stock)"
                        )
                    else:
                        errors.append(
                            f"[STOCK-DIFF] Active in ours ({o_val[0]}) but UNUSED in stock: {port} ({pin}, {key[0]}.{key[1]})"
                        )

            print(
                f"[audit] Stock comparison: {matched_sites} active IOB sites matched driver direction "
                f"(stock active={len(stock_active)}, ours active={len(our_active)})"
            )
    finally:
        if temp_stock_fasm and os.path.exists(temp_stock_fasm):
            os.unlink(temp_stock_fasm)

    print(
        f"[audit] Summary: RTL ports={len(rtl_ports)}, XDC mapped={len(port_constraints)}, "
        f"verified inputs={checked_inputs}, outputs={checked_outputs}, inouts={checked_inouts}, "
        f"stray_active={len(stray_active)}"
    )
    for w in warnings:
        print(f"  WARN : {w}")
    for e in errors:
        print(f"  ERROR: {e}", file=sys.stderr)

    if errors:
        print(f"[audit] FAILED with {len(errors)} error(s)! DO NOT LOAD BITSTREAM ON HARDWARE.", file=sys.stderr)
        sys.exit(1)

    print(f"[audit] PASSED with 0 errors ({len(warnings)} informational warning(s)). Electrical safety verified.")


if __name__ == "__main__":
    main()
