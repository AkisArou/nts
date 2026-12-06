#include <cstdint>
#include <string>
#include <vector>
#include "harness.h"

static std::string make_owner(char marker) {
    std::string text = std::string(1, marker) + "bcdefghijklmnop";
    for (int power = 0; power < 13; power++) text += text;
    return text;
}

static std::int32_t work(std::int32_t seed) {
    std::vector<std::string> slices;
    for (std::int32_t i = 0; i < 24; i++) {
        const std::string owner = make_owner(static_cast<char>(65 + ((seed + i) & 15)));
        const std::size_t start = static_cast<std::size_t>((seed + i) & 127) * 16;
        slices.push_back(owner.substr(start, 24));
    }
    std::int32_t checksum = 0;
    for (const std::string &slice : slices) {
        checksum += static_cast<std::int32_t>(slice.size()) * slice[0] + slice[16];
    }
    return checksum;
}

double bench_run(void) {
    volatile std::int32_t seed = 3;
    return static_cast<double>(work(seed));
}
