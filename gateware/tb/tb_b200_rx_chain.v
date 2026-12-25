`timescale 1ns/1ps
module tb_b200_rx_chain;
   reg bus_clk = 0, radio_clk = 0;
   always #5 bus_clk = ~bus_clk;         // 100 MHz
   always #31.25 radio_clk = ~radio_clk; // 16 MHz

   reg bus_rst = 1, radio_rst = 1;

   reg [63:0] ctrl_tdata = 0;
   reg ctrl_tlast = 0, ctrl_tvalid = 0;
   wire ctrl_tready;

   wire [63:0] resp_tdata, rx_tdata;
   wire resp_tlast, resp_tvalid, rx_tlast, rx_tvalid;

   wire [31:0] tx0;
   reg [31:0] rx0 = 32'h1234_5678;

   radio_legacy dut (
      .radio_clk(radio_clk), .radio_rst(radio_rst),
      .rx(rx0), .tx(tx0), .pps(1'b0), .time_sync(1'b0),
      .fe_gpio_in(32'd0), .fe_gpio_out(), .fe_gpio_ddr(),
      .fp_gpio_in(10'd0), .fp_gpio_out(), .fp_gpio_ddr(),
      .bus_clk(bus_clk), .bus_rst(bus_rst),
      .tx_tdata(64'd0), .tx_tlast(1'b0), .tx_tvalid(1'b0), .tx_tready(),
      .rx_tdata(rx_tdata), .rx_tlast(rx_tlast), .rx_tvalid(rx_tvalid), .rx_tready(1'b1),
      .ctrl_tdata(ctrl_tdata), .ctrl_tlast(ctrl_tlast), .ctrl_tvalid(ctrl_tvalid), .ctrl_tready(ctrl_tready),
      .resp_tdata(resp_tdata), .resp_tlast(resp_tlast), .resp_tvalid(resp_tvalid), .resp_tready(1'b1),
      .debug()
   );

   task send_ctrl_reg(input [7:0] addr, input [31:0] data);
      begin
         // CHDR settings write: 2x 64-bit words (hdr + {24'b0, addr, data})
         // Header: pkt_type=2'b10 (cmd), has_time=0, eob=0, seq=0, len=16, sid=0x0000_0000
         @(negedge bus_clk);
         ctrl_tdata  = {16'h8000, 16'd16, 32'h0000_0000};
         ctrl_tlast  = 1'b0;
         ctrl_tvalid = 1'b1;
         @(posedge bus_clk);
         while (!ctrl_tready) @(posedge bus_clk);
         @(negedge bus_clk);
         ctrl_tdata  = {24'd0, addr, data};
         ctrl_tlast  = 1'b1;
         ctrl_tvalid = 1'b1;
         @(posedge bus_clk);
         while (!ctrl_tready) @(posedge bus_clk);
         @(negedge bus_clk);
         ctrl_tvalid = 1'b0;
         ctrl_tlast  = 1'b0;
         repeat (10) @(posedge bus_clk);
      end
   endtask

   integer rx_words = 0, resp_words = 0;
   always @(posedge bus_clk) begin
      if (!bus_rst && rx_tvalid) begin
         rx_words <= rx_words + 1;
         if (rx_words < 5)
            $display("T=%0t RX_OUT[%0d] last=%b data=%h", $time, rx_words, rx_tlast, rx_tdata);
      end
      if (!bus_rst && resp_tvalid) begin
         resp_words <= resp_words + 1;
         if (resp_words < 5)
            $display("T=%0t RESP_OUT[%0d] last=%b data=%h", $time, resp_words, resp_tlast, resp_tdata);
      end
   end

   initial begin
      repeat (20) @(posedge bus_clk);
      bus_rst = 0;
      repeat (10) @(posedge radio_clk);
      radio_rst = 0;
      repeat (20) @(posedge radio_clk);

      // Program DDC decim = 1 (SR_RX_DSP + 2 = 144 + 2 = 146, rate = 1)
      send_ctrl_reg(8'd146, 32'd1);
      // Program RX max pkt len (SR_RX_CTRL_MAXLEN = 100 -> 16 samples)
      send_ctrl_reg(8'd100, 32'd16);
      // Issue RX stream command: SR_RX_CTRL_COMMAND = 96 -> {now=1, chain=0, reload=0, stop=0, num_samps=32}
      send_ctrl_reg(8'd96, {4'b1000, 28'd32});
      // Also write time_hi=97, time_lo=98 (triggers command push in new_rx_control!)
      send_ctrl_reg(8'd97, 32'd0);
      send_ctrl_reg(8'd98, 32'd0);

      repeat (200) @(posedge radio_clk);
      $display("STATUS: run_rx=%b strobe_rx=%b rx_tvalid_i=%b rx_tready_i=%b prefc_v=%b prefc_r=%b rx_tvalid_r=%b rx_tready_r=%b rx_tvalid_int=%b rx_tvalid=%b",
         dut.run_rx, dut.strobe_rx, dut.rx_tvalid_i, dut.rx_tready_i,
         dut.rx_prefc_tvalid_r, dut.rx_prefc_tready_r,
         dut.rx_tvalid_r, dut.rx_tready_r, dut.rx_tvalid_int, rx_tvalid);
      $display("COUNTS: rx_words=%0d resp_words=%0d", rx_words, resp_words);
      $finish;
   end
endmodule
