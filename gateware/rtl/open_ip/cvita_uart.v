//
// Copyright 2013 Ettus Research LLC
// Copyright 2018 Ettus Research, a National Instruments Company
// Copyright 2026 libre_xc7k325t_sdr contributors
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//
// Compressed VITA (CHDR) UART interface with automatic baud-rate detection
// for onboard GNSS receivers (e.g. u-blox MAX-M10S @ 9600/38400/115200 bps)
// while remaining 100% compatible with Ettus Jackson Labs GPSDOs @ 115200 bps.
//
// UHD's `b200_uart` always programs `clkdiv = round(100e6 / 115200) = 868`.
// Under `ENABLE_GNSS_UART`, we passively measure the minimum pulse width on
// `rxd` (independent of `rxd_enable`) so the baud divider locks automatically
// onto the receiver's first NMEA burst even before UHD opens the device:
//   - min pulse < 1500 cycles (@ 100 MHz): 115200 bps -> host `clkdiv` (868)
//   - min pulse 1500..5000 cycles:          38400 bps -> 2604
//   - min pulse 5000..15000 cycles:          9600 bps -> 10417 (u-blox default)

module cvita_uart
#(
    parameter SIZE = 0
)
(
    //clocking interface
    input clk, input rst,

    //uart interface
    input rxd, output txd,

    //chdr fifo input
    input [63:0] i_tdata,
    input i_tlast,
    input i_tvalid,
    output i_tready,

    //chdr fifo output
    output [63:0] o_tdata,
    output o_tlast,
    output o_tvalid,
    input o_tready
);

    reg [31:0] sid;

    // Host-programmed baud clock divider (from UHD CHDR context packets)
    reg [15:0] clkdiv;

    // Hold rx in disable until a tx event (matching stock Ettus behavior)
    reg rxd_enable;

`ifdef ENABLE_GNSS_UART
    // ==================================================================
    // Passive RXD auto-baud detector (runs continuously after FPGA boot)
    // ==================================================================
    reg        ab_rxd_d1, ab_rxd_d2, ab_rxd_d3;
    reg [15:0] ab_pulse_cnt;
    reg [15:0] ab_min_pulse;
    reg        ab_locked;
    reg [3:0]  ab_edge_cnt;

    wire ab_edge = (ab_rxd_d2 != ab_rxd_d3);

    always @(posedge clk) begin
        if (rst) begin
            ab_rxd_d1    <= 1'b1;
            ab_rxd_d2    <= 1'b1;
            ab_rxd_d3    <= 1'b1;
            ab_pulse_cnt <= 16'd0;
            ab_min_pulse <= 16'hFFFF;
            ab_locked    <= 1'b0;
            ab_edge_cnt  <= 4'd0;
        end else begin
            ab_rxd_d1 <= rxd;
            ab_rxd_d2 <= ab_rxd_d1;
            ab_rxd_d3 <= ab_rxd_d2;

            if (ab_edge) begin
                // Valid 1-bit pulse widths at 100 MHz:
                //   115200 bps = 868, 38400 bps = 2604, 9600 bps = 10417
                // Ignore glitches (< 400 cycles) and long inter-byte idle (> 15000 cycles)
                if (ab_pulse_cnt >= 16'd400 && ab_pulse_cnt <= 16'd15000) begin
                    if (ab_pulse_cnt < ab_min_pulse)
                        ab_min_pulse <= ab_pulse_cnt;
                    if (ab_edge_cnt == 4'd7)
                        ab_locked <= 1'b1;
                    else
                        ab_edge_cnt <= ab_edge_cnt + 4'd1;
                end
                ab_pulse_cnt <= 16'd1;
            end else if (ab_pulse_cnt != 16'hFFFF) begin
                ab_pulse_cnt <= ab_pulse_cnt + 16'd1;
            end
        end
    end

    // Classify detected bit period into standard GNSS/GPSDO dividers @ 100 MHz
    wire [15:0] active_clkdiv =
        !ab_locked                     ? clkdiv    :
        (ab_min_pulse < 16'd1500)      ? clkdiv    : // 115200 bps (use UHD's exact clkdiv)
        (ab_min_pulse < 16'd5000)      ? 16'd2604  : // 38400 bps
                                         16'd10417;  // 9600 bps (u-blox MAX-M10S default)
`else
    wire [15:0] active_clkdiv = clkdiv;
