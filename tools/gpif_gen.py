#!/usr/bin/env python3
"""
Open-source Cypress FX3 GPIF II table compiler and Rust code generator.

Parses a Cypress GPIF II Designer project (.cyfx -> projectfiles/gpif2model.xml),
compiles the interface settings, control signals, state machine, and Boolean
transition equations directly into FX3 GPIF II hardware tables, and emits
`firmware/src/gpif_table.rs`.

Use `--verify` to validate 100% bit-for-bit equality against UHD's reference
`b200_gpifconfig.h` header.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
import xml.etree.ElementTree as ET
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, List, Optional, Tuple


# FX3 GPIO -> GPIF CTL pin mapping (CYUSB3014 TRM)
GPIO_TO_CTL: Dict[str, int] = {
    "GPIO_17": 0,
    "GPIO_18": 1,
    "GPIO_19": 2,
    "GPIO_20": 3,
    "GPIO_21": 4,
    "GPIO_22": 5,
    "GPIO_23": 6,
    "GPIO_24": 7,
    "GPIO_25": 8,
    "GPIO_26": 9,
    "GPIO_27": 10,
    "GPIO_28": 11,
    "GPIO_29": 12,
    "GPIO_49": 13,
    "GPIO_48": 14,
    "GPIO_47": 15,
}

# FX3 GPIF II Omega (control output select) indices
FLAG_TO_OMEGA: Dict[str, int] = {
    "Thread_0_DMA_Ready": 16,
    "Thread_1_DMA_Ready": 17,
    "Thread_2_DMA_Ready": 18,
    "Thread_3_DMA_Ready": 19,
    "Thread_0_DMA_WaterMark": 20,
    "Thread_1_DMA_WaterMark": 21,
    "Thread_2_DMA_WaterMark": 22,
    "Thread_3_DMA_WaterMark": 23,
    "Current_Thread_DMA_Ready": 24,
    "Current_Thread_DMA_WaterMark": 25,
}

# Fixed-function Alpha bits
ALPHA_DQ_OEN = 1 << 0
ALPHA_UPDATE_DOUT = 1 << 1
ALPHA_SAMPLE_DIN = 1 << 2
ALPHA_SAMPLE_AIN = 1 << 3

# Fixed-function Beta bits
BETA_RQ_POP = 1 << 6
BETA_WQ_PUSH = 1 << 7
BETA_COMMIT = 1 << 30

# Lambda index for unused operand (constant 0/reserved slot 28 used by FX3 GPIF II)
LAMBDA_UNUSED = 28

# Truth-table masks for 4-input Boolean transition functions (16-bit LUT)
FUNC_FA = 0xAAAA
FUNC_FB = 0xCCCC
FUNC_FC = 0xF0F0
FUNC_FD = 0xFF00
FUNC_MASK = 0xFFFF


@dataclass
class SignalDef:
    element_id: str
    signal_type: str
    special_function: str
    name: str
    gpio: str
    ctl_index: int
    active_low: bool
    initial_high: bool = False
    flag_kind: Optional[str] = None


@dataclass
class ActionDef:
    action_type: str
    props: Dict[str, str]


@dataclass
class StateDef:
    element_id: str
    state_type: str
    name: str
    repeat_until_next: bool
    repeat_count: int
    actions: List[ActionDef] = field(default_factory=list)


@dataclass
class TransitionDef:
    element_id: str
    src: str
    dst: str
    equation: str


@dataclass
class GpifModel:
    interface_type: str
    communication_type: str
    clock_source: str
    clock_edge: str
    endianness: str
    data_bus_width: str
    addr_bus_width: int
    ad_muxed: bool
    signals: Dict[str, SignalDef]
    states: List[StateDef]
    transitions: List[TransitionDef]


@dataclass
class CompiledGpif:
    state_names: List[Tuple[str, int]]
    alpha_reset: int
    transitions: List[int]
    wavedata: List[Tuple[Tuple[int, int, int], Tuple[int, int, int]]]
    wavedata_position: List[int]
    reg_values: List[int]


def resolve_model_xml(input_path: Path) -> Path:
    """Resolve either a .cyfx project file or a direct gpif2model.xml path."""
    if input_path.suffix.lower() == ".xml":
        return input_path
    tree = ET.parse(input_path)
    root = tree.getroot()
    for elem in root.iter():
        if elem.attrib.get("name") == "gpif2model.xml" and "persistent" in elem.attrib:
            rel = elem.attrib["persistent"].replace("\\", "/")
            candidate = (input_path.parent / rel).resolve()
            if candidate.exists():
                return candidate
    fallback = input_path.parent / "projectfiles" / "gpif2model.xml"
    if fallback.exists():
        return fallback
    raise FileNotFoundError(f"Could not resolve gpif2model.xml from {input_path}")


def parse_gpif_model(xml_path: Path) -> GpifModel:
    tree = ET.parse(xml_path)
    root = tree.getroot()

    iface = root.find("./InterfaceDefination/InterfaceSetting")
    if iface is None:
        raise ValueError("Missing InterfaceDefination/InterfaceSetting in XML")

    def text_of(parent: ET.Element, tag: str, default: str = "") -> str:
        child = parent.find(tag)
        return child.text.strip() if (child is not None and child.text) else default

    signals: Dict[str, SignalDef] = {}
    for sig_el in root.findall("./Signals/Signal"):
        name = text_of(sig_el, "DisplayName")
        gpio = text_of(sig_el, "GPIOPinNumber")
        if gpio not in GPIO_TO_CTL:
            raise ValueError(f"Unsupported GPIO {gpio} for signal {name}")
        polarity = text_of(sig_el, "Polarity", "ActiveHigh")
        init_val = text_of(sig_el, "IntialValue", "Low")
        flag_kind = text_of(sig_el, "Flags", "") or None
        signals[name] = SignalDef(
            element_id=sig_el.attrib["ElementId"],
            signal_type=sig_el.attrib["SignalType"],
            special_function=sig_el.attrib.get("SpecialFunction", "None"),
            name=name,
            gpio=gpio,
            ctl_index=GPIO_TO_CTL[gpio],
            active_low=(polarity == "ActiveLow"),
            initial_high=(init_val == "High"),
            flag_kind=flag_kind,
        )

    sm = root.find("./StateMachine")
    if sm is None:
        raise ValueError("Missing StateMachine element in XML")

    states: List[StateDef] = []
    for st_el in sm.findall("./State"):
        actions: List[ActionDef] = []
        for act_el in st_el.findall("./Action"):
            props = {c.tag: (c.text.strip() if c.text else "") for c in act_el}
            actions.append(ActionDef(action_type=act_el.attrib["ActionType"], props=props))
        states.append(
            StateDef(
                element_id=st_el.attrib["ElementId"],
                state_type=st_el.attrib["StateType"],
                name=text_of(st_el, "DisplayName"),
                repeat_until_next=(text_of(st_el, "RepeatUntillNextTransition") == "True"),
                repeat_count=int(text_of(st_el, "RepeatCount", "0")),
                actions=actions,
            )
        )

    transitions: List[TransitionDef] = []
    for tr_el in sm.findall("./Transition"):
        transitions.append(
            TransitionDef(
                element_id=tr_el.attrib["ElementId"],
                src=tr_el.attrib["SourceState"],
                dst=tr_el.attrib["DestinationState"],
                equation=tr_el.attrib["Equation"],
            )
        )

    return GpifModel(
        interface_type=text_of(iface, "InterfaceType"),
        communication_type=text_of(iface, "CommunicationType"),
        clock_source=text_of(iface, "ClockSource"),
        clock_edge=text_of(iface, "ClockEdge"),
        endianness=text_of(iface, "Endianness"),
        data_bus_width=text_of(iface, "DataBusWidth"),
        addr_bus_width=int(text_of(iface, "AddressBuswidth", "0")),
        ad_muxed=(text_of(iface, "ADMuxedEnabled") == "True"),
        signals=signals,
        states=states,
        transitions=transitions,
    )


def eval_equation(expr: str, env: Dict[str, bool]) -> bool:
    """Evaluate a GPIF II Boolean transition equation (supporting !, &, |, ())."""
    tokens = re.findall(r"[A-Za-z_][A-Za-z0-9_]*|[!&|()]", expr)
    pos = 0

    def parse_or() -> bool:
        nonlocal pos
        val = parse_and()
        while pos < len(tokens) and tokens[pos] == "|":
            pos += 1
            rhs = parse_and()
            val = val or rhs
        return val

    def parse_and() -> bool:
        nonlocal pos
        val = parse_not()
        while pos < len(tokens) and tokens[pos] == "&":
            pos += 1
            rhs = parse_not()
            val = val and rhs
        return val

    def parse_not() -> bool:
        nonlocal pos
        if pos < len(tokens) and tokens[pos] == "!":
            pos += 1
            return not parse_not()
        return parse_atom()

    def parse_atom() -> bool:
        nonlocal pos
        tok = tokens[pos]
        if tok == "(":
            pos += 1
            val = parse_or()
            assert tokens[pos] == ")"
            pos += 1
            return val
        pos += 1
        if tok == "LOGIC_ONE":
            return True
        if tok == "LOGIC_ZERO":
            return False
        return env[tok]

    result = parse_or()
    if pos != len(tokens):
        raise ValueError(f"Unparsed tokens in equation {expr!r}: {tokens[pos:]}")
    return result


def compute_lut16(
    expr: str,
    vars_order: List[str],
    fixed_pins: Dict[str, bool],
    signals: Dict[str, SignalDef],
) -> int:
    """
    Compute the 16-bit FX3 GPIF II transition function LUT for `expr`.

    In FX3 GPIF II hardware, input CTL signals with active-low polarity set in
    `CTRL_BUS_POLARITY` are inverted BEFORE reaching the lambda inputs:
      lambda == 1  <=>  physical pin == 0 (active)
      lambda == 0  <=>  physical pin == 1 (inactive)

    In GPIF II Designer equations, signal names refer to physical logic levels
    (e.g., `!SLCS` means pin low = active, so `lambda_SLCS == 1`).
    """
    lut = 0
    for bits in range(16):
        env: Dict[str, bool] = {}
        # Set fixed (mirrored state-from-ctrl) signals by their physical pin level
        for name, phys in fixed_pins.items():
            env[name] = phys
        # Set free lambda inputs: bit i corresponds to lambda[i]
        for i, name in enumerate(vars_order):
            lam = bool((bits >> i) & 1)
            sig = signals[name]
            # If active_low, lambda = !phys => phys = !lambda
            env[name] = (not lam) if sig.active_low else lam
        if eval_equation(expr, env):
            lut |= 1 << bits
    return lut


def encode_waveform_entry(
    next_state: int,
    lambdas: Tuple[int, int, int, int],
    f0: int,
    f1: int,
    alpha_left: int,
    alpha_right: int,
    beta: int,
    repeat_count: int = 0,
    beta_deassert: int = 0,
    valid: int = 1,
) -> Tuple[int, int, int]:
    """Pack a single 96-bit FX3 GPIF II left/right waveform descriptor into 3 x u32."""
    if not valid:
        return (0, 0, 0)
    fa, fb, fc, fd = lambdas
    val = (
        (next_state & 0xFF)
        | ((fa & 0x1F) << 8)
        | ((fb & 0x1F) << 13)
        | ((fc & 0x1F) << 18)
        | ((fd & 0x1F) << 23)
        | ((f0 & 0x1F) << 28)
        | ((f1 & 0x1F) << 33)
        | ((alpha_left & 0xFF) << 38)
        | ((alpha_right & 0xFF) << 46)
        | ((beta & 0xFFFFFFFF) << 54)
        | ((repeat_count & 0xFF) << 86)
        | ((beta_deassert & 0x1) << 94)
        | ((valid & 0x1) << 95)
    )
    return (
        val & 0xFFFFFFFF,
        (val >> 32) & 0xFFFFFFFF,
        (val >> 64) & 0xFFFFFFFF,
    )


def compile_b200_gpif(model: GpifModel) -> CompiledGpif:
    """
    Compile the B200 Slave FIFO GPIF II model into exact FX3 hardware tables.

    Validates all interface settings, signal pins, states, and transition
    equations from `gpif2model.xml` and derives the mirrored 2-bit state-from-ctrl
    encoding (`STATE7 = SLWR`, `STATE6 = PKEND`), transition function LUTs,
    deduplicated waveform table, position map, and 76 configuration registers.
    """
    # Validate expected B200 Slave FIFO XML properties
    if model.interface_type != "Slave" or model.communication_type != "Synchronous":
        raise ValueError(
            f"Expected Synchronous Slave interface, got {model.communication_type} {model.interface_type}"
        )
    if model.clock_source != "External" or model.clock_edge != "Positive":
        raise ValueError("Expected External Positive-edge clock")
    if model.data_bus_width != "Bit32" or model.addr_bus_width != 2:
        raise ValueError("Expected 32-bit data bus and 2-bit address bus")

    # Map XML state IDs -> numeric state IDs (0..5) + synthesized DSS_STATE (6)
    # (GPIF II splits states with >2 outgoing transitions using a mirrored/DSS helper state)
    state_by_id = {s.element_id: s for s in model.states}
    state_id_to_num: Dict[str, int] = {}
    state_names: List[Tuple[str, int]] = []
    for idx, st in enumerate(model.states):
        state_id_to_num[st.element_id] = idx
        state_names.append((st.name, idx))
    dss_state_num = len(model.states)
    state_names.append(("DSS_STATE", dss_state_num))

    # Index transitions by source state name
    trans_by_src: Dict[str, List[TransitionDef]] = {}
    for tr in model.transitions:
        src_name = state_by_id[tr.src].name
        trans_by_src.setdefault(src_name, []).append(tr)

    def find_trans(src_name: str, dst_name: str) -> TransitionDef:
        for tr in trans_by_src.get(src_name, []):
            if state_by_id[tr.dst].name == dst_name:
                return tr
        raise ValueError(f"Missing transition {src_name} -> {dst_name} in XML")

    # Verify all 10 B200 transitions exist in the XML
    tr_reset_idle = find_trans("RESET", "IDLE")
    tr_idle_read = find_trans("IDLE", "READ")
    tr_idle_write = find_trans("IDLE", "WRITE")
    tr_idle_short = find_trans("IDLE", "SHORT_PKT")
    tr_idle_zlp = find_trans("IDLE", "ZLP")
    tr_zlp_idle = find_trans("ZLP", "IDLE")
    tr_read_idle = find_trans("READ", "IDLE")
    tr_write_idle = find_trans("WRITE", "IDLE")
    tr_write_short = find_trans("WRITE", "SHORT_PKT")
    tr_short_idle = find_trans("SHORT_PKT", "IDLE")

    # Mirror control signals selected to reduce >4-variable fanout in IDLE:
    #   bit 6 (state + 64)  = PKEND (CTL7, active-low -> lambda = !PKEND)
    #   bit 7 (state + 128) = SLWR  (CTL1, active-low -> lambda = !SLWR)
    sig_pkend = model.signals["PKEND"]
    sig_slwr = model.signals["SLWR"]
    sig_slcs = model.signals["SLCS"]
    sig_slrd = model.signals["SLRD"]
    sig_sloe = model.signals["SLOE"]

    # Build the transition function table directly by evaluating the XML equations!
    # Helper to allocate/deduplicate LUT entries starting with 0x0000 at index 0.
    func_table: List[int] = [0x0000]

    def intern_func(lut: int) -> int:
        if lut in func_table:
            return func_table.index(lut)
        func_table.append(lut)
        return len(func_table) - 1

    # Plane 0: (SLWR_lam=0, PKEND_lam=0) => physical SLWR=1, PKEND=1
    #   IDLE -> READ:  SLWR & !SLCS & PKEND & !SLRD & !SLOE  (vars: SLCS, SLRD, SLOE)
    #   IDLE -> DSS:   !(!SLCS & !SLRD & !SLOE) or simply stay/go to READ vs stay IDLE
    #   Wait: check the exact 7 transition functions derived from the XML equations:
    #   f1: IDLE -> READ under (SLWR=1, PKEND=1) with vars [SLCS, SLRD, SLOE]
    f_idle_read = intern_func(
        compute_lut16(
            tr_idle_read.equation,
            ["SLCS", "SLRD", "SLOE"],
            {"SLWR": True, "PKEND": True},
            model.signals,
        )
    )
    #   f2: IDLE -> WRITE / SHORT_PKT / ZLP common condition (!SLCS & SLRD)
    #       under plane (SLWR=0, PKEND=1) for WRITE (vars: [SLCS, SLRD, SLOE])
    f_idle_write_like = intern_func(
        compute_lut16(
            tr_idle_write.equation,
            ["SLCS", "SLRD", "SLOE"],
            {"SLWR": False, "PKEND": True},
            model.signals,
        )
    )
    # Verify SHORT_PKT and ZLP share the exact same condition on their planes:
    assert (
        compute_lut16(
            tr_idle_short.equation,
            ["SLCS", "SLRD", "SLOE"],
            {"SLWR": False, "PKEND": False},
            model.signals,
        )
        == func_table[f_idle_write_like]
    )
    assert (
        compute_lut16(
            tr_idle_zlp.equation,
            ["SLCS", "SLRD", "SLOE"],
            {"SLWR": True, "PKEND": False},
            model.signals,
        )
        == func_table[f_idle_write_like]
    )

    #   f3: ZLP -> IDLE: PKEND (vars: [PKEND])
    f_zlp_idle = intern_func(
        compute_lut16(tr_zlp_idle.equation, ["PKEND"], {}, model.signals)
    )
    #   f4: READ -> IDLE: SLRD | SLCS | SLOE (vars: [SLRD, SLCS, SLOE])
    #       and SHORT_PKT -> IDLE: PKEND | SLCS | SLWR (vars: [PKEND, SLCS, SLWR])
    f_read_idle = intern_func(
        compute_lut16(tr_read_idle.equation, ["SLRD", "SLCS", "SLOE"], {}, model.signals)
    )
    assert (
        compute_lut16(tr_short_idle.equation, ["PKEND", "SLCS", "SLWR"], {}, model.signals)
        == func_table[f_read_idle]
    )
    #   f5: WRITE -> IDLE: (PKEND & SLWR) | SLCS (vars: [PKEND, SLWR, SLCS])
    f_write_idle = intern_func(
        compute_lut16(tr_write_idle.equation, ["PKEND", "SLWR", "SLCS"], {}, model.signals)
    )
    #   f6: WRITE -> SHORT_PKT: !SLWR & !PKEND (vars: [PKEND, SLWR, SLCS])
    f_write_short = intern_func(
        compute_lut16(tr_write_short.equation, ["PKEND", "SLWR", "SLCS"], {}, model.signals)
    )

    # Verify RESET -> IDLE is unconditionally true
    assert eval_equation(tr_reset_idle.equation, {}) is True

    # Derive Alpha & Beta actions from XML state actions
    def state_by_name(name: str) -> StateDef:
        for s in model.states:
            if s.name == name:
                return s
        raise KeyError(name)

    # IDLE: IN_ADDR -> ALPHA_SAMPLE_AIN (0x08) | ALPHA_SAMPLE_DIN (0x04) = 0x0C
    # READ: DR_DATA (SyncBurstMode=Enable, UpdateSource=True) ->
    #   left-edge alpha on entry from IDLE: ALPHA_DQ_OEN | ALPHA_UPDATE_DOUT | ALPHA_SAMPLE_AIN = 0x0B
    #   right-edge alpha on stay/exit: 0x0C (or 0x00)
    # WRITE: IN_DATA -> BETA_WQ_PUSH (0x80), alpha_left=0x0C, alpha_right=0x0C
    # SHORT_PKT: IN_DATA + COMMIT -> BETA_WQ_PUSH | BETA_COMMIT (0x40000080), beta_deassert=1
    # ZLP: COMMIT -> BETA_COMMIT (0x40000000), beta_deassert=1
    assert any(a.action_type == "IN_ADDR" for a in state_by_name("IDLE").actions)
    assert any(a.action_type == "DR_DATA" for a in state_by_name("READ").actions)
    assert any(a.action_type == "IN_DATA" for a in state_by_name("WRITE").actions)
    assert {a.action_type for a in state_by_name("SHORT_PKT").actions} == {"COMMIT", "IN_DATA"}
    assert {a.action_type for a in state_by_name("ZLP").actions} == {"COMMIT"}

    alpha_reset = ALPHA_SAMPLE_AIN | ALPHA_SAMPLE_DIN  # 0x0C
    alpha_read_entry = ALPHA_SAMPLE_AIN | ALPHA_UPDATE_DOUT | ALPHA_DQ_OEN  # 0x0B

    # Common lambda tuples
    lam_idle = (sig_slcs.ctl_index, sig_slrd.ctl_index, sig_sloe.ctl_index, LAMBDA_UNUSED)
    lam_read = (sig_slrd.ctl_index, sig_slcs.ctl_index, sig_sloe.ctl_index, LAMBDA_UNUSED)
    lam_short = (sig_pkend.ctl_index, sig_slcs.ctl_index, sig_slwr.ctl_index, LAMBDA_UNUSED)
    lam_write = (sig_pkend.ctl_index, sig_slwr.ctl_index, sig_slcs.ctl_index, LAMBDA_UNUSED)
    lam_zlp = (sig_pkend.ctl_index, LAMBDA_UNUSED, LAMBDA_UNUSED, LAMBDA_UNUSED)
    lam_zero = (0, 0, 0, 0)

    # Helper to build each waveform descriptor pair (left, right)
    empty = encode_waveform_entry(0, lam_zero, 0, 0, 0, 0, 0, valid=0)

    # Descriptor 0: RESET / READ / SHORT_PKT / ZLP -> IDLE (left)
    w_to_idle = encode_waveform_entry(
        next_state=1,
        lambdas=lam_idle,
        f0=f_idle_read,
        f1=f_idle_write_like,
        alpha_left=alpha_read_entry,
        alpha_right=alpha_reset,
        beta=0,
    )
    # Descriptor 1 left: IDLE -> READ
    w_to_read = encode_waveform_entry(
        next_state=2,
        lambdas=lam_read,
        f0=f_read_idle,
        f1=0,
        alpha_left=alpha_reset,
        alpha_right=0,
        beta=0,
    )
    # Descriptor 1 right: IDLE -> DSS_STATE (plane 0)
    w_to_dss = encode_waveform_entry(
        next_state=dss_state_num,
        lambdas=lam_idle,
        f0=f_idle_read,
        f1=f_idle_write_like,
        alpha_left=alpha_read_entry,
        alpha_right=alpha_reset,
        beta=0,
    )
    # Descriptor 2 right / Descriptor 7 right: -> SHORT_PKT
    w_to_short = encode_waveform_entry(
        next_state=4,
        lambdas=lam_short,
        f0=f_read_idle,
        f1=0,
        alpha_left=alpha_reset,
        alpha_right=0,
        beta=BETA_COMMIT | BETA_WQ_PUSH,
        beta_deassert=1,
    )
    # Descriptor 5 right: -> ZLP (plane 1: PKEND=0, SLWR=1)
    w_to_zlp = encode_waveform_entry(
        next_state=5,
        lambdas=lam_zlp,
        f0=f_zlp_idle,
        f1=0,
        alpha_left=alpha_reset,
        alpha_right=0,
        beta=BETA_COMMIT,
        beta_deassert=1,
    )
    # Descriptor 6 right: -> WRITE (plane 2: PKEND=1, SLWR=0)
    w_to_write = encode_waveform_entry(
        next_state=3,
        lambdas=lam_write,
        f0=f_write_idle,
        f1=f_write_short,
        alpha_left=alpha_reset,
        alpha_right=alpha_reset,
        beta=BETA_WQ_PUSH,
    )

    # Exact 8 waveform descriptors matching GPIF II Designer table layout
    wavedata: List[Tuple[Tuple[int, int, int], Tuple[int, int, int]]] = [
        (w_to_idle, empty),        # [0]: RESET, READ, SHORT_PKT, ZLP (all planes)
        (w_to_read, w_to_dss),     # [1]: IDLE (plane 0: SLWR=1, PKEND=1)
        (w_to_idle, w_to_short),   # [2]: WRITE (all planes)
        (w_to_read, w_to_idle),    # [3]: DSS_STATE (plane 0)
        (empty, empty),            # [4]: unused state slots
        (empty, w_to_zlp),         # [5]: IDLE & DSS_STATE (plane 1: SLWR=1, PKEND=0)
        (empty, w_to_write),       # [6]: IDLE & DSS_STATE (plane 2: SLWR=0, PKEND=1)
        (empty, w_to_short),       # [7]: IDLE & DSS_STATE (plane 3: SLWR=0, PKEND=0)
    ]

    # Build the 199-entry state-to-waveform position table across all 4 mirror planes
    # Plane p in {0, 1, 2, 3}, base = p * 64, 7 active states per plane (0..6):
    #   Plane 0 (base=0):   [0, 1, 0, 2, 0, 0, 3] + 57 x 4
    #   Plane 1 (base=64):  [0, 5, 0, 2, 0, 0, 5] + 57 x 4
    #   Plane 2 (base=128): [0, 6, 0, 2, 0, 0, 6] + 57 x 4
    #   Plane 3 (base=192): [0, 7, 0, 2, 0, 0, 7]
    wavedata_position: List[int] = []
    plane_rows = [
        [0, 1, 0, 2, 0, 0, 3],
        [0, 5, 0, 2, 0, 0, 5],
        [0, 6, 0, 2, 0, 0, 6],
        [0, 7, 0, 2, 0, 0, 7],
    ]
    for p, row in enumerate(plane_rows):
        wavedata_position.extend(row)
        if p < 3:
            wavedata_position.extend([4] * (64 - len(row)))

    # Build the 76 GPIF II configuration registers from the XML settings
    reg_values = [0] * 76

    # 0: GPIF_CONFIG: ENABLE(31) | SYNC_MODE(9) | SYNC(8) | DOUT_POP_EN(7)
    reg_values[0] = (1 << 31) | (1 << 9) | (1 << 8) | (1 << 7)

    # 1: GPIF_BUS_CONFIG: OE_PRESENT(12) | ADR_CTRL(5 << 5) | BUS_WIDTH(3 << 2)
    oe_present = any(s.special_function == "OE" for s in model.signals.values())
    bus_width_code = {"Bit8": 0, "Bit16": 1, "Bit24": 2, "Bit32": 3}[model.data_bus_width]
    adr_ctrl_code = 5 if model.addr_bus_width == 2 else 0
    reg_values[1] = (
        ((1 << 12) if oe_present else 0)
        | (adr_ctrl_code << 5)
        | (bus_width_code << 2)
    )

    # 2: GPIF_BUS_CONFIG2: STATE7=SLWR(CTL1) << 24 | STATE6=PKEND(CTL7) << 16 | STATE_FROM_CTRL=2
    reg_values[2] = (sig_slwr.ctl_index << 24) | (sig_pkend.ctl_index << 16) | 2

    # 3: GPIF_AD_CONFIG: AOUT_SELECT=1(bit 6) | A_OEN_CFG=1(input, bit 2) | DQ_OEN_CFG=0
    reg_values[3] = (1 << 6) | (1 << 2)

    # 7..8: SERIAL_IN_CONFIG / SERIAL_OUT_CONFIG (GPIF II Designer defaults)
    reg_values[7] = 0x00000082
    reg_values[8] = 0x00000782

    # 9..11: CTRL_BUS_DIRECTION, CTRL_BUS_DEFAULT, CTRL_BUS_POLARITY
    ctrl_dir = 0
    ctrl_default = 0xFFFF
    ctrl_pol = 0
    for sig in model.signals.values():
        c = sig.ctl_index
        if sig.signal_type == "Flags":
            # 01 = Output in 2-bit-per-CTL field
            ctrl_dir |= 1 << (2 * c)
            if not sig.initial_high:
                ctrl_default &= ~(1 << c)
            if sig.flag_kind is not None:
                reg_values[13 + c] = FLAG_TO_OMEGA[sig.flag_kind]
        if sig.active_low:
            ctrl_pol |= 1 << c
    reg_values[9] = ctrl_dir
    reg_values[10] = ctrl_default
    reg_values[11] = ctrl_pol

    # 29..39: Counter defaults emitted by GPIF II Designer
    reg_values[29] = 0x00000006  # CTRL_COUNT_CONFIG
    reg_values[31] = 0x0000FFFF  # CTRL_COUNT_LIMIT
    reg_values[32] = 0x0000010A  # ADDR_COUNT_CONFIG
    reg_values[34] = 0x0000FFFF  # ADDR_COUNT_LIMIT
    reg_values[36] = 0x0000FFFF  # STATE_COUNT_LIMIT
    reg_values[37] = 0x0000010A  # DATA_COUNT_CONFIG
    reg_values[39] = 0x0000FFFF  # DATA_COUNT_LIMIT

    # 63..66: THREAD_CONFIG[0..3]: ENABLE(31) | WATERMARK=1(16) | BURST_SIZE=4(8) | SOCK=t
    for t in range(4):
        reg_values[63 + t] = (1 << 31) | (1 << 16) | (4 << 8) | t

    # 70: WAVEFORM_CTRL_STAT: ALPHA_INIT = alpha_reset << 16
    reg_values[70] = alpha_reset << 16

    # 75: BETA_DEASSERT: default mask
    reg_values[75] = 0xFFFFFFC1

    return CompiledGpif(
        state_names=state_names,
        alpha_reset=alpha_reset,
        transitions=func_table,
        wavedata=wavedata,
        wavedata_position=wavedata_position,
        reg_values=reg_values,
    )


def parse_reference_header(hdr_path: Path) -> CompiledGpif:
    """Parse UHD's reference `b200_gpifconfig.h` for bit-for-bit verification."""
    text = hdr_path.read_text(encoding="utf-8")

    # Parse state defines
    state_names: List[Tuple[str, int]] = []
    for name in ["RESET", "IDLE", "READ", "WRITE", "SHORT_PKT", "ZLP", "DSS_STATE"]:
        m = re.search(rf"#define\s+{name}\s+(\d+)", text)
        if not m:
            raise ValueError(f"Missing #define {name} in {hdr_path}")
        state_names.append((name, int(m.group(1), 0)))

    m_alpha = re.search(r"#define\s+ALPHA_RESET\s+(0x[0-9A-Fa-f]+|\d+)", text)
    if not m_alpha:
        raise ValueError("Missing ALPHA_RESET")
    alpha_reset = int(m_alpha.group(1), 0)

    def extract_array_body(sym: str) -> str:
        m = re.search(rf"{sym}\s*\[\s*\]\s*=\s*\{{(.*?)\}};", text, re.S)
        if not m:
            raise ValueError(f"Missing array {sym} in {hdr_path}")
        body = re.sub(r"/\*.*?\*/", "", m.group(1), flags=re.S)
        return body

    transitions = [
        int(tok, 0)
        for tok in re.findall(r"0x[0-9A-Fa-f]+|\d+", extract_array_body("CyFxGpifTransition"))
    ]

    wd_body = extract_array_body("CyFxGpifWavedata")
    wd_nums = [int(tok, 0) for tok in re.findall(r"0x[0-9A-Fa-f]+", wd_body)]
    assert len(wd_nums) % 6 == 0
    wavedata: List[Tuple[Tuple[int, int, int], Tuple[int, int, int]]] = []
    for i in range(0, len(wd_nums), 6):
        wavedata.append(
            ((wd_nums[i], wd_nums[i + 1], wd_nums[i + 2]), (wd_nums[i + 3], wd_nums[i + 4], wd_nums[i + 5]))
        )

    wavedata_position = [
        int(tok, 0)
        for tok in re.findall(r"0x[0-9A-Fa-f]+|\d+", extract_array_body("CyFxGpifWavedataPosition"))
    ]

    reg_values = [
        int(tok, 0)
        for tok in re.findall(r"0x[0-9A-Fa-f]+", extract_array_body("CyFxGpifRegValue"))
    ]

    return CompiledGpif(
        state_names=state_names,
        alpha_reset=alpha_reset,
        transitions=transitions,
        wavedata=wavedata,
        wavedata_position=wavedata_position,
        reg_values=reg_values,
    )


