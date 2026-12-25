//
// Self-checking testbench for hbdec1 and hbdec2 (open_hbdec47)
// Tests:
//   1) Impulse response (even-phase center tap + odd-phase 24 symmetric even taps)
//   2) Bit-exact reference convolution against hb47.coe at 100% continuous rate (nd=1)
//      and multi-tone passband + stopband inputs (also writes logs for Python FFT check)
//   3) Sporadic nd spacing and ce gating
//   4) Cascaded hbdec1 -> hbdec2 (matching ddc_chain HB1_SCALE=18 wiring)
//   5) Runtime coefficient reload (hbdec1_reload_order & hbdec2_reload_order)
//

`timescale 1ns / 1ps

module tb_hbdec47;

    integer errors = 0;

    reg clk = 1'b0;
    always #7.8125 clk = ~clk; // 64 MHz

    // hbdec1 signals
    reg         sclr1    = 1'b1;
    reg         ce1      = 1'b1;
    reg         coef_ld1 = 1'b0;
    reg         coef_we1 = 1'b0;
    reg  [17:0] coef_d1  = 18'd0;
    wire        rfd1;
    reg         nd1      = 1'b0;
    reg  [23:0] din1_i   = 24'd0;
    reg  [23:0] din1_q   = 24'd0;
    wire        rdy1;
    wire        dv1;
    wire [46:0] dout1_i;
    wire [46:0] dout1_q;

    hbdec1 u_hbdec1 (
        .clk        (clk),
        .sclr       (sclr1),
        .ce         (ce1),
        .coef_ld    (coef_ld1),
        .coef_we    (coef_we1),
        .coef_din   (coef_d1),
        .rfd        (rfd1),
        .nd         (nd1),
        .din_1      (din1_i),
        .din_2      (din1_q),
        .rdy        (rdy1),
        .data_valid (dv1),
        .dout_1     (dout1_i),
        .dout_2     (dout1_q)
    );

    // hbdec2 signals (can be driven standalone or cascaded from hbdec1)
    reg         cascade_mode = 1'b0;
    reg         sclr2    = 1'b1;
    reg         ce2      = 1'b1;
    reg         coef_ld2 = 1'b0;
    reg         coef_we2 = 1'b0;
    reg  [17:0] coef_d2  = 18'd0;
    wire        rfd2;
    reg         nd2_drv  = 1'b0;
    reg  [23:0] din2_i_drv = 24'd0;
    reg  [23:0] din2_q_drv = 24'd0;

    wire        nd2    = cascade_mode ? dv1            : nd2_drv;
    wire [23:0] din2_i = cascade_mode ? dout1_i[41:18] : din2_i_drv;
    wire [23:0] din2_q = cascade_mode ? dout1_q[41:18] : din2_q_drv;

    wire        rdy2;
    wire        dv2;
    wire [46:0] dout2_i;
    wire [46:0] dout2_q;

    hbdec2 u_hbdec2 (
        .clk        (clk),
        .sclr       (sclr2),
        .ce         (ce2),
        .coef_ld    (coef_ld2),
        .coef_we    (coef_we2),
        .coef_din   (coef_d2),
        .rfd        (rfd2),
        .nd         (nd2),
        .din_1      (din2_i),
        .din_2      (din2_q),
        .rdy        (rdy2),
        .data_valid (dv2),
        .dout_1     (dout2_i),
        .dout_2     (dout2_q)
    );

    // Exact hb47.coe reference table
    reg signed [17:0] h_ref [0:46];
    integer idx;

    // Golden convolution shift registers
    reg signed [23:0] ref_hist_i [0:46];
    reg signed [23:0] ref_hist_q [0:46];
    reg signed [46:0] exp_q_i [0:15];
    reg signed [46:0] exp_q_q [0:15];
    integer q_wr, q_rd;
    reg     ref_phase;

    task init_default_coefs;
        begin
            for (idx = 0; idx < 47; idx = idx + 1) h_ref[idx] = 18'sd0;
            h_ref[0]  = -18'sd62;    h_ref[46] = -18'sd62;
            h_ref[2]  =  18'sd194;   h_ref[44] =  18'sd194;
            h_ref[4]  = -18'sd440;   h_ref[42] = -18'sd440;
            h_ref[6]  =  18'sd855;   h_ref[40] =  18'sd855;
            h_ref[8]  = -18'sd1505;  h_ref[38] = -18'sd1505;
            h_ref[10] =  18'sd2478;  h_ref[36] =  18'sd2478;
            h_ref[12] = -18'sd3900;  h_ref[34] = -18'sd3900;
            h_ref[14] =  18'sd5990;  h_ref[32] =  18'sd5990;
            h_ref[16] = -18'sd9187;  h_ref[30] = -18'sd9187;
            h_ref[18] =  18'sd14632; h_ref[28] =  18'sd14632;
            h_ref[20] = -18'sd26536; h_ref[26] = -18'sd26536;
            h_ref[22] =  18'sd83009; h_ref[24] =  18'sd83009;
            h_ref[23] =  18'sd131071;
        end
    endtask

    task clear_ref;
        begin
            for (idx = 0; idx < 47; idx = idx + 1) begin
                ref_hist_i[idx] = 24'sd0;
                ref_hist_q[idx] = 24'sd0;
            end
            q_wr      = 0;
            q_rd      = 0;
            ref_phase = 1'b0;
        end
    endtask

    task push_ref_sample;
        input signed [23:0] xi;
        input signed [23:0] xq;
        reg signed [63:0] acc_i, acc_q;
        integer k;
        begin
            for (k = 46; k > 0; k = k - 1) begin
                ref_hist_i[k] = ref_hist_i[k-1];
                ref_hist_q[k] = ref_hist_q[k-1];
            end
            ref_hist_i[0] = xi;
            ref_hist_q[0] = xq;

            if (ref_phase == 1'b1) begin
                acc_i = 64'sd0;
                acc_q = 64'sd0;
                for (k = 0; k < 47; k = k + 1) begin
                    acc_i = acc_i + ($signed(ref_hist_i[k]) * $signed(h_ref[k]));
                    acc_q = acc_q + ($signed(ref_hist_q[k]) * $signed(h_ref[k]));
                end
                exp_q_i[q_wr & 15] = acc_i[46:0];
                exp_q_q[q_wr & 15] = acc_q[46:0];
                q_wr = q_wr + 1;
            end
            ref_phase = ~ref_phase;
        end
    endtask

    // File handles for Python independent verification
    integer fd_in, fd_out1, fd_out2;

    // ------------------------------------------------------------------------
    // Test 1: Impulse response check on hbdec1 & hbdec2
    // ------------------------------------------------------------------------
    task test_impulse;
        integer n, out_cnt;
        reg signed [23:0] vi, vq;
        begin
            $display("[TEST 1] Impulse response (even-phase I=1 at n=0, odd-phase Q=1 at n=1)");
            init_default_coefs();
            clear_ref();
            cascade_mode = 1'b0;
            sclr1 = 1'b1; sclr2 = 1'b1;
            ce1 = 1'b1;   ce2 = 1'b1;
            nd1 = 1'b0;   nd2_drv = 1'b0;
            repeat (4) @(posedge clk);
            @(negedge clk);
            sclr1 = 1'b0; sclr2 = 1'b0;

            out_cnt = 0;
            for (n = 0; n < 80; n = n + 1) begin
                vi = (n == 0) ? 24'sd1 : 24'sd0;
                vq = (n == 1) ? 24'sd1 : 24'sd0;
                @(negedge clk);
                nd1        = 1'b1;
                din1_i     = vi;
                din1_q     = vq;
                nd2_drv    = 1'b1;
                din2_i_drv = vi;
                din2_q_drv = vq;
                push_ref_sample(vi, vq);
                @(posedge clk);
                #1;
                if (dv1) begin
                    if (dout1_i !== exp_q_i[q_rd & 15] || dout1_q !== exp_q_q[q_rd & 15]) begin
                        $display("FAIL: hbdec1 impulse[%0d] I got=%0d exp=%0d | Q got=%0d exp=%0d",
                                 out_cnt, $signed(dout1_i), $signed(exp_q_i[q_rd & 15]),
                                 $signed(dout1_q), $signed(exp_q_q[q_rd & 15]));
                        errors = errors + 1;
                    end
                    if (!dv2 || dout2_i !== dout1_i || dout2_q !== dout1_q) begin
                        $display("FAIL: hbdec2 mismatch vs hbdec1 at impulse[%0d]", out_cnt);
                        errors = errors + 1;
                    end
                    q_rd    = q_rd + 1;
                    out_cnt = out_cnt + 1;
                end
            end

            // Flush pipeline
            @(negedge clk);
            nd1 = 1'b0; nd2_drv = 1'b0;
            repeat (16) begin
                @(posedge clk);
                #1;
                if (dv1) begin
                    if (dout1_i !== exp_q_i[q_rd & 15] || dout1_q !== exp_q_q[q_rd & 15]) begin
                        $display("FAIL: hbdec1 flush impulse[%0d] I got=%0d exp=%0d | Q got=%0d exp=%0d",
                                 out_cnt, $signed(dout1_i), $signed(exp_q_i[q_rd & 15]),
                                 $signed(dout1_q), $signed(exp_q_q[q_rd & 15]));
                        errors = errors + 1;
                    end
                    q_rd    = q_rd + 1;
                    out_cnt = out_cnt + 1;
                end
            end
            if (out_cnt != 40 || q_rd != q_wr) begin
                $display("FAIL: impulse output count mismatch out_cnt=%0d q_wr=%0d q_rd=%0d",
                         out_cnt, q_wr, q_rd);
                errors = errors + 1;
            end
            $display("  PASS: Impulse response (%0d decimated outputs verified bit-exact)", out_cnt);
        end
    endtask

    // ------------------------------------------------------------------------
    // Test 2: Multi-tone + random signed 24-bit stream @ 100% nd=1 + dump for Python
    // ------------------------------------------------------------------------
    task test_multitone_and_dump;
        integer n, out_cnt1, out_cnt2, seed;
        real pi, t_pass, t_stop;
        integer si, sq;
        begin
            $display("[TEST 2] Multi-tone + full-scale signed stream & Python golden dump");
            init_default_coefs();
            clear_ref();
            cascade_mode = 1'b0;
            sclr1 = 1'b1; sclr2 = 1'b1;
            ce1 = 1'b1;   ce2 = 1'b1;
            nd1 = 1'b0;   nd2_drv = 1'b0;
            repeat (4) @(posedge clk);
            @(negedge clk);
            sclr1 = 1'b0; sclr2 = 1'b0;

            fd_in   = $fopen("/tmp/hbdec_in.txt", "w");
            fd_out1 = $fopen("/tmp/hbdec1_out.txt", "w");
            fd_out2 = $fopen("/tmp/hbdec2_out.txt", "w");

            pi       = 3.14159265358979323846;
            seed     = 32'hCAFE_1234;
            out_cnt1 = 0;
            out_cnt2 = 0;

            // 1024 input samples:
            //   I: Passband tone (0.10*Fs) + Stopband tone (0.40*Fs)
            //   Q: Full-range signed pseudo-random 24-bit values
            for (n = 0; n < 1024; n = n + 1) begin
                t_pass = $sin(2.0 * pi * 0.10 * n);
                t_stop = $sin(2.0 * pi * 0.40 * n);
                si = $rtoi(2000000.0 * t_pass + 2000000.0 * t_stop);
                sq = $signed($random(seed)) >>> 8; // full 24-bit signed range

                @(negedge clk);
                nd1        = 1'b1;
                din1_i     = si[23:0];
                din1_q     = sq[23:0];
                nd2_drv    = 1'b1;
                din2_i_drv = si[23:0];
                din2_q_drv = sq[23:0];
                $fwrite(fd_in, "%0d %0d\n", $signed(si[23:0]), $signed(sq[23:0]));
                push_ref_sample(si[23:0], sq[23:0]);

                @(posedge clk);
                #1;
                if (dv1) begin
                    $fwrite(fd_out1, "%0d %0d\n", $signed(dout1_i), $signed(dout1_q));
                    if (dout1_i !== exp_q_i[q_rd & 15] || dout1_q !== exp_q_q[q_rd & 15]) begin
                        $display("FAIL: hbdec1 stream[%0d] I got=%0d exp=%0d | Q got=%0d exp=%0d",
                                 out_cnt1, $signed(dout1_i), $signed(exp_q_i[q_rd & 15]),
                                 $signed(dout1_q), $signed(exp_q_q[q_rd & 15]));
                        errors = errors + 1;
                    end
                    q_rd     = q_rd + 1;
                    out_cnt1 = out_cnt1 + 1;
                end
                if (dv2) begin
                    $fwrite(fd_out2, "%0d %0d\n", $signed(dout2_i), $signed(dout2_q));
                    out_cnt2 = out_cnt2 + 1;
                end
            end

            // Flush pipeline
            @(negedge clk);
            nd1 = 1'b0; nd2_drv = 1'b0;
            repeat (16) begin
                @(posedge clk);
                #1;
                if (dv1) begin
                    $fwrite(fd_out1, "%0d %0d\n", $signed(dout1_i), $signed(dout1_q));
                    if (dout1_i !== exp_q_i[q_rd & 15] || dout1_q !== exp_q_q[q_rd & 15]) begin
                        $display("FAIL: hbdec1 flush[%0d]", out_cnt1);
                        errors = errors + 1;
                    end
                    q_rd     = q_rd + 1;
                    out_cnt1 = out_cnt1 + 1;
                end
                if (dv2) begin
                    $fwrite(fd_out2, "%0d %0d\n", $signed(dout2_i), $signed(dout2_q));
                    out_cnt2 = out_cnt2 + 1;
                end
            end

            $fclose(fd_in);
            $fclose(fd_out1);
            $fclose(fd_out2);

            if (out_cnt1 != 512 || out_cnt2 != 512) begin
                $display("FAIL: stream output counts wrong: out1=%0d out2=%0d", out_cnt1, out_cnt2);
                errors = errors + 1;
            end
            $display("  PASS: Multi-tone + PRBS stream (%0d outputs verified bit-exact)", out_cnt1);
        end
    endtask

    // ------------------------------------------------------------------------
    // Test 3: Sporadic nd spacing + ce gating + cascade hbdec1 -> hbdec2
    // ------------------------------------------------------------------------
    task test_sporadic_and_cascade;
        integer n, cyc, out1, out2;
        reg signed [23:0] vi, vq;
        begin
            $display("[TEST 3] Sporadic nd + ce freeze + cascade hbdec1 -> hbdec2");
            init_default_coefs();
            clear_ref();
            cascade_mode = 1'b1;
            sclr1 = 1'b1; sclr2 = 1'b1;
            ce1 = 1'b1;   ce2 = 1'b1;
            nd1 = 1'b0;
            repeat (4) @(posedge clk);
            @(negedge clk);
            sclr1 = 1'b0; sclr2 = 1'b0;

            out1 = 0; out2 = 0;
            n = 0;
            for (cyc = 0; cyc < 500; cyc = cyc + 1) begin
                @(negedge clk);
                // Freeze ce for 5 cycles in the middle to verify state hold
                if (cyc >= 150 && cyc < 155) begin
                    ce1 = 1'b0;
                    ce2 = 1'b0;
                    nd1 = 1'b1; // must be ignored while ce=0!
                end else begin
                    ce1 = 1'b1;
                    ce2 = 1'b1;
                    if ((cyc % 3 == 0) && n < 128) begin
                        vi = (n * 1000) - 50000;
                        vq = -vi;
                        nd1    = 1'b1;
                        din1_i = vi;
                        din1_q = vq;
                        push_ref_sample(vi, vq);
                        n = n + 1;
                    end else begin
                        nd1 = 1'b0;
                    end
                end
                @(posedge clk);
                #1;
                if (ce1 && dv1) begin
                    if (dout1_i !== exp_q_i[q_rd & 15] || dout1_q !== exp_q_q[q_rd & 15]) begin
                        $display("FAIL: sporadic hbdec1[%0d] I got=%0d exp=%0d",
                                 out1, $signed(dout1_i), $signed(exp_q_i[q_rd & 15]));
                        errors = errors + 1;
                    end
                    q_rd = q_rd + 1;
                    out1 = out1 + 1;
                end
                if (ce2 && dv2) begin
                    out2 = out2 + 1;
                end
            end

            if (out1 != 64 || out2 != 32) begin
                $display("FAIL: cascade counts wrong: out1=%0d (exp 64), out2=%0d (exp 32)", out1, out2);
                errors = errors + 1;
            end
            $display("  PASS: Sporadic nd + ce gating + cascade (128 -> %0d -> %0d)", out1, out2);
        end
    endtask

    // ------------------------------------------------------------------------
    // Test 4: Runtime coefficient reload (hbdec1 & hbdec2 reload order)
    // ------------------------------------------------------------------------
    task test_coef_reload;
        integer i, n, out_cnt;
        reg signed [17:0] custom_pair [0:12];
        reg signed [17:0] seq1 [0:12];
        reg signed [17:0] seq2 [0:12];
        begin
            $display("[TEST 4] Runtime coefficient reload (hbdec1 & hbdec2 reload orders)");
            cascade_mode = 1'b0;
            sclr1 = 1'b1; sclr2 = 1'b1;
            ce1 = 1'b1;   ce2 = 1'b1;
            nd1 = 1'b0;   nd2_drv = 1'b0;
            repeat (4) @(posedge clk);
            @(negedge clk);
            sclr1 = 1'b0; sclr2 = 1'b0;

            // Define custom distinct coefficients for every pair so any order mistake fails immediately!
            for (i = 0; i < 12; i = i + 1) custom_pair[i] = (i + 1) * 100;
            custom_pair[12] = 18'sd77777; // center tap

            // Update reference h_ref
            for (i = 0; i < 47; i = i + 1) h_ref[i] = 18'sd0;
            for (i = 0; i < 12; i = i + 1) begin
                h_ref[2*i]      = custom_pair[i];
                h_ref[46 - 2*i] = custom_pair[i];
            end
            h_ref[23] = custom_pair[12];

            // hbdec1_reload_order: 20,22,16,18,12,14,8,10,4,6,0,2,23
            seq1[0]=custom_pair[10]; seq1[1]=custom_pair[11];
            seq1[2]=custom_pair[8];  seq1[3]=custom_pair[9];
            seq1[4]=custom_pair[6];  seq1[5]=custom_pair[7];
            seq1[6]=custom_pair[4];  seq1[7]=custom_pair[5];
            seq1[8]=custom_pair[2];  seq1[9]=custom_pair[3];
            seq1[10]=custom_pair[0]; seq1[11]=custom_pair[1];
            seq1[12]=custom_pair[12];

            // hbdec2_reload_order: 16,18,20,22,8,10,12,14,0,2,4,6,23
            seq2[0]=custom_pair[8];  seq2[1]=custom_pair[9];
            seq2[2]=custom_pair[10]; seq2[3]=custom_pair[11];
            seq2[4]=custom_pair[4];  seq2[5]=custom_pair[5];
            seq2[6]=custom_pair[6];  seq2[7]=custom_pair[7];
            seq2[8]=custom_pair[0];  seq2[9]=custom_pair[1];
            seq2[10]=custom_pair[2]; seq2[11]=custom_pair[3];
            seq2[12]=custom_pair[12];

            // Pulse coef_ld then stream 13 coefficients via coef_we
            @(negedge clk);
            coef_ld1 = 1'b1; coef_ld2 = 1'b1;
            coef_we1 = 1'b0; coef_we2 = 1'b0;
            @(posedge clk);
            for (i = 0; i < 13; i = i + 1) begin
                @(negedge clk);
                coef_ld1 = 1'b0; coef_ld2 = 1'b0;
                coef_we1 = 1'b1; coef_we2 = 1'b1;
                coef_d1  = seq1[i];
                coef_d2  = seq2[i];
                @(posedge clk);
            end
            @(negedge clk);
            coef_we1 = 1'b0; coef_we2 = 1'b0;
            @(posedge clk);

            // Now run impulse on both hbdec1 and hbdec2 and verify bit-exact match
            clear_ref();
            out_cnt = 0;
            for (n = 0; n < 64; n = n + 1) begin
                @(negedge clk);
                nd1        = 1'b1;
                din1_i     = (n == 0) ? 24'sd1 : 24'sd0;
                din1_q     = (n == 1) ? 24'sd1 : 24'sd0;
                nd2_drv    = 1'b1;
                din2_i_drv = din1_i;
                din2_q_drv = din1_q;
                push_ref_sample(din1_i, din1_q);
                @(posedge clk);
                #1;
                if (dv1) begin
                    if (dout1_i !== exp_q_i[q_rd & 15] || dout1_q !== exp_q_q[q_rd & 15] ||
                        dout2_i !== exp_q_i[q_rd & 15] || dout2_q !== exp_q_q[q_rd & 15]) begin
                        $display("FAIL: reload[%0d] hb1=(%0d,%0d) hb2=(%0d,%0d) exp=(%0d,%0d)",
                                 out_cnt, $signed(dout1_i), $signed(dout1_q),
                                 $signed(dout2_i), $signed(dout2_q),
                                 $signed(exp_q_i[q_rd & 15]), $signed(exp_q_q[q_rd & 15]));
                        errors = errors + 1;
                    end
                    q_rd    = q_rd + 1;
                    out_cnt = out_cnt + 1;
                end
            end
            @(negedge clk);
            nd1 = 1'b0; nd2_drv = 1'b0;
            repeat (16) begin
                @(posedge clk);
                #1;
                if (dv1) begin
                    if (dout1_i !== exp_q_i[q_rd & 15] || dout1_q !== exp_q_q[q_rd & 15] ||
                        dout2_i !== exp_q_i[q_rd & 15] || dout2_q !== exp_q_q[q_rd & 15]) begin
                        $display("FAIL: reload flush[%0d]", out_cnt);
                        errors = errors + 1;
                    end
                    q_rd    = q_rd + 1;
                    out_cnt = out_cnt + 1;
                end
            end
            $display("  PASS: Runtime coefficient reload (%0d outputs verified bit-exact)", out_cnt);
        end
    endtask

    initial begin
        test_impulse();
        test_multitone_and_dump();
        test_sporadic_and_cascade();
        test_coef_reload();

        if (errors == 0) begin
            $display("=============================================");
            $display("ALL HBDEC47 TESTS PASSED (0 errors)");
            $display("=============================================");
            $finish;
        end else begin
            $display("=============================================");
            $display("HBDEC47 TESTS FAILED (%0d errors)", errors);
            $display("=============================================");
            $fatal(1, "tb_hbdec47 failed");
        end
    end

endmodule
