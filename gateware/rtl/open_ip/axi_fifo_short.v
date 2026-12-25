//
// Clean-room open-source 32-word AXI4-Stream FWFT FIFO (Distributed LUTRAM / RAM32M)
// Drop-in replacement for Xilinx SRLC32E-based `axi_fifo_short.v`.
// Avoids openXC7/nextpnr-xilinx SLICEM WEMUX.CE omission on SRLC32E primitives.
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module axi_fifo_short #(
  parameter WIDTH = 32
) (
  input              clk,
  input              reset,
  input              clear,
  input  [WIDTH-1:0] i_tdata,
  input              i_tvalid,
  output             i_tready,
  output [WIDTH-1:0] o_tdata,
  output             o_tvalid,
  input              o_tready,

  output reg [5:0] space,
  output reg [5:0] occupied
);

  (* ram_style = "distributed" *)
  reg [WIDTH-1:0] mem [0:31];

  reg [4:0] wr_ptr = 5'd0;
  reg [4:0] rd_ptr = 5'd0;
  reg       full   = 1'b0;
  reg       empty  = 1'b1;

  wire write = i_tvalid & i_tready;
  wire read  = o_tready & o_tvalid;

  assign i_tready = ~full;
  assign o_tvalid = ~empty;
  assign o_tdata  = mem[rd_ptr];

  always @(posedge clk) begin
    if (write)
      mem[wr_ptr] <= i_tdata;
  end

  wire [5:0] occ_next = (write & ~read) ? (occupied + 6'd1) :
                        (read & ~write) ? (occupied - 6'd1) :
                                          occupied;

  always @(posedge clk) begin
    if (reset || clear) begin
      wr_ptr   <= 5'd0;
      rd_ptr   <= 5'd0;
      occupied <= 6'd0;
      space    <= 6'd32;
      empty    <= 1'b1;
      full     <= 1'b0;
    end else begin
      if (write)
        wr_ptr <= wr_ptr + 5'd1;
      if (read)
        rd_ptr <= rd_ptr + 5'd1;

      occupied <= occ_next;
      space    <= 6'd32 - occ_next;
      empty    <= (occ_next == 6'd0);
      full     <= (occ_next == 6'd32);
    end
  end

endmodule // axi_fifo_short
