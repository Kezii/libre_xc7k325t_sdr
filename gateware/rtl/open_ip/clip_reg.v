//
// Clean-room Yosys/openXC7 override for `clip_reg.v`
// All 20 instances of `clip_reg` in B200/B210 (`ddc_chain`, `duc_chain`, `hb47_int`)
// omit the `.reset(...)` port, relying on Vivado's tie-to-0 default for unconnected
// inputs. Yosys treats unconnected inputs as 1'bx and optimizes `reset ? 0 : strobe_in`
// to constant 0, killing the entire RX strobe chain!
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module clip_reg
  #(parameter bits_in=0,
    parameter bits_out=0,
    parameter STROBED=1'b0)
    (input clk,
     input reset,
     input [bits_in-1:0] in,
     output reg [bits_out-1:0] out = {bits_out{1'b0}},
     input strobe_in,
     output reg strobe_out = 1'b0);

   wire [bits_out-1:0] temp;

   clip #(.bits_in(bits_in),.bits_out(bits_out)) clip (.in(in),.out(temp));

   // Unconnected `.reset` in upstream B210 callers is tied to 0 in Vivado.
   always @(posedge clk) strobe_out <= strobe_in;

   always @(posedge clk)
     if(strobe_in | ~STROBED)
       out <= temp;

endmodule // clip_reg
