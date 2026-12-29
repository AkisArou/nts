// A new vector for each map, as `map` makes a new typed array.
#include "harness.h"
#include <algorithm>
#include <cstdint>
#include <numeric>
#include <vector>
static std::vector<float> floats(4096);
static std::vector<std::int16_t> shorts(4096);
static const bool filled = [] {
  for (int i = 0; i < 4096; ++i) {
    floats[i] = static_cast<float>(i * 0.25);
    shorts[i] = static_cast<std::int16_t>(i * 7);
  }
  return true;
}();
static double work(int n) {
  n = (n & 3) + 8;
  double total = 0;
  for (int round = 0; round < n; ++round) {
    std::vector<float> scaled(floats.size());
    std::transform(floats.begin(), floats.end(), scaled.begin(), [=](double x) {
      return static_cast<float>(x * 0.5 + round);
    });
    std::vector<std::int16_t> wrapped(shorts.size());
    std::transform(shorts.begin(), shorts.end(), wrapped.begin(), [=](int x) {
      return static_cast<std::int16_t>(x * 5 + round);
    });
    total += std::accumulate(scaled.begin(), scaled.end(), 0.0);
    total += std::accumulate(wrapped.begin(), wrapped.end(), std::int32_t{0});
  }
  return total;
}
double bench_run() {
  volatile int seed = filled ? 0 : 1;
  return work(seed);
}
