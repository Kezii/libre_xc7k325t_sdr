# Open-source Rust/Embassy FX3 Firmware Makefile for USRP B210 Kintex-7
TARGET      := armv5te-fx3-none-eabi
BUILD_DIR   := build
ELF_STD     := $(BUILD_DIR)/usrp_b200_fw.elf
HEX_STD     := $(BUILD_DIR)/usrp_b200_fw.hex
ELF_CDC     := $(BUILD_DIR)/usrp_b200_fw_cdc.elf
HEX_CDC     := $(BUILD_DIR)/usrp_b200_fw_cdc.hex
CARGO_OUT   := target/$(TARGET)/release/b210-fx3-fw

OBJCOPY     := arm-none-eabi-objcopy
SIZE        := arm-none-eabi-size
CARGO_FLAGS ?=

.PHONY: all std cdc gpif test clean

all: std cdc

std:
	@mkdir -p $(BUILD_DIR)
	RUSTC_BOOTSTRAP=1 cargo build --release $(CARGO_FLAGS)
	cp $(CARGO_OUT) $(ELF_STD)
	$(OBJCOPY) -O ihex $(ELF_STD) $(HEX_STD)
	$(SIZE) $(ELF_STD)

cdc:
	@mkdir -p $(BUILD_DIR)
	RUSTC_BOOTSTRAP=1 cargo build --release --features cdc-debug $(CARGO_FLAGS)
	cp $(CARGO_OUT) $(ELF_CDC)
	$(OBJCOPY) -O ihex $(ELF_CDC) $(HEX_CDC)
	$(SIZE) $(ELF_CDC)

# Optional: regenerate/verify src/gpif_table.rs from UHD's gpif2model.xml
gpif:
	python3 ../tools/gpif_gen.py --verify

test: all
	@mkdir -p $(BUILD_DIR)
	rustc --test --edition 2024 src/b200_logic.rs -o $(BUILD_DIR)/b200_logic_tests
	./$(BUILD_DIR)/b200_logic_tests
	python3 check_ihex.py $(HEX_STD) $(HEX_CDC)

clean:
	rm -rf $(BUILD_DIR) target
