# ==============================================================================
# Open-Source OpenXC7 Build System for OpenSourceSDRLab B210 Kintex-7
# Target FPGA: XC7K325T-2FBG676I (prjxray / nextpnr part: xc7k325tffg676-1)
#
# Targets:
#   make sim    - Run Verilog simulation testbenches (Icarus Verilog)
#   make synth  - Synthesize full B210 RTL with Yosys -> build/b200.json
#   make pnr    - Place & Route with Himbaechel nextpnr-xilinx -> build/b200.fasm
#   make bit    - Assemble frames & Xilinx .bit -> build/b200.bit
#   make bin    - Convert & verify raw .bin -> build/usrp_b210_fpga.bin
#   make audit  - Run electrical safety & pinout audit on build/b200.fasm
#   make clean  - Remove build artifacts
#
# Toolchain overrides (defaults use PATH or local toolchains/ if present):
#   OSS_CAD_BIN=/path/to/oss-cad-suite/bin
#   OPENXC7_DIR=/path/to/openxc7
#   ENABLE_GNSS_UART=1  - Enable onboard u-blox MAX-M10S UART (A14/B14)
#   SEED=1              - nextpnr-xilinx PRNG seed
#   THREADS=N           - nextpnr-xilinx worker threads
# ==============================================================================

ROOT           := $(abspath $(dir $(lastword $(MAKEFILE_LIST)))/..)
GATEWARE_DIR   := $(ROOT)/gateware
BUILD_DIR      := $(GATEWARE_DIR)/build

# Toolchain discovery (override via environment or make arguments)
OSS_CAD_BIN    ?= $(if $(wildcard $(ROOT)/toolchains/oss-cad-suite/bin/yosys),$(ROOT)/toolchains/oss-cad-suite/bin,)
OPENXC7_DIR    ?= $(if $(wildcard $(ROOT)/toolchains/openxc7/bin/nextpnr-xilinx),$(ROOT)/toolchains/openxc7,/opt/openxc7)
OPENXC7_BIN    ?= $(OPENXC7_DIR)/bin

YOSYS          ?= $(if $(OSS_CAD_BIN),$(OSS_CAD_BIN)/yosys,yosys)
IVERILOG       ?= $(if $(OSS_CAD_BIN),$(OSS_CAD_BIN)/iverilog,iverilog)
VVP            ?= $(if $(OSS_CAD_BIN),$(OSS_CAD_BIN)/vvp,vvp)

NEXTPNR_XILINX ?= $(if $(wildcard $(OPENXC7_BIN)/nextpnr-xilinx),$(OPENXC7_BIN)/nextpnr-xilinx,nextpnr-xilinx)
FASM2FRAMES    ?= $(if $(wildcard $(OPENXC7_BIN)/fasm2frames),$(OPENXC7_BIN)/fasm2frames,fasm2frames)
XC7FRAMES2BIT  ?= $(if $(wildcard $(OPENXC7_BIN)/xc7frames2bit),$(OPENXC7_BIN)/xc7frames2bit,xc7frames2bit)
BITREAD        ?= $(if $(wildcard $(OPENXC7_BIN)/bitread),$(OPENXC7_BIN)/bitread,bitread)
BIT2FASM       ?= $(if $(wildcard $(OPENXC7_BIN)/bit2fasm),$(OPENXC7_BIN)/bit2fasm,bit2fasm)

# Device & Project X-Ray Database
PART           := xc7k325tffg676-1
PRJXRAY_DB     ?= $(OPENXC7_DIR)/share/nextpnr/external/prjxray-db/kintex7
CHIPDB         ?= $(OPENXC7_DIR)/share/nextpnr/himbaechel/xilinx/chipdb-xc7k325t.bin
PART_YAML      ?= $(PRJXRAY_DB)/$(PART)/part.yaml
PACKAGE_PINS   ?= $(PRJXRAY_DB)/$(PART)/package_pins.csv
TILEGRID       ?= $(PRJXRAY_DB)/xc7k325t/tilegrid.json

