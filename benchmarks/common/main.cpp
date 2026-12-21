// Times bench_run() and prints "<ns per op> <checksum>".
//
// The checksum is not decoration. The runner compares it across variants, so a
// backend that is fast because it computes the wrong thing fails the benchmark
// rather than winning it.
//
// It is printed as the value's **sixty-four bits**, and that is load-bearing
// rather than fussy. `%.17g` and JavaScript's shortest round-trip disagree on
// ordinary values -- `0.1` is `0.10000000000000001` here and `0.1` there -- and
// the runner compares checksums as *strings*, so the first case to return one
// would report a disagreement no lane caused. Nothing has, because every
// checksum so far happens to be integral. Java's `Double.toString` disagrees
// with both (`1.437497244444425E7`), so a third lane makes it certain rather
// than likely.
//
// This is the convention `nts/rt/Check` already uses in the differential, for
// the reason written there: a harness that lost a bit in transit would report a
// disagreement it caused itself.
//
// Every path runs the workload through one loop, run_window(), compiled once:
// the checksum, the warmup, the timed trials, calibration and every counted
// window. Under LTO the workload inlines into whatever loop calls it, and each
// such loop is its own copy, compiled under its own register pressure: on
// closures a counting loop beside the timed one ran 3 more instructions an
// iteration than the timed copy. One out-of-line loop is the only copy, so
// what is counted is what is timed. nts-bench checks each native binary for
// exactly one run_window (tooling/bench/src/harness_shape.rs).
//
// Counting mode (tooling/bench/README.md is the spec) is selected by
// NTS_BENCH_COUNT_MODE, spelled exactly as bench.mjs spells it: calibrate
// picks a fixed repetition count, count warms the window loop once and then
// runs each of its windows inside perf's enable/disable bracket.
#include "harness.h"
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>

static double now_ns(void) {
  const auto now = std::chrono::steady_clock::now().time_since_epoch();
  return static_cast<double>(
      std::chrono::duration_cast<std::chrono::nanoseconds>(now).count());
}

static std::uint64_t bits_of(double value) {
  std::uint64_t bits;
  std::memcpy(&bits, &value, sizeof bits);
  return bits;
}

static long long count_env(const char *name) {
  const char *text = std::getenv(name);
  if (text == nullptr || *text == '\0') return -1;
  char *end = nullptr;
  const long long value = std::strtoll(text, &end, 10);
  return end != text && *end == '\0' ? value : -1;
}

// One window: the sum of its operations and the time they took.
struct Window {
  double sum;
  double elapsed;
};

// The one loop. Out of line, so no caller gets a copy of the workload of its
// own; its count is read through a volatile, so clang cannot specialize a
// clone for a caller's constant (the checksum's 1, an empty window's 0). The
// sum starts at -0.0, the exact identity of +, so one operation returns
// bench_run()'s own bits. The loop times itself, and its sum outlives the
// clock's call after it, so the sum is kept as a loop inlined into a timing
// caller keeps it: in a stack slot across a workload called out of line (a
// reload, an add and a spill an operation), in a register when the workload
// inlines. A loop that returned its sum bound it to the register a call
// returns in, and spilled and reloaded it twice an operation more.
[[gnu::noinline]] static void run_window(long long reps, Window *out) {
  volatile long long opaque = reps;
  const long long times = opaque;
  const double start = now_ns();
  double sum = -0.0;
  for (long long i = 0; i < times; i++) {
    sum += bench_run();
  }
  out->elapsed = now_ns() - start;
  out->sum = sum;
}

// `reps` operations through the one loop.
static Window window(long long reps) {
  Window ran;
  run_window(reps, &ran);
  return ran;
}

static void perf_command(std::FILE *control, std::FILE *acknowledgement,
                         const char *value) {
  std::fprintf(control, "%s\n", value);
  std::fflush(control);
  char message[8] = {};
  std::size_t length = 0;
  for (;;) {
    const int next = std::fgetc(acknowledgement);
    if (next == EOF) {
      std::fprintf(stderr, "perf control acknowledgement missing\n");
      std::exit(1);
    }
    if (next == '\0') continue; // perf appends a NUL after ack\n
    if (length + 1 < sizeof message) message[length++] = static_cast<char>(next);
    if (next == '\n') break;
  }
  if (std::strcmp(message, "ack\n") != 0) {
    std::fprintf(stderr, "unexpected perf acknowledgement: %s", message);
    std::exit(1);
  }
}

static int calibrate(double checksum) {
  // The timed path's warmup bounds: 20,000 calls or 300 ms.
  const double until = now_ns() + 300'000'000.0;
  long long warmed = 0;
  while (warmed < 20000 && now_ns() < until) {
    window(1);
    warmed++;
  }
  long long reps = 1;
  double elapsed = 0;
  double sink = 0;
  for (;;) {
    const Window ran = window(reps);
    sink += ran.sum;
    elapsed = ran.elapsed;
    if (elapsed >= 20'000'000.0 || reps >= 50'000'000LL) break;
    reps = reps * 2 < 50'000'000LL ? reps * 2 : 50'000'000LL;
  }
  if (sink != sink) {
    std::fprintf(stderr, "unreachable\n");
    return 1;
  }
  std::fprintf(stderr, "NTS_BENCH_SINK %016llx\n",
               static_cast<unsigned long long>(bits_of(sink)));
  std::printf("{\"checksum\":\"%016llx\",\"warmup\":%lld,\"nsPerOp\":%.17g,\"reps\":%lld}\n",
              static_cast<unsigned long long>(bits_of(checksum)), warmed,
              elapsed / static_cast<double>(reps), reps);
  return 0;
}

