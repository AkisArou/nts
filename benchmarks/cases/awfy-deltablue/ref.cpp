// AWFY's implementation and object tracker are compiled with the reference shim.
#include <cstdint>
#include <cstdlib>
#include <memory>

#include "harness.h"
#include "memory/object_tracker.cpp"
#include "deltablue.cpp"

double bench_run(void) {
    DeltaBlue benchmark;
    volatile int32_t iterations = 1200;
    return benchmark.inner_benchmark_loop(iterations) ? 1 : 0;
}
