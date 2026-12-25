# ==============================================================================
# Complete Open-Source RTL Filelist for OpenSourceSDRLab B210 Kintex-7
# Paths are relative to the repository root.
#
# Audited against: repos/B210-Kintex-7/fpga/B210_Project_Firmwire.xpr
# Excluded proprietary / unused files:
#   - .xci IP cores: b200_clk_gen.xci, fifo_4k_2clk.xci, fifo_short_2clk.xci
#   - .edif netlists: hbdec1.edif, hbdec2.edif
#   - Vivado/CoreGen sim netlists: top/b200/coregen_dsp/hbdec1.v, hbdec2.v
#   - Stock Xilinx-specific wrappers replaced by gateware/rtl/open_ip/:
#       b200_io.v, add_then_mac.v
#   - Stock top-level replaced by gateware/rtl/top/b200.v
#   - Unused legacy USRP2/Spartan-6 halfband filters (NEW_HB_INTERP=1,
#     NEW_HB_DECIM=1 in b200_core.v; hb_interp.v/small_hb_int.v reference
#     obsolete Spartan-6 MULT18X18S):
#       hb_interp.v, small_hb_int.v, hb_dec.v, small_hb_dec.v
#   - Unused White Rabbit .mif files: wrc_phy8.mif, wrc_phy8_sim.mif
#
# Note: Must be parsed in Verilog-2005 mode (NOT -sv), because
#       gpif2_to_fifo64.v uses 'checker' as an instance identifier.
# ==============================================================================

+define+TARGET_B210
+incdir+gateware/rtl/open_ip
+incdir+gateware/rtl/usrp3/lib/control

# --- Clean-room open-source IP replacements ---
gateware/rtl/open_ip/b200_clk_gen.v
gateware/rtl/open_ip/b200_io.v
gateware/rtl/open_ip/open_async_fifo_fwft.v
gateware/rtl/open_ip/fifo_4k_2clk.v
gateware/rtl/open_ip/fifo_short_2clk.v
gateware/rtl/open_ip/open_hbdec47.v
gateware/rtl/open_ip/hbdec1.v
gateware/rtl/open_ip/hbdec2.v
gateware/rtl/open_ip/MULT_MACRO.v
gateware/rtl/open_ip/add_then_mac.v

# --- Clean-room adapted top-level ---
gateware/rtl/top/b200.v

# --- OpenSourceSDRLab B210 Kintex-7 board helpers ---
gateware/rtl/board/edge_detect.v
gateware/rtl/board/pps_switch.v

# --- Ettus USRP B200/B210 Core & Radio (LGPL-3.0-or-later) ---
gateware/rtl/usrp3/top/b200/b200_core.v
gateware/rtl/usrp3/lib/radio_200/radio_legacy.v

# --- Control & Memory ---
gateware/rtl/usrp3/lib/control/binary_encoder.v
gateware/rtl/usrp3/lib/control/gpio_atr.v
gateware/rtl/usrp3/lib/control/gpio_atr_io.v
gateware/rtl/open_ip/ram_2port.v
gateware/rtl/usrp3/lib/control/reset_sync.v
gateware/rtl/usrp3/lib/control/serial_to_settings.v
gateware/rtl/usrp3/lib/control/setting_reg.v
gateware/rtl/usrp3/lib/control/simple_spi_core.v
gateware/rtl/usrp3/lib/control/synchronizer.v
gateware/rtl/usrp3/lib/control/synchronizer_impl.v
gateware/rtl/usrp3/lib/control/user_settings.v
gateware/rtl/usrp3/lib/control_200/cvita_uart.v
gateware/rtl/usrp3/lib/control_200/radio_ctrl_proc.v

# --- Wishbone UART ---
gateware/rtl/usrp3/lib/wishbone/simple_uart.v
gateware/rtl/usrp3/lib/wishbone/simple_uart_rx.v
gateware/rtl/usrp3/lib/wishbone/simple_uart_tx.v

# --- Timing ---
gateware/rtl/usrp3/lib/timing/pps_generator.v
gateware/rtl/usrp3/lib/timing/time_compare.v
gateware/rtl/usrp3/lib/timing/timekeeper_legacy.v

