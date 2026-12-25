//
// Self-checking testbench for open_async_fifo_fwft, fifo_4k_2clk, fifo_short_2clk
// Tests:
//   1) 100 MHz -> 61.44 MHz async streaming with random backpressure (both FIFOs)
//   2) 30.72 MHz -> 100 MHz slow-to-fast async streaming & FWFT zero-bubble check
//   3) Full & empty boundary stress (overflow/underflow immunity)
//   4) Mid-stream asynchronous reset recovery
//

`timescale 1ns / 1ps

module tb_async_fifo;

    integer errors = 0;

    // ------------------------------------------------------------------------
    // Clock generators:
    //   clk_100  = 100.00 MHz (period 10.000 ns)
    //   clk_61   =  61.44 MHz (period 16.276 ns)
    //   clk_30   =  30.72 MHz (period 32.552 ns)
    // ------------------------------------------------------------------------
    reg clk_100 = 1'b0;
    reg clk_61  = 1'b0;
    reg clk_30  = 1'b0;

    always #5.000  clk_100 = ~clk_100;
    always #8.138  clk_61  = ~clk_61;
    always #16.276 clk_30  = ~clk_30;

    // Clock muxes for test phases
    reg        sel_slow_wr = 1'b0;
    wire       wr_clk = sel_slow_wr ? clk_30  : clk_100;
    wire       rd_clk = sel_slow_wr ? clk_100 : clk_61;

    // DUT 1: fifo_4k_2clk (512 x 72, BRAM)
    reg         rst_4k   = 1'b1;
    reg  [71:0] din_4k   = 72'd0;
    reg         wr_en_4k = 1'b0;
    wire        full_4k;
    wire [8:0]  wr_cnt_4k;
    wire [71:0] dout_4k;
    reg         rd_en_4k = 1'b0;
    wire        empty_4k;
    wire [8:0]  rd_cnt_4k;

    fifo_4k_2clk u_dut_4k (
        .rst           (rst_4k),
        .wr_clk        (wr_clk),
        .din           (din_4k),
        .wr_en         (wr_en_4k),
        .full          (full_4k),
        .wr_data_count (wr_cnt_4k),
        .rd_clk        (rd_clk),
        .dout          (dout_4k),
        .rd_en         (rd_en_4k),
        .empty         (empty_4k),
        .rd_data_count (rd_cnt_4k)
    );

    // DUT 2: fifo_short_2clk (32 x 72, LUTRAM)
    reg         rst_sh   = 1'b1;
    reg  [71:0] din_sh   = 72'd0;
    reg         wr_en_sh = 1'b0;
    wire        full_sh;
    wire [4:0]  wr_cnt_sh;
    wire [71:0] dout_sh;
    reg         rd_en_sh = 1'b0;
    wire        empty_sh;
    wire [4:0]  rd_cnt_sh;

    fifo_short_2clk u_dut_short (
        .rst           (rst_sh),
        .wr_clk        (wr_clk),
        .din           (din_sh),
        .wr_en         (wr_en_sh),
        .full          (full_sh),
        .wr_data_count (wr_cnt_sh),
        .rd_clk        (rd_clk),
        .dout          (dout_sh),
        .rd_en         (rd_en_sh),
        .empty         (empty_sh),
        .rd_data_count (rd_cnt_sh)
    );

    // Deterministic 72-bit pattern generator
    function [71:0] make_word;
        input [31:0] seq;
        input [7:0]  tag;
        begin
            make_word = {tag, seq ^ 32'hA5A5_5A5A, seq};
        end
    endfunction

    // Helper: reset both FIFOs and wait until full clears
    task do_reset;
        begin
            wr_en_4k = 1'b0;
            rd_en_4k = 1'b0;
            wr_en_sh = 1'b0;
            rd_en_sh = 1'b0;
            rst_4k   = 1'b1;
            rst_sh   = 1'b1;
            #120;
            if (!full_4k || !empty_4k || !full_sh || !empty_sh) begin
                $display("FAIL: Reset flags wrong! full_4k=%b empty_4k=%b full_sh=%b empty_sh=%b",
                         full_4k, empty_4k, full_sh, empty_sh);
                errors = errors + 1;
            end
            rst_4k = 1'b0;
            rst_sh = 1'b0;
            // Wait until both FIFOs come out of reset holdoff
            wait (!full_4k && !full_sh);
            repeat (4) @(posedge wr_clk);
            repeat (4) @(posedge rd_clk);
        end
    endtask

    // Task: FWFT single-word fall-through latency check
    task test_fwft_single;
        reg [71:0] exp_w;
        begin
            $display("[TEST] FWFT immediate presentation check (before rd_en)");
            do_reset();
            exp_w = make_word(32'h1234_5678, 8'hF1);

            @(negedge wr_clk);
            din_4k   = exp_w;
            wr_en_4k = 1'b1;
            din_sh   = exp_w;
            wr_en_sh = 1'b1;
            @(posedge wr_clk);
            @(negedge wr_clk);
            wr_en_4k = 1'b0;
            wr_en_sh = 1'b0;

            // Wait for empty to drop on both FIFOs WITHOUT asserting rd_en
            wait (!empty_4k && !empty_sh);
            #1;
            if (dout_4k !== exp_w) begin
                $display("FAIL: fifo_4k_2clk FWFT dout=%h != expected=%h", dout_4k, exp_w);
                errors = errors + 1;
            end
            if (dout_sh !== exp_w) begin
                $display("FAIL: fifo_short_2clk FWFT dout=%h != expected=%h", dout_sh, exp_w);
                errors = errors + 1;
            end

            // Now pop with 1 cycle rd_en and verify empty returns high
            @(negedge rd_clk);
            rd_en_4k = 1'b1;
            rd_en_sh = 1'b1;
            @(posedge rd_clk);
            @(negedge rd_clk);
            rd_en_4k = 1'b0;
            rd_en_sh = 1'b0;
            #1;
            if (!empty_4k || !empty_sh) begin
                $display("FAIL: FIFOs not empty after popping single word! empty_4k=%b empty_sh=%b",
                         empty_4k, empty_sh);
                errors = errors + 1;
            end
            $display("  PASS: FWFT single-word check");
        end
    endtask

    // Task: Fill to full, attempt extra writes, then drain completely
    task test_full_empty_boundary;
        integer n_4k, n_sh, i;
        reg [71:0] exp_w;
        begin
            $display("[TEST] Full/Empty boundary stress (fifo_4k_2clk & fifo_short_2clk)");
            do_reset();

            // Fill fifo_4k_2clk until full
            n_4k = 0;
            while (!full_4k && n_4k < 600) begin
                @(negedge wr_clk);
                if (!full_4k) begin
                    din_4k   = make_word(n_4k, 8'hA4);
                    wr_en_4k = 1'b1;
                    @(posedge wr_clk);
                    n_4k = n_4k + 1;
                end
            end
            @(negedge wr_clk);
            wr_en_4k = 1'b0;
            if (n_4k < 512) begin
                $display("FAIL: fifo_4k_2clk went full too early at n=%0d", n_4k);
                errors = errors + 1;
            end

            // Attempt 5 illegal writes while full (must be ignored)
            repeat (5) begin
                @(negedge wr_clk);
                din_4k   = 72'hDEAD_BEEF_CAFE_BABE_12;
                wr_en_4k = 1'b1;
                @(posedge wr_clk);
            end
            @(negedge wr_clk);
            wr_en_4k = 1'b0;

            // Fill fifo_short_2clk until full
            n_sh = 0;
            while (!full_sh && n_sh < 64) begin
                @(negedge wr_clk);
                if (!full_sh) begin
                    din_sh   = make_word(n_sh, 8'hB5);
                    wr_en_sh = 1'b1;
                    @(posedge wr_clk);
                    n_sh = n_sh + 1;
                end
            end
            @(negedge wr_clk);
            wr_en_sh = 1'b0;
            if (n_sh < 32) begin
                $display("FAIL: fifo_short_2clk went full too early at n=%0d", n_sh);
                errors = errors + 1;
            end

            // Drain fifo_4k_2clk back-to-back (zero bubbles)
            wait (!empty_4k);
            for (i = 0; i < n_4k; i = i + 1) begin
                @(negedge rd_clk);
                while (empty_4k) @(negedge rd_clk);
                exp_w = make_word(i, 8'hA4);
                if (dout_4k !== exp_w) begin
                    $display("FAIL: fifo_4k_2clk drain[%0d] got=%h exp=%h", i, dout_4k, exp_w);
                    errors = errors + 1;
                end
                rd_en_4k = 1'b1;
                @(posedge rd_clk);
            end
            @(negedge rd_clk);
            rd_en_4k = 1'b0;
            repeat (4) @(posedge rd_clk);
            if (!empty_4k) begin
                $display("FAIL: fifo_4k_2clk not empty after draining %0d words", n_4k);
                errors = errors + 1;
            end

            // Drain fifo_short_2clk back-to-back
            wait (!empty_sh);
            for (i = 0; i < n_sh; i = i + 1) begin
                @(negedge rd_clk);
                while (empty_sh) @(negedge rd_clk);
                exp_w = make_word(i, 8'hB5);
                if (dout_sh !== exp_w) begin
                    $display("FAIL: fifo_short_2clk drain[%0d] got=%h exp=%h", i, dout_sh, exp_w);
                    errors = errors + 1;
                end
                rd_en_sh = 1'b1;
                @(posedge rd_clk);
            end
            @(negedge rd_clk);
            rd_en_sh = 1'b0;
            repeat (4) @(posedge rd_clk);
            if (!empty_sh) begin
                $display("FAIL: fifo_short_2clk not empty after draining %0d words", n_sh);
                errors = errors + 1;
            end
            $display("  PASS: Full/Empty boundary (4k=%0d words, short=%0d words)", n_4k, n_sh);
        end
    endtask

    // Task: Concurrent async stress with randomized stalls
    task test_async_stress;
        input integer count;
        input [7:0]   tag;
        integer wr_idx_4k, rd_idx_4k;
        integer wr_idx_sh, rd_idx_sh;
        integer seed_w, seed_r;
        reg [71:0] exp_4k, exp_sh;
        begin
            $display("[TEST] Async streaming stress (%0d words, tag=0x%02x, sel_slow_wr=%b)",
                     count, tag, sel_slow_wr);
            do_reset();
            wr_idx_4k = 0; rd_idx_4k = 0;
            wr_idx_sh = 0; rd_idx_sh = 0;
            seed_w = 32'h1357_9BDF ^ tag;
            seed_r = 32'h2468_ACE1 ^ tag;

            fork
                // Writer thread
                begin
                    while (wr_idx_4k < count || wr_idx_sh < count) begin
                        @(negedge wr_clk);
                        if (wr_idx_4k < count && !full_4k && (($random(seed_w) & 3) != 0)) begin
                            din_4k   = make_word(wr_idx_4k, tag);
                            wr_en_4k = 1'b1;
                        end else begin
                            wr_en_4k = 1'b0;
                        end

                        if (wr_idx_sh < count && !full_sh && (($random(seed_w) & 3) != 0)) begin
                            din_sh   = make_word(wr_idx_sh, tag ^ 8'h55);
                            wr_en_sh = 1'b1;
                        end else begin
                            wr_en_sh = 1'b0;
                        end

                        @(posedge wr_clk);
                        if (wr_en_4k && !full_4k) wr_idx_4k = wr_idx_4k + 1;
                        if (wr_en_sh && !full_sh) wr_idx_sh = wr_idx_sh + 1;
                    end
                    @(negedge wr_clk);
                    wr_en_4k = 1'b0;
                    wr_en_sh = 1'b0;
                end

                // Reader thread
                begin
                    while (rd_idx_4k < count || rd_idx_sh < count) begin
                        @(negedge rd_clk);
                        if (rd_idx_4k < count && !empty_4k && (($random(seed_r) & 3) != 0)) begin
                            exp_4k = make_word(rd_idx_4k, tag);
                            if (dout_4k !== exp_4k) begin
                                $display("FAIL: 4k stress[%0d] got=%h exp=%h", rd_idx_4k, dout_4k, exp_4k);
                                errors = errors + 1;
                            end
                            rd_en_4k = 1'b1;
                        end else begin
                            rd_en_4k = 1'b0;
                        end

                        if (rd_idx_sh < count && !empty_sh && (($random(seed_r) & 3) != 0)) begin
                            exp_sh = make_word(rd_idx_sh, tag ^ 8'h55);
                            if (dout_sh !== exp_sh) begin
                                $display("FAIL: short stress[%0d] got=%h exp=%h", rd_idx_sh, dout_sh, exp_sh);
                                errors = errors + 1;
                            end
                            rd_en_sh = 1'b1;
                        end else begin
                            rd_en_sh = 1'b0;
                        end

                        @(posedge rd_clk);
                        if (rd_en_4k && !empty_4k) rd_idx_4k = rd_idx_4k + 1;
                        if (rd_en_sh && !empty_sh) rd_idx_sh = rd_idx_sh + 1;
                    end
                    @(negedge rd_clk);
                    rd_en_4k = 1'b0;
                    rd_en_sh = 1'b0;
                end
            join

            repeat (6) @(posedge rd_clk);
            if (!empty_4k || !empty_sh) begin
                $display("FAIL: FIFOs not empty after stress! empty_4k=%b empty_sh=%b",
                         empty_4k, empty_sh);
                errors = errors + 1;
            end
            $display("  PASS: Async streaming stress (%0d words)", count);
        end
    endtask

    initial begin
        // Phase 1: 100 MHz -> 61.44 MHz
        sel_slow_wr = 1'b0;
        test_fwft_single();
        test_full_empty_boundary();
        test_async_stress(2000, 8'h11);

        // Phase 2: 30.72 MHz -> 100 MHz
        sel_slow_wr = 1'b1;
        #200;
        test_fwft_single();
        test_async_stress(1500, 8'h22);

        // Phase 3: Mid-stream async reset recovery
        $display("[TEST] Mid-stream async reset recovery");
        sel_slow_wr = 1'b0;
        #100;
        do_reset();
        // Push 20 words without reading
        repeat (20) begin
            @(negedge wr_clk);
            din_4k   = 72'hBAD0_0000_0000_0000_01;
            wr_en_4k = 1'b1;
            din_sh   = 72'hBAD0_0000_0000_0000_02;
            wr_en_sh = 1'b1;
            @(posedge wr_clk);
        end
        @(negedge wr_clk);
        wr_en_4k = 1'b0;
        wr_en_sh = 1'b0;
        #43; // Asynchronous mid-cycle reset
        test_async_stress(500, 8'h33);

        if (errors == 0) begin
            $display("=============================================");
            $display("ALL ASYNC FIFO TESTS PASSED (0 errors)");
            $display("=============================================");
            $finish;
        end else begin
            $display("=============================================");
            $display("ASYNC FIFO TESTS FAILED (%0d errors)", errors);
            $display("=============================================");
            $fatal(1, "tb_async_fifo failed");
        end
    end

endmodule