// One counted window: perf enables the named event (every event when the
// name is empty), the loop runs `reps` operations, and perf disables it.
static void count_window(std::FILE *control, std::FILE *acknowledgement,
                         const char *name, long long reps, double *sink,
                         double *elapsed) {
  char command[48];
  std::snprintf(command, sizeof command, *name ? "enable %s" : "enable", name);
  perf_command(control, acknowledgement, command);
  const Window ran = window(reps);
  *sink = ran.sum;
  *elapsed = ran.elapsed;
  std::snprintf(command, sizeof command, *name ? "disable %s" : "disable", name);
  perf_command(control, acknowledgement, command);
}

static int count(double checksum) {
  const long long n = count_env("NTS_BENCH_COUNT_N");
  const long long warmed = count_env("NTS_BENCH_COUNT_WARMUP");
  if (n < 0 || warmed < 0) {
    std::fprintf(stderr, "fixed counts are required: NTS_BENCH_COUNT_N and NTS_BENCH_COUNT_WARMUP\n");
    return 1;
  }
  // NTS_BENCH_COUNT_WINDOWS names the windows counted after the one warmup,
  // in order: a window named `work...` runs the n operations, every other
  // window runs none, on the same path; the one named `work-1`, or else the
  // first work window, is the one reported (a primed count's work-0 is not).
  // Unset, one unnamed window runs the n operations.
  char windows[128] = "";
  const char *const named = std::getenv("NTS_BENCH_COUNT_WINDOWS");
  if (named != nullptr) {
    const std::size_t length = std::strlen(named);
    if (length == 0 || length >= sizeof windows ||
        std::strspn(named, "abcdefghijklmnopqrstuvwxyz0123456789-,") != length) {
      std::fprintf(stderr, "invalid NTS_BENCH_COUNT_WINDOWS: %s\n", named);
      return 1;
    }
    std::memcpy(windows, named, length + 1);
  }
  // Warm up the loop being counted, outside every window.
  window(warmed);
  std::FILE *const control = std::fopen(std::getenv("NTS_BENCH_COUNT_CONTROL"), "w");
  std::FILE *const acknowledgement = std::fopen(std::getenv("NTS_BENCH_COUNT_ACK"), "r");
  if (control == nullptr || acknowledgement == nullptr) {
    std::fprintf(stderr, "perf control acknowledgement missing\n");
    return 1;
  }
  double sink = 0;
  double elapsed = 0;
  if (named == nullptr) {
    count_window(control, acknowledgement, "", n, &sink, &elapsed);
  } else {
    bool worked = false;
    for (char *window = std::strtok(windows, ","); window != nullptr;
         window = std::strtok(nullptr, ",")) {
      const bool work = std::strncmp(window, "work", 4) == 0;
      double window_sink = 0;
      double window_elapsed = 0;
      count_window(control, acknowledgement, window, work ? n : 0,
                   &window_sink, &window_elapsed);
      if (work && (!worked || std::strcmp(window, "work-1") == 0)) {
        sink = window_sink;
        elapsed = window_elapsed;
        worked = true;
      }
    }
    if (!worked) {
      std::fprintf(stderr, "NTS_BENCH_COUNT_WINDOWS names no work window\n");
      return 1;
    }
  }
  std::fclose(control);
  std::fclose(acknowledgement);
  if (sink != sink) {
    std::fprintf(stderr, "unreachable\n");
    return 1;
  }
  std::printf("{\"checksum\":\"%016llx\",\"warmup\":%lld,\"n\":%lld,\"elapsedNs\":%.17g,\"nsPerOp\":%.17g,\"sink\":%.17g}\n",
              static_cast<unsigned long long>(bits_of(checksum)), warmed, n,
              elapsed, n == 0 ? 0 : elapsed / static_cast<double>(n), sink);
  return 0;
}

int main(void) {
  const char *const mode = std::getenv("NTS_BENCH_COUNT_MODE");
  if (mode != nullptr) {
    const double checksum = window(1).sum;
    if (std::strcmp(mode, "calibrate") == 0) return calibrate(checksum);
    if (std::strcmp(mode, "count") == 0) return count(checksum);
    std::fprintf(stderr, "unknown NTS_BENCH_COUNT_MODE: %s\n", mode);
    return 1;
  }

  // Warm up, and take the value the runner will compare.
  double checksum = window(1).sum;

  // Calibrate to roughly 100ms of work, so a fast case is not measured by
  // clock granularity and a slow one does not take all day.
  const Window first = window(1);
  volatile double sink = first.sum;
  double one = first.elapsed;
  long reps = static_cast<long>(1e8 / (one > 1.0 ? one : 1.0));
  if (reps < 1) {
    reps = 1;
  }
  if (reps > 50000000) {
    reps = 50000000;
  }

  // Best of five. The minimum is the run least contaminated by the scheduler:
  // the mean measures the machine's other tenants as much as the code.
  double best = 1e30;
  for (int trial = 0; trial < 5; trial++) {
    const Window ran = window(reps);
    sink += ran.sum;
    double per = ran.elapsed / static_cast<double>(reps);
    if (per < best) {
      best = per;
    }
  }

  static_cast<void>(sink);
  std::uint64_t bits;
  std::memcpy(&bits, &checksum, sizeof bits);
  printf("%.4f %016llx\n", best, static_cast<unsigned long long>(bits));
  return 0;
}
