//
// Clean-room open-source 16-tap addressable shift register
// Drop-in replacement for Xilinx SRL16E-based `srl.v`.
// Avoids openXC7/nextpnr-xilinx SLICEM WEMUX.CE omission on SRL16E primitives.
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module srl #(
  parameter WIDTH = 18
) (
  input              clk,
  input              rst,
  input              write,
  input  [WIDTH-1:0] in,
  input  [3:0]       addr,
  output [WIDTH-1:0] out
);

  reg [WIDTH-1:0] sr [0:15];
  integer k;

  initial begin
    for (k = 0; k < 16; k = k + 1)
      sr[k] = {WIDTH{1'b0}};
  end

  always @(posedge clk) begin
    if (write | rst) begin
      sr[0] <= in;
      for (k = 1; k < 16; k = k + 1)
        sr[k] <= sr[k-1];
    end
  end

  assign out = sr[addr];

endmodule // srl
