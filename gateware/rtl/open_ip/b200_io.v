//
// Clean-room open-source replacement for b200_io (AD9361 CMOS DDR I/O interface)
// Target: OpenSourceSDRLab B210 Kintex-7 (XC7K325T-2FBG676I) with openXC7 + Yosys
//
// openXC7 Kintex-7 Constraint:
//   BUFR does not exist in chipdb-xc7k325t.bin. Replaced BUFR(BYPASS) + BUFR(DIV2) +
//   BUFGMUX with parallel IBUF -> BUFG (rx_clk_bufg) + BUFGCE (radio_clk) driven by
//   a toggle flip-flop div2_en clocked on rx_clk_bufg with CE = mimo_sync ? div2_en : 1'b1.
//
// Phase Alignment (MIMO 2R2T):
//   - BUFGCE passes rx_clk_ibuf rising edges when div2_en == 1 (sampled just before edge).
//   - On those edges (div2_en == 1), radio_clk has a rising edge:
//       * Downstream radio_clk logic captures rx_i0/q0/i1/q1 and launches new tx_i0/q0/i1/q1.
//   - On the alternate rx_clk_bufg edges (div2_en == 0, no radio_clk edge):
//       * RX updates all 4 outputs (rx_i0, rx_q0, rx_i1, rx_q1) coherently from the
//         completed 2-channel frame buffer (giving a full rx_clk cycle setup/hold margin
//         across rx_clk_bufg -> radio_clk and eliminating any Ch0/Ch1 sample skew).
//       * TX captures tx_i0/q0/i1/q1 launched by radio_clk (giving a full rx_clk cycle
//         setup/hold margin across radio_clk -> rx_clk_bufg), drives Ch0 with tx_frame=1,
//         and drives held Ch1 with tx_frame=0 on the following edge (div2_en == 1).
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module b200_io (
    input  wire        areset,
    input  wire        mimo,
    // Baseband sample interface
    output wire        radio_clk,
    output wire        radio_rst,
    output reg  [11:0] rx_i0,
    output reg  [11:0] rx_q0,
    output reg  [11:0] rx_i1,
    output reg  [11:0] rx_q1,
    output reg         rx_stb,
    input  wire [11:0] tx_i0,
    input  wire [11:0] tx_q0,
    input  wire [11:0] tx_i1,
    input  wire [11:0] tx_q1,
    output reg         tx_stb,
    // AD9361 interface
    input  wire        rx_clk,
    input  wire        rx_frame,
    input  wire [11:0] rx_data,
    output wire        tx_clk,
    output wire        tx_frame,
    output wire [11:0] tx_data
);

    // ------------------------------------------------------------------------
    // Clocking: IBUF -> parallel BUFG (rx_clk_bufg) + BUFGCE (radio_clk)
    // ------------------------------------------------------------------------
    wire rx_clk_ibuf;
    wire rx_clk_bufg;

    IBUF u_ibuf_rx_clk (
        .I (rx_clk),
        .O (rx_clk_ibuf)
    );

    BUFG u_bufg_rx_clk (
        .I (rx_clk_ibuf),
        .O (rx_clk_bufg)
    );

    // Synchronize asynchronous reset to rx_clk_bufg (3-stage async-assert, sync-deassert)
    (* ASYNC_REG = "TRUE" *) reg [2:0] rx_rst_sync = 3'b111;
    always @(posedge rx_clk_bufg or posedge areset) begin
        if (areset)
            rx_rst_sync <= 3'b111;
        else
            rx_rst_sync <= {rx_rst_sync[1:0], 1'b0};
    end
    wire rx_rst = rx_rst_sync[2];

    // Synchronize mimo control to rx_clk_bufg (clears to 0 on reset so radio_clk always runs)
    (* ASYNC_REG = "TRUE" *) reg [1:0] mimo_sync_pipe = 2'b00;
    always @(posedge rx_clk_bufg or posedge rx_rst) begin
        if (rx_rst)
            mimo_sync_pipe <= 2'b00;
        else
            mimo_sync_pipe <= {mimo_sync_pipe[0], mimo};
    end
    wire mimo_sync = mimo_sync_pipe[1];

    // Divide-by-2 clock enable toggle flip-flop in rx_clk_bufg domain
    reg div2_en = 1'b1;
    always @(posedge rx_clk_bufg or posedge rx_rst) begin
        if (rx_rst)
            div2_en <= 1'b1;
        else if (mimo_sync)
            div2_en <= ~div2_en;
        else
            div2_en <= 1'b1;
    end

    wire radio_clk_ce = mimo_sync ? div2_en : 1'b1;

    BUFGCE u_bufgce_radio_clk (
        .I  (rx_clk_ibuf),
        .CE (radio_clk_ce),
        .O  (radio_clk)
    );

    // Synchronize asynchronous reset to radio_clk (3-stage async-assert, sync-deassert)
    (* ASYNC_REG = "TRUE" *) reg [2:0] radio_rst_sync = 3'b111;
    always @(posedge radio_clk or posedge areset) begin
        if (areset)
            radio_rst_sync <= 3'b111;
        else
            radio_rst_sync <= {radio_rst_sync[1:0], 1'b0};
    end
    assign radio_rst = radio_rst_sync[2];

    // ------------------------------------------------------------------------
    // RX Capture Interface (IDDR SAME_EDGE clocked by rx_clk_bufg)
    // ------------------------------------------------------------------------
    wire [11:0] rx_i, rx_q;
    genvar n;
    generate
        for (n = 0; n < 12; n = n + 1) begin : gen_rx_iddr
            IDDR #(
                .DDR_CLK_EDGE ("SAME_EDGE"),
                .INIT_Q1      (1'b0),
                .INIT_Q2      (1'b0),
                .SRTYPE       ("SYNC")
            ) u_iddr_data (
                .C  (rx_clk_bufg),
                .CE (1'b1),
                .R  (1'b0),
                .S  (1'b0),
                .D  (rx_data[n]),
                .Q1 (rx_q[n]),
                .Q2 (rx_i[n])
            );
        end
    endgenerate

    wire rx_frame_rising, rx_frame_falling;
    IDDR #(
        .DDR_CLK_EDGE ("SAME_EDGE"),
        .INIT_Q1      (1'b0),
        .INIT_Q2      (1'b0),
        .SRTYPE       ("SYNC")
    ) u_iddr_frame (
        .C  (rx_clk_bufg),
        .CE (1'b1),
        .R  (1'b0),
        .S  (1'b0),
        .D  (rx_frame),
        .Q1 (rx_frame_rising),
        .Q2 (rx_frame_falling)
    );

    // Coherent 2R MIMO frame assembly & rx_clk_bufg -> radio_clk alignment:
    //   1) When rx_frame_rising==1, store Ch0 (rx_i0_hold, rx_q0_hold).
    //   2) When rx_frame_rising==0, commit complete (Ch0, Ch1) frame to rx_*_full.
    //   3) When div2_en==0 (half-cycle between radio_clk rising edges), transfer
    //      rx_*_full to output ports (rx_i0, rx_q0, rx_i1, rx_q1).
    reg [11:0] rx_i0_hold, rx_q0_hold;
    reg [11:0] rx_i0_full, rx_q0_full, rx_i1_full, rx_q1_full;

    always @(posedge rx_clk_bufg or posedge rx_rst) begin
        if (rx_rst) begin
            rx_i0_hold <= 12'd0;
            rx_q0_hold <= 12'd0;
            rx_i0_full <= 12'd0;
            rx_q0_full <= 12'd0;
            rx_i1_full <= 12'd0;
            rx_q1_full <= 12'd0;
            rx_i0      <= 12'd0;
            rx_q0      <= 12'd0;
            rx_i1      <= 12'd0;
            rx_q1      <= 12'd0;
            rx_stb     <= 1'b0;
        end else begin
            if (mimo_sync) begin
                if (rx_frame_rising) begin
                    rx_i0_hold <= rx_i;
                    rx_q0_hold <= rx_q;
                end else begin
                    rx_i0_full <= rx_i0_hold;
                    rx_q0_full <= rx_q0_hold;
                    rx_i1_full <= rx_i;
                    rx_q1_full <= rx_q;
                end

                // Transfer coherent 4-word sample on the rx_clk_bufg edge where
                // radio_clk is NOT rising (div2_en == 0) for full-cycle timing margin.
                if (!div2_en) begin
                    rx_i0  <= rx_i0_full;
                    rx_q0  <= rx_q0_full;
                    rx_i1  <= rx_i1_full;
                    rx_q1  <= rx_q1_full;
                    rx_stb <= 1'b1;
                end else begin
                    rx_stb <= 1'b0;
                end
            end else begin
                rx_i0  <= rx_i;
                rx_q0  <= rx_q;
                rx_i1  <= rx_i;
                rx_q1  <= rx_q;
                rx_stb <= 1'b1;
            end
        end
    end

    // ------------------------------------------------------------------------
    // TX Output Interface (ODDR SAME_EDGE clocked by rx_clk_bufg)
    // ------------------------------------------------------------------------
    reg [11:0] tx_i, tx_q;
    reg [11:0] tx_i1_hold, tx_q1_hold;
    reg        tx_frame_int = 1'b1;

    generate
        for (n = 0; n < 12; n = n + 1) begin : gen_tx_oddr
            ODDR #(
                .DDR_CLK_EDGE ("SAME_EDGE"),
                .INIT         (1'b0),
                .SRTYPE       ("SYNC")
            ) u_oddr_data (
                .C  (rx_clk_bufg),
                .CE (1'b1),
                .R  (1'b0),
                .S  (1'b0),
                .D1 (tx_i[n]),
                .D2 (tx_q[n]),
                .Q  (tx_data[n])
            );
        end
    endgenerate

    ODDR #(
        .DDR_CLK_EDGE ("SAME_EDGE"),
        .INIT         (1'b0),
        .SRTYPE       ("SYNC")
    ) u_oddr_frame (
        .C  (rx_clk_bufg),
        .CE (1'b1),
        .R  (1'b0),
        .S  (1'b0),
        // SISO: TX frame HIGH on rising edge (I), LOW on falling edge (Q)
        // MIMO: TX frame HIGH for full cycle on Ch0 (I0,Q0), LOW for full cycle on Ch1 (I1,Q1)
        .D1 (tx_frame_int),
        .D2 (tx_frame_int & mimo_sync),
        .Q  (tx_frame)
    );

    ODDR #(
        .DDR_CLK_EDGE ("SAME_EDGE"),
        .INIT         (1'b0),
        .SRTYPE       ("SYNC")
    ) u_oddr_clk (
        .C  (rx_clk_bufg),
        .CE (1'b1),
        .R  (1'b0),
        .S  (1'b0),
        .D1 (1'b1),
        .D2 (1'b0),
        .Q  (tx_clk)
    );

    always @(posedge rx_clk_bufg or posedge rx_rst) begin
        if (rx_rst) begin
            tx_stb       <= 1'b0;
            tx_frame_int <= 1'b1;
            tx_i         <= 12'd0;
            tx_q         <= 12'd0;
            tx_i1_hold   <= 12'd0;
            tx_q1_hold   <= 12'd0;
        end else begin
            if (mimo_sync) begin
                // Capture new (tx_i0, tx_q0, tx_i1, tx_q1) on div2_en == 0 (one full
                // rx_clk_bufg cycle after radio_clk launched them).
                if (!div2_en) begin
                    tx_stb       <= 1'b1;
                    tx_frame_int <= 1'b1;
                    tx_i         <= tx_i0;
                    tx_q         <= tx_q0;
                    tx_i1_hold   <= tx_i1;
                    tx_q1_hold   <= tx_q1;
                end else begin
                    tx_stb       <= 1'b0;
                    tx_frame_int <= 1'b0;
                    tx_i         <= tx_i1_hold;
                    tx_q         <= tx_q1_hold;
                end
            end else begin
                tx_stb       <= 1'b1;
                tx_frame_int <= 1'b1;
                if ({tx_i0, tx_q0} != 24'd0) begin
                    tx_i <= tx_i0;
                    tx_q <= tx_q0;
                end else begin
                    tx_i <= tx_i1;
                    tx_q <= tx_q1;
                end
            end
        end
    end

endmodule