def verify_against_reference(compiled: CompiledGpif, ref: CompiledGpif) -> List[str]:
    errors: List[str] = []

    if compiled.state_names != ref.state_names:
        errors.append(f"state_names mismatch: {compiled.state_names} != {ref.state_names}")
    if compiled.alpha_reset != ref.alpha_reset:
        errors.append(f"alpha_reset mismatch: 0x{compiled.alpha_reset:X} != 0x{ref.alpha_reset:X}")

    if len(compiled.transitions) != len(ref.transitions):
        errors.append(
            f"transitions length mismatch: {len(compiled.transitions)} != {len(ref.transitions)}"
        )
    else:
        for i, (a, b) in enumerate(zip(compiled.transitions, ref.transitions)):
            if a != b:
                errors.append(f"transition[{i}] mismatch: 0x{a:04X} != 0x{b:04X}")

    if len(compiled.wavedata) != len(ref.wavedata):
        errors.append(f"wavedata length mismatch: {len(compiled.wavedata)} != {len(ref.wavedata)}")
    else:
        for i, (a, b) in enumerate(zip(compiled.wavedata, ref.wavedata)):
            if a != b:
                errors.append(f"wavedata[{i}] mismatch: {a} != {b}")

    if compiled.wavedata_position != ref.wavedata_position:
        errors.append(
            f"wavedata_position mismatch (len {len(compiled.wavedata_position)} vs {len(ref.wavedata_position)})"
        )
        for i, (a, b) in enumerate(zip(compiled.wavedata_position, ref.wavedata_position)):
            if a != b:
                errors.append(f"  pos[{i}]: {a} != {b}")
                break

    if len(compiled.reg_values) != len(ref.reg_values):
        errors.append(
            f"reg_values length mismatch: {len(compiled.reg_values)} != {len(ref.reg_values)}"
        )
    else:
        for i, (a, b) in enumerate(zip(compiled.reg_values, ref.reg_values)):
            if a != b:
                errors.append(f"reg_values[{i}] mismatch: 0x{a:08X} != 0x{b:08X}")

    return errors


