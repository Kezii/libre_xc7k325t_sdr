`timescale 1ns/1ps

// Self-checking testbench for sc12 packed mode (stock UHD & SoapySDR wirefmt=sc12):
//   Stage 1: chdr_16sc_to_12sc (RX pack, with 12'h7FF saturation fix + latch fix)
//   Stage 2: chdr_12sc_to_16sc (TX unpack, with in_exline reset fix)
// Verifies:
//   - Exact 25% over-the-wire bandwidth reduction (3 bytes/sample vs 4 bytes/sample)
//   - 100% lossless bit-exact round-trip for 12-bit AD9361 samples
//   - Full +2047 (12'h7FF) / -2048 (12'h800) saturation on BOTH even AND odd samples
module tb_sc12_pack;
   reg clk = 1'b0;
   always #5 clk = ~clk;

   reg reset = 1'b1;

   // Stage 1: RX packer (16sc -> 12sc)
   reg [63:0] p_i_tdata = 64'd0;
   reg p_i_tlast = 1'b0, p_i_tvalid = 1'b0;
   wire p_i_tready;
   wire [63:0] p_o_tdata;
   wire p_o_tlast, p_o_tvalid;

   chdr_16sc_to_12sc #(.BASE(0)) u_pack (
      .clk(clk), .reset(reset),
      .set_data(32'd0), .set_stb(1'b0), .set_addr(8'd0),
      .i_tdata(p_i_tdata), .i_tlast(p_i_tlast), .i_tvalid(p_i_tvalid), .i_tready(p_i_tready),
      .o_tdata(p_o_tdata), .o_tlast(p_o_tlast), .o_tvalid(p_o_tvalid), .o_tready(1'b1),
      .debug()
   );

   // Stage 2: TX unpacker (12sc -> 16sc)
   reg [63:0] u_i_tdata = 64'd0;
   reg u_i_tlast = 1'b0, u_i_tvalid = 1'b0;
   wire u_i_tready;
   wire [63:0] u_o_tdata;
   wire u_o_tlast, u_o_tvalid;

   chdr_12sc_to_16sc #(.BASE(0)) u_unpack (
      .clk(clk), .reset(reset),
      .set_data(32'd0), .set_stb(1'b0), .set_addr(8'd0),
      .i_tdata(u_i_tdata), .i_tlast(u_i_tlast), .i_tvalid(u_i_tvalid), .i_tready(u_i_tready),
      .o_tdata(u_o_tdata), .o_tlast(u_o_tlast), .o_tvalid(u_o_tvalid), .o_tready(1'b1),
      .debug()
   );

   reg [63:0] tx_words [0:63];
   reg [63:0] wire_words [0:63];
   reg        wire_last [0:63];
   reg [63:0] rx_words [0:63];
   integer wire_cnt, rx_cnt, errors = 0;

   always @(posedge clk) begin
      if (!reset && p_o_tvalid) begin
         wire_words[wire_cnt] <= p_o_tdata;
         wire_last[wire_cnt]  <= p_o_tlast;
         wire_cnt             <= wire_cnt + 1;
      end
      if (!reset && u_o_tvalid) begin
         rx_words[rx_cnt] <= u_o_tdata;
         rx_cnt           <= rx_cnt + 1;
      end
   end

   task run_packet(input integer num_sample_words);
      integer k, expected_wire_bytes, expected_wire_words;
      reg [15:0] pkt_bytes, q0, i0, q1, i1;
      reg [63:0] exp_w;
      begin
         wire_cnt = 0;
         rx_cnt   = 0;
         pkt_bytes = 16'd8 + num_sample_words * 16'd8;
         expected_wire_bytes = 8 + ((num_sample_words * 8) * 3) / 4;
         expected_wire_words = 1 + ((num_sample_words * 3 + 3) / 4);

         tx_words[0] = {16'h0001, pkt_bytes, 32'h0000_0010};
         // Word 1: exact 12-bit extremes (+2047/-2048) on BOTH even and odd samples
         tx_words[1] = {12'h7FF, 4'h0, 12'h800, 4'h0, 12'h7FF, 4'h0, 12'h7FF, 4'h0};
         // Word 2: 16-bit positive overflow (0x7FFF -> 12'h7FF on BOTH even and odd!)
         tx_words[2] = {16'h7FFF, 16'h8000, 16'h7FFF, 16'h7FFF};
         for (k = 3; k <= num_sample_words; k = k + 1) begin
            q0 = {k[11:0] ^ 12'hA55, 4'h0};
            i0 = {(~k[11:0]) ^ 12'h3C3, 4'h0};
            q1 = {(k[11:0] * 12'd7) ^ 12'h5A5, 4'h0};
            i1 = {(k[11:0] * 12'd13) ^ 12'h123, 4'h0};
            tx_words[k] = {q0, i0, q1, i1};
         end

         // Feed Stage 1 (RX sc16 -> sc12)
         for (k = 0; k <= num_sample_words; k = k + 1) begin
            @(negedge clk);
            p_i_tdata  = tx_words[k];
            p_i_tlast  = (k == num_sample_words);
            p_i_tvalid = 1'b1;
            @(posedge clk);
         end
         @(negedge clk);
         p_i_tvalid = 1'b0;
         p_i_tlast  = 1'b0;
         repeat (4) @(posedge clk);

         if (wire_cnt != expected_wire_words) begin
            $display("FAIL[%0d]: wire_cnt=%0d expected=%0d", num_sample_words, wire_cnt, expected_wire_words);
            errors = errors + 1;
         end
         if (wire_words[0][47:32] !== expected_wire_bytes[15:0]) begin
            $display("FAIL[%0d]: wire hdr bytes=%0d expected=%0d", num_sample_words, wire_words[0][47:32], expected_wire_bytes);
            errors = errors + 1;
         end

         // Feed Stage 2 (TX sc12 -> sc16)
         for (k = 0; k < wire_cnt; k = k + 1) begin
            @(negedge clk);
            u_i_tdata  = wire_words[k];
            u_i_tlast  = wire_last[k];
            u_i_tvalid = 1'b1;
            @(posedge clk);
            while (!u_i_tready) @(posedge clk);
         end
         @(negedge clk);
         u_i_tvalid = 1'b0;
         u_i_tlast  = 1'b0;
         repeat (6) @(posedge clk);

         if (rx_cnt != num_sample_words + 1) begin
            $display("FAIL[%0d]: rx_cnt=%0d expected=%0d", num_sample_words, rx_cnt, num_sample_words + 1);
            errors = errors + 1;
         end else begin
            if (rx_words[0] !== tx_words[0]) begin
               $display("FAIL[%0d] hdr: exp=%h got=%h", num_sample_words, tx_words[0], rx_words[0]);
               errors = errors + 1;
            end
            if (rx_words[1] !== tx_words[1]) begin
               $display("FAIL[%0d] word1: exp=%h got=%h", num_sample_words, tx_words[1], rx_words[1]);
               errors = errors + 1;
            end
            exp_w = {12'h7FF, 4'h0, 12'h800, 4'h0, 12'h7FF, 4'h0, 12'h7FF, 4'h0};
            if (rx_words[2] !== exp_w) begin
               $display("FAIL[%0d] word2 (0x7FFF sat): exp=%h got=%h", num_sample_words, exp_w, rx_words[2]);
               errors = errors + 1;
            end
            for (k = 3; k <= num_sample_words; k = k + 1) begin
               if (rx_words[k] !== tx_words[k]) begin
                  $display("FAIL[%0d] word%0d: exp=%h got=%h", num_sample_words, k, tx_words[k], rx_words[k]);
                  errors = errors + 1;
               end
            end
         end
      end
   endtask

   initial begin
      repeat (5) @(posedge clk);
      reset = 1'b0;
      repeat (2) @(posedge clk);

      // Test all 4 mod-4 packet lengths (8, 9, 10, 11 sample words)
      run_packet(8);
      run_packet(9);
      run_packet(10);
      run_packet(11);

      if (errors == 0)
         $display("PASS: tb_sc12_pack (0 errors — all 4 mod-4 lengths, 25%% wire reduction, bit-exact 12-bit round-trip & 0x7FF saturation verified!)");
      else
         $display("FAIL: tb_sc12_pack (%0d errors)", errors);
      $finish;
   end
endmodule