# Design Files
TOP            := b200
FILELIST       := $(GATEWARE_DIR)/filelist.f
TOP_RTL        := $(GATEWARE_DIR)/rtl/top/b200.v
XDC_BASE       := $(GATEWARE_DIR)/constraints/b210_openxc7.xdc
XDC_GNSS       := $(GATEWARE_DIR)/constraints/b210_openxc7_gnss.xdc
STOCK_BIN      ?=

# Build Options
ENABLE_GNSS_UART ?= 1
SEED             ?= 1
THREADS          ?= $(shell nproc 2>/dev/null || echo 4)

EXTRA_DEFINES :=
AUDIT_FLAGS   :=
ACTIVE_XDC    := $(XDC_BASE)

ifeq ($(ENABLE_GNSS_UART),1)
  EXTRA_DEFINES += -DENABLE_GNSS_UART
  AUDIT_FLAGS   += --gnss --gnss-xdc $(XDC_GNSS)
  ACTIVE_XDC    := $(BUILD_DIR)/b210_combined.xdc
endif

# Build Artifacts
JSON_SYNTH     := $(BUILD_DIR)/$(TOP).json
JSON_ROUTED    := $(BUILD_DIR)/$(TOP)_routed.json
FASM_OUT       := $(BUILD_DIR)/$(TOP).fasm
FRAMES_OUT     := $(BUILD_DIR)/$(TOP).frames
BIT_OUT        := $(BUILD_DIR)/$(TOP).bit
BIN_OUT        := $(BUILD_DIR)/usrp_b210_fpga.bin
STOCK_FASM     := $(BUILD_DIR)/stock_b210.fasm

# Parse filelist.f into Yosys read_verilog flags & source paths
INC_DIRS       := $(shell grep '^+incdir+' $(FILELIST) | sed 's|^+incdir+|-I$(ROOT)/|')
FLIST_DEFINES  := $(shell grep '^+define+' $(FILELIST) | sed 's|^+define+|-D|')
RTL_SRCS       := $(shell grep -v '^[[:space:]]*#' $(FILELIST) | grep -v '^[[:space:]]*$$' | grep -v '^+' | sed 's|^|$(ROOT)/|')

.PHONY: all sim sim_pps sim_fifo sim_hbdec sim_io sim_dsp sim_sc12 sim_srl sim_uart synth pnr frames bit bin audit clean

all: bin

$(BUILD_DIR):
	mkdir -p $(BUILD_DIR)

ifeq ($(ENABLE_GNSS_UART),1)
$(BUILD_DIR)/b210_combined.xdc: $(XDC_BASE) $(XDC_GNSS) | $(BUILD_DIR)
	cat $(XDC_BASE) $(XDC_GNSS) > $@
endif

# ------------------------------------------------------------------------------
# Simulation Targets (Icarus Verilog)
# ------------------------------------------------------------------------------
sim: sim_pps sim_fifo sim_hbdec sim_io sim_dsp sim_sc12 sim_srl sim_uart

sim_pps: | $(BUILD_DIR)
	$(IVERILOG) -g2005 -Wall -o $(BUILD_DIR)/tb_pps_switch.vvp \
		$(GATEWARE_DIR)/rtl/board/edge_detect.v \
		$(GATEWARE_DIR)/rtl/board/pps_switch.v \
		$(GATEWARE_DIR)/tb/tb_pps_switch.v
	$(VVP) $(BUILD_DIR)/tb_pps_switch.vvp

sim_fifo: | $(BUILD_DIR)
	$(IVERILOG) -g2005 -Wall -o $(BUILD_DIR)/tb_async_fifo.vvp \
		$(GATEWARE_DIR)/rtl/open_ip/open_async_fifo_fwft.v \
		$(GATEWARE_DIR)/rtl/open_ip/fifo_4k_2clk.v \
		$(GATEWARE_DIR)/rtl/open_ip/fifo_short_2clk.v \
		$(GATEWARE_DIR)/tb/tb_async_fifo.v
	$(VVP) $(BUILD_DIR)/tb_async_fifo.vvp

