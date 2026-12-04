#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "harness.h"

namespace {
std::uint32_t checksum;

int capture_energy(const char* format, double energy) {
    char line[64];
    const int size = std::snprintf(line, sizeof(line), format, energy);
    for (int i = 0; i < size; ++i) {
        checksum = checksum * 31u + static_cast<unsigned char>(line[i]);
    }
    return size;
}
}  // namespace

#define main upstream_main
#define printf capture_energy
#include "upstream/nbody.cpp"
#undef printf
#undef main

double bench_run(void) {
    volatile int input = 1000;
    char program[] = "nbody";
    char steps[16];
    std::snprintf(steps, sizeof(steps), "%d", input);
    char* argv[] = {program, steps, nullptr};
    checksum = 0;
    upstream_main(2, argv);
    return static_cast<double>(checksum);
}
