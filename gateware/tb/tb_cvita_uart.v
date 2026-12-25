`timescale 1ns/1ps

// Self-checking testbench for cvita_uart auto-baud GNSS support (9600 / 38400 / 115200 bps)
module tb_cvita_uart;
    reg clk = 0;
    always #5 clk = ~clk; // 100 MHz

    reg        rst = 1;
    reg        rxd = 1;
    wire       txd;
    reg [63:0] i_tdata = 0;
    reg        i_tlast = 0;
    reg        i_tvalid = 0;
    wire       i_tready;
    wire [63:0] o_tdata;
    wire        o_tlast;
    wire        o_tvalid;
    reg         o_tready = 1;

    cvita_uart #(.SIZE(5)) dut (
        .clk(clk), .rst(rst),
        .rxd(rxd), .txd(txd),
        .i_tdata(i_tdata), .i_tlast(i_tlast), .i_tvalid(i_tvalid), .i_tready(i_tready),
        .o_tdata(o_tdata), .o_tlast(o_tlast), .o_tvalid(o_tvalid), .o_tready(o_tready)
    );

    integer rx_idx;
    reg [7:0] rx_buf [0:31];
    reg       rx_is_body;

    always @(posedge clk) begin
        if (rst) begin
            rx_idx <= 0;
            rx_is_body <= 0;
        end else if (o_tvalid && o_tready && o_tlast) begin
            rx_buf[rx_idx] <= o_tdata[7:0];
            rx_idx <= rx_idx + 1;
        end
    end

    task send_uart_byte;
        input [7:0] b;
        input integer bit_cycles;
        integer k;
        begin
            // Start bit
            rxd = 1'b0;
            repeat (bit_cycles) @(posedge clk);
            // 8 data bits LSB first
            for (k = 0; k < 8; k = k + 1) begin
                rxd = b[k];
                repeat (bit_cycles) @(posedge clk);
            end
            // Stop bit
            rxd = 1'b1;
            repeat (bit_cycles) @(posedge clk);
        end
    endtask

    task send_host_chdr_char;
        input [7:0] ch;
        input [15:0] host_div;
        begin
            @(posedge clk);
            i_tdata  <= {16'h4000, 16'd16, 32'h0000_0001}; // CHDR context, no time
            i_tlast  <= 1'b0;
            i_tvalid <= 1'b1;
            while (!i_tready) @(posedge clk);
            @(posedge clk);
            i_tdata  <= {16'd0, host_div, 24'd0, ch};
            i_tlast  <= 1'b1;
            i_tvalid <= 1'b1;
            while (!i_tready) @(posedge clk);
            @(posedge clk);
            i_tvalid <= 1'b0;
            i_tlast  <= 1'b0;
        end
    endtask

    integer errors;

    task test_baud;
        input integer bit_cycles;
        input integer expected_div;
        begin
            rst = 1;
            rxd = 1;
            repeat (20) @(posedge clk);
            rst = 0;
            repeat (20) @(posedge clk);

            // 1. GNSS module emits NMEA prefix BEFORE UHD opens UART (auto-baud locks passively)
            send_uart_byte("$", bit_cycles);
            send_uart_byte("G", bit_cycles);
            send_uart_byte("N", bit_cycles);

            // 2. UHD opens UART sending '*' with hardcoded 115200 bps clkdiv=868
            send_host_chdr_char("*", 16'd868);
            repeat (50) @(posedge clk);

            if (dut.active_clkdiv !== expected_div[15:0]) begin
                $display("FAIL: bit_cycles=%0d expected active_clkdiv=%0d got %0d",
                         bit_cycles, expected_div, dut.active_clkdiv);
                errors = errors + 1;
            end

            // 3. GNSS module emits "$GNRMC\n" and verify every received CHDR UART character
            send_uart_byte("$", bit_cycles);
            send_uart_byte("G", bit_cycles);
            send_uart_byte("N", bit_cycles);
            send_uart_byte("R", bit_cycles);
            send_uart_byte("M", bit_cycles);
            send_uart_byte("C", bit_cycles);
            send_uart_byte(8'h0A, bit_cycles);
            repeat (200) @(posedge clk);

            if (rx_idx != 7 ||
                rx_buf[0] != "$" || rx_buf[1] != "G" || rx_buf[2] != "N" ||
                rx_buf[3] != "R" || rx_buf[4] != "M" || rx_buf[5] != "C" || rx_buf[6] != 8'h0A) begin
                $display("FAIL: bit_cycles=%0d rx_idx=%0d got %c%c%c%c%c%c",
                         bit_cycles, rx_idx, rx_buf[0], rx_buf[1], rx_buf[2], rx_buf[3], rx_buf[4], rx_buf[5]);
                errors = errors + 1;
            end else begin
                $display("  PASS: bit_cycles=%0d (active_clkdiv=%0d) -> decoded \"$GNRMC\\n\" bit-exact",
                         bit_cycles, dut.active_clkdiv);
            end
        end
    endtask

    initial begin
        errors = 0;
        test_baud(10417, 10417); // 9600 bps (u-blox MAX-M10S default)
        test_baud(2604,  2604);  // 38400 bps
        test_baud(868,   868);   // 115200 bps (Ettus Jackson Labs GPSDO)

        if (errors == 0) begin
            $display("PASS: tb_cvita_uart (0 errors — 9600/38400/115200 auto-baud verified!)");
        end else begin
            $display("FAIL: tb_cvita_uart (%0d errors)", errors);
            $fatal;
        end
        $finish;
    end
endmodule
