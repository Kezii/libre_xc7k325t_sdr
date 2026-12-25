//
// Copyright 2013 Ettus Research LLC
// Copyright 2017 Ettus Research, a National Instruments Company
// Copyright 2026 Open-Source B210 Kintex-7 Rewrite Contributors
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//
// Top-level module for OpenSourceSDRLab B210 Kintex-7 (XC7K325T-2FBG676I)
// 100% open-source OpenXC7 (Yosys + nextpnr-xilinx + prjxray) flow.
//
// Build-time options:
//   TARGET_B210      : Enable 2x2 radio and 8-bit front-panel GPIO (default in build).
//   DEBUG_UART       : Route FX3 debug UART to FPGA_TXD0/FPGA_RXD0 instead of fp_gpio[9:8].
//   ENABLE_GNSS_UART : Expose onboard u-blox MAX-M10S UART (gps_txd=B14, gps_rxd=A14)
//                      and drive LED_CLK_G from pll_lock (off by default for 1:1 stock parity).
//

/***********************************************************
 * B200 / B210 Top-Level Module Declaration
 **********************************************************/
module b200 (
   // SPI Interfaces
   output        cat_ce,
   input         cat_miso,
   output        cat_mosi,
   output        cat_sclk,

   output        pll_ce,
   output        pll_mosi,
   output        pll_sclk,

   // UART / 1.8V GPIO Header J400
   // By default these provide bits [9:8] of fp_gpio (or FX3 debug UART with DEBUG_UART).
   inout         FPGA_RXD0,
   inout         FPGA_TXD0,

   // Catalina (AD9361) Controls
   output        codec_enable,
   output        codec_en_agc,
   output        codec_reset,
   output        codec_sync,
   output        codec_txrx,
   output [3:0]  codec_ctrl_in,   // MUST BE OUTPUT
   input  [7:0]  codec_ctrl_out,  // MUST BE INPUT

   // Catalina (AD9361) Data
   input         codec_data_clk_p, // Clock from CAT (RX)
   output        codec_fb_clk_p,   // Clock to CAT (TX)
   input  [11:0] rx_codec_d,
   output [11:0] tx_codec_d,
   input         rx_frame_p,
   output        tx_frame_p,

   input         cat_clkout_fpga,

   // Always-on 40 MHz differential clock (Bank 32 LVDS, AA17/AA18)
   input         codec_main_clk_p,
   input         codec_main_clk_n,

   // GPIF, FX3 Slave FIFO
   output        IFCLK,       // pclk (100 MHz via ODDR)
   input         FX3_EXTINT,
   output        GPIF_CTL0,   // n_slcs
   output        GPIF_CTL1,   // n_slwr
   output        GPIF_CTL2,   // n_sloe
   output        GPIF_CTL3,   // n_slrd
   output        GPIF_CTL7,   // n_pktend
   input         GPIF_CTL4,   // slfifo_flags[0]
   input         GPIF_CTL5,   // slfifo_flags[1]
   input         GPIF_CTL6,   // Serial settings bus from FX3. SDA
   input         GPIF_CTL8,   // Serial settings bus from FX3. SCL
   output        GPIF_CTL11,  // slfifo_addr[1]
   output        GPIF_CTL12,  // slfifo_addr[0]
   inout  [31:0] GPIF_D,
   input         GPIF_CTL9,   // global_reset

`ifdef ENABLE_GNSS_UART
   // Onboard u-blox MAX-M10S GNSS UART (Bank 16 LVCMOS33: A14/B14)
   output        gps_rxd,     // FPGA TX -> GNSS RXD (A14)
   input         gps_txd,     // GNSS TXD -> FPGA RX (B14)
`endif

   // LEDs (Bank 16 LVCMOS33)
   output        LED_RX1,
   output        LED_RX2,
   output        LED_TXRX1_RX,
   output        LED_TXRX1_TX,
   output        LED_TXRX2_RX,
   output        LED_TXRX2_TX,

   // GPIO Header J504 (1.8V on Kintex-7 Bank 33)
`ifdef TARGET_B210
   inout  [7:0]  fp_gpio,
`endif

   // Misc Hardware Control
   output        ref_sel,
   input         pll_lock,

   // PPS Inputs (Bank 16 LVCMOS33)
   input         PPS_IN_EXT,
   input         PPS_IN_INT,

   // RF Hardware Control (Bank 16 LVCMOS33)
   output        SFDX1_RX,
   output        SFDX1_TX,
   output        SFDX2_RX,
   output        SFDX2_TX,
   output        SRX1_RX,
   output        SRX1_TX,
   output        SRX2_RX,
   output        SRX2_TX,
   output        tx_bandsel_a,
   output        tx_bandsel_b,
   output        tx_enable1,
   output        tx_enable2,
   output        rx_bandsel_a,
   output        rx_bandsel_b,
   output        rx_bandsel_c,

   output        LED_STATUS,
   output        LED_CLK_G,
   output        LED_CLK_R
);

   wire reset_global = GPIF_CTL9;

   ///////////////////////////////////////////////////////////////////////
   // Generate clocks from always-on 40 MHz LVDS codec_main_clk
   ///////////////////////////////////////////////////////////////////////
   (* keep = "true" *) wire gpif_clk;
   wire bus_clk;
   wire radio_clk;
   wire locked;

   b200_clk_gen gen_clks (
      .clk_in1_p        (codec_main_clk_p),
      .clk_in1_n        (codec_main_clk_n),
      .CLK_OUT1_40_int  (),
      .CLK_OUT2_100_gpif(gpif_clk),
      .CLK_OUT3_100_bus (),
      .reset            (reset_global),
      .locked           (locked)
   );

   // Bus Clock and GPIF Clock share the same 100 MHz global clock.
   assign bus_clk = gpif_clk;

   // Hold-off counter for clocks ready after reset/lock
   wire       clocks_ready_rst = reset_global | ~locked;
   reg [15:0] clocks_ready_count;
   reg        clocks_ready;
   always @(posedge bus_clk or posedge clocks_ready_rst) begin
      if (clocks_ready_rst) begin
         clocks_ready_count <= 16'b0;
         clocks_ready       <= 1'b0;
      end else if (!clocks_ready) begin
         clocks_ready_count <= clocks_ready_count + 16'd1;
         clocks_ready       <= (clocks_ready_count == 16'hffff);
      end
   end

   ///////////////////////////////////////////////////////////////////////
   // Drive output GPIF clock (IFCLK) via dedicated 7-series ODDR
   ///////////////////////////////////////////////////////////////////////
   ODDR #(
      .DDR_CLK_EDGE("OPPOSITE_EDGE"),
      .INIT        (1'b0),
      .SRTYPE      ("SYNC")
   ) ODDR_U (
      .Q (IFCLK),
      .C (gpif_clk),
      .CE(1'b1),
      .D1(1'b1),
      .D2(1'b0),
      .R (1'b0),
      .S (1'b0)
   );

   ///////////////////////////////////////////////////////////////////////
   // Create synchronized reset signals
   ///////////////////////////////////////////////////////////////////////
   wire gpif_rst, bus_rst, radio_rst;
   reset_sync gpif_sync  (.clk(gpif_clk),  .reset_in(!clocks_ready), .reset_out(gpif_rst));
   reset_sync bus_sync   (.clk(bus_clk),   .reset_in(!clocks_ready), .reset_out(bus_rst));
   reset_sync radio_sync (.clk(radio_clk), .reset_in(!clocks_ready), .reset_out(radio_rst));

   ///////////////////////////////////////////////////////////////////////
   // PPS Switch: 1. Onboard GPS PPS (priority), 2. External PPS fallback
   ///////////////////////////////////////////////////////////////////////
   wire pps_ext_int;
   pps_switch u_pps_switch (
      .clk    (gpif_clk),
      .rst_n  (!gpif_rst),
      .gps_pps(PPS_IN_INT),
      .ext_pps(PPS_IN_EXT),
      .pps_out(pps_ext_int)
   );

   ///////////////////////////////////////////////////////////////////////
   // AD9361 (Catalina) DDR Baseband I/O
   ///////////////////////////////////////////////////////////////////////
   wire [31:0] rx_data0, rx_data1;
   wire [31:0] tx_data0, tx_data1;
   wire        mimo;

   b200_io b200_io_i0 (
      .areset   (reset_global),
      .mimo     (mimo),

      // Baseband sample interface
      .radio_clk(radio_clk),

      .rx_i0    (rx_data0[31:20]),
      .rx_q0    (rx_data0[15:4]),
      .rx_i1    (rx_data1[31:20]),
      .rx_q1    (rx_data1[15:4]),

      .tx_i0    (tx_data0[31:20]),
      .tx_q0    (tx_data0[15:4]),
      .tx_i1    (tx_data1[31:20]),
      .tx_q1    (tx_data1[15:4]),

      // Catalina interface
      .rx_clk   (codec_data_clk_p),
      .rx_frame (rx_frame_p),
      .rx_data  (rx_codec_d),

      .tx_clk   (codec_fb_clk_p),
      .tx_frame (tx_frame_p),
      .tx_data  (tx_codec_d)
   );

   assign {rx_data0[19:16], rx_data0[3:0], rx_data1[19:16], rx_data1[3:0]} = 16'h0;

   ///////////////////////////////////////////////////////////////////////
   // SPI connections
   ///////////////////////////////////////////////////////////////////////
   wire       mosi, miso, sclk;
   wire [7:0] sen;

   // AD9361 Slave
   assign cat_ce   = sen[0];
   assign cat_mosi = ~sen[0] & mosi;
   assign cat_sclk = ~sen[0] & sclk;
   assign miso     = cat_miso; // PLL does not have a MISO

   // ADF4001 Slave
   assign pll_ce   = sen[1];
   assign pll_mosi = ~sen[1] & mosi;
   assign pll_sclk = ~sen[1] & sclk;

   ///////////////////////////////////////////////////////////////////////
   // Bus signals (AXI4-Stream)
   ///////////////////////////////////////////////////////////////////////
   wire [63:0] ctrl_tdata, resp_tdata, rx_tdata, tx_tdata;
   wire        ctrl_tlast, resp_tlast, rx_tlast, tx_tlast;
   wire        ctrl_tvalid, resp_tvalid, rx_tvalid, tx_tvalid;
   wire        ctrl_tready, resp_tready, rx_tready, tx_tready;

   ///////////////////////////////////////////////////////////////////////
   // Frontend ATR assignments
   ///////////////////////////////////////////////////////////////////////
   wire       swap_atr_n;
   wire [7:0] radio0_gpio, radio1_gpio;
   reg  [7:0] fe0_gpio, fe1_gpio;
   always @(posedge radio_clk) begin
      fe0_gpio <= swap_atr_n ? radio1_gpio : radio0_gpio;
      fe1_gpio <= swap_atr_n ? radio0_gpio : radio1_gpio;
   end
   assign {tx_enable1, SFDX1_RX, SFDX1_TX, SRX1_RX, SRX1_TX, LED_RX1, LED_TXRX1_RX, LED_TXRX1_TX} = fe0_gpio;
   assign {tx_enable2, SFDX2_RX, SFDX2_TX, SRX2_RX, SRX2_TX, LED_RX2, LED_TXRX2_RX, LED_TXRX2_TX} = fe1_gpio;

   wire [31:0] misc_outs;
   reg  [31:0] misc_outs_r;
   always @(posedge bus_clk) misc_outs_r <= misc_outs;

   wire codec_arst;
   assign {swap_atr_n, tx_bandsel_a, tx_bandsel_b, rx_bandsel_a, rx_bandsel_b, rx_bandsel_c, codec_arst, mimo, ref_sel} = misc_outs_r[8:0];

   assign codec_ctrl_in = 4'b0001;
   assign codec_en_agc  = 1'b1;
   assign codec_txrx    = 1'b1;
   assign codec_enable  = 1'b1;
   assign codec_reset   = ~codec_arst; // RESETB active-low
   assign codec_sync    = 1'b0;

   ///////////////////////////////////////////////////////////////////////
   // b200_core
   ///////////////////////////////////////////////////////////////////////
   wire [9:0] fp_gpio_in, fp_gpio_out, fp_gpio_ddr;

   b200_core #(.EXTRA_BUFF_SIZE(12)) b200_core (
      .bus_clk      (bus_clk),
      .bus_rst      (bus_rst),
      .tx_tdata     (tx_tdata),
      .tx_tlast     (tx_tlast),
      .tx_tvalid    (tx_tvalid),
      .tx_tready    (tx_tready),
      .rx_tdata     (rx_tdata),
      .rx_tlast     (rx_tlast),
      .rx_tvalid    (rx_tvalid),
      .rx_tready    (rx_tready),
      .ctrl_tdata   (ctrl_tdata),
      .ctrl_tlast   (ctrl_tlast),
      .ctrl_tvalid  (ctrl_tvalid),
      .ctrl_tready  (ctrl_tready),
      .resp_tdata   (resp_tdata),
      .resp_tlast   (resp_tlast),
      .resp_tvalid  (resp_tvalid),
      .resp_tready  (resp_tready),

      .radio_clk    (radio_clk),
      .radio_rst    (radio_rst),
      .rx0          (rx_data0),
      .rx1          (rx_data1),
      .tx0          (tx_data0),
      .tx1          (tx_data1),
      .fe0_gpio_out (radio0_gpio),
      .fe1_gpio_out (radio1_gpio),
      .fp_gpio_in   (fp_gpio_in),
      .fp_gpio_out  (fp_gpio_out),
      .fp_gpio_ddr  (fp_gpio_ddr),

      .pps_int      (pps_ext_int),
      .pps_ext      (pps_ext_int),
`ifdef ENABLE_GNSS_UART
      .rxd          (gps_txd),
      .txd          (gps_rxd),
`else
      .rxd          (1'b1),
      .txd          (),
`endif
      .pps          (LED_CLK_R),
      .sclk         (sclk),
      .sen          (sen),
      .mosi         (mosi),
      .miso         (miso),
      .rb_misc      ({31'b0, pll_lock}),
      .misc_outs    (misc_outs),

      .debug_scl    (GPIF_CTL8),
      .debug_sda    (GPIF_CTL6),
`ifdef DEBUG_UART
      .debug_txd    (FPGA_TXD0),
      .debug_rxd    (FPGA_RXD0),
`else
      .debug_txd    (),
      .debug_rxd    (1'b0),
`endif

      .lock_signals (codec_ctrl_out[7:6]),
      .debug        ()
   );

`ifdef TARGET_B210
   `ifdef DEBUG_UART
      gpio_atr_io #(.WIDTH(8)) gpio_atr_io_inst (   // B210 with UART
         .clk      (radio_clk),
         .gpio_pins(fp_gpio),
         .gpio_ddr (fp_gpio_ddr[7:0]),
         .gpio_out (fp_gpio_out[7:0]),
         .gpio_in  (fp_gpio_in[7:0])
      );
      assign fp_gpio_in[9:8] = 2'b00;
   `else
      gpio_atr_io #(.WIDTH(10)) gpio_atr_io_inst (  // B210 no UART
         .clk      (radio_clk),
         .gpio_pins({FPGA_RXD0, FPGA_TXD0, fp_gpio}),
         .gpio_ddr (fp_gpio_ddr),
         .gpio_out (fp_gpio_out),
         .gpio_in  (fp_gpio_in)
      );
   `endif
`else
   `ifdef DEBUG_UART
      assign fp_gpio_in = 10'h000;                  // B200 with UART
   `else
      gpio_atr_io #(.WIDTH(2)) gpio_atr_io_inst (   // B200 no UART
         .clk      (radio_clk),
         .gpio_pins({FPGA_RXD0, FPGA_TXD0}),
         .gpio_ddr (fp_gpio_ddr[9:8]),
         .gpio_out (fp_gpio_out[9:8]),
         .gpio_in  (fp_gpio_in[9:8])
      );
      assign fp_gpio_in[7:0] = 8'h00;
   `endif
`endif

   ///////////////////////////////////////////////////////////////////////
   // GPIF2 FX3 Slave FIFO (32-bit, 100 MHz)
   ///////////////////////////////////////////////////////////////////////
   gpif2_slave_fifo32 #(
      .DATA_RX_FIFO_SIZE(14),
      .DATA_TX_FIFO_SIZE(14)
   ) slave_fifo32 (
      .gpif_clk   (gpif_clk),
      .gpif_rst   (gpif_rst),
      .gpif_enb   (1'b1),
      .gpif_ctl   ({GPIF_CTL8, GPIF_CTL6, GPIF_CTL5, GPIF_CTL4}),
      .fifoadr    ({GPIF_CTL11, GPIF_CTL12}),
      .slwr       (GPIF_CTL1),
      .sloe       (GPIF_CTL2),
      .slcs       (GPIF_CTL0),
      .slrd       (GPIF_CTL3),
      .pktend     (GPIF_CTL7),
      .gpif_d     (GPIF_D),

      .fifo_clk   (bus_clk),
      .fifo_rst   (bus_rst),
      .tx_tdata   (tx_tdata),
      .tx_tlast   (tx_tlast),
      .tx_tvalid  (tx_tvalid),
      .tx_tready  (tx_tready),
      .rx_tdata   (rx_tdata),
      .rx_tlast   (rx_tlast),
      .rx_tvalid  (rx_tvalid),
      .rx_tready  (rx_tready),
      .ctrl_tdata (ctrl_tdata),
      .ctrl_tlast (ctrl_tlast),
      .ctrl_tvalid(ctrl_tvalid),
      .ctrl_tready(ctrl_tready),
      .resp_tdata (resp_tdata),
      .resp_tlast (resp_tlast),
      .resp_tvalid(resp_tvalid),
      .resp_tready(resp_tready),

      .debug      ()
   );

   ///////////////////////////////////////////////////////////////////////
   // Status LEDs
   ///////////////////////////////////////////////////////////////////////
   assign LED_STATUS = 1'b1;
`ifdef ENABLE_GNSS_UART
   assign LED_CLK_G  = pll_lock;
`else
   assign LED_CLK_G  = 1'b0;
`endif

endmodule // b200