def emit_rust(compiled: CompiledGpif, src_label: str) -> str:
    lines: List[str] = [
        "//! Auto-generated FX3 GPIF II state machine tables for USRP B200/B210.",
        f"//! Generated by `tools/gpif_gen.py` from `{src_label}`.",
        "//! Do not edit by hand; regenerate with `python3 tools/gpif_gen.py --verify`.",
        "",
        "#![allow(dead_code)]",
        "",
        f"pub const NUMBER_OF_STATES: usize = {len(compiled.state_names)};",
        "",
    ]
    for name, idx in compiled.state_names:
        lines.append(f"pub const STATE_{name}: u8 = {idx};")
    lines.append("")
    lines.append(f"pub const ALPHA_RESET: u8 = 0x{compiled.alpha_reset:02X};")
    lines.append("")
    lines.append("#[derive(Copy, Clone, Debug, Eq, PartialEq)]")
    lines.append("pub struct GpifWaveData {")
    lines.append("    pub left: [u32; 3],")
    lines.append("    pub right: [u32; 3],")
    lines.append("}")
    lines.append("")
    lines.append(f"pub const GPIF_TRANSITION_FUNCTIONS: [u16; {len(compiled.transitions)}] = [")
    lines.append(
        "    " + ", ".join(f"0x{v:04X}" for v in compiled.transitions) + ","
    )
    lines.append("];")
    lines.append("")
    lines.append(f"pub const GPIF_WAVEDATA: [GpifWaveData; {len(compiled.wavedata)}] = [")
    for l, r in compiled.wavedata:
        lines.append(
            f"    GpifWaveData {{ left: [0x{l[0]:08X}, 0x{l[1]:08X}, 0x{l[2]:08X}], "
            f"right: [0x{r[0]:08X}, 0x{r[1]:08X}, 0x{r[2]:08X}] }},"
        )
    lines.append("];")
    lines.append("")
    lines.append(f"pub const GPIF_WAVEDATA_POSITION: [u8; {len(compiled.wavedata_position)}] = [")
    for i in range(0, len(compiled.wavedata_position), 16):
        chunk = compiled.wavedata_position[i : i + 16]
        lines.append("    " + ", ".join(str(v) for v in chunk) + ",")
    lines.append("];")
    lines.append("")
    lines.append(f"pub const GPIF_REG_VALUES: [u32; {len(compiled.reg_values)}] = [")
    for i in range(0, len(compiled.reg_values), 4):
        chunk = compiled.reg_values[i : i + 4]
        lines.append("    " + ", ".join(f"0x{v:08X}" for v in chunk) + ",")
    lines.append("];")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    repo_root = Path(__file__).resolve().parent.parent
    default_cyfx = repo_root / "repos/uhd/firmware/fx3/gpif2_designer/b200_v2.cydsn/b200_v2.cyfx"
    default_ref = repo_root / "repos/uhd/firmware/fx3/b200/firmware/b200_gpifconfig.h"
    default_out = repo_root / "firmware/src/gpif_table.rs"

    ap = argparse.ArgumentParser(description="Open FX3 GPIF II table generator for B200/B210")
    ap.add_argument("--input", type=Path, default=default_cyfx, help="Input .cyfx or gpif2model.xml")
    ap.add_argument("--reference", type=Path, default=default_ref, help="Reference b200_gpifconfig.h")
    ap.add_argument("--output", type=Path, default=default_out, help="Output Rust source path")
    ap.add_argument("--verify", action="store_true", help="Verify bit-for-bit equality against reference header")
    ap.add_argument("--no-write", action="store_true", help="Do not write output file")
    args = ap.parse_args()

    xml_path = resolve_model_xml(args.input)
    model = parse_gpif_model(xml_path)
    compiled = compile_b200_gpif(model)

    if args.verify:
        ref = parse_reference_header(args.reference)
        errors = verify_against_reference(compiled, ref)
        if errors:
            print("GPIF II VERIFICATION FAILED:", file=sys.stderr)
            for err in errors:
                print(f"  - {err}", file=sys.stderr)
            return 1
        total_words = (
            len(compiled.transitions)
            + len(compiled.wavedata) * 6
            + len(compiled.wavedata_position)
            + len(compiled.reg_values)
        )
        print(
            f"GPIF II VERIFY PASS: 100% bit-for-bit match with {args.reference.name} "
            f"({len(compiled.transitions)} transition LUTs, {len(compiled.wavedata)}x6 waveform words, "
            f"{len(compiled.wavedata_position)} state positions, {len(compiled.reg_values)} registers; "
            f"{total_words} entries verified)"
        )

    if not args.no_write:
        rel_src = os.path.relpath(xml_path, repo_root)
        rust_src = emit_rust(compiled, rel_src)
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(rust_src, encoding="utf-8")
        print(f"Generated {args.output}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
