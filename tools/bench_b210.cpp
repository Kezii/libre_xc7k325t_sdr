#include <uhd/usrp/multi_usrp.hpp>
#include <uhd/utils/thread.hpp>
#include <atomic>
#include <chrono>
#include <cmath>
#include <complex>
#include <cstdint>
#include <iomanip>
#include <iostream>
#include <string>
#include <thread>
#include <vector>

struct BenchStats {
    std::atomic<uint64_t> rx_samps{0};
    std::atomic<uint64_t> rx_overruns{0};
    std::atomic<uint64_t> rx_seq_errors{0};
    std::atomic<uint64_t> rx_timeouts{0};
    std::atomic<uint64_t> rx_other_errors{0};
    std::atomic<uint64_t> rx_ts_gaps{0};
    std::atomic<uint64_t> tx_samps{0};
    std::atomic<uint64_t> tx_underruns{0};
    std::atomic<uint64_t> tx_seq_errors{0};
    std::atomic<uint64_t> tx_late{0};
};

int main(int argc, char** argv) {
    std::string args = "type=b200";
    std::string mode = "rx"; // rx, tx, duplex
    std::string otw  = "sc16";
    double rate      = 30.72e6;
    double duration  = 4.0;
    size_t nch       = 1;

    for (int i = 1; i < argc; ++i) {
        std::string a = argv[i];
        if (a == "--args" && i + 1 < argc) args = argv[++i];
        else if (a == "--mode" && i + 1 < argc) mode = argv[++i];
        else if (a == "--otw" && i + 1 < argc) otw = argv[++i];
        else if (a == "--rate" && i + 1 < argc) rate = std::stod(argv[++i]);
        else if (a == "--duration" && i + 1 < argc) duration = std::stod(argv[++i]);
        else if (a == "--channels" && i + 1 < argc) nch = std::stoul(argv[++i]);
    }

    bool do_rx = (mode == "rx" || mode == "duplex");
    bool do_tx = (mode == "tx" || mode == "duplex");

    auto usrp = uhd::usrp::multi_usrp::make(args);

    // Master clock rate = sample rate (decim=1/interp=1 for clean max-bandwidth testing)
    double mcr = (nch == 2) ? std::min(rate, 30.72e6) : std::min(rate, 61.44e6);
    usrp->set_master_clock_rate(mcr);

    std::vector<size_t> chans;
    for (size_t c = 0; c < nch; ++c) {
        chans.push_back(c);
        if (do_rx) {
            usrp->set_rx_rate(rate, c);
            usrp->set_rx_gain(0.0, c);
        }
        if (do_tx) {
            usrp->set_tx_rate(rate, c);
            usrp->set_tx_gain(0.0, c);
        }
    }

    double actual_rate = do_rx ? usrp->get_rx_rate(0) : usrp->get_tx_rate(0);
    uhd::rx_streamer::sptr rx_stream;
    uhd::tx_streamer::sptr tx_stream;

    if (do_rx) {
        uhd::stream_args_t sa("sc16", otw);
        sa.channels = chans;
        rx_stream = usrp->get_rx_stream(sa);
    }
    if (do_tx) {
        uhd::stream_args_t sa("sc16", otw);
        sa.channels = chans;
        tx_stream = usrp->get_tx_stream(sa);
    }

    BenchStats st;
    std::atomic<bool> stop{false};
    auto start_time = usrp->get_time_now() + uhd::time_spec_t(0.15);

    std::thread rx_thr, tx_thr, async_thr;

    if (do_rx) {
        rx_thr = std::thread([&]() {
            const size_t spb = rx_stream->get_max_num_samps() * 4;
            std::vector<std::vector<std::complex<int16_t>>> buffs(
                nch, std::vector<std::complex<int16_t>>(spb));
            std::vector<void*> ptrs;
            for (auto& b : buffs) ptrs.push_back(b.data());

            uhd::stream_cmd_t cmd(uhd::stream_cmd_t::STREAM_MODE_START_CONTINUOUS);
            cmd.stream_now = false;
            cmd.time_spec  = start_time;
            rx_stream->issue_stream_cmd(cmd);

            uhd::rx_metadata_t md;
            bool have_ts = false;
            int64_t expected_ticks = 0;
            const double tick_rate = actual_rate;

            while (!stop.load(std::memory_order_relaxed)) {
                size_t n = rx_stream->recv(ptrs, spb, md, 0.25);
                if (md.error_code == uhd::rx_metadata_t::ERROR_CODE_OVERFLOW) {
                    st.rx_overruns.fetch_add(1, std::memory_order_relaxed);
                    if (md.out_of_sequence) st.rx_seq_errors.fetch_add(1, std::memory_order_relaxed);
                    have_ts = false;
                    continue;
                } else if (md.error_code == uhd::rx_metadata_t::ERROR_CODE_TIMEOUT) {
                    if (!stop.load()) st.rx_timeouts.fetch_add(1, std::memory_order_relaxed);
                    have_ts = false;
                    continue;
                } else if (md.error_code != uhd::rx_metadata_t::ERROR_CODE_NONE) {
                    st.rx_other_errors.fetch_add(1, std::memory_order_relaxed);
                    have_ts = false;
                    continue;
                }
                if (n > 0) {
                    st.rx_samps.fetch_add(n, std::memory_order_relaxed);
                    if (md.has_time_spec) {
                        int64_t cur_ticks = md.time_spec.to_ticks(tick_rate);
                        if (have_ts && std::llabs(cur_ticks - expected_ticks) > 1) {
                            st.rx_ts_gaps.fetch_add(1, std::memory_order_relaxed);
                        }
                        expected_ticks = cur_ticks + static_cast<int64_t>(n);
                        have_ts = true;
                    }
                }
            }
            rx_stream->issue_stream_cmd(uhd::stream_cmd_t::STREAM_MODE_STOP_CONTINUOUS);
            // Drain residual
            while (rx_stream->recv(ptrs, spb, md, 0.05) > 0) {}
        });
    }

    if (do_tx) {
        async_thr = std::thread([&]() {
            uhd::async_metadata_t amd;
            while (!stop.load(std::memory_order_relaxed)) {
                if (tx_stream->recv_async_msg(amd, 0.1)) {
                    switch (amd.event_code) {
                        case uhd::async_metadata_t::EVENT_CODE_UNDERFLOW:
                        case uhd::async_metadata_t::EVENT_CODE_UNDERFLOW_IN_PACKET:
                            st.tx_underruns.fetch_add(1, std::memory_order_relaxed);
                            break;
                        case uhd::async_metadata_t::EVENT_CODE_SEQ_ERROR:
                        case uhd::async_metadata_t::EVENT_CODE_SEQ_ERROR_IN_BURST:
                            st.tx_seq_errors.fetch_add(1, std::memory_order_relaxed);
                            break;
                        case uhd::async_metadata_t::EVENT_CODE_TIME_ERROR:
                            st.tx_late.fetch_add(1, std::memory_order_relaxed);
                            break;
                        default:
                            break;
                    }
                }
            }
        });

        tx_thr = std::thread([&]() {
            const size_t spb = tx_stream->get_max_num_samps() * 4;
            std::vector<std::vector<std::complex<int16_t>>> buffs(
                nch, std::vector<std::complex<int16_t>>(spb, {0, 0}));
            std::vector<const void*> ptrs;
            for (auto& b : buffs) ptrs.push_back(b.data());

            uhd::tx_metadata_t md;
            md.start_of_burst = true;
            md.end_of_burst   = false;
            md.has_time_spec  = true;
            md.time_spec      = start_time;

            while (!stop.load(std::memory_order_relaxed)) {
                size_t n = tx_stream->send(ptrs, spb, md, 0.25);
                st.tx_samps.fetch_add(n, std::memory_order_relaxed);
                md.start_of_burst = false;
                md.has_time_spec  = false;
            }
            md.end_of_burst = true;
            tx_stream->send(ptrs, 0, md, 0.1);
        });
    }

    // Wait for scheduled start + duration
    std::this_thread::sleep_for(std::chrono::milliseconds(150));
    auto t0 = std::chrono::steady_clock::now();
    std::this_thread::sleep_for(std::chrono::duration<double>(duration));
    stop.store(true, std::memory_order_release);
    auto t1 = std::chrono::steady_clock::now();
    double elapsed = std::chrono::duration<double>(t1 - t0).count();

    if (rx_thr.joinable()) rx_thr.join();
    if (tx_thr.joinable()) tx_thr.join();
    if (async_thr.joinable()) async_thr.join();

    double b_per_samp = (otw == "sc12") ? 3.0 : (otw == "sc8" ? 2.0 : 4.0);
    double rx_msps = (st.rx_samps.load() / elapsed) / 1e6;
    double tx_msps = (st.tx_samps.load() / elapsed) / 1e6;
    double wire_mbps = ((do_rx ? rx_msps : 0.0) + (do_tx ? tx_msps : 0.0)) * nch * b_per_samp;

    uint64_t total_errs = st.rx_overruns + st.rx_seq_errors + st.rx_timeouts +
                          st.rx_other_errors + st.rx_ts_gaps +
                          st.tx_underruns + st.tx_seq_errors + st.tx_late;

    std::cout << std::fixed << std::setprecision(2)
              << "BENCH|" << mode << "|ch=" << nch << "|otw=" << otw
              << "|req=" << (actual_rate / 1e6) << "MS/s"
              << "|rx=" << rx_msps << "MS/s|tx=" << tx_msps << "MS/s"
              << "|wire=" << wire_mbps << "MB/s"
              << "|O=" << st.rx_overruns.load()
              << "|D=" << st.rx_seq_errors.load()
              << "|GAP=" << st.rx_ts_gaps.load()
              << "|TO=" << st.rx_timeouts.load()
              << "|U=" << st.tx_underruns.load()
              << "|S=" << st.tx_seq_errors.load()
              << "|L=" << st.tx_late.load()
              << "|" << (total_errs == 0 ? "PASS" : "FAIL")
              << std::endl;
    return (total_errs == 0) ? 0 : 1;
}
