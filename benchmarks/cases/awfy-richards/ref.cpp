// AWFY's implementation and object tracker are compiled with the reference shim.
#include <cstdint>
#include <cstdlib>
#include <memory>

#include "harness.h"
#include "memory/object_tracker.cpp"
#include "richards.cpp"

double bench_run(void) {
    Richards benchmark;
    volatile int32_t iterations = 1;
    return benchmark.inner_benchmark_loop(iterations) ? 1 : 0;
}
