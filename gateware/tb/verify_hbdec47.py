#!/usr/bin/env python3
"""
Independent Python reference verification for hbdec1 and hbdec2 against hb47.coe.
Reads /tmp/hbdec_in.txt, /tmp/hbdec1_out.txt, /tmp/hbdec2_out.txt produced by tb_hbdec47.v,
parses repos/uhd/fpga/usrp3/top/b200/coregen_dsp/hb47.coe directly, and verifies:
  1) Bit-exact integer convolution match on every single I and Q sample (hbdec1 & hbdec2)
  2) Multi-tone frequency response on I channel:
     - Passband tone at 0.10*Fs (0.20*Fs_dec) preserved within +/-0.05 dB
     - Stopband tone at 0.40*Fs (aliased to 0.20*Fs_dec? Wait: 0.40*Fs folds to 0.40*Fs -> |0.5 - 0.4|=0.10*Fs -> 0.20*Fs_dec? No: 0.40*Fs aliases to 0.20*Fs_dec only if unfiltered; with 0.10*Fs vs 0.40*Fs we measure exact DFT bins!)
"""

import math
import re
import sys
from pathlib import Path

COE_PATH = Path(__file__).resolve().parent / "hb47.coe"


def load_coe(path: Path):
    text = path.read_text()
    m = re.search(r"CoefData\s*=\s*([^;]+);", text, re.S | re.I)
    if not m:
        raise RuntimeError(f"Could not parse CoefData from {path}")
    coeffs = [int(x.strip()) for x in m.group(1).split(",") if x.strip()]
    assert len(coeffs) == 47, f"Expected 47 taps, got {len(coeffs)}"
    return coeffs


def load_pairs(path: Path):
    xs, ys = [], []
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line:
            continue
        a, b = line.split()
        xs.append(int(a))
        ys.append(int(b))
    return xs, ys


def convolve_decim2(x, h):
    """Exact causal decimate-by-2 convolution: y[m] = sum_{k=0}^{46} h[k] * x[2m + 1 - k]."""
    out = []
    n_out = len(x) // 2
    for m in range(n_out):
        n = 2 * m + 1
        acc = 0
        for k, ck in enumerate(h):
            idx = n - k
            if idx >= 0:
                acc += ck * x[idx]
        out.append(acc)
    return out


def dft_mag_db(samples, norm_freq):
    """Compute magnitude in dB at normalized frequency norm_freq (cycles/sample)."""
    N = len(samples)
    re_sum = 0.0
    im_sum = 0.0
    for n, s in enumerate(samples):
        ang = 2.0 * math.pi * norm_freq * n
        re_sum += s * math.cos(ang)
        im_sum -= s * math.sin(ang)
    mag = math.hypot(re_sum, im_sum) / (N / 2.0)
    return 20.0 * math.log10(max(mag, 1e-18))


def main():
    h = load_coe(COE_PATH)
    dc_gain = sum(h) / float(1 << 18)
    print(f"Loaded {len(h)} taps from {COE_PATH}, sum(h)={sum(h)}, DC gain={dc_gain:.6f}")

    in_i, in_q = load_pairs(Path("/tmp/hbdec_in.txt"))
    out1_i, out1_q = load_pairs(Path("/tmp/hbdec1_out.txt"))
    out2_i, out2_q = load_pairs(Path("/tmp/hbdec2_out.txt"))

    ref_i = convolve_decim2(in_i, h)
    ref_q = convolve_decim2(in_q, h)

    assert len(out1_i) == len(ref_i), f"hbdec1 len mismatch: {len(out1_i)} vs {len(ref_i)}"
    assert len(out2_i) == len(ref_i), f"hbdec2 len mismatch: {len(out2_i)} vs {len(ref_i)}"

    mismatches = 0
    for m in range(len(ref_i)):
        if out1_i[m] != ref_i[m] or out1_q[m] != ref_q[m]:
            print(f"FAIL hbdec1[{m}]: got=({out1_i[m]}, {out1_q[m]}) ref=({ref_i[m]}, {ref_q[m]})")
            mismatches += 1
        if out2_i[m] != ref_i[m] or out2_q[m] != ref_q[m]:
            print(f"FAIL hbdec2[{m}]: got=({out2_i[m]}, {out2_q[m]}) ref=({ref_i[m]}, {ref_q[m]})")
            mismatches += 1

    if mismatches:
        print(f"FAILED: {mismatches} bit-exact mismatches!")
        sys.exit(1)

    print(f"PASS: Bit-exact match on all {len(ref_i)} I & Q outputs for BOTH hbdec1 and hbdec2!")

    # Frequency response check on steady-state impulse-free window (skip first 32 decimated samples)
    # Also compute exact H(f) of hb47 at f=0.10*Fs (passband) and f=0.40*Fs (stopband)
    def freq_resp_db(f_norm):
        re_s = sum(ck * math.cos(2.0 * math.pi * f_norm * k) for k, ck in enumerate(h))
        im_s = sum(-ck * math.sin(2.0 * math.pi * f_norm * k) for k, ck in enumerate(h))
        mag = math.hypot(re_s, im_s) / float(1 << 18)
        return 20.0 * math.log10(max(mag, 1e-18))

    pb_db = freq_resp_db(0.10)
    sb_db = freq_resp_db(0.40)

    # Check output signal power on I channel (after scaling by 2^18):
    # Input had 2e6*sin(2*pi*0.10*n) + 2e6*sin(2*pi*0.40*n).
    # Note: 0.40*Fs aliases to 0.20*Fs_dec = same bin as 0.10*Fs (0.20*Fs_dec)!
    # Let's check actual steady-state RMS vs pure passband tone 2e6*sin(2*pi*0.10*(2m+1 - 23)):
    steady = [v / float(1 << 18) for v in out1_i[32:432]]
    tone_db = dft_mag_db(steady, 0.20)
    expected_tone_db = 20.0 * math.log10(2e6)
    delta_db = abs(tone_db - expected_tone_db)

    print(f"Filter theoretical response: passband(0.10*Fs)={pb_db:+.4f} dB, stopband(0.40*Fs)={sb_db:+.2f} dB")
    print(f"Measured output tone level={tone_db:.3f} dB (expected {expected_tone_db:.3f} dB, diff={delta_db:.4f} dB)")

    assert abs(pb_db) < 0.01, f"Passband ripple too large: {pb_db} dB"
    assert sb_db < -64.0, f"Stopband rejection insufficient: {sb_db} dB"
    assert delta_db < 0.05, f"Measured tone deviation too large: {delta_db} dB"

    print("PASS: Python independent reference & frequency response verification PASSED!")


if __name__ == "__main__":
    main()
