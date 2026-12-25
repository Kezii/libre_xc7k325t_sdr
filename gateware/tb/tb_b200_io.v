//
// Self-checking testbench for b200_io (AD9361 CMOS DDR SISO + MIMO 2R2T interface)
// Includes accurate Xilinx 7-series behavioral simulation models for:
//   IBUF, BUFG, BUFGCE (UG472 SYNC CE), IDDR (SAME_EDGE), ODDR (SAME_EDGE)
//
// Tests:
//   1) SISO mode (mimo=0):
//        - radio_clk == rx_clk (1:1 frequency)
//        - RX DDR framing & I0/Q0 recovery on posedge radio_clk
//        - TX DDR framing (tx_frame HIGH on I, LOW on Q) & I0/Q0 + fallback I1/Q1 drive
//   2) MIMO mode (mimo=1) - Phase A (rx_frame aligned to div2_en=1) AND Phase B (div2_en=0):
//        - radio_clk == rx_clk / 2 (exact 2:1 frequency)
//        - RX 2R2T DDR capture: coherent (I0, Q0, I1, Q1) on every posedge radio_clk
//          with zero Ch0/Ch1 sample skew, zero dropped/duplicated samples
//        - TX 2R2T DDR drive: tx_frame HIGH for full (I0, Q0) cycle, LOW for full (I1, Q1)
//          cycle, bit-exact recovery on tx_clk edges
//   3) Mode switch SISO -> MIMO -> SISO and areset recovery
//

