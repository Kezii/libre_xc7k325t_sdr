//
// Self-checking testbench for MULT_MACRO and add_then_mac
// Tests:
//   1) MULT_MACRO signed arithmetic, CE gating, synchronous RST, and exact cycle
//      latency for LATENCY = 0, 1, 2, 3, 4
//   2) add_then_mac signed pre-add + multiply + load/accumulate + carryin with
//      exact DSP48E1 staggered pipeline latencies (a,d=4; b=3; load,c,carryin=2)
//   3) Exact hb47_int 2-tap MAC schedule (stb_pipe0..5) verification
//

`timescale 1ns / 1ps

module tb_dsp_macros;

    integer errors = 0;

    reg clk = 1'b0;
    always #5 clk = ~clk;

    // ------------------------------------------------------------------------
    // MULT_MACRO instances (LATENCY = 0, 1, 2, 3, 4)
    // ------------------------------------------------------------------------
    reg         m_rst = 1'b1;
    reg         m_ce  = 1'b1;
    reg  [17:0] m_a   = 18'd0;
    reg  [17:0] m_b   = 18'd0;
    wire [35:0] p_lat0, p_lat1, p_lat2, p_lat3, p_lat4;

    MULT_MACRO #(.DEVICE("7SERIES"), .LATENCY(0), .WIDTH_A(18), .WIDTH_B(18))
        u_m0 (.P(p_lat0), .A(m_a), .B(m_b), .CE(m_ce), .CLK(clk), .RST(m_rst));
    MULT_MACRO #(.DEVICE("7SERIES"), .LATENCY(1), .WIDTH_A(18), .WIDTH_B(18))
        u_m1 (.P(p_lat1), .A(m_a), .B(m_b), .CE(m_ce), .CLK(clk), .RST(m_rst));
    MULT_MACRO #(.DEVICE("7SERIES"), .LATENCY(2), .WIDTH_A(18), .WIDTH_B(18))
        u_m2 (.P(p_lat2), .A(m_a), .B(m_b), .CE(m_ce), .CLK(clk), .RST(m_rst));
    MULT_MACRO #(.DEVICE("7SERIES"), .LATENCY(3), .WIDTH_A(18), .WIDTH_B(18))
        u_m3 (.P(p_lat3), .A(m_a), .B(m_b), .CE(m_ce), .CLK(clk), .RST(m_rst));
    MULT_MACRO #(.DEVICE("7SERIES"), .LATENCY(4), .WIDTH_A(18), .WIDTH_B(18))
        u_m4 (.P(p_lat4), .A(m_a), .B(m_b), .CE(m_ce), .CLK(clk), .RST(m_rst));

    // ------------------------------------------------------------------------
    // add_then_mac instance
    // ------------------------------------------------------------------------
    reg         atm_rst     = 1'b1;
    reg         atm_ce      = 1'b1;
    reg         atm_carryin = 1'b0;
    reg         atm_load    = 1'b0;
    reg  [17:0] atm_a       = 18'd0;
    reg  [17:0] atm_d       = 18'd0;
    reg  [17:0] atm_b       = 18'd0;
    reg  [47:0] atm_c       = 48'd0;
    wire [47:0] atm_acc;

    add_then_mac #(.DEVICE("7SERIES")) u_atm (
        .acc     (atm_acc),
        .carryin (atm_carryin),
        .ce      (atm_ce),
        .clk     (clk),
        .b       (atm_b),
        .load    (atm_load),
        .c       (atm_c),
        .a       (atm_a),
        .d       (atm_d),
        .rst     (atm_rst)
    );

    // ------------------------------------------------------------------------
    // Test 1: MULT_MACRO all latencies + signed extremes + CE hold + RST
    // ------------------------------------------------------------------------
    task test_mult_macro;
        reg signed [17:0] va [0:15];
        reg signed [17:0] vb [0:15];
        reg signed [35:0] exp_p [0:15];
        integer i;
        begin
            $display("[TEST 1] MULT_MACRO LATENCY=0..4 signed arithmetic, CE, RST");
            va[0]=18'sd0;       vb[0]=18'sd0;
            va[1]=18'sd100;     vb[1]=18'sd200;
            va[2]=-18'sd12345;  vb[2]=18'sd6789;
            va[3]=18'sd131071;  vb[3]=18'sd131071;  // +max * +max
            va[4]=-18'sd131072; vb[4]=-18'sd131072; // -min * -min
            va[5]=-18'sd131072; vb[5]=18'sd131071;  // -min * +max
            va[6]=18'sd1;       vb[6]=-18'sd1;
            va[7]=-18'sd99999;  vb[7]=-18'sd88888;
            for (i = 8; i < 16; i = i + 1) begin
                va[i] = 18'sd0;
                vb[i] = 18'sd0;
            end
            for (i = 0; i < 16; i = i + 1) exp_p[i] = va[i] * vb[i];

            m_rst = 1'b1; m_ce = 1'b1; m_a = 18'd0; m_b = 18'd0;
            repeat (3) @(posedge clk);
            @(negedge clk);
            m_rst = 1'b0;

            for (i = 0; i < 14; i = i + 1) begin
                @(negedge clk);
                m_a = va[i];
                m_b = vb[i];
                #1;
                if ($signed(p_lat0) !== exp_p[i]) begin
                    $display("FAIL: MULT_MACRO LAT=0[%0d] got=%0d exp=%0d", i, $signed(p_lat0), exp_p[i]);
                    errors = errors + 1;
                end
                @(posedge clk);
                #1;
                if (p_lat1 !== exp_p[i]) begin
                    $display("FAIL: MULT_MACRO LAT=1[%0d] got=%0d exp=%0d", i, $signed(p_lat1), exp_p[i]);
                    errors = errors + 1;
                end
                if (i >= 1 && p_lat2 !== exp_p[i-1]) begin
                    $display("FAIL: MULT_MACRO LAT=2[%0d] got=%0d exp=%0d", i, $signed(p_lat2), exp_p[i-1]);
                    errors = errors + 1;
                end
                if (i >= 2 && p_lat3 !== exp_p[i-2]) begin
                    $display("FAIL: MULT_MACRO LAT=3[%0d] got=%0d exp=%0d", i, $signed(p_lat3), exp_p[i-2]);
                    errors = errors + 1;
                end
                if (i >= 3 && p_lat4 !== exp_p[i-3]) begin
                    $display("FAIL: MULT_MACRO LAT=4[%0d] got=%0d exp=%0d", i, $signed(p_lat4), exp_p[i-3]);
                    errors = errors + 1;
                end
            end

            // CE hold check on LAT=1
            @(negedge clk);
            m_a = 18'sd55; m_b = -18'sd77; m_ce = 1'b1;
            @(posedge clk);
            #1;
            if ($signed(p_lat1) !== -36'sd4235) begin
                $display("FAIL: MULT_MACRO pre-CE check got=%0d", $signed(p_lat1));
                errors = errors + 1;
            end
            @(negedge clk);
            m_a = 18'sd999; m_b = 18'sd999; m_ce = 1'b0;
            @(posedge clk);
            #1;
            if ($signed(p_lat1) !== -36'sd4235) begin
                $display("FAIL: MULT_MACRO CE=0 did not hold! got=%0d", $signed(p_lat1));
                errors = errors + 1;
            end

            // RST priority over CE=0
            @(negedge clk);
            m_rst = 1'b1; m_ce = 1'b0;
            @(posedge clk);
            #1;
            if (p_lat1 !== 36'd0 || p_lat2 !== 36'd0 || p_lat3 !== 36'd0 || p_lat4 !== 36'd0) begin
                $display("FAIL: MULT_MACRO RST did not clear outputs");
                errors = errors + 1;
            end
            $display("  PASS: MULT_MACRO LATENCY=0..4, CE, RST verified");
        end
    endtask

    // ------------------------------------------------------------------------
    // Test 2: add_then_mac exact DSP48E1 staggered latency + hb47_int schedule
    // ------------------------------------------------------------------------
    task test_add_then_mac;
        reg signed [17:0] a0, d0, b0, a1, d1, b1;
        reg signed [47:0] c0, exp0, exp1;
        begin
            $display("[TEST 2] add_then_mac exact DSP48E1 staggered latencies & hb47_int MAC schedule");
            atm_rst = 1'b1; atm_ce = 1'b1;
            atm_a = 18'd0; atm_d = 18'd0; atm_b = 18'd0;
            atm_c = 48'd0; atm_load = 1'b0; atm_carryin = 1'b0;
            repeat (3) @(posedge clk);
            @(negedge clk);
            atm_rst = 1'b0;

            // Operands with worst-case signed pre-add (negative + negative, positive + positive)
            a0 = -18'sd100000; d0 = -18'sd90000; b0 = -18'sd26536; c0 = 48'sd1234567;
            a1 =  18'sd110000; d1 =  18'sd120000; b1 =  18'sd83009;

            exp0 = (($signed({{7{a0[17]}}, a0}) + $signed({{7{d0[17]}}, d0})) * $signed(b0)) + c0 + 48'sd1;
            exp1 = exp0 + (($signed({{7{a1[17]}}, a1}) + $signed({{7{d1[17]}}, d1})) * $signed(b1));

            // Exact hb47_int schedule:
            // Cycle 1 (stb_pipe0=1): present pair 0 (a0, d0)
            @(negedge clk);
            atm_a = a0; atm_d = d0; atm_b = 18'sd0; atm_load = 1'b0; atm_c = 48'd0; atm_carryin = 1'b0;
            @(posedge clk);

            // Cycle 2 (stb_pipe1=1): present pair 1 (a1, d1) and coeff 0 (b0)
            @(negedge clk);
            atm_a = a1; atm_d = d1; atm_b = b0; atm_load = 1'b0; atm_c = 48'd0; atm_carryin = 1'b0;
            @(posedge clk);

            // Cycle 3 (stb_pipe2=1): present coeff 1 (b1) and load=1, c=c0, carryin=1 for op 0
            @(negedge clk);
            atm_a = 18'sd0; atm_d = 18'sd0; atm_b = b1; atm_load = 1'b1; atm_c = c0; atm_carryin = 1'b1;
            @(posedge clk);

            // Cycle 4 (stb_pipe3=1): load=0 (accumulate op 1), op 0 lands in acc at THIS posedge!
            @(negedge clk);
            atm_b = 18'sd0; atm_load = 1'b0; atm_c = 48'd0; atm_carryin = 1'b0;
            @(posedge clk);
            #1;
            if ($signed(atm_acc) !== exp0) begin
                $display("FAIL: add_then_mac op0 (cycle 4) got=%0d exp=%0d", $signed(atm_acc), exp0);
                errors = errors + 1;
            end

            // Cycle 5 (stb_pipe4=1): op 1 accumulates onto op 0 at THIS posedge (ready for stb_pipe5)!
            @(posedge clk);
            #1;
            if ($signed(atm_acc) !== exp1) begin
                $display("FAIL: add_then_mac op1 (cycle 5 / stb_pipe5) got=%0d exp=%0d",
                         $signed(atm_acc), exp1);
                errors = errors + 1;
            end

            // Verify CE=0 holds accumulator
            @(negedge clk);
            atm_ce = 1'b0; atm_load = 1'b1; atm_c = 48'sd999999;
            @(posedge clk);
            #1;
            if ($signed(atm_acc) !== exp1) begin
                $display("FAIL: add_then_mac CE=0 did not hold!");
                errors = errors + 1;
            end

            $display("  PASS: add_then_mac exact 4/3/2 cycle latency & signed MAC verified");
        end
    endtask

    initial begin
        test_mult_macro();
        test_add_then_mac();

        if (errors == 0) begin
            $display("=============================================");
            $display("ALL DSP MACRO TESTS PASSED (0 errors)");
            $display("=============================================");
            $finish;
        end else begin
            $display("=============================================");
            $display("DSP MACRO TESTS FAILED (%0d errors)", errors);
            $display("=============================================");
            $fatal(1, "tb_dsp_macros failed");
        end
    end

endmodule
