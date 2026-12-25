`timescale 1ns / 1ps
// =============================================================================
// Testbench for pps_switch.v + edge_detect.v
// Verifies:
//   1. Reset defaults to GPS PPS source and pps_out=0
//   2. GPS-only pulses pass through cleanly
//   3. Fallback to EXT PPS when only EXT pulses arrive
//   4. Priority takeover back to GPS PPS when GPS resumes
//   5. Simultaneous rising edges prefer GPS PPS over EXT PPS
// =============================================================================

module tb_pps_switch;

    reg  clk     = 1'b0;
    reg  rst_n   = 1'b0;
    reg  gps_pps = 1'b0;
    reg  ext_pps = 1'b0;
    wire pps_out;

    integer errors = 0;

    // 100 MHz clock (10 ns period, matching gpif_clk)
    always #5 clk = ~clk;

    pps_switch dut (
        .clk    (clk),
        .rst_n  (rst_n),
        .gps_pps(gps_pps),
        .ext_pps(ext_pps),
        .pps_out(pps_out)
    );

    task tick(input integer n);
        integer i;
        begin
            for (i = 0; i < n; i = i + 1)
                @(posedge clk);
        end
    endtask

    task expect_val(input expected, input [255:0] msg);
        begin
            #1;
            if (pps_out !== expected) begin
                $display("[FAIL] %0s: expected pps_out=%b, got %b at t=%0t", msg, expected, pps_out, $time);
                errors = errors + 1;
            end
        end
    endtask

    initial begin
        // 1. Reset behavior
        rst_n   = 1'b0;
        gps_pps = 1'b0;
        ext_pps = 1'b0;
        tick(4);
        expect_val(1'b0, "reset state");

        rst_n = 1'b1;
        tick(2);
        expect_val(1'b0, "post-reset idle");

        // 2. GPS-only pulse (default active source is GPS)
        gps_pps = 1'b1;
        tick(1); // registered output updates after 1 cycle
        expect_val(1'b1, "GPS pulse high (default source)");
        tick(3);
        gps_pps = 1'b0;
        tick(1);
        expect_val(1'b0, "GPS pulse low");
        tick(4);

        // 3. EXT-only pulse -> should switch active_pps_source to EXT
        //    Note: edge_detect takes 1 cycle to assert dout, then state machine
        //    switches active_pps_source on the next edge, and output mux registers
        //    ext_pps on the cycle after that (total 3 cycles latency on switch).
        ext_pps = 1'b1;
        tick(4);
        expect_val(1'b1, "EXT fallback pulse high");
        ext_pps = 1'b0;
        tick(1);
        expect_val(1'b0, "EXT fallback pulse low");
        tick(4);

        // Subsequent EXT pulse while already selected (1 cycle latency)
        ext_pps = 1'b1;
        tick(1);
        expect_val(1'b1, "EXT steady-state pulse high");
        ext_pps = 1'b0;
        tick(1);
        expect_val(1'b0, "EXT steady-state pulse low");
        tick(4);

        // 4. GPS returns -> must preempt EXT and switch back to GPS
        gps_pps = 1'b1;
        tick(4);
        expect_val(1'b1, "GPS takeover pulse high");
        gps_pps = 1'b0;
        tick(1);
        expect_val(1'b0, "GPS takeover pulse low");
        tick(4);

        // Verify EXT stays ignored when GPS is active (unless EXT has a new rising edge)
        // First confirm GPS tracks with 1-cycle latency again
        gps_pps = 1'b1;
        tick(1);
        expect_val(1'b1, "GPS steady-state after takeover");
        gps_pps = 1'b0;
        tick(1);
        expect_val(1'b0, "GPS steady-state low");
        tick(4);

        // 5. Simultaneous rising edge of GPS and EXT -> GPS wins priority
        //    Drive GPS high for 6 cycles, EXT high for 3 cycles; at cycle 5 GPS=1, EXT=0
        gps_pps = 1'b1;
        ext_pps = 1'b1;
        tick(3);
        ext_pps = 1'b0;
        tick(2);
        expect_val(1'b1, "Simultaneous edge prioritizes GPS (GPS=1, EXT=0)");
        gps_pps = 1'b0;
        tick(1);
        expect_val(1'b0, "Post-simultaneous idle");

        // 6. Async reset clears output immediately
        gps_pps = 1'b1;
        tick(2);
        expect_val(1'b1, "Pre-async-reset high");
        rst_n = 1'b0;
        #1;
        expect_val(1'b0, "Async reset clears pps_out");

        if (errors == 0) begin
            $display("PASS: tb_pps_switch completed with 0 errors.");
        end else begin
            $display("FAIL: tb_pps_switch completed with %0d error(s).", errors);
            $fatal(1);
        end
        $finish;
    end

endmodule