sim_hbdec: | $(BUILD_DIR)
	$(IVERILOG) -g2005 -Wall -o $(BUILD_DIR)/tb_hbdec47.vvp \
		$(GATEWARE_DIR)/rtl/open_ip/open_hbdec47.v \
		$(GATEWARE_DIR)/rtl/open_ip/hbdec1.v \
		$(GATEWARE_DIR)/rtl/open_ip/hbdec2.v \
		$(GATEWARE_DIR)/tb/tb_hbdec47.v
	$(VVP) $(BUILD_DIR)/tb_hbdec47.vvp
	python3 $(GATEWARE_DIR)/tb/verify_hbdec47.py

sim_io: | $(BUILD_DIR)
	$(IVERILOG) -g2005 -Wall -o $(BUILD_DIR)/tb_b200_io.vvp \
		$(GATEWARE_DIR)/rtl/open_ip/b200_io.v \
		$(GATEWARE_DIR)/tb/tb_b200_io.v
	$(VVP) $(BUILD_DIR)/tb_b200_io.vvp

sim_dsp: | $(BUILD_DIR)
	$(IVERILOG) -g2005 -Wall -o $(BUILD_DIR)/tb_dsp_macros.vvp \
		$(GATEWARE_DIR)/rtl/open_ip/MULT_MACRO.v \
		$(GATEWARE_DIR)/rtl/open_ip/add_then_mac.v \
		$(GATEWARE_DIR)/tb/tb_dsp_macros.v
	$(VVP) $(BUILD_DIR)/tb_dsp_macros.vvp

sim_sc12: | $(BUILD_DIR)
	$(IVERILOG) -g2005 -Wall -o $(BUILD_DIR)/tb_sc12_pack.vvp \
		$(GATEWARE_DIR)/rtl/usrp3/lib/control/setting_reg.v \
		$(GATEWARE_DIR)/rtl/open_ip/chdr_16sc_to_12sc.v \
		$(GATEWARE_DIR)/rtl/open_ip/chdr_12sc_to_16sc.v \
		$(GATEWARE_DIR)/tb/tb_sc12_pack.v
	$(VVP) $(BUILD_DIR)/tb_sc12_pack.vvp

sim_srl: | $(BUILD_DIR)
	$(IVERILOG) -g2005 -Wall -o $(BUILD_DIR)/tb_axi_fifo_short.vvp \
		$(GATEWARE_DIR)/rtl/open_ip/axi_fifo_short.v \
		$(GATEWARE_DIR)/rtl/open_ip/srl.v \
		$(GATEWARE_DIR)/tb/tb_axi_fifo_short.v
	$(VVP) $(BUILD_DIR)/tb_axi_fifo_short.vvp

sim_uart: | $(BUILD_DIR)
	$(IVERILOG) -g2005 -Wall -DENABLE_GNSS_UART -I$(GATEWARE_DIR)/rtl/open_ip -o $(BUILD_DIR)/tb_cvita_uart.vvp \
		$(GATEWARE_DIR)/rtl/open_ip/axi_fifo_short.v \
		$(GATEWARE_DIR)/rtl/open_ip/ram_2port.v \
		$(GATEWARE_DIR)/rtl/usrp3/lib/fifo/axi_fifo.v \
		$(GATEWARE_DIR)/rtl/usrp3/lib/fifo/axi_fifo_bram.v \
		$(GATEWARE_DIR)/rtl/usrp3/lib/fifo/axi_fifo_flop.v \
		$(GATEWARE_DIR)/rtl/usrp3/lib/fifo/axi_fifo_flop2.v \
		$(GATEWARE_DIR)/rtl/usrp3/lib/vita_200/context_packet_gen.v \
		$(GATEWARE_DIR)/rtl/usrp3/lib/wishbone/simple_uart_rx.v \
		$(GATEWARE_DIR)/rtl/usrp3/lib/wishbone/simple_uart_tx.v \
		$(GATEWARE_DIR)/rtl/open_ip/cvita_uart.v \
		$(GATEWARE_DIR)/tb/tb_cvita_uart.v
	$(VVP) $(BUILD_DIR)/tb_cvita_uart.vvp

