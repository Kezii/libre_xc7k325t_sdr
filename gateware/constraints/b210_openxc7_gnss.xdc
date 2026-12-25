# ==============================================================================
# Optional GNSS UART Constraints Fragment (ENABLE_GNSS_UART=1)
# Onboard u-blox MAX-M10S connected to Bank 16 (LVCMOS33)
# Concatenate with b210_openxc7.xdc when building with -DENABLE_GNSS_UART
# ==============================================================================
set_property -dict {PACKAGE_PIN A14 IOSTANDARD LVCMOS33} [get_ports gps_rxd]
set_property -dict {PACKAGE_PIN B14 IOSTANDARD LVCMOS33 PULLTYPE PULLUP} [get_ports gps_txd]
