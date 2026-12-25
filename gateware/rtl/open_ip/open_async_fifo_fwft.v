//
// Clean-room open-source dual-clock asynchronous FWFT FIFO
// Target: Xilinx 7-series (Kintex-7) with openXC7 + Yosys
//
// Features:
//   - Gray-code pointer crossing with 2-FF synchronizers in both directions
//   - Safe async-assert / sync-deassert reset synchronizers on both clock domains
//   - Write-side reset holdoff until read-side reset has deasserted (prevents
//     fast-write / slow-read reset race; full=1 during reset)
//   - Zero-bubble First-Word-Fall-Through (FWFT) output stage with 1 word/clk
//     sustained throughput
//   - Clean BRAM (USE_BRAM=1) or Distributed LUTRAM (USE_BRAM=0) inference in Yosys
//
// SPDX-License-Identifier: LGPL-3.0-or-later
//

`timescale 1ns / 1ps

module open_async_fifo_fwft #(
    parameter WIDTH     = 72,
    parameter ADDR_BITS = 9,
    parameter USE_BRAM  = 1
) (
    input  wire                 rst,
    input  wire                 wr_clk,
    input  wire [WIDTH-1:0]     din,
    input  wire                 wr_en,
    output wire                 full,
    output wire [ADDR_BITS-1:0] wr_data_count,
    input  wire                 rd_clk,
    output wire [WIDTH-1:0]     dout,
    input  wire                 rd_en,
    output wire                 empty,
    output wire [ADDR_BITS-1:0] rd_data_count
);

    localparam DEPTH = (1 << ADDR_BITS);

    // ------------------------------------------------------------------------
    // Reset synchronization (async assert, sync deassert in both domains)
    // ------------------------------------------------------------------------
    (* ASYNC_REG = "TRUE" *) reg [2:0] wr_rst_pipe = 3'b111;
    always @(posedge wr_clk or posedge rst) begin
        if (rst)
            wr_rst_pipe <= 3'b111;
        else
            wr_rst_pipe <= {wr_rst_pipe[1:0], 1'b0};
    end
    wire wr_rst = wr_rst_pipe[2];

    (* ASYNC_REG = "TRUE" *) reg [2:0] rd_rst_pipe = 3'b111;
    always @(posedge rd_clk or posedge rst) begin
        if (rst)
            rd_rst_pipe <= 3'b111;
        else
            rd_rst_pipe <= {rd_rst_pipe[1:0], 1'b0};
    end
    wire rd_rst = rd_rst_pipe[2];

    // Hold write side in full/blocked state until rd_rst has deasserted in rd_clk domain
    (* ASYNC_REG = "TRUE" *) reg [1:0] rd_rst_in_wr_pipe = 2'b11;
    always @(posedge wr_clk or posedge rst) begin
        if (rst)
            rd_rst_in_wr_pipe <= 2'b11;
        else
            rd_rst_in_wr_pipe <= {rd_rst_in_wr_pipe[0], rd_rst};
    end
    wire wr_rst_busy = wr_rst | rd_rst_in_wr_pipe[1];

    // ------------------------------------------------------------------------
    // Gray <-> Binary conversion helper functions
    // ------------------------------------------------------------------------
    function [ADDR_BITS:0] bin2gray;
        input [ADDR_BITS:0] b;
        begin
            bin2gray = (b >> 1) ^ b;
        end
    endfunction

    function [ADDR_BITS:0] gray2bin;
        input [ADDR_BITS:0] g;
        integer k;
        begin
            gray2bin[ADDR_BITS] = g[ADDR_BITS];
            for (k = ADDR_BITS - 1; k >= 0; k = k - 1) begin
                gray2bin[k] = gray2bin[k + 1] ^ g[k];
            end
        end
    endfunction

    // ------------------------------------------------------------------------
    // Write clock domain pointers & full logic
    // ------------------------------------------------------------------------
    reg [ADDR_BITS:0] wr_bin  = {(ADDR_BITS+1){1'b0}};
    reg [ADDR_BITS:0] wr_gray = {(ADDR_BITS+1){1'b0}};
    reg               full_reg = 1'b1;

    // 2-FF synchronizer: rd_gray -> wr_clk domain
    reg [ADDR_BITS:0] rd_gray = {(ADDR_BITS+1){1'b0}};
    (* ASYNC_REG = "TRUE" *) reg [ADDR_BITS:0] rd_gray_sync1 = {(ADDR_BITS+1){1'b0}};
    (* ASYNC_REG = "TRUE" *) reg [ADDR_BITS:0] rd_gray_sync2 = {(ADDR_BITS+1){1'b0}};

    always @(posedge wr_clk or posedge wr_rst) begin
        if (wr_rst) begin
            rd_gray_sync1 <= {(ADDR_BITS+1){1'b0}};
            rd_gray_sync2 <= {(ADDR_BITS+1){1'b0}};
        end else begin
            rd_gray_sync1 <= rd_gray;
            rd_gray_sync2 <= rd_gray_sync1;
        end
    end

    assign full = full_reg | wr_rst_busy;
    wire wr_fire = wr_en & ~full;

    wire [ADDR_BITS:0] wr_bin_next  = wr_bin + {{ADDR_BITS{1'b0}}, wr_fire};
    wire [ADDR_BITS:0] wr_gray_next = bin2gray(wr_bin_next);
    wire full_next = (wr_gray_next == {~rd_gray_sync2[ADDR_BITS:ADDR_BITS-1],
                                        rd_gray_sync2[ADDR_BITS-2:0]});

    always @(posedge wr_clk or posedge wr_rst) begin
        if (wr_rst) begin
            wr_bin   <= {(ADDR_BITS+1){1'b0}};
            wr_gray  <= {(ADDR_BITS+1){1'b0}};
            full_reg <= 1'b1;
        end else begin
            wr_bin   <= wr_bin_next;
            wr_gray  <= wr_gray_next;
            full_reg <= full_next;
        end
    end

    wire [ADDR_BITS:0] rd_bin_in_wr = gray2bin(rd_gray_sync2);
    wire [ADDR_BITS:0] wr_diff      = wr_bin - rd_bin_in_wr;
    assign wr_data_count = wr_diff[ADDR_BITS] ? {ADDR_BITS{1'b1}} : wr_diff[ADDR_BITS-1:0];

    // ------------------------------------------------------------------------
    // Read clock domain pointers & zero-bubble FWFT prefetch control
    // ------------------------------------------------------------------------
    reg [ADDR_BITS:0] rd_bin = {(ADDR_BITS+1){1'b0}};
    reg               dout_valid = 1'b0;

    // 2-FF synchronizer: wr_gray -> rd_clk domain
    (* ASYNC_REG = "TRUE" *) reg [ADDR_BITS:0] wr_gray_sync1 = {(ADDR_BITS+1){1'b0}};
    (* ASYNC_REG = "TRUE" *) reg [ADDR_BITS:0] wr_gray_sync2 = {(ADDR_BITS+1){1'b0}};

    always @(posedge rd_clk or posedge rd_rst) begin
        if (rd_rst) begin
            wr_gray_sync1 <= {(ADDR_BITS+1){1'b0}};
            wr_gray_sync2 <= {(ADDR_BITS+1){1'b0}};
        end else begin
            wr_gray_sync1 <= wr_gray;
            wr_gray_sync2 <= wr_gray_sync1;
        end
    end

    wire core_empty = (rd_gray == wr_gray_sync2);
    wire mem_rd_en  = (~rd_rst) & (~core_empty) & (~dout_valid | rd_en);

    wire [ADDR_BITS:0] rd_bin_next  = rd_bin + {{ADDR_BITS{1'b0}}, mem_rd_en};
    wire [ADDR_BITS:0] rd_gray_next = bin2gray(rd_bin_next);

    always @(posedge rd_clk or posedge rd_rst) begin
        if (rd_rst) begin
            rd_bin     <= {(ADDR_BITS+1){1'b0}};
            rd_gray    <= {(ADDR_BITS+1){1'b0}};
            dout_valid <= 1'b0;
        end else begin
            rd_bin  <= rd_bin_next;
            rd_gray <= rd_gray_next;
            if (mem_rd_en)
                dout_valid <= 1'b1;
            else if (rd_en)
                dout_valid <= 1'b0;
        end
    end

    assign empty = ~dout_valid;

    wire [ADDR_BITS:0] wr_bin_in_rd = gray2bin(wr_gray_sync2);
    wire [ADDR_BITS:0] rd_diff      = (wr_bin_in_rd - rd_bin) + {{ADDR_BITS{1'b0}}, dout_valid};
    assign rd_data_count = rd_diff[ADDR_BITS] ? {ADDR_BITS{1'b1}} : rd_diff[ADDR_BITS-1:0];

    // ------------------------------------------------------------------------
    // Dual-port memory array (BRAM or Distributed LUTRAM)
    // ------------------------------------------------------------------------
    wire [ADDR_BITS-1:0] wr_addr = wr_bin[ADDR_BITS-1:0];
    wire [ADDR_BITS-1:0] rd_addr = rd_bin[ADDR_BITS-1:0];

    reg [WIDTH-1:0] mem_dout = {WIDTH{1'b0}};

    generate
        if (USE_BRAM != 0) begin : gen_bram
            (* ram_style = "block" *)
            reg [WIDTH-1:0] mem [0:DEPTH-1];

            always @(posedge wr_clk) begin
                if (wr_fire)
                    mem[wr_addr] <= din;
            end

            always @(posedge rd_clk) begin
                if (mem_rd_en)
                    mem_dout <= mem[rd_addr];
            end
        end else begin : gen_lutram
            (* ram_style = "distributed" *)
            reg [WIDTH-1:0] mem [0:DEPTH-1];

            always @(posedge wr_clk) begin
                if (wr_fire)
                    mem[wr_addr] <= din;
            end

            wire [WIDTH-1:0] mem_rd_data = mem[rd_addr];
            always @(posedge rd_clk) begin
                if (mem_rd_en)
                    mem_dout <= mem_rd_data;
            end
        end
    endgenerate

    assign dout = dout_valid ? mem_dout : {WIDTH{1'b0}};

endmodule