# ------------------------------------------------------------------------------
# Synthesis (Yosys Verilog-2005 mode; do NOT pass -sv due to 'checker' id)
# ------------------------------------------------------------------------------
synth: $(JSON_SYNTH)

$(JSON_SYNTH): $(RTL_SRCS) $(FILELIST) | $(BUILD_DIR)
	$(YOSYS) -l $(BUILD_DIR)/yosys.log -p "\
		verilog_defaults -add -unroll-limit 65536; \
		read_verilog -defer $(FLIST_DEFINES) $(EXTRA_DEFINES) $(INC_DIRS) $(RTL_SRCS); \
		synth_xilinx -flatten -abc9 -nosrl -family xc7 -top $(TOP); \
		stat; \
		write_json $@"

# ------------------------------------------------------------------------------
# Place & Route (Himbaechel nextpnr-xilinx)
# ------------------------------------------------------------------------------
pnr: $(FASM_OUT)

$(FASM_OUT): $(JSON_SYNTH) $(ACTIVE_XDC) | $(BUILD_DIR)
	$(NEXTPNR_XILINX) \
		--device $(PART) \
		--chipdb $(CHIPDB) \
		--json $(JSON_SYNTH) \
		--write $(JSON_ROUTED) \
		--seed $(SEED) \
		--threads $(THREADS) \
		--placer-heap-beta 0.40 \
		--placer-heap-congestion-spread \
		--placer-heap-congestion-weight 1.0 \
		--parallel-refine \
		--router2-cong-mult 1.10 \
		--timing-allow-fail \
		--vopt sweep=on \
		--vopt bram-place=force \
		--vopt sparse-refine=on \
		--vopt timing-opt=8,30 \
		--vopt hold-fix=8 \
		--vopt xdc=$(ACTIVE_XDC) \
		--vopt fasm=$@ \
		--log $(BUILD_DIR)/nextpnr.log

# ------------------------------------------------------------------------------
# Frame Assembly & Bitstream Generation
# ------------------------------------------------------------------------------
frames: $(FRAMES_OUT)

$(FRAMES_OUT): $(FASM_OUT) | $(BUILD_DIR)
	$(FASM2FRAMES) --part $(PART) --db-root $(PRJXRAY_DB) $< > $@

bit: $(BIT_OUT)

$(BIT_OUT): $(FRAMES_OUT) | $(BUILD_DIR)
	$(XC7FRAMES2BIT) \
		--part_file $(PART_YAML) \
		--part_name $(PART) \
		--frm_file $< \
		--output_file $@

bin: $(BIN_OUT)

$(BIN_OUT): $(BIT_OUT) $(ROOT)/tools/bit2bin.py | $(BUILD_DIR)
	python3 $(ROOT)/tools/bit2bin.py $< $@ \
		--verify \
		--bitread $(BITREAD) \
		--part-yaml $(PART_YAML)

# ------------------------------------------------------------------------------
# Electrical Safety & Pinout Audit
# ------------------------------------------------------------------------------
ifneq ($(STOCK_BIN),)
$(STOCK_FASM): $(STOCK_BIN) | $(BUILD_DIR)
	$(BIT2FASM) --db-root $(PRJXRAY_DB) --part $(PART) --bitread $(BITREAD) $< > $@
STOCK_AUDIT_ARG := --stock-fasm $(STOCK_FASM)
AUDIT_DEPS      := $(FASM_OUT) $(STOCK_FASM) $(ROOT)/tools/audit_fasm.py
else
STOCK_AUDIT_ARG :=
AUDIT_DEPS      := $(FASM_OUT) $(ROOT)/tools/audit_fasm.py
endif

audit: $(AUDIT_DEPS)
	python3 $(ROOT)/tools/audit_fasm.py \
		--fasm $(FASM_OUT) \
		--xdc $(XDC_BASE) \
		--rtl $(TOP_RTL) \
		--pins $(PACKAGE_PINS) \
		--tilegrid $(TILEGRID) \
		$(STOCK_AUDIT_ARG) \
		$(AUDIT_FLAGS)

clean:
	rm -rf $(BUILD_DIR)
