//
// Clean-room open-source replacement for add_then_mac (used in hb47_int)
// Implements acc = ((a + d) * b) + (load ? c : acc') + carryin
//
// Cycle-exact pipeline alignment matching Xilinx 7-series DSP48E1 configuration
// (AREG=1, DREG=1, ADREG=1, BREG=1, CREG=1, OPMODEREG=1, CARRYINREG=1, MREG=1, PREG=1):
//   - a, d:             4 cycles to acc (A/D reg -> AD reg -> M reg -> P reg)
//   - b:                3 cycles to acc (B reg -> M reg -> P reg)
//   - load, c, carryin: 2 cycles to acc (CTRL/C/CI reg -> P reg)
//
// Pure behavioral Verilog so Yosys maps cleanly to DSP48E1 without Vivado-only
// primitive attributes.
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module add_then_mac #(
    parameter DEVICE = "7SERIES"
) (
    output wire [47:0] acc,
    input  wire        carryin,
    input  wire        ce,
    input  wire        clk,
    input  wire [17:0] b,
    input  wire        load,
    input  wire [47:0] c,
    input  wire [17:0] a,
    input  wire [17:0] d,
    input  wire        rst
);

    // Stage 1: A/D input registers (sign-extended to 25-bit signed)
    reg signed [24:0] a_reg = 25'sd0;
    reg signed [24:0] d_reg = 25'sd0;

    // Stage 2: Pre-adder register (ADREG=1) and B input register (BREG=1)
    reg signed [24:0] ad_reg = 25'sd0;
    reg signed [17:0] b_reg  = 18'sd0;

    // Stage 3: Multiplier register (MREG=1) and control/C/carryin registers
    reg signed [42:0] m_reg       = 43'sd0;
    reg               load_reg    = 1'b0;
    reg signed [47:0] c_reg       = 48'sd0;
    reg               carryin_reg = 1'b0;

    // Stage 4: Accumulator / Output register (PREG=1)
    reg signed [47:0] p_reg = 48'sd0;

    wire signed [24:0] a_sext = {{7{a[17]}}, a};
    wire signed [24:0] d_sext = {{7{d[17]}}, d};

    always @(posedge clk) begin
        if (rst) begin
            a_reg       <= 25'sd0;
            d_reg       <= 25'sd0;
            ad_reg      <= 25'sd0;
            b_reg       <= 18'sd0;
            m_reg       <= 43'sd0;
            load_reg    <= 1'b0;
            c_reg       <= 48'sd0;
            carryin_reg <= 1'b0;
            p_reg       <= 48'sd0;
        end else if (ce) begin
            // Stage 1
            a_reg <= a_sext;
            d_reg <= d_sext;

            // Stage 2
            ad_reg <= a_reg + d_reg;
            b_reg  <= $signed(b);

            // Stage 3
            m_reg       <= ad_reg * b_reg;
            load_reg    <= load;
            c_reg       <= $signed(c);
            carryin_reg <= carryin;

            // Stage 4
            p_reg <= {{5{m_reg[42]}}, m_reg} + (load_reg ? c_reg : p_reg) + {47'd0, carryin_reg};
        end
    end

    assign acc = p_reg;

endmodule
