// `std::sort` of a fresh copy. The elements hold no NaN and no -0, so `<`
// orders the doubles as JavaScript does.
#include "harness.h"
#include <algorithm>
#include <cstdint>
#include <vector>
static std::vector<std::int32_t> ints(4096);
static std::vector<std::uint32_t> words(4096);
static std::vector<double> doubles(4096);
static const bool filled = [] {
  std::uint32_t state = 1;
  for (int i = 0; i < 4096; ++i) {
    state = state * 1103515245u + 12345u;
    ints[i] = static_cast<std::int32_t>(state);
    words[i] = state;
    doubles[i] = static_cast<std::int32_t>(state) / 1024.0;
  }
  return true;
}();
template <typename T> static std::vector<T> sorted(const std::vector<T> &from) {
  auto copy = from;
  std::sort(copy.begin(), copy.end());
  return copy;
}
static double work(int n) {
  n = (n & 3) + 2;
  double total = 0;
  for (int round = 0; round < n; ++round) {
    const auto a = sorted(ints);
    const auto b = sorted(words);
    const auto c = sorted(doubles);
    for (int i = round; i < 4096; i += 64)
      total += static_cast<double>(a[i]) + b[i] + c[i];
  }
  return total;
}
double bench_run() {
  volatile int seed = filled ? 0 : 1;
  return work(seed);
}