`timescale 1ns / 1ps

// ----------------------------------------------------------------------------
// Behavioral 7-series primitive models for Icarus Verilog simulation
// ----------------------------------------------------------------------------
module IBUF (input wire I, output wire O);
    assign O = I;
endmodule

module BUFG (input wire I, output wire O);
    assign O = I;
endmodule

// UG472 BUFGCE (CE_TYPE="SYNC"): CE is latched while I is LOW; passes full HIGH pulse of I
module BUFGCE #(
    parameter CE_TYPE = "SYNC"
) (
    input  wire I,
    input  wire CE,
    output wire O
);
    reg ce_latched = 1'b0;
    always @(I or CE) begin
        if (!I)
            ce_latched <= CE;
    end
    assign O = I & ce_latched;
endmodule

// UG471 IDDR (DDR_CLK_EDGE="SAME_EDGE"):
//   On posedge C: Q1 <= D(posedge C), Q2 <= D_fall (captured on previous negedge C)
module IDDR #(
    parameter DDR_CLK_EDGE = "SAME_EDGE",
    parameter INIT_Q1      = 1'b0,
    parameter INIT_Q2      = 1'b0,
    parameter SRTYPE       = "SYNC"
) (
    output reg  Q1 = INIT_Q1,
    output reg  Q2 = INIT_Q2,
    input  wire C,
    input  wire CE,
    input  wire D,
    input  wire R,
    input  wire S
);
    reg q2_neg = INIT_Q2;

    always @(negedge C) begin
        if (R)       q2_neg <= 1'b0;
        else if (S)  q2_neg <= 1'b1;
        else if (CE) q2_neg <= D;
    end

    always @(posedge C) begin
        if (R) begin
            Q1 <= 1'b0;
            Q2 <= 1'b0;
        end else if (S) begin
            Q1 <= 1'b1;
            Q2 <= 1'b1;
        end else if (CE) begin
            Q1 <= D;
            Q2 <= q2_neg;
        end
    end
endmodule

// UG471 ODDR (DDR_CLK_EDGE="SAME_EDGE"):
//   Both D1 and D2 are sampled on posedge C; D1 driven during C HIGH, D2 driven during C LOW.
module ODDR #(
    parameter DDR_CLK_EDGE = "SAME_EDGE",
    parameter INIT         = 1'b0,
    parameter SRTYPE       = "SYNC"
) (
    output reg  Q = INIT,
    input  wire C,
    input  wire CE,
    input  wire D1,
    input  wire D2,
    input  wire R,
    input  wire S
);
    reg d2_lat = INIT;

    always @(posedge C) begin
        if (R) begin
            Q      <= 1'b0;
            d2_lat <= 1'b0;
        end else if (S) begin
            Q      <= 1'b1;
            d2_lat <= 1'b1;
        end else if (CE) begin
            Q      <= D1;
            d2_lat <= D2;
        end
    end

    always @(negedge C) begin
        if (R)       Q <= 1'b0;
        else if (S)  Q <= 1'b1;
        else if (CE) Q <= d2_lat;
    end
endmodule

// ----------------------------------------------------------------------------
// Testbench
// ----------------------------------------------------------------------------
module tb_b200_io;

    integer errors = 0;

    // Reference 2x clock (122.88 MHz -> rx_clk = 61.44 MHz, period ~16.276 ns)
    // Use clean integer ns for deterministic edge spacing: tb_clk = 4ns half-period, rx_clk = 16ns period
    reg tb_clk = 1'b0;
    reg rx_clk = 1'b0;
    always #4 tb_clk = ~tb_clk;
    always @(negedge tb_clk) rx_clk <= ~rx_clk;

    reg         areset   = 1'b1;
    reg         mimo     = 1'b0;
    wire        radio_clk;
    wire        radio_rst;
    wire [11:0] rx_i0, rx_q0, rx_i1, rx_q1;
    wire        rx_stb;
    reg  [11:0] tx_i0 = 12'd0, tx_q0 = 12'd0, tx_i1 = 12'd0, tx_q1 = 12'd0;
    wire        tx_stb;
    reg         rx_frame = 1'b0;
    reg  [11:0] rx_data  = 12'd0;
    wire        tx_clk;
    wire        tx_frame;
    wire [11:0] tx_data;

    b200_io dut (
        .areset    (areset),
        .mimo      (mimo),
        .radio_clk (radio_clk),
        .radio_rst (radio_rst),
        .rx_i0     (rx_i0),
        .rx_q0     (rx_q0),
        .rx_i1     (rx_i1),
        .rx_q1     (rx_q1),
        .rx_stb    (rx_stb),
        .tx_i0     (tx_i0),
        .tx_q0     (tx_q0),
        .tx_i1     (tx_i1),
        .tx_q1     (tx_q1),
        .tx_stb    (tx_stb),
        .rx_clk    (rx_clk),
        .rx_frame  (rx_frame),
        .rx_data   (rx_data),
        .tx_clk    (tx_clk),
        .tx_frame  (tx_frame),
        .tx_data   (tx_data)
    );

    // Count radio_clk and rx_clk edges to verify exact 1:1 (SISO) and 2:1 (MIMO) ratio
    integer rx_clk_cnt = 0;
    integer radio_clk_cnt = 0;
    always @(posedge rx_clk)    rx_clk_cnt    = rx_clk_cnt + 1;
    always @(posedge radio_clk) radio_clk_cnt = radio_clk_cnt + 1;

    // ------------------------------------------------------------------------
    // Capture RX outputs on posedge radio_clk
    // ------------------------------------------------------------------------
    reg         cap_rx_en = 1'b0;
    reg  [11:0] cap_i0 [0:255];
    reg  [11:0] cap_q0 [0:255];
    reg  [11:0] cap_i1 [0:255];
    reg  [11:0] cap_q1 [0:255];
    integer     cap_rx_idx = 0;

    always @(posedge radio_clk) begin
        if (cap_rx_en && cap_rx_idx < 256) begin
            cap_i0[cap_rx_idx] <= rx_i0;
            cap_q0[cap_rx_idx] <= rx_q0;
            cap_i1[cap_rx_idx] <= rx_i1;
            cap_q1[cap_rx_idx] <= rx_q1;
            cap_rx_idx = cap_rx_idx + 1;
        end
    end

    // ------------------------------------------------------------------------
    // Capture TX DDR outputs (emulating AD9361 TX receiver):
    //   ODDR drives (I, frame_I) while tx_clk == 1 (from posedge tx_clk to negedge tx_clk)
    //   and (Q, frame_Q) while tx_clk == 0 (from negedge tx_clk to next posedge tx_clk).
    //   Sample at mid-half-cycle (#2 after each tx_clk edge) to avoid delta-cycle races.
    // ------------------------------------------------------------------------
    reg         cap_tx_en = 1'b0;
    reg  [11:0] tx_cap_i [0:255];
    reg  [11:0] tx_cap_q [0:255];
    reg         tx_cap_fi [0:255];
    reg         tx_cap_fq [0:255];
    integer     tx_cap_idx = 0;
    reg  [11:0] tmp_ti;
    reg         tmp_tfi;
    reg         have_ti = 1'b0;

    always @(posedge tx_clk) begin
        if (cap_tx_en) begin
            #2;
            tmp_ti  <= tx_data;
            tmp_tfi <= tx_frame;
            have_ti <= 1'b1;
        end else begin
            have_ti <= 1'b0;
        end
    end

    always @(negedge tx_clk) begin
        if (cap_tx_en && have_ti && tx_cap_idx < 256) begin
            #2;
            tx_cap_i[tx_cap_idx]  <= tmp_ti;
            tx_cap_fi[tx_cap_idx] <= tmp_tfi;
            tx_cap_q[tx_cap_idx]  <= tx_data;
            tx_cap_fq[tx_cap_idx] <= tx_frame;
            tx_cap_idx = tx_cap_idx + 1;
        end
    end

    // ------------------------------------------------------------------------
    // Test 1: SISO RX & TX
    // ------------------------------------------------------------------------
    task test_siso;
        integer k, k_rx, k_tx, start_rx, start_radio, found, idx;
        reg [11:0] exp_i, exp_q;
        begin
            $display("[TEST 1] SISO mode (mimo=0): Clock ratio, RX DDR capture, TX DDR drive");
            mimo     = 1'b0;
            areset   = 1'b1;
            rx_frame = 1'b0;
            rx_data  = 12'd0;
            tx_i0 = 12'd0; tx_q0 = 12'd0; tx_i1 = 12'd0; tx_q1 = 12'd0;
            repeat (6) @(posedge rx_clk);
            areset = 1'b0;
            wait (!radio_rst);
            repeat (6) @(posedge rx_clk);
            #1;

            // Check 1:1 clock ratio
            start_rx    = rx_clk_cnt;
            start_radio = radio_clk_cnt;
            repeat (20) @(posedge rx_clk);
            #1;
            if ((radio_clk_cnt - start_radio) != (rx_clk_cnt - start_rx)) begin
                $display("FAIL: SISO clock ratio mismatch! rx=%0d radio=%0d",
                         rx_clk_cnt - start_rx, radio_clk_cnt - start_radio);
                errors = errors + 1;
            end

            // Drive 40 SISO RX samples while driving 40 SISO TX samples on radio_clk
            cap_rx_idx = 0;
            cap_rx_en  = 1'b1;
            tx_cap_idx = 0;
            cap_tx_en  = 1'b1;

            // Align just after posedge rx_clk
            @(posedge rx_clk);
            fork
                // RX stimulus (AD9361 DDR: I surrounds negedge rx_clk with rx_frame=1,
                // Q surrounds posedge rx_clk with rx_frame=0)
                begin
                    for (k_rx = 0; k_rx < 40; k_rx = k_rx + 1) begin
                        @(posedge tb_clk);
                        rx_data  <= {4'hA, k_rx[7:0]};
                        rx_frame <= 1'b1;
                        @(posedge tb_clk);
                        rx_data  <= {4'hB, k_rx[7:0]};
                        rx_frame <= 1'b0;
                    end
                    repeat (6) @(posedge rx_clk);
                end

                // TX stimulus launched on posedge radio_clk
                begin
                    for (k_tx = 0; k_tx < 40; k_tx = k_tx + 1) begin
                        @(posedge radio_clk);
                        if (k_tx < 20) begin
                            tx_i0 <= {4'h1, k_tx[7:0]};
                            tx_q0 <= {4'h2, k_tx[7:0]};
                            tx_i1 <= 12'd0;
                            tx_q1 <= 12'd0;
                        end else begin
                            // Test fallback to ch1 when ch0 == 0
                            tx_i0 <= 12'd0;
                            tx_q0 <= 12'd0;
                            tx_i1 <= {4'h3, k_tx[7:0]};
                            tx_q1 <= {4'h4, k_tx[7:0]};
                        end
                    end
                    repeat (6) @(posedge radio_clk);
                end
            join

            cap_rx_en = 1'b0;
            cap_tx_en = 1'b0;

            // Find start of RX sequence (sample k=1 -> 0xA01, 0xB01) and verify all consecutive 38 samples
            found = -1;
            for (idx = 0; idx < cap_rx_idx; idx = idx + 1) begin
                if (found == -1 && cap_i0[idx] == 12'hA01 && cap_q0[idx] == 12'hB01)
                    found = idx;
            end
            if (found < 0) begin
                $display("FAIL: SISO RX sequence start 0xA01/0xB01 not found!");
                errors = errors + 1;
            end else begin
                for (k = 1; k < 39; k = k + 1) begin
                    idx = found + (k - 1);
                    if (cap_i0[idx] !== {4'hA, k[7:0]} || cap_q0[idx] !== {4'hB, k[7:0]} ||
                        cap_i1[idx] !== {4'hA, k[7:0]} || cap_q1[idx] !== {4'hB, k[7:0]}) begin
                        $display("FAIL: SISO RX[%0d] got=(%h,%h) exp=(%h,%h)",
                                 k, cap_i0[idx], cap_q0[idx], {4'hA, k[7:0]}, {4'hB, k[7:0]});
                        errors = errors + 1;
                    end
                end
            end

            // Find start of TX sequence (sample k=1 -> 0x101, 0x201) and verify framing + data
            found = -1;
            for (idx = 0; idx < tx_cap_idx; idx = idx + 1) begin
                if (found == -1 && tx_cap_i[idx] == 12'h101 && tx_cap_q[idx] == 12'h201)
                    found = idx;
            end
            if (found < 0) begin
                $display("FAIL: SISO TX sequence start 0x101/0x201 not found!");
                errors = errors + 1;
            end else begin
                for (k = 1; k < 39; k = k + 1) begin
                    idx = found + (k - 1);
                    exp_i = (k < 20) ? {4'h1, k[7:0]} : {4'h3, k[7:0]};
                    exp_q = (k < 20) ? {4'h2, k[7:0]} : {4'h4, k[7:0]};
                    if (tx_cap_i[idx] !== exp_i || tx_cap_q[idx] !== exp_q ||
                        tx_cap_fi[idx] !== 1'b1 || tx_cap_fq[idx] !== 1'b0) begin
                        $display("FAIL: SISO TX[%0d] got=(%h,%h,f=%b/%b) exp=(%h,%h,f=1/0)",
                                 k, tx_cap_i[idx], tx_cap_q[idx], tx_cap_fi[idx], tx_cap_fq[idx],
                                 exp_i, exp_q);
                        errors = errors + 1;
                    end
                end
            end
            $display("  PASS: SISO mode RX/TX DDR & 1:1 clock verified");
        end
    endtask

    // ------------------------------------------------------------------------
    // Test 2: MIMO 2R2T RX & TX (tested with BOTH rx_frame startup phases!)
    // ------------------------------------------------------------------------
    task test_mimo;
        input integer phase_shift; // 0 or 1 rx_clk cycles offset
        integer k, k_rx, k_tx, start_rx, start_radio, found, idx;
        begin
            $display("[TEST 2.%0d] MIMO 2R2T mode (mimo=1, rx_frame phase_shift=%0d)", phase_shift, phase_shift);
            mimo     = 1'b1;
            rx_frame = 1'b0;
            rx_data  = 12'd0;
            tx_i0 = 12'd0; tx_q0 = 12'd0; tx_i1 = 12'd0; tx_q1 = 12'd0;
            repeat (10) @(posedge rx_clk);
            #1;

            // Check exact 2:1 clock ratio (radio_clk = rx_clk / 2)
            start_rx    = rx_clk_cnt;
            start_radio = radio_clk_cnt;
            repeat (40) @(posedge rx_clk);
            #1;
            if ((radio_clk_cnt - start_radio) != 20) begin
                $display("FAIL: MIMO clock ratio wrong! rx=%0d radio=%0d (expected 20)",
                         rx_clk_cnt - start_rx, radio_clk_cnt - start_radio);
                errors = errors + 1;
            end

            cap_rx_idx = 0;
            cap_rx_en  = 1'b1;
            tx_cap_idx = 0;
            cap_tx_en  = 1'b1;

            @(posedge rx_clk);
            if (phase_shift != 0) @(posedge rx_clk);

            fork
                // MIMO 2R RX stimulus: Ch0 has rx_frame=1 for full cycle, Ch1 has rx_frame=0
                begin
                    for (k_rx = 1; k_rx <= 48; k_rx = k_rx + 1) begin
                        @(posedge tb_clk);
                        rx_data  <= {4'hA, k_rx[7:0]}; // I0
                        rx_frame <= 1'b1;
                        @(posedge tb_clk);
                        rx_data  <= {4'hB, k_rx[7:0]}; // Q0
                        rx_frame <= 1'b1;
                        @(posedge tb_clk);
                        rx_data  <= {4'hC, k_rx[7:0]}; // I1
                        rx_frame <= 1'b0;
                        @(posedge tb_clk);
                        rx_data  <= {4'hD, k_rx[7:0]}; // Q1
                        rx_frame <= 1'b0;
                    end
                    repeat (8) @(posedge rx_clk);
                end

                // MIMO 2T TX stimulus launched on posedge radio_clk
                begin
                    for (k_tx = 1; k_tx <= 48; k_tx = k_tx + 1) begin
                        @(posedge radio_clk);
                        tx_i0 <= {4'h5, k_tx[7:0]};
                        tx_q0 <= {4'h6, k_tx[7:0]};
                        tx_i1 <= {4'h7, k_tx[7:0]};
                        tx_q1 <= {4'h8, k_tx[7:0]};
                    end
                    repeat (6) @(posedge radio_clk);
                end
            join

            cap_rx_en = 1'b0;
            cap_tx_en = 1'b0;

            // Verify coherent MIMO RX (I0, Q0, I1, Q1) on EVERY radio_clk edge
            found = -1;
            for (idx = 0; idx < cap_rx_idx; idx = idx + 1) begin
                if (found == -1 && cap_i0[idx] == 12'hA02 && cap_q0[idx] == 12'hB02 &&
                    cap_i1[idx] == 12'hC02 && cap_q1[idx] == 12'hD02)
                    found = idx;
            end
            if (found < 0) begin
                $display("FAIL: MIMO RX coherent sample 2 (A02/B02/C02/D02) not found!");
                for (idx = 0; idx < 12; idx = idx + 1)
                    $display("  cap[%0d]: i0=%h q0=%h i1=%h q1=%h",
                             idx, cap_i0[idx], cap_q0[idx], cap_i1[idx], cap_q1[idx]);
                errors = errors + 1;
            end else begin
                for (k = 2; k <= 46; k = k + 1) begin
                    idx = found + (k - 2);
                    if (cap_i0[idx] !== {4'hA, k[7:0]} || cap_q0[idx] !== {4'hB, k[7:0]} ||
                        cap_i1[idx] !== {4'hC, k[7:0]} || cap_q1[idx] !== {4'hD, k[7:0]}) begin
                        $display("FAIL: MIMO RX[%0d] got=(%h,%h,%h,%h) exp=(%h,%h,%h,%h)",
                                 k, cap_i0[idx], cap_q0[idx], cap_i1[idx], cap_q1[idx],
                                 {4'hA, k[7:0]}, {4'hB, k[7:0]}, {4'hC, k[7:0]}, {4'hD, k[7:0]});
                        errors = errors + 1;
                    end
                end
            end

            // Verify MIMO TX (Ch0 with tx_frame=1/1 followed by Ch1 with tx_frame=0/0)
            found = -1;
            for (idx = 0; idx < tx_cap_idx - 1; idx = idx + 1) begin
                if (found == -1 && tx_cap_i[idx] == 12'h502 && tx_cap_q[idx] == 12'h602 &&
                    tx_cap_fi[idx] == 1'b1 && tx_cap_fq[idx] == 1'b1)
                    found = idx;
            end
            if (found < 0) begin
                $display("FAIL: MIMO TX sample 2 (502/602 with frame=1/1) not found!");
                for (idx = 0; idx < 16; idx = idx + 1)
                    $display("  tx_cap[%0d]: i=%h q=%h fi=%b fq=%b",
                             idx, tx_cap_i[idx], tx_cap_q[idx], tx_cap_fi[idx], tx_cap_fq[idx]);
                errors = errors + 1;
            end else begin
                for (k = 2; k <= 46; k = k + 1) begin
                    idx = found + 2 * (k - 2);
                    // Ch0 cycle: frame = 1,1
                    if (tx_cap_i[idx] !== {4'h5, k[7:0]} || tx_cap_q[idx] !== {4'h6, k[7:0]} ||
                        tx_cap_fi[idx] !== 1'b1 || tx_cap_fq[idx] !== 1'b1) begin
                        $display("FAIL: MIMO TX Ch0[%0d] got=(%h,%h,f=%b/%b) exp=(%h,%h,f=1/1)",
                                 k, tx_cap_i[idx], tx_cap_q[idx], tx_cap_fi[idx], tx_cap_fq[idx],
                                 {4'h5, k[7:0]}, {4'h6, k[7:0]});
                        errors = errors + 1;
                    end
                    // Ch1 cycle: frame = 0,0
                    if (tx_cap_i[idx+1] !== {4'h7, k[7:0]} || tx_cap_q[idx+1] !== {4'h8, k[7:0]} ||
                        tx_cap_fi[idx+1] !== 1'b0 || tx_cap_fq[idx+1] !== 1'b0) begin
                        $display("FAIL: MIMO TX Ch1[%0d] got=(%h,%h,f=%b/%b) exp=(%h,%h,f=0/0)",
                                 k, tx_cap_i[idx+1], tx_cap_q[idx+1], tx_cap_fi[idx+1], tx_cap_fq[idx+1],
                                 {4'h7, k[7:0]}, {4'h8, k[7:0]});
                        errors = errors + 1;
                    end
                end
            end
            $display("  PASS: MIMO 2R2T (phase_shift=%0d) RX/TX framing & 2:1 clock verified", phase_shift);
        end
    endtask

    initial begin
        test_siso();
        test_mimo(0);
        test_mimo(1);
        test_siso(); // Verify clean MIMO -> SISO transition

        if (errors == 0) begin
            $display("=============================================");
            $display("ALL B200_IO TESTS PASSED (0 errors)");
            $display("=============================================");
            $finish;
        end else begin
            $display("=============================================");
            $display("B200_IO TESTS FAILED (%0d errors)", errors);
            $display("=============================================");
            $fatal(1, "tb_b200_io failed");
        end
    end

endmodule
