//
// Clean-room open-source replacement for Xilinx FIFO Generator IP (fifo_short_2clk.xci)
// Configuration: Independent clocks, Distributed RAM, FWFT, 32 x 72-bit
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module fifo_short_2clk (
    input  wire        rst,
    input  wire        wr_clk,
    input  wire [71:0] din,
    input  wire        wr_en,
    output wire        full,
    output wire [4:0]  wr_data_count,
    input  wire        rd_clk,
    output wire [71:0] dout,
    input  wire        rd_en,
    output wire        empty,
    output wire [4:0]  rd_data_count
);

    open_async_fifo_fwft #(
        .WIDTH     (72),
        .ADDR_BITS (5),
        .USE_BRAM  (0)
    ) u_fifo (
        .rst           (rst),
        .wr_clk        (wr_clk),
        .din           (din),
        .wr_en         (wr_en),
        .full          (full),
        .wr_data_count (wr_data_count),
        .rd_clk        (rd_clk),
        .dout          (dout),
        .rd_en         (rd_en),
        .empty         (empty),
        .rd_data_count (rd_data_count)
    );

endmodule