`endif

    //==================================================================
    //== RXD capture and packet generation interface
    //==================================================================
    wire [7:0] rx_char;
    wire fifo_empty;
    wire fifo_read;
    reg [11:0] seqnum;
    wire pgen_trigger;
    wire pgen_done;

    //rx uart capture
    simple_uart_rx #(.SIZE(SIZE)) simple_uart_rx
    (
        .clk(clk), .rst(rst | ~rxd_enable),
        .fifo_out(rx_char), .fifo_read(fifo_read), .fifo_level(), .fifo_empty(fifo_empty),
        .clkdiv(active_clkdiv), .rx(rxd)
    );

    //packet generation - holds rx character
    context_packet_gen context_packet_gen
    (
        .clk(clk), .reset(rst), .clear(1'b0),
        .trigger(pgen_trigger),
        .seqnum(seqnum),
        .sid({sid[15:0], sid[31:16]}),
        .body({56'b0, rx_char}),
        .vita_time(64'b0),

        .done(pgen_done),
        .o_tdata(o_tdata), .o_tlast(o_tlast), .o_tvalid(o_tvalid), .o_tready(o_tready)
    );

    //state machine to manage pgen and rx uart
    reg [1:0] rxd_state;
    localparam RXD_STATE_RECV_CHAR = 0;
    localparam RXD_STATE_PGEN_TRIG = 1;
    localparam RXD_STATE_WAIT_DONE = 2;
    localparam RXD_STATE_READ_FIFO = 3;

    always @(posedge clk) begin
        if (rst) begin
            seqnum <= 12'b0;
            rxd_state <= RXD_STATE_RECV_CHAR;
        end
        else case (rxd_state)

        RXD_STATE_RECV_CHAR: begin
            if (!fifo_empty && rxd_enable) rxd_state <= RXD_STATE_PGEN_TRIG;
        end

        RXD_STATE_PGEN_TRIG: begin
            rxd_state <= RXD_STATE_WAIT_DONE;
        end

        RXD_STATE_WAIT_DONE: begin
            if (pgen_done) rxd_state <= RXD_STATE_READ_FIFO;
        end

        RXD_STATE_READ_FIFO: begin
            rxd_state <= RXD_STATE_RECV_CHAR;
            seqnum <= seqnum + 1'b1;
        end

        endcase //rxd_state
    end

    assign fifo_read = (rxd_state == RXD_STATE_READ_FIFO) || (!rxd_enable);
    assign pgen_trigger = (rxd_state == RXD_STATE_PGEN_TRIG);

    //==================================================================
    //== TXD generation and packet control interface
    //==================================================================
    wire [7:0] tx_char;
    wire fifo_write;
    wire fifo_full;

    simple_uart_tx #(.SIZE(SIZE)) simple_uart_tx
    (
        .clk(clk), .rst(rst),
        .fifo_in(tx_char), .fifo_write(fifo_write), .fifo_level(), .fifo_full(fifo_full),
        .clkdiv(active_clkdiv), .baudclk(), .tx(txd)
    );

    //state machine to manage control and tx uart
    reg [1:0] txd_state;
    localparam TXD_STATE_RECV_CHDR = 0;
    localparam TXD_STATE_RECV_TIME = 1;
    localparam TXD_STATE_RECV_BODY = 2;
    localparam TXD_STATE_DROP_FIFO = 3;

    always @(posedge clk) begin
        if (rst) begin
            txd_state <= TXD_STATE_RECV_CHDR;
            rxd_enable <= 1'b0;
            clkdiv <= 16'd868;
            sid <= 32'd0;
        end
        else if (i_tvalid && i_tready) case (txd_state)

        TXD_STATE_RECV_CHDR: begin
            txd_state <= (i_tdata[61])? TXD_STATE_RECV_TIME : TXD_STATE_RECV_BODY;
            sid <= i_tdata[31:0];
        end

        TXD_STATE_RECV_TIME: begin
            txd_state <= TXD_STATE_RECV_BODY;
        end

        TXD_STATE_RECV_BODY: begin
            txd_state <= (i_tlast)? TXD_STATE_RECV_CHDR : TXD_STATE_DROP_FIFO;
            clkdiv <= i_tdata[47:32];
            rxd_enable <= 1'b1;
        end

        TXD_STATE_DROP_FIFO: begin
            if (i_tlast) txd_state <= TXD_STATE_RECV_CHDR;
        end

        endcase //txd_state
    end

    assign tx_char = i_tdata[7:0];
    assign fifo_write = (txd_state == TXD_STATE_RECV_BODY) && i_tvalid && i_tready;
    assign i_tready = !fifo_full;

endmodule // cvita_uart