# --- FIFOs ---
gateware/rtl/usrp3/lib/fifo/axi_demux4.v
gateware/rtl/usrp3/lib/fifo/axi_fifo.v
gateware/rtl/usrp3/lib/fifo/axi_fifo32_to_fifo64.v
gateware/rtl/usrp3/lib/fifo/axi_fifo64_to_fifo32.v
gateware/rtl/usrp3/lib/fifo/axi_fifo_2clk.v
gateware/rtl/usrp3/lib/fifo/axi_fifo_bram.v
gateware/rtl/usrp3/lib/fifo/axi_fifo_flop.v
gateware/rtl/usrp3/lib/fifo/axi_fifo_flop2.v
gateware/rtl/open_ip/axi_fifo_short.v
gateware/rtl/usrp3/lib/fifo/axi_mux4.v
gateware/rtl/usrp3/lib/fifo/axi_packet_gate.v
gateware/rtl/usrp3/lib/fifo_200/axi_fifo_legacy.v

# --- GPIF-II FX3 Interface ---
gateware/rtl/usrp3/lib/gpif2/fifo64_to_gpif2.v
gateware/rtl/usrp3/lib/gpif2/gpif2_error_checker.v
gateware/rtl/usrp3/lib/gpif2/gpif2_slave_fifo32.v
gateware/rtl/usrp3/lib/gpif2/gpif2_to_fifo64.v

# --- Packet Processing & CHDR / VITA-200 ---
gateware/rtl/usrp3/lib/packet_proc_200/source_flow_control_legacy.v
gateware/rtl/open_ip/chdr_12sc_to_16sc.v
gateware/rtl/open_ip/chdr_16sc_to_12sc.v
gateware/rtl/usrp3/lib/vita_200/chdr_16sc_to_32f.v
gateware/rtl/usrp3/lib/vita_200/chdr_16sc_to_8sc.v
gateware/rtl/usrp3/lib/vita_200/chdr_16sc_to_xxxx_chain.v
gateware/rtl/usrp3/lib/vita_200/chdr_32f_to_16sc.v
gateware/rtl/usrp3/lib/vita_200/chdr_8sc_to_16sc.v
gateware/rtl/usrp3/lib/vita_200/chdr_xxxx_to_16sc_chain.v
gateware/rtl/usrp3/lib/vita_200/context_packet_gen.v
gateware/rtl/usrp3/lib/vita_200/float_to_iq.v
gateware/rtl/usrp3/lib/vita_200/iq_to_float.v
gateware/rtl/usrp3/lib/vita_200/new_rx_control.v
gateware/rtl/usrp3/lib/vita_200/new_rx_framer.v
gateware/rtl/usrp3/lib/vita_200/new_tx_control.v
gateware/rtl/usrp3/lib/vita_200/new_tx_deframer.v
gateware/rtl/usrp3/lib/vita_200/trigger_context_pkt.v
gateware/rtl/usrp3/lib/vita_200/tx_responder.v

# --- DSP Chains & Primitives ---
gateware/rtl/usrp3/lib/dsp/acc.v
gateware/rtl/usrp3/lib/dsp/add2.v
gateware/rtl/usrp3/lib/dsp/add2_and_clip.v
gateware/rtl/usrp3/lib/dsp/add2_and_clip_reg.v
gateware/rtl/usrp3/lib/dsp/add2_and_round.v
gateware/rtl/usrp3/lib/dsp/add2_and_round_reg.v
gateware/rtl/usrp3/lib/dsp/add2_reg.v
gateware/rtl/usrp3/lib/dsp/cic_dec_shifter.v
gateware/rtl/usrp3/lib/dsp/cic_decim.v
gateware/rtl/usrp3/lib/dsp/cic_int_shifter.v
gateware/rtl/usrp3/lib/dsp/cic_interp.v
gateware/rtl/usrp3/lib/dsp/cic_strober.v
gateware/rtl/usrp3/lib/dsp/clip.v
gateware/rtl/open_ip/clip_reg.v
gateware/rtl/usrp3/lib/dsp/cordic_stage.v
gateware/rtl/usrp3/lib/dsp/cordic_z24.v
gateware/rtl/usrp3/lib/dsp/ddc_chain.v
gateware/rtl/usrp3/lib/dsp/duc_chain.v
gateware/rtl/usrp3/lib/dsp/hb47_int.v
gateware/rtl/usrp3/lib/dsp/round.v
gateware/rtl/usrp3/lib/dsp/round_reg.v
gateware/rtl/usrp3/lib/dsp/round_sd.v
gateware/rtl/usrp3/lib/dsp/sign_extend.v
gateware/rtl/open_ip/srl.v
