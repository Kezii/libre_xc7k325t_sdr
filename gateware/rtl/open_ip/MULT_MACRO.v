//
// Clean-room open-source replacement for Xilinx UniMacro MULT_MACRO
// Implements signed P = A * B with configurable pipeline latency (0..4 cycles),
// synchronous active-high RST (priority over CE), and clean DSP48E1 inference in Yosys.
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module MULT_MACRO #(
    parameter DEVICE  = "7SERIES",
    parameter LATENCY = 3,
    parameter WIDTH_A = 25,
    parameter WIDTH_B = 18
) (
    output wire [WIDTH_A+WIDTH_B-1:0] P,
    input  wire [WIDTH_A-1:0]         A,
    input  wire [WIDTH_B-1:0]         B,
    input  wire                       CE,
    input  wire                       CLK,
    input  wire                       RST
);

    localparam WIDTH_P = WIDTH_A + WIDTH_B;

    generate
        if (LATENCY == 0) begin : gen_lat0
            wire signed [WIDTH_P-1:0] prod = $signed(A) * $signed(B);
            assign P = prod;
        end else if (LATENCY == 1) begin : gen_lat1
            reg signed [WIDTH_P-1:0] p_reg = {WIDTH_P{1'b0}};
            always @(posedge CLK) begin
                if (RST)
                    p_reg <= {WIDTH_P{1'b0}};
                else if (CE)
                    p_reg <= $signed(A) * $signed(B);
            end
            assign P = p_reg;
        end else if (LATENCY == 2) begin : gen_lat2
            reg signed [WIDTH_P-1:0] m_reg = {WIDTH_P{1'b0}};
            reg signed [WIDTH_P-1:0] p_reg = {WIDTH_P{1'b0}};
            always @(posedge CLK) begin
                if (RST) begin
                    m_reg <= {WIDTH_P{1'b0}};
                    p_reg <= {WIDTH_P{1'b0}};
                end else if (CE) begin
                    m_reg <= $signed(A) * $signed(B);
                    p_reg <= m_reg;
                end
            end
            assign P = p_reg;
        end else if (LATENCY == 3) begin : gen_lat3
            reg signed [WIDTH_A-1:0] a_reg = {WIDTH_A{1'b0}};
            reg signed [WIDTH_B-1:0] b_reg = {WIDTH_B{1'b0}};
            reg signed [WIDTH_P-1:0] m_reg = {WIDTH_P{1'b0}};
            reg signed [WIDTH_P-1:0] p_reg = {WIDTH_P{1'b0}};
            always @(posedge CLK) begin
                if (RST) begin
                    a_reg <= {WIDTH_A{1'b0}};
                    b_reg <= {WIDTH_B{1'b0}};
                    m_reg <= {WIDTH_P{1'b0}};
                    p_reg <= {WIDTH_P{1'b0}};
                end else if (CE) begin
                    a_reg <= $signed(A);
                    b_reg <= $signed(B);
                    m_reg <= a_reg * b_reg;
                    p_reg <= m_reg;
                end
            end
            assign P = p_reg;
        end else begin : gen_lat4
            reg signed [WIDTH_A-1:0] a1_reg = {WIDTH_A{1'b0}};
            reg signed [WIDTH_B-1:0] b1_reg = {WIDTH_B{1'b0}};
            reg signed [WIDTH_A-1:0] a2_reg = {WIDTH_A{1'b0}};
            reg signed [WIDTH_B-1:0] b2_reg = {WIDTH_B{1'b0}};
            reg signed [WIDTH_P-1:0] m_reg  = {WIDTH_P{1'b0}};
            reg signed [WIDTH_P-1:0] p_reg  = {WIDTH_P{1'b0}};
            always @(posedge CLK) begin
                if (RST) begin
                    a1_reg <= {WIDTH_A{1'b0}};
                    b1_reg <= {WIDTH_B{1'b0}};
                    a2_reg <= {WIDTH_A{1'b0}};
                    b2_reg <= {WIDTH_B{1'b0}};
                    m_reg  <= {WIDTH_P{1'b0}};
                    p_reg  <= {WIDTH_P{1'b0}};
                end else if (CE) begin
                    a1_reg <= $signed(A);
                    b1_reg <= $signed(B);
                    a2_reg <= a1_reg;
                    b2_reg <= b1_reg;
                    m_reg  <= a2_reg * b2_reg;
                    p_reg  <= m_reg;
                end
            end
            assign P = p_reg;
        end
    endgenerate

endmodule
