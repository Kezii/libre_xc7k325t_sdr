//
// Clean-room open-source replacement for Xilinx Clocking Wizard IP (b200_clk_gen.xci)
// Target: OpenSourceSDRLab B210 Kintex-7 (XC7K325T-2FBG676I) with openXC7 + Yosys
//
// openXC7 Kintex-7 Constraint:
//   MMCME2_ADV uses ONLY CLKOUT0 (not CLKOUT1..3 which have missing prjxray PIPs
//   on Kintex-7). VCO = 40 MHz * 25 / 1 = 1000 MHz, CLKOUT0 = 1000 MHz / 10 = 100 MHz.
//   CLK_OUT3_100_bus shares CLK_OUT2_100_gpif; CLK_OUT1_40_int is the buffered 40 MHz input.
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module b200_clk_gen (
    input  wire clk_in1_p,
    input  wire clk_in1_n,
    output wire CLK_OUT1_40_int,
    output wire CLK_OUT2_100_gpif,
    output wire CLK_OUT3_100_bus,
    input  wire reset,
    output wire locked
);

    wire clk_in1_ibuf;
    wire clk_40_bufg;
    wire clk_fb;
    wire clk_100_unbuf;
    wire clk_100_bufg;

    // Differential 40 MHz input clock buffer (LVDS with internal termination)
    IBUFDS #(
        .DIFF_TERM    ("TRUE"),
        .IBUF_LOW_PWR ("FALSE")
    ) u_ibufds_clk_in1 (
        .I  (clk_in1_p),
        .IB (clk_in1_n),
        .O  (clk_in1_ibuf)
    );

    // Global buffer for 40 MHz reference clock
    BUFG u_bufg_clk40 (
        .I (clk_in1_ibuf),
        .O (clk_40_bufg)
    );

    // Kintex-7 MMCM: 40 MHz * 25.0 / 1 = 1000 MHz VCO; CLKOUT0 = 1000 / 10.0 = 100 MHz
    MMCME2_ADV #(
        .BANDWIDTH            ("OPTIMIZED"),
        .COMPENSATION         ("INTERNAL"),
        .STARTUP_WAIT         ("FALSE"),
        .DIVCLK_DIVIDE        (1),
        .CLKFBOUT_MULT_F      (25.000),
        .CLKFBOUT_PHASE       (0.000),
        .CLKFBOUT_USE_FINE_PS ("FALSE"),
        .CLKIN1_PERIOD        (25.000),
        .REF_JITTER1          (0.010),
        .CLKOUT0_DIVIDE_F     (10.000),
        .CLKOUT0_PHASE        (0.000),
        .CLKOUT0_DUTY_CYCLE   (0.500),
        .CLKOUT0_USE_FINE_PS  ("FALSE"),
        .CLKOUT4_CASCADE      ("FALSE")
    ) u_mmcm_adv (
        .CLKIN1       (clk_40_bufg),
        .CLKIN2       (1'b0),
        .CLKINSEL     (1'b1),
        .CLKFBIN      (clk_fb),
        .CLKFBOUT     (clk_fb),
        .CLKFBOUTB    (),
        .CLKOUT0      (clk_100_unbuf),
        .CLKOUT0B     (),
        .CLKOUT1      (),
        .CLKOUT1B     (),
        .CLKOUT2      (),
        .CLKOUT2B     (),
        .CLKOUT3      (),
        .CLKOUT3B     (),
        .CLKOUT4      (),
        .CLKOUT5      (),
        .CLKOUT6      (),
        .LOCKED       (locked),
        .CLKINSTOPPED (),
        .CLKFBSTOPPED (),
        .PWRDWN       (1'b0),
        .RST          (reset),
        .DADDR        (7'b0),
        .DCLK         (1'b0),
        .DEN          (1'b0),
        .DI           (16'b0),
        .DO           (),
        .DRDY         (),
        .DWE          (1'b0),
        .PSCLK        (1'b0),
        .PSEN         (1'b0),
        .PSINCDEC     (1'b0),
        .PSDONE       ()
    );

    // Global buffer for 100 MHz GPIF / bus clock
    BUFG u_bufg_clk100 (
        .I (clk_100_unbuf),
        .O (clk_100_bufg)
    );

    assign CLK_OUT1_40_int   = clk_40_bufg;
    assign CLK_OUT2_100_gpif = clk_100_bufg;
    assign CLK_OUT3_100_bus  = clk_100_bufg;

endmodule
