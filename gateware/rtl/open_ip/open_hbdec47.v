//
// Clean-room open-source 47-tap symmetric half-band decimator (decimate-by-2, dual-path I/Q)
// Drop-in engine for Xilinx FIR Compiler v5.0 hbdec1 and hbdec2 in USRP B210 ddc_chain
//
// Filter Specification (hb47.coe):
//   - 47 taps, symmetric half-band, 24-bit signed inputs, 18-bit signed coefficients,
//     47-bit signed full-precision outputs, 2 parallel paths (din_1/dout_1, din_2/dout_2).
//   - 12 non-zero symmetric even tap pairs + 1 center tap (h[23] = 131071); all other
//     odd taps are identically zero and skipped.
//   - Polyphase TDM-2 MAC architecture:
//       * Accepts up to 1 input sample per clock cycle (rfd = 1 always)
//       * Produces 1 decimated output every 2 input samples (y[m] = sum_{k=0}^{46} h[k] * x[2m+1-k])
//       * Uses 6 DSP48E1 (I pairs) + 6 DSP48E1 (Q pairs) + 1 shared DSP48E1 (I/Q center) = 13 DSP48E1
//       * Fully pipelined (pre-add -> mult -> acc -> 3-stage adder tree) for >150 MHz on Kintex-7
//   - Supports runtime coefficient reload via coef_ld / coef_we / coef_din following
//     exact hbdec1_reload_order.txt (RELOAD_MODE=1) or hbdec2_reload_order.txt (RELOAD_MODE=2).
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module open_hbdec47 #(
    parameter RELOAD_MODE = 1  // 1 = hbdec1_reload_order, 2 = hbdec2_reload_order
) (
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
    output reg         data_valid,
    output reg  [46:0] dout_1,
    output reg  [46:0] dout_2
);

    // ------------------------------------------------------------------------
    // Default hb47.coe coefficients (12 symmetric pairs + center tap)
    //   pair[j] corresponds to tap 2*j and tap 46 - 2*j
    // ------------------------------------------------------------------------
    reg signed [17:0] coef_active [0:12];
    reg signed [17:0] coef_shadow [0:12];

    initial begin
        // Active bank (default hb47.coe)
        coef_active[0]  = -18'sd62;      // h[0],  h[46]
        coef_active[1]  =  18'sd194;     // h[2],  h[44]
        coef_active[2]  = -18'sd440;     // h[4],  h[42]
        coef_active[3]  =  18'sd855;     // h[6],  h[40]
        coef_active[4]  = -18'sd1505;    // h[8],  h[38]
        coef_active[5]  =  18'sd2478;    // h[10], h[36]
        coef_active[6]  = -18'sd3900;    // h[12], h[34]
        coef_active[7]  =  18'sd5990;    // h[14], h[32]
        coef_active[8]  = -18'sd9187;    // h[16], h[30]
        coef_active[9]  =  18'sd14632;   // h[18], h[28]
        coef_active[10] = -18'sd26536;   // h[20], h[26]
        coef_active[11] =  18'sd83009;   // h[22], h[24]
        coef_active[12] =  18'sd131071;  // h[23] (center tap)

        // Shadow bank mirrors default
        coef_shadow[0]  = -18'sd62;
        coef_shadow[1]  =  18'sd194;
        coef_shadow[2]  = -18'sd440;
        coef_shadow[3]  =  18'sd855;
        coef_shadow[4]  = -18'sd1505;
        coef_shadow[5]  =  18'sd2478;
        coef_shadow[6]  = -18'sd3900;
        coef_shadow[7]  =  18'sd5990;
        coef_shadow[8]  = -18'sd9187;
        coef_shadow[9]  =  18'sd14632;
        coef_shadow[10] = -18'sd26536;
        coef_shadow[11] =  18'sd83009;
        coef_shadow[12] =  18'sd131071;
    end

    // ------------------------------------------------------------------------
    // Runtime coefficient reload logic (matches hbdec1/hbdec2_reload_order.txt)
    // ------------------------------------------------------------------------
    reg [4:0] reload_cnt = 5'd0;
    wire [4:0] reload_idx = coef_ld ? 5'd0 : reload_cnt;

    function [3:0] map_reload_addr;
        input [4:0] idx;
        begin
            if (RELOAD_MODE == 1) begin
                // hbdec1_reload_order.txt: 20,22,16,18,12,14,8,10,4,6,0,2,23
                case (idx)
                    5'd0:  map_reload_addr = 4'd10; // Index 20
                    5'd1:  map_reload_addr = 4'd11; // Index 22
                    5'd2:  map_reload_addr = 4'd8;  // Index 16
                    5'd3:  map_reload_addr = 4'd9;  // Index 18
                    5'd4:  map_reload_addr = 4'd6;  // Index 12
                    5'd5:  map_reload_addr = 4'd7;  // Index 14
                    5'd6:  map_reload_addr = 4'd4;  // Index 8
                    5'd7:  map_reload_addr = 4'd5;  // Index 10
                    5'd8:  map_reload_addr = 4'd2;  // Index 4
                    5'd9:  map_reload_addr = 4'd3;  // Index 6
                    5'd10: map_reload_addr = 4'd0;  // Index 0
                    5'd11: map_reload_addr = 4'd1;  // Index 2
                    5'd12: map_reload_addr = 4'd12; // Index 23 (center)
                    default: map_reload_addr = 4'd15; // Unused padding
                endcase
            end else begin
                // hbdec2_reload_order.txt: 16,18,20,22,8,10,12,14,0,2,4,6,23
                case (idx)
                    5'd0:  map_reload_addr = 4'd8;  // Index 16
                    5'd1:  map_reload_addr = 4'd9;  // Index 18
                    5'd2:  map_reload_addr = 4'd10; // Index 20
                    5'd3:  map_reload_addr = 4'd11; // Index 22
                    5'd4:  map_reload_addr = 4'd4;  // Index 8
                    5'd5:  map_reload_addr = 4'd5;  // Index 10
                    5'd6:  map_reload_addr = 4'd6;  // Index 12
                    5'd7:  map_reload_addr = 4'd7;  // Index 14
                    5'd8:  map_reload_addr = 4'd0;  // Index 0
                    5'd9:  map_reload_addr = 4'd1;  // Index 2
                    5'd10: map_reload_addr = 4'd2;  // Index 4
                    5'd11: map_reload_addr = 4'd3;  // Index 6
                    5'd12: map_reload_addr = 4'd12; // Index 23 (center)
                    default: map_reload_addr = 4'd15; // Unused padding
                endcase
            end
        end
    endfunction

    wire [3:0] mapped_addr = map_reload_addr(reload_idx);

    integer ci;
    always @(posedge clk) begin
        if (sclr) begin
            reload_cnt <= 5'd0;
        end else if (ce) begin
            if (coef_we) begin
                if (mapped_addr < 4'd13) begin
                    coef_shadow[mapped_addr] <= $signed(coef_din);
                end
                if (reload_idx == 5'd12) begin
                    // Atomic commit of reloaded bank upon writing the center tap (index 12)
                    for (ci = 0; ci < 12; ci = ci + 1) begin
                        coef_active[ci] <= coef_shadow[ci];
                    end
                    coef_active[12] <= $signed(coef_din);
                end
                if (reload_idx < 5'd24)
                    reload_cnt <= reload_idx + 5'd1;
            end else if (coef_ld) begin
                reload_cnt <= 5'd0;
            end
        end
    end

    // ------------------------------------------------------------------------
    // Polyphase Input Delay Lines
    //   phase == 0: even input sample x[2m]   -> shifts into dly_c[0..11] (center tap path)
    //   phase == 1: odd  input sample x[2m+1] -> shifts into dly_s[0..23] (symmetric pairs)
    //                                            and captures dly_c[11] = x[2m-22] = x[(2m+1)-23]
    // ------------------------------------------------------------------------
    reg        phase = 1'b0;
    reg signed [23:0] dly_c_i [0:11];
    reg signed [23:0] dly_c_q [0:11];
    reg signed [23:0] dly_s_i [0:23];
    reg signed [23:0] dly_s_q [0:23];
    reg signed [23:0] center_i = 24'sd0;
    reg signed [23:0] center_q = 24'sd0;
    reg        stage0_vld = 1'b0;

    integer k;
    initial begin
        for (k = 0; k < 12; k = k + 1) begin
            dly_c_i[k] = 24'sd0;
            dly_c_q[k] = 24'sd0;
        end
        for (k = 0; k < 24; k = k + 1) begin
            dly_s_i[k] = 24'sd0;
            dly_s_q[k] = 24'sd0;
        end
        data_valid = 1'b0;
        dout_1     = 47'd0;
        dout_2     = 47'd0;
    end

    always @(posedge clk) begin
        if (sclr) begin
            phase      <= 1'b0;
            stage0_vld <= 1'b0;
            center_i   <= 24'sd0;
            center_q   <= 24'sd0;
            for (k = 0; k < 12; k = k + 1) begin
                dly_c_i[k] <= 24'sd0;
                dly_c_q[k] <= 24'sd0;
            end
            for (k = 0; k < 24; k = k + 1) begin
                dly_s_i[k] <= 24'sd0;
                dly_s_q[k] <= 24'sd0;
            end
        end else if (ce) begin
            stage0_vld <= 1'b0;
            if (nd) begin
                if (!phase) begin
                    // Even-phase sample -> center delay line
                    dly_c_i[0] <= $signed(din_1);
                    dly_c_q[0] <= $signed(din_2);
                    for (k = 1; k < 12; k = k + 1) begin
                        dly_c_i[k] <= dly_c_i[k-1];
                        dly_c_q[k] <= dly_c_q[k-1];
                    end
                    phase <= 1'b1;
                end else begin
                    // Odd-phase sample -> symmetric delay line + trigger output computation
                    dly_s_i[0] <= $signed(din_1);
                    dly_s_q[0] <= $signed(din_2);
                    for (k = 1; k < 24; k = k + 1) begin
                        dly_s_i[k] <= dly_s_i[k-1];
                        dly_s_q[k] <= dly_s_q[k-1];
                    end
                    center_i   <= dly_c_i[11];
                    center_q   <= dly_c_q[11];
                    phase      <= 1'b0;
                    stage0_vld <= 1'b1;
                end
            end
        end
    end

    // ------------------------------------------------------------------------
    // Stage A: Pre-adder + Coefficient mux (TDM-2: stage0_vld=ph0, stage1_vld=ph1)
    //   Because phase must alternate 0 -> 1 -> 0, stage0_vld and stage1_vld are
    //   strictly mutually exclusive even at 100% continuous nd=1.
    // ------------------------------------------------------------------------
    reg stage1_vld = 1'b0;
    reg mul_ph0    = 1'b0;
    reg mul_ph1    = 1'b0;
    reg acc_ph0    = 1'b0;
    reg acc_ph1    = 1'b0;
    reg tree0_vld  = 1'b0;
    reg tree1_vld  = 1'b0;
    reg tree2_vld  = 1'b0;

    reg signed [24:0] sum_i [0:5];
    reg signed [24:0] sum_q [0:5];
    reg signed [17:0] c_pair [0:5];
    reg signed [24:0] c_data_reg = 25'sd0;
    reg signed [17:0] c_cent_reg = 18'sd0;

    reg signed [42:0] prod_i [0:5];
    reg signed [42:0] prod_q [0:5];
    reg signed [42:0] prod_c = 43'sd0;

    reg signed [46:0] acc_i [0:5];
    reg signed [46:0] acc_q [0:5];
    reg signed [46:0] cent_i_prod = 47'sd0;
    reg signed [46:0] cent_q_prod = 47'sd0;

    reg signed [46:0] s1_i0, s1_i1, s1_i2, s1_i3;
    reg signed [46:0] s1_q0, s1_q1, s1_q2, s1_q3;
    reg signed [46:0] s2_i0, s2_i1;
    reg signed [46:0] s2_q0, s2_q1;

    integer u;
    always @(posedge clk) begin
        if (sclr) begin
            stage1_vld  <= 1'b0;
            mul_ph0     <= 1'b0;
            mul_ph1     <= 1'b0;
            acc_ph0     <= 1'b0;
            acc_ph1     <= 1'b0;
            tree0_vld   <= 1'b0;
            tree1_vld   <= 1'b0;
            tree2_vld   <= 1'b0;
            data_valid  <= 1'b0;
            dout_1      <= 47'd0;
            dout_2      <= 47'd0;
            c_data_reg  <= 25'sd0;
            c_cent_reg  <= 18'sd0;
            prod_c      <= 43'sd0;
            cent_i_prod <= 47'sd0;
            cent_q_prod <= 47'sd0;
            s1_i0 <= 47'sd0; s1_i1 <= 47'sd0; s1_i2 <= 47'sd0; s1_i3 <= 47'sd0;
            s1_q0 <= 47'sd0; s1_q1 <= 47'sd0; s1_q2 <= 47'sd0; s1_q3 <= 47'sd0;
            s2_i0 <= 47'sd0; s2_i1 <= 47'sd0;
            s2_q0 <= 47'sd0; s2_q1 <= 47'sd0;
            for (u = 0; u < 6; u = u + 1) begin
                sum_i[u]  <= 25'sd0;
                sum_q[u]  <= 25'sd0;
                c_pair[u] <= 18'sd0;
                prod_i[u] <= 43'sd0;
                prod_q[u] <= 43'sd0;
                acc_i[u]  <= 47'sd0;
                acc_q[u]  <= 47'sd0;
            end
        end else if (ce) begin
            // Pipeline control propagation
            stage1_vld <= stage0_vld;
            mul_ph0    <= stage0_vld;
            mul_ph1    <= stage1_vld;
            acc_ph0    <= mul_ph0;
            acc_ph1    <= mul_ph1;
            tree0_vld  <= acc_ph1;
            tree1_vld  <= tree0_vld;
            tree2_vld  <= tree1_vld;
            data_valid <= tree2_vld;

            // Stage A: Pre-adder (24b + 24b -> 25b signed) + Coefficient select
            if (stage0_vld) begin
                for (u = 0; u < 6; u = u + 1) begin
                    sum_i[u]  <= {dly_s_i[2*u][23], dly_s_i[2*u]} +
                                 {dly_s_i[23 - 2*u][23], dly_s_i[23 - 2*u]};
                    sum_q[u]  <= {dly_s_q[2*u][23], dly_s_q[2*u]} +
                                 {dly_s_q[23 - 2*u][23], dly_s_q[23 - 2*u]};
                    c_pair[u] <= coef_active[2*u];
                end
                c_data_reg <= {center_i[23], center_i};
                c_cent_reg <= coef_active[12];
            end else if (stage1_vld) begin
                for (u = 0; u < 6; u = u + 1) begin
                    sum_i[u]  <= {dly_s_i[2*u + 1][23], dly_s_i[2*u + 1]} +
                                 {dly_s_i[22 - 2*u][23], dly_s_i[22 - 2*u]};
                    sum_q[u]  <= {dly_s_q[2*u + 1][23], dly_s_q[2*u + 1]} +
                                 {dly_s_q[22 - 2*u][23], dly_s_q[22 - 2*u]};
                    c_pair[u] <= coef_active[2*u + 1];
                end
                c_data_reg <= {center_q[23], center_q};
                c_cent_reg <= coef_active[12];
            end

            // Stage B: 25x18 signed multipliers (maps to 13 DSP48E1 slices)
            for (u = 0; u < 6; u = u + 1) begin
                prod_i[u] <= sum_i[u] * c_pair[u];
                prod_q[u] <= sum_q[u] * c_pair[u];
            end
            prod_c <= c_data_reg * c_cent_reg;

            // Stage C: 2-cycle accumulation per DSP lane
            if (acc_ph0) begin
                for (u = 0; u < 6; u = u + 1) begin
                    acc_i[u] <= {{4{prod_i[u][42]}}, prod_i[u]};
                    acc_q[u] <= {{4{prod_q[u][42]}}, prod_q[u]};
                end
                cent_i_prod <= {{4{prod_c[42]}}, prod_c};
            end else if (acc_ph1) begin
                for (u = 0; u < 6; u = u + 1) begin
                    acc_i[u] <= acc_i[u] + {{4{prod_i[u][42]}}, prod_i[u]};
                    acc_q[u] <= acc_q[u] + {{4{prod_q[u][42]}}, prod_q[u]};
                end
                cent_q_prod <= {{4{prod_c[42]}}, prod_c};
            end

            // Stage D1: Balanced adder tree level 1 (7 -> 4)
            if (tree0_vld) begin
                s1_i0 <= acc_i[0] + acc_i[1];
                s1_i1 <= acc_i[2] + acc_i[3];
                s1_i2 <= acc_i[4] + acc_i[5];
                s1_i3 <= cent_i_prod;

                s1_q0 <= acc_q[0] + acc_q[1];
                s1_q1 <= acc_q[2] + acc_q[3];
                s1_q2 <= acc_q[4] + acc_q[5];
                s1_q3 <= cent_q_prod;
            end

            // Stage D2: Balanced adder tree level 2 (4 -> 2)
            if (tree1_vld) begin
                s2_i0 <= s1_i0 + s1_i1;
                s2_i1 <= s1_i2 + s1_i3;
                s2_q0 <= s1_q0 + s1_q1;
                s2_q1 <= s1_q2 + s1_q3;
            end

            // Stage D3: Final sum and output register (2 -> 1)
            if (tree2_vld) begin
                dout_1 <= s2_i0 + s2_i1;
                dout_2 <= s2_q0 + s2_q1;
            end
        end
    end

    assign rfd = 1'b1;
    assign rdy = data_valid;

endmodule
