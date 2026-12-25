#!/usr/bin/env python3
"""Validate FX3 Intel HEX firmware files for stock B200 EEPROM bootloader compatibility."""

import sys
from pathlib import Path


def check_ihex(path: Path) -> None:
    base = 0
    segs = []
    cur = None
    entry = None
    total = 0

    for lineno, raw in enumerate(path.read_text(encoding="ascii").splitlines(), 1):
        line = raw.strip()
        if not line:
            continue
        if not line.startswith(":"):
            raise ValueError(f"{path}:{lineno}: missing ':' prefix")
        bs = bytes.fromhex(line[1:])
        if (sum(bs) & 0xFF) != 0:
            raise ValueError(f"{path}:{lineno}: checksum mismatch")
        cnt = bs[0]
        addr = (bs[1] << 8) | bs[2]
        rtype = bs[3]
        if len(bs) != cnt + 5:
            raise ValueError(f"{path}:{lineno}: length mismatch")

        if rtype == 4:
            base = ((bs[4] << 8) | bs[5]) << 16
        elif rtype == 0:
            a = base + addr
            total += cnt
            if cur is None:
                cur = [a, a + cnt]
            elif a == cur[1]:
                cur[1] = a + cnt
            else:
                segs.append(tuple(cur))
                cur = [a, a + cnt]
        elif rtype == 5:
            entry = int.from_bytes(bs[4:8], "big")
        elif rtype == 1:
            break

    if cur is not None:
        segs.append(tuple(cur))

    if entry is None:
        raise ValueError(f"{path}: missing Start Linear Address (type 05) record")

    for start, end in segs:
        in_itcm = 0x0000_0100 <= start and end <= 0x0000_4000
        in_sysram = 0x4000_3000 <= start and end <= 0x4005_0000
        if not (in_itcm or in_sysram):
            raise ValueError(
                f"{path}: segment 0x{start:08X}..0x{end:08X} outside safe FX3 bootloader SRAM range"
            )

    seg_str = ", ".join(f"0x{s:08X}..0x{e:08X}" for s, e in segs)
    print(f"IHEX OK: {path} ({total} B, entry=0x{entry:08X}, segs=[{seg_str}])")


def main() -> int:
    for arg in sys.argv[1:]:
        check_ihex(Path(arg))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
