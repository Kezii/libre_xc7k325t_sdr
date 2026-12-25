`timescale 1ns/1ps
module tb_axi_fifo_short;
   reg clk = 0;
   always #5 clk = ~clk;

   reg reset = 1, clear = 0;
   reg [31:0] i_tdata = 0;
   reg i_tvalid = 0, o_tready = 0;
   wire i_tready, o_tvalid;
   wire [31:0] o_tdata;
   wire [5:0] space, occupied;

   axi_fifo_short #(.WIDTH(32)) dut (
      .clk(clk), .reset(reset), .clear(clear),
      .i_tdata(i_tdata), .i_tvalid(i_tvalid), .i_tready(i_tready),
      .o_tdata(o_tdata), .o_tvalid(o_tvalid), .o_tready(o_tready),
      .space(space), .occupied(occupied)
   );

   integer k, errors = 0;

   initial begin
      repeat (3) @(posedge clk);
      reset = 0;
      @(posedge clk);
      if (o_tvalid !== 1'b0 || i_tready !== 1'b1 || space !== 6'd32 || occupied !== 6'd0) begin
         $display("FAIL reset state"); errors = errors + 1;
      end

      // Fill all 32 entries
      for (k = 0; k < 32; k = k + 1) begin
         @(negedge clk);
         i_tdata  = 32'hA000_0000 + k;
         i_tvalid = 1'b1;
         o_tready = 1'b0;
         @(posedge clk);
      end
      @(negedge clk); i_tvalid = 1'b0;
      #1;
      if (i_tready !== 1'b0 || occupied !== 6'd32 || space !== 6'd0 || o_tdata !== 32'hA000_0000) begin
         $display("FAIL full state: rdy=%b occ=%0d sp=%0d d=%h", i_tready, occupied, space, o_tdata);
         errors = errors + 1;
      end

      // Drain 16, check FWFT order
      for (k = 0; k < 16; k = k + 1) begin
         #1;
         if (o_tvalid !== 1'b1 || o_tdata !== (32'hA000_0000 + k)) begin
            $display("FAIL drain[%0d]: v=%b d=%h", k, o_tvalid, o_tdata);
            errors = errors + 1;
         end
         @(negedge clk); o_tready = 1'b1;
         @(posedge clk);
      end

      // Simultaneous read+write for 64 cycles (steady occupancy = 16)
      for (k = 0; k < 64; k = k + 1) begin
         #1;
         if (o_tdata !== (32'hA000_0000 + 16 + k)) begin
            $display("FAIL simrw[%0d]: exp=%h got=%h", k, 32'hA000_0000 + 16 + k, o_tdata);
            errors = errors + 1;
         end
         @(negedge clk);
         i_tdata  = 32'hA000_0000 + 32 + k;
         i_tvalid = 1'b1;
         o_tready = 1'b1;
         @(posedge clk);
      end
      @(negedge clk); i_tvalid = 1'b0; o_tready = 1'b0;
      #1;
      if (occupied !== 6'd16 || space !== 6'd16) begin
         $display("FAIL post-simrw occ=%0d sp=%0d", occupied, space);
         errors = errors + 1;
      end

      // Test clear
      @(negedge clk); clear = 1'b1;
      @(posedge clk);
      @(negedge clk); clear = 1'b0;
      #1;
      if (o_tvalid !== 1'b0 || occupied !== 6'd0 || space !== 6'd32) begin
         $display("FAIL clear"); errors = errors + 1;
      end

      if (errors == 0)
         $display("PASS: tb_axi_fifo_short (0 errors — 32-word LUTRAM FWFT FIFO verified!)");
      else
         $display("FAIL: tb_axi_fifo_short (%0d errors)", errors);
      $finish;
   end
endmodule
