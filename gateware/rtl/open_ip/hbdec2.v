//
// Clean-room open-source replacement for Xilinx FIR Compiler IP (hbdec2)
// 47-tap symmetric half-band decimator (stage 2), 2-path I/Q, decimate-by-2
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module hbdec2 (
    input  wire        clk,
    input  wire        sclr,
    input  wire        ce,
    input  wire        coef_ld,
    input  wire        coef_we,
    input  wire [17:0] coef_din,
    output wire        rfd,
    input  wire        nd,
    input  wire [23:0] din_1,
    input  wire [23:0] din_2,
    output wire        rdy,
    output wire        data_valid,
    output wire [46:0] dout_1,
    output wire [46:0] dout_2
);

    open_hbdec47 #(
        .RELOAD_MODE (2)
    ) u_hbdec2 (
        .clk        (clk),
        .sclr       (sclr),
        .ce         (ce),
        .coef_ld    (coef_ld),
        .coef_we    (coef_we),
        .coef_din   (coef_din),
        .rfd        (rfd),
        .nd         (nd),
        .din_1      (din_1),
        .din_2      (din_2),
        .rdy        (rdy),
        .data_valid (data_valid),
        .dout_1     (dout_1),
        .dout_2     (dout_2)
    );

endmodule
